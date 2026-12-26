//! A lab identity provider for MCP over HTTPS (L09): OpenID metadata, keys,
//! the authorization code flow with PKCE, refresh and sign-out, over HTTPS
//! with a certificate of the test's own CA, on loopback. Tests can also
//! have it sign any claims, change its keys or go down.
//!
//! It exists to test what the Hub checks. It is not an identity provider
//! anyone should run, and passing here says nothing about a real one.

#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Form, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Json, Response};
use axum::routing::{get, post};
use axum::{Router, serve::Listener};
use jsonwebtoken::jwk::Jwk;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use rcgen::{KeyPair, PKCS_ECDSA_P256_SHA256, PKCS_RSA_SHA256};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;

use crate::common::pki::LabCa;

pub const SCOPE: &str = "rag:read";
/// Life of an access token unless a test changes it.
const TOKEN_SECS: u64 = 300;

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_secs()
}

pub fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .chain(std::iter::repeat(&0))
            .take(3)
            .fold(0_usize, |n, b| (n << 8) | usize::from(*b));
        for i in 0..=chunk.len() {
            text.push(char::from(ALPHABET[(n >> (18 - 6 * i)) & 63]));
        }
    }
    text
}

fn random() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A signing key and what the provider publishes about it.
pub struct Key {
    kid: String,
    alg: Algorithm,
    signer: EncodingKey,
    jwk: Value,
}

impl Key {
    pub fn new(alg: Algorithm) -> Self {
        let pair = match alg {
            Algorithm::RS256 => KeyPair::generate_for(&PKCS_RSA_SHA256),
            Algorithm::ES256 => KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256),
            other => panic!("no lab key for {other:?}"),
        }
        .expect("key pair");
        let der = pair.serialize_der();
        let signer = match alg {
            // PKCS#8 wraps the PKCS#1 key this function wants in a header of
            // fixed length for a key of this size.
            Algorithm::RS256 => {
                assert_eq!(der[22..24], [0x04, 0x82], "an octet string");
                EncodingKey::from_rsa_der(&der[26..])
            }
            _ => EncodingKey::from_ec_der(&der),
        };
        let kid = random();
        let mut jwk =
            serde_json::to_value(Jwk::from_encoding_key(&signer, alg).expect("jwk")).expect("json");
        jwk["kid"] = json!(kid);
        jwk["use"] = json!("sig");
        Self {
            kid,
            alg,
            signer,
            jwk,
        }
    }

    pub fn kid(&self) -> &str {
        &self.kid
    }

    pub fn sign(&self, claims: &Value) -> String {
        let mut header = Header::new(self.alg);
        header.typ = Some("at+jwt".to_owned());
        header.kid = Some(self.kid.clone());
        self.sign_with(&header, claims)
    }

    pub fn sign_with(&self, header: &Header, claims: &Value) -> String {
        encode(header, claims, &self.signer).expect("sign")
    }
}

/// What a person agreed to, behind a code or a refresh token.
#[derive(Clone)]
struct Grant {
    subject: String,
    client_id: String,
    redirect_uri: String,
    challenge: String,
    resource: String,
    scope: String,
}

struct Inner {
    url: String,
    /// Client id to its registered redirect address.
    clients: Mutex<HashMap<String, String>>,
    /// The key that signs, and whether it is published.
    keys: Mutex<Vec<Arc<Key>>>,
    codes: Mutex<HashMap<String, Grant>>,
    refresh: Mutex<HashMap<String, Grant>>,
    person: Mutex<Option<String>>,
    token_secs: AtomicU64,
    down: AtomicBool,
    key_reads: AtomicUsize,
    named_issuer: Mutex<Option<String>>,
    issued: Mutex<Vec<String>>,
}

impl Inner {
    fn access_token(&self, grant: &Grant) -> String {
        let claims = json!({
            "iss": self.url,
            "sub": grant.subject,
            "aud": grant.resource,
            "client_id": grant.client_id,
            "scope": grant.scope,
            "iat": now(),
            "exp": now() + self.token_secs.load(Ordering::SeqCst),
            "jti": random(),
        });
        let key = Arc::clone(&self.keys.lock().expect("keys")[0]);
        key.sign(&claims)
    }

    fn issue(&self, grant: Grant) -> Response {
        let (access, refresh) = (self.access_token(&grant), random());
        let reply = json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": self.token_secs.load(Ordering::SeqCst),
            "refresh_token": refresh,
            "scope": grant.scope,
        });
        self.issued
            .lock()
            .expect("issued")
            .extend([access, refresh.clone()]);
        self.refresh.lock().expect("refresh").insert(refresh, grant);
        ([(header::CACHE_CONTROL, "no-store")], Json(reply)).into_response()
    }
}

pub struct Idp {
    inner: Arc<Inner>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Idp {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Idp {
    /// Starts on a free loopback port with a certificate of `ca`.
    pub fn start(rt: &tokio::runtime::Runtime, ca: &LabCa) -> Self {
        let leaf = ca.leaf(&["127.0.0.1"], false);
        let cert = CertificateDer::from_pem_slice(leaf.cert_pem.as_bytes()).expect("cert");
        let key = PrivateKeyDer::from_pem_slice(leaf.key_pem.as_bytes()).expect("key");
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .expect("tls");
        let tcp = rt
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .expect("listen");
        let inner = Arc::new(Inner {
            url: format!("https://{}", tcp.local_addr().expect("addr")),
            clients: Mutex::default(),
            keys: Mutex::new(vec![Arc::new(Key::new(Algorithm::RS256))]),
            codes: Mutex::default(),
            refresh: Mutex::default(),
            person: Mutex::default(),
            token_secs: AtomicU64::new(TOKEN_SECS),
            down: AtomicBool::new(false),
            key_reads: AtomicUsize::new(0),
            named_issuer: Mutex::default(),
            issued: Mutex::default(),
        });
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(metadata))
            .route("/keys", get(keys))
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .with_state(Arc::clone(&inner));
        let listener = Https {
            tcp,
            tls: TlsAcceptor::from(Arc::new(tls)),
            inner: Arc::clone(&inner),
        };
        let server = rt.spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self { inner, server }
    }

    /// The issuer identifier.
    pub fn url(&self) -> &str {
        &self.inner.url
    }

    pub fn register(&self, client_id: &str, redirect_uri: &str) {
        self.inner
            .clients
            .lock()
            .expect("clients")
            .insert(client_id.to_owned(), redirect_uri.to_owned());
    }

    /// Who the provider's sign-in page sees from now on.
    pub fn sign_in(&self, subject: &str) {
        *self.inner.person.lock().expect("person") = Some(subject.to_owned());
    }

    /// Ends the person's session: no new code and no refresh. Access tokens
    /// already issued cannot be called back.
    pub fn sign_out(&self, subject: &str) {
        *self.inner.person.lock().expect("person") = None;
        self.inner
            .refresh
            .lock()
            .expect("refresh")
            .retain(|_, grant| grant.subject != subject);
    }

    /// Connections are dropped before any reply while `down`.
    pub fn down(&self, down: bool) {
        self.inner.down.store(down, Ordering::SeqCst);
    }

    pub fn token_life(&self, secs: u64) {
        self.inner.token_secs.store(secs, Ordering::SeqCst);
    }

    /// Signs with a new key and stops publishing the old one.
    pub fn rotate(&self, alg: Algorithm) {
        *self.inner.keys.lock().expect("keys") = vec![Arc::new(Key::new(alg))];
    }

    /// How often the keys were read.
    pub fn key_reads(&self) -> usize {
        self.inner.key_reads.load(Ordering::SeqCst)
    }

    /// Makes the metadata name another issuer (`None`: its own).
    pub fn name_issuer(&self, issuer: Option<&str>) {
        *self.inner.named_issuer.lock().expect("issuer") = issuer.map(str::to_owned);
    }

    pub fn key(&self) -> Arc<Key> {
        Arc::clone(&self.inner.keys.lock().expect("keys")[0])
    }

    /// The claims of a good access token for `resource`.
    pub fn claims(&self, resource: &str, subject: &str, client_id: &str) -> Value {
        json!({
            "iss": self.inner.url,
            "sub": subject,
            "aud": resource,
            "client_id": client_id,
            "scope": SCOPE,
            "iat": now(),
            "exp": now() + TOKEN_SECS,
        })
    }

    /// A good access token, as the token endpoint would issue it.
    pub fn token(&self, resource: &str, subject: &str, client_id: &str) -> String {
        self.key().sign(&self.claims(resource, subject, client_id))
    }

    /// Every access and refresh token handed out through the flow.
    pub fn issued(&self) -> Vec<String> {
        self.inner.issued.lock().expect("issued").clone()
    }
}

struct Https {
    tcp: TcpListener,
    tls: TlsAcceptor,
    inner: Arc<Inner>,
}

impl Listener for Https {
    type Io = tokio_rustls::server::TlsStream<TcpStream>;
    type Addr = std::net::SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            let Ok((stream, addr)) = self.tcp.accept().await else {
                continue;
            };
            if self.inner.down.load(Ordering::SeqCst) {
                continue;
            }
            if let Ok(stream) = self.tls.accept(stream).await {
                return (stream, addr);
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

type Shared = State<Arc<Inner>>;
type Fields = HashMap<String, String>;

async fn metadata(State(idp): Shared) -> Json<Value> {
    let named = idp.named_issuer.lock().expect("issuer").clone();
    Json(json!({
        "issuer": named.unwrap_or_else(|| idp.url.clone()),
        "authorization_endpoint": format!("{}/authorize", idp.url),
        "token_endpoint": format!("{}/token", idp.url),
        "jwks_uri": format!("{}/keys", idp.url),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "scopes_supported": [SCOPE],
        "authorization_response_iss_parameter_supported": true,
    }))
}

async fn keys(State(idp): Shared) -> Json<Value> {
    idp.key_reads.fetch_add(1, Ordering::SeqCst);
    let keys: Vec<Value> = idp
        .keys
        .lock()
        .expect("keys")
        .iter()
        .map(|key| key.jwk.clone())
        .collect();
    Json(json!({ "keys": keys }))
}

fn refuse(error: &str) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": error }))).into_response()
}

/// Percent-encodes a query value.
fn encoded(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The sign-in and consent pages, reduced to their outcome.
async fn authorize(State(idp): Shared, Query(q): Query<Fields>) -> Response {
    let field = |name: &str| q.get(name).cloned().unwrap_or_default();
    let (client_id, redirect_uri) = (field("client_id"), field("redirect_uri"));
    let known = idp
        .clients
        .lock()
        .expect("clients")
        .get(&client_id)
        .cloned();
    if known.as_deref() != Some(redirect_uri.as_str()) {
        return refuse("invalid_client");
    }
    if field("response_type") != "code"
        || field("code_challenge_method") != "S256"
        || field("code_challenge").len() != 43
    {
        return refuse("invalid_request");
    }
    if field("resource").is_empty() {
        return refuse("invalid_target");
    }
    let Some(subject) = idp.person.lock().expect("person").clone() else {
        return refuse("login_required");
    };
    let code = random();
    let grant = Grant {
        subject,
        client_id,
        redirect_uri: redirect_uri.clone(),
        challenge: field("code_challenge"),
        resource: field("resource"),
        scope: field("scope"),
    };
    idp.codes.lock().expect("codes").insert(code.clone(), grant);
    let to = format!(
        "{redirect_uri}?code={code}&state={}&iss={}",
        encoded(&field("state")),
        encoded(&idp.url)
    );
    (StatusCode::FOUND, [(header::LOCATION, to)]).into_response()
}

async fn token(State(idp): Shared, Form(f): Form<Fields>) -> Response {
    let field = |name: &str| f.get(name).cloned().unwrap_or_default();
    let grant = match field("grant_type").as_str() {
        // A code and a refresh token work once.
        "authorization_code" => {
            let grant = idp.codes.lock().expect("codes").remove(&field("code"));
            let verifier = field("code_verifier");
            grant.filter(|g| {
                g.redirect_uri == field("redirect_uri")
                    && base64url(&Sha256::digest(verifier.as_bytes())) == g.challenge
            })
        }
        "refresh_token" => idp
            .refresh
            .lock()
            .expect("refresh")
            .remove(&field("refresh_token")),
        _ => return refuse("unsupported_grant_type"),
    };
    match grant.filter(|g| {
        g.client_id == field("client_id") && [&g.resource, ""].contains(&field("resource").as_str())
    }) {
        Some(grant) => idp.issue(grant),
        None => refuse("invalid_grant"),
    }
}
