//! TLS for the `lan` profile. The Hub refuses to start unless its own
//! certificate chain verifies against the configured CA for the public
//! host name at the current time, and the private key matches the
//! certificate (L02-T01). Nothing here reads or changes the Windows
//! certificate store.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::ServerCertVerifier;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::{RootCertStore, ServerConfig};

#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("cannot read {what} {path}: {reason}")]
    Read {
        what: &'static str,
        path: PathBuf,
        reason: String,
    },
    #[error("{what} {path} holds no usable PEM item")]
    Empty { what: &'static str, path: PathBuf },
    #[error("CA file {0} holds no valid CA certificate")]
    NoTrustAnchor(PathBuf),
    #[error("public host name is not valid for TLS: {0}")]
    BadServerName(String),
    #[error("certificate does not verify for {host} against the configured CA: {reason}")]
    Untrusted { host: String, reason: String },
    #[error("private key does not match the certificate or is unsupported: {0}")]
    KeyMismatch(String),
}

pub struct TlsFiles<'a> {
    pub cert: &'a Path,
    pub key: &'a Path,
    pub ca: &'a Path,
}

fn provider() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

fn read_certs(what: &'static str, path: &Path) -> Result<Vec<CertificateDer<'static>>, TlsError> {
    let certs = CertificateDer::pem_file_iter(path)
        .and_then(|iter| iter.collect::<Result<Vec<_>, _>>())
        .map_err(|error| TlsError::Read {
            what,
            path: path.to_path_buf(),
            reason: error.to_string(),
        })?;
    if certs.is_empty() {
        return Err(TlsError::Empty {
            what,
            path: path.to_path_buf(),
        });
    }
    Ok(certs)
}

/// Loads and checks the certificate, key and CA, then builds the server
/// configuration (TLS 1.3 and 1.2, ALPN `http/1.1`, no client certificate).
pub fn load(files: &TlsFiles<'_>, server_name: &str) -> Result<Arc<ServerConfig>, TlsError> {
    let chain = read_certs("certificate", files.cert)?;
    let anchors = read_certs("CA file", files.ca)?;
    let key = PrivateKeyDer::from_pem_file(files.key).map_err(|error| TlsError::Read {
        what: "private key",
        path: files.key.to_path_buf(),
        reason: error.to_string(),
    })?;

    let mut roots = RootCertStore::empty();
    let (added, _ignored) = roots.add_parsable_certificates(anchors);
    if added == 0 {
        return Err(TlsError::NoTrustAnchor(files.ca.to_path_buf()));
    }
    let name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| TlsError::BadServerName(server_name.to_owned()))?;
    let verifier = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider())
        .build()
        .map_err(|error| TlsError::Untrusted {
            host: server_name.to_owned(),
            reason: error.to_string(),
        })?;
    let (end_entity, intermediates) = chain.split_first().ok_or_else(|| TlsError::Empty {
        what: "certificate",
        path: files.cert.to_path_buf(),
    })?;
    verifier
        .verify_server_cert(end_entity, intermediates, &name, &[], UnixTime::now())
        .map_err(|error| TlsError::Untrusted {
            host: server_name.to_owned(),
            reason: error.to_string(),
        })?;

    let mut config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .map_err(|error| TlsError::KeyMismatch(error.to_string()))?
        .with_no_client_auth()
        .with_single_cert(chain, key)
        .map_err(|error| TlsError::KeyMismatch(error.to_string()))?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}
