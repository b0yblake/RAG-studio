//! The identity provider the Hub trusts (one issuer): its metadata and
//! signing keys, fetched over HTTPS and verified against the CA file the
//! operator named.
//!
//! Keys are public, so a copy is kept: fresh for ten minutes, and usable up
//! to an hour when the provider cannot be reached. After that every token
//! is refused until the provider answers again; nothing falls back to
//! anonymous access.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http::Uri;
use http_body_util::{BodyExt, Empty, Limited};
use hyper_util::rt::TokioIo;
use jsonwebtoken::jwk::{AlgorithmParameters, Jwk, PublicKeyUse};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_DOCUMENT_BYTES: usize = 256 * 1024;

/// How long keys are used and how often the provider is asked.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Keys younger than this are used without asking again.
    pub fresh: Duration,
    /// Keys older than this are never used.
    pub usable: Duration,
    /// Pause between two attempts, whatever started them: tokens naming
    /// unknown keys cannot make the Hub flood the provider.
    pub pause: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            fresh: Duration::from_secs(600),
            usable: Duration::from_secs(3600),
            pause: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IssuerError {
    #[error("the issuer must be an https URL without query, fragment or user info")]
    BadUrl,
    #[error("cannot read the identity provider's CA file: {0}")]
    CaFile(String),
    #[error("the identity provider's CA file holds no valid CA certificate")]
    NoTrustAnchor,
}

/// Why no key can be given for a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyError {
    /// The provider's current keys do not include it.
    Unknown,
    /// The provider's keys are not available, so nothing can be checked.
    Unavailable,
}

struct Keys {
    keys: Vec<Jwk>,
    fetched: Instant,
}

pub struct Issuer {
    issuer: String,
    tls: Arc<ClientConfig>,
    timing: Timing,
    keys: Mutex<Option<Arc<Keys>>>,
    /// The last attempt; held while one runs, so there is one at a time.
    attempt: tokio::sync::Mutex<Option<Instant>>,
}

#[derive(Deserialize)]
struct ServerMetadata {
    issuer: String,
    jwks_uri: String,
}

#[derive(Deserialize)]
struct KeySet {
    keys: Vec<Value>,
}

/// An `https` URL with a host, and nothing that hides where it goes.
fn https_url(url: &str) -> Option<Uri> {
    let uri: Uri = url.parse().ok()?;
    let authority = uri.authority()?;
    let ok = uri.scheme_str() == Some("https")
        && !authority.as_str().contains('@')
        && !authority.host().is_empty()
        && !url.contains('#');
    ok.then_some(uri)
}

/// Where the provider may publish its metadata: OpenID Connect Discovery,
/// then RFC 8414.
fn metadata_urls(issuer: &str) -> Option<[String; 2]> {
    let uri = https_url(issuer)?;
    let path = uri.path().trim_end_matches('/');
    Some([
        format!(
            "{}/.well-known/openid-configuration",
            issuer.trim_end_matches('/')
        ),
        format!(
            "https://{}/.well-known/oauth-authorization-server{path}",
            uri.authority()?
        ),
    ])
}

/// Signing keys only: no symmetric secret, no encryption key. A key this
/// version cannot read is skipped, not an error.
fn signing_keys(set: KeySet) -> Vec<Jwk> {
    set.keys
        .into_iter()
        .filter_map(|key| serde_json::from_value::<Jwk>(key).ok())
        .filter(|key| {
            matches!(
                key.algorithm,
                AlgorithmParameters::RSA(_)
                    | AlgorithmParameters::EllipticCurve(_)
                    | AlgorithmParameters::OctetKeyPair(_)
            ) && !matches!(
                key.common.public_key_use,
                Some(PublicKeyUse::Encryption | PublicKeyUse::Other(_))
            )
        })
        .collect()
}

impl Issuer {
    /// `ca_pem` holds the CA certificate(s) the provider's own certificate
    /// must verify against. The Windows store is not consulted.
    pub fn new(issuer: &str, ca_pem: &Path, timing: Timing) -> Result<Self, IssuerError> {
        if https_url(issuer).is_none_or(|uri| uri.query().is_some()) {
            return Err(IssuerError::BadUrl);
        }
        let anchors = CertificateDer::pem_file_iter(ca_pem)
            .and_then(|iter| iter.collect::<Result<Vec<_>, _>>())
            .map_err(|error| IssuerError::CaFile(error.to_string()))?;
        let mut roots = RootCertStore::empty();
        if roots.add_parsable_certificates(anchors).0 == 0 {
            return Err(IssuerError::NoTrustAnchor);
        }
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut tls = ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
            .map_err(|error| IssuerError::CaFile(error.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Self {
            issuer: issuer.to_owned(),
            tls: Arc::new(tls),
            timing,
            keys: Mutex::new(None),
            attempt: tokio::sync::Mutex::new(None),
        })
    }

    /// The issuer identifier, compared as text everywhere.
    pub fn id(&self) -> &str {
        &self.issuer
    }

    fn known(&self) -> Option<Arc<Keys>> {
        self.keys
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The key a token's header names. Without a `kid` the provider must
    /// have exactly one key.
    pub async fn key(&self, kid: Option<&str>) -> Result<Jwk, KeyError> {
        if let Some(keys) = self.known()
            && keys.fetched.elapsed() < self.timing.fresh
            && let Some(key) = find(&keys.keys, kid)
        {
            return Ok(key.clone());
        }
        self.refresh().await;
        let keys = self
            .known()
            .filter(|keys| keys.fetched.elapsed() < self.timing.usable)
            .ok_or(KeyError::Unavailable)?;
        find(&keys.keys, kid).cloned().ok_or(KeyError::Unknown)
    }

    /// Asks the provider again, unless an attempt was just made (this one
    /// may have waited for it). The keys known stay when it fails.
    async fn refresh(&self) {
        let mut last = self.attempt.lock().await;
        if last.is_some_and(|at| at.elapsed() < self.timing.pause) {
            return;
        }
        *last = Some(Instant::now());
        match self.fetch_keys().await {
            Ok(keys) => {
                let keys = Keys {
                    keys,
                    fetched: Instant::now(),
                };
                *self.keys.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(keys));
            }
            Err(reason) => {
                tracing::warn!(%reason, "the identity provider's keys could not be read");
            }
        }
    }

    async fn fetch_keys(&self) -> Result<Vec<Jwk>, String> {
        let urls = metadata_urls(&self.issuer).ok_or("bad issuer URL")?;
        let mut metadata = None;
        let mut reason = String::new();
        for url in urls {
            match self.get::<ServerMetadata>(&url).await {
                Ok(found) => {
                    metadata = Some(found);
                    break;
                }
                Err(error) => reason = error,
            }
        }
        let metadata = metadata.ok_or(reason)?;
        // Another issuer's document would hand over another issuer's keys.
        if metadata.issuer != self.issuer {
            return Err("the metadata names another issuer".into());
        }
        let keys = signing_keys(self.get::<KeySet>(&metadata.jwks_uri).await?);
        if keys.is_empty() {
            return Err("the key set holds no signing key".into());
        }
        Ok(keys)
    }

    async fn get<T: DeserializeOwned>(&self, url: &str) -> Result<T, String> {
        let body = tokio::time::timeout(FETCH_TIMEOUT, self.fetch(url))
            .await
            .map_err(|_| "timed out".to_owned())??;
        serde_json::from_slice(&body).map_err(|error| format!("not the expected JSON: {error}"))
    }

    /// One GET, no redirect followed, no credential sent.
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, String> {
        let text = |error: &dyn std::fmt::Display| error.to_string();
        let uri = https_url(url).ok_or("not an https URL")?;
        let authority = uri.authority().ok_or("no host")?.clone();
        let host = authority.host().trim_matches(['[', ']']).to_owned();
        let name = ServerName::try_from(host.clone()).map_err(|e| text(&e))?;
        let stream = TcpStream::connect((host.as_str(), authority.port_u16().unwrap_or(443)))
            .await
            .map_err(|e| text(&e))?;
        let stream = TlsConnector::from(Arc::clone(&self.tls))
            .connect(name, stream)
            .await
            .map_err(|e| text(&e))?;
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| text(&e))?;
        let request = http::Request::get(uri.path_and_query().map_or("/", |p| p.as_str()))
            .header(http::header::HOST, authority.as_str())
            .header(http::header::ACCEPT, "application/json")
            .body(Empty::<bytes::Bytes>::new())
            .map_err(|e| text(&e))?;
        let exchange = async {
            let response = sender.send_request(request).await.map_err(|e| text(&e))?;
            if response.status() != http::StatusCode::OK {
                return Err(format!("HTTP {}", response.status().as_u16()));
            }
            Limited::new(response.into_body(), MAX_DOCUMENT_BYTES)
                .collect()
                .await
                .map(|body| body.to_bytes().to_vec())
                .map_err(|e| text(&e))
        };
        tokio::pin!(connection);
        tokio::pin!(exchange);
        tokio::select! {
            done = &mut exchange => done,
            ended = &mut connection => match ended {
                // The provider closed after its reply: what arrived is read.
                Ok(()) => exchange.await,
                Err(error) => Err(text(&error)),
            },
        }
    }
}

fn find<'a>(keys: &'a [Jwk], kid: Option<&str>) -> Option<&'a Jwk> {
    match kid {
        Some(kid) => keys
            .iter()
            .find(|key| key.common.key_id.as_deref() == Some(kid)),
        None => match keys {
            [only] => Some(only),
            _ => None,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn metadata_is_looked_for_where_both_standards_put_it() {
        assert_eq!(
            metadata_urls("https://idp.lab.test/realms/lab").expect("urls"),
            [
                "https://idp.lab.test/realms/lab/.well-known/openid-configuration",
                "https://idp.lab.test/.well-known/oauth-authorization-server/realms/lab",
            ]
        );
        assert_eq!(
            metadata_urls("https://idp.lab.test/").expect("urls"),
            [
                "https://idp.lab.test/.well-known/openid-configuration",
                "https://idp.lab.test/.well-known/oauth-authorization-server",
            ]
        );
    }

    #[test]
    fn only_plain_https_issuers_are_accepted() {
        let ca = std::path::PathBuf::from("no-such-file.pem");
        for bad in [
            "http://idp.lab.test",
            "idp.lab.test",
            "https://user@idp.lab.test",
            "https://idp.lab.test/#x",
            "https://idp.lab.test/?a=1",
            "",
        ] {
            assert_eq!(
                Issuer::new(bad, &ca, Timing::default()).err(),
                Some(IssuerError::BadUrl),
                "{bad}"
            );
        }
        assert!(matches!(
            Issuer::new("https://idp.lab.test", &ca, Timing::default()),
            Err(IssuerError::CaFile(_))
        ));
    }

    #[test]
    fn symmetric_encryption_and_unreadable_keys_are_left_out() {
        let set: KeySet = serde_json::from_value(json!({ "keys": [
            {"kty": "oct", "kid": "secret", "k": "c2VjcmV0"},
            {"kty": "RSA", "kid": "enc", "use": "enc", "n": "AQAB", "e": "AQAB"},
            {"kty": "RSA", "kid": "sig", "use": "sig", "n": "AQAB", "e": "AQAB"},
            {"kty": "RSA", "kid": "plain", "n": "AQAB", "e": "AQAB"},
            {"kty": "RSA", "kid": "broken"},
            "not a key",
        ]}))
        .expect("set");
        let keys = signing_keys(set);
        let kids: Vec<_> = keys
            .iter()
            .filter_map(|k| k.common.key_id.as_deref())
            .collect();
        assert_eq!(kids, ["sig", "plain"]);
        assert!(find(&keys, Some("sig")).is_some());
        assert!(find(&keys, Some("other")).is_none());
        assert!(find(&keys, None).is_none(), "two keys and no name");
        assert!(find(&keys[..1], None).is_some());
    }
}
