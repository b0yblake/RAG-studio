//! A small HTTP/1.1 client: one request per connection, `Connection:
//! close`, TLS through rustls. Plain HTTP is accepted only for a loopback
//! Hub (the `dev` profile); anything on the network must be HTTPS with a
//! certificate the client trusts. Nothing here logs a header or a body.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rustls::pki_types::{CertificateDer, ServerName};

/// Replies larger than this are refused (a chunk window is 2 KiB).
const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

/// Where the Hub is: scheme, host, port. Paths are absolute (`/api/...`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub scheme: Scheme,
    pub host: String,
    pub port: u16,
}

fn is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

impl Endpoint {
    /// Parses `https://host[:port][/]`. `http://` only for a loopback host.
    pub fn parse(url: &str) -> Result<Self, String> {
        let (scheme, rest) = if let Some(rest) = url.strip_prefix("https://") {
            (Scheme::Https, rest)
        } else if let Some(rest) = url.strip_prefix("http://") {
            (Scheme::Http, rest)
        } else {
            return Err("the Hub address must start with https://".into());
        };
        let authority = rest.trim_end_matches('/');
        if authority.is_empty() || authority.contains(['/', '?', '#', '@', ' ']) {
            return Err("the Hub address must be https://host[:port] with no path".into());
        }
        let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
            let (host, after) = bracketed
                .split_once(']')
                .ok_or("unclosed [ in the Hub address")?;
            let port = match after.strip_prefix(':') {
                Some(port) => Some(port),
                None if after.is_empty() => None,
                None => return Err("bad port in the Hub address".into()),
            };
            (host.to_owned(), port)
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) => (host.to_owned(), Some(port)),
                None => (authority.to_owned(), None),
            }
        };
        let port = match port {
            Some(port) => port
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or("bad port in the Hub address")?,
            None if scheme == Scheme::Https => 443,
            None => 80,
        };
        if host.is_empty() {
            return Err("the Hub address has no host".into());
        }
        if scheme == Scheme::Http && !is_loopback(&host) {
            return Err("plain http:// is only for a Hub on this machine; use https://".into());
        }
        Ok(Self { scheme, host, port })
    }

    /// The value of the `Host` header.
    fn host_header(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        let default = match self.scheme {
            Scheme::Https => 443,
            Scheme::Http => 80,
        };
        if self.port == default {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// The canonical form, as stored and shown.
    pub fn url(&self) -> String {
        let scheme = match self.scheme {
            Scheme::Https => "https",
            Scheme::Http => "http",
        };
        format!("{scheme}://{}", self.host_header())
    }
}

#[derive(Debug)]
pub enum HttpError {
    /// No connection was made: nothing reached the Hub.
    Connect(String),
    /// The connection broke after the request may have been sent.
    Io(String),
    /// TLS failed (untrusted certificate, wrong name, protocol).
    Tls(String),
    /// The reply could not be read as HTTP.
    BadReply(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(why) => write!(f, "cannot connect to the Hub: {why}"),
            Self::Io(why) => write!(f, "connection to the Hub broke: {why}"),
            Self::Tls(why) => write!(f, "TLS with the Hub failed: {why}"),
            Self::BadReply(why) => write!(f, "unreadable reply from the Hub: {why}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// From before the connection to the last byte of the reply.
    pub took: Duration,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }

    /// The Hub's `error.code`, if the reply carries one.
    pub fn error_code(&self) -> Option<String> {
        self.json()?
            .get("error")?
            .get("code")?
            .as_str()
            .map(str::to_owned)
    }

    pub fn retry_after(&self) -> Option<u64> {
        self.header("retry-after")?.trim().parse().ok()
    }

    /// How long the Hub says it worked on the reply (`Server-Timing`).
    pub fn hub_time(&self) -> Option<Duration> {
        let ms: f64 = self
            .header("server-timing")?
            .split(',')
            .find_map(|entry| entry.trim().strip_prefix("hub;dur="))?
            .parse()
            .ok()?;
        Duration::try_from_secs_f64(ms / 1000.0).ok()
    }
}

/// SHA-256 fingerprint of every certificate in a PEM file, upper-case hex
/// with colons, as Windows and browsers show it: for a person to compare
/// with the one the administrator gave.
pub fn pem_fingerprints(pem: &[u8]) -> Result<Vec<String>, String> {
    use rustls::pki_types::pem::PemObject;
    use sha2::{Digest, Sha256};
    CertificateDer::pem_slice_iter(pem)
        .map(|cert| {
            let cert = cert.map_err(|error| format!("bad certificate in the CA file: {error}"))?;
            Ok(Sha256::digest(cert.as_ref())
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(":"))
        })
        .collect()
}

/// Trust anchors: a PEM file (lab CA, company CA) or the Windows ROOT store.
pub fn roots_from_pem(pem: &[u8]) -> Result<rustls::RootCertStore, String> {
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(pem) {
        let cert = cert.map_err(|error| format!("bad certificate in the CA file: {error}"))?;
        roots
            .add(cert)
            .map_err(|error| format!("unusable certificate in the CA file: {error}"))?;
    }
    if roots.is_empty() {
        return Err("the CA file holds no certificate".into());
    }
    Ok(roots)
}

/// The current user's and the machine's trusted roots (`ROOT` store).
#[cfg(windows)]
pub fn system_roots() -> Result<rustls::RootCertStore, String> {
    use windows_sys::Win32::Security::Cryptography::{
        CertCloseStore, CertEnumCertificatesInStore, CertOpenSystemStoreW,
    };
    let name: Vec<u16> = "ROOT".encode_utf16().chain(Some(0)).collect();
    let mut roots = rustls::RootCertStore::empty();
    // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the
    // call; the store handle is closed below; each context returned by the
    // enumeration is valid until the next call, and its bytes are copied
    // before that.
    unsafe {
        let store = CertOpenSystemStoreW(0, name.as_ptr());
        if store.is_null() {
            return Err("cannot open the Windows ROOT certificate store".into());
        }
        let mut context = CertEnumCertificatesInStore(store, std::ptr::null());
        while !context.is_null() {
            let encoded = std::slice::from_raw_parts(
                (*context).pbCertEncoded,
                usize::try_from((*context).cbCertEncoded).unwrap_or(0),
            );
            // Some system roots are not usable by webpki; skip them.
            let _ = roots.add(CertificateDer::from(encoded.to_vec()));
            context = CertEnumCertificatesInStore(store, context);
        }
        CertCloseStore(store, 0);
    }
    if roots.is_empty() {
        return Err("the Windows ROOT store holds no usable certificate".into());
    }
    Ok(roots)
}

#[cfg(not(windows))]
pub fn system_roots() -> Result<rustls::RootCertStore, String> {
    Err("give --ca-file: the system store is only read on Windows".into())
}

#[derive(Clone)]
pub struct Client {
    endpoint: Endpoint,
    tls: Option<Arc<rustls::ClientConfig>>,
    /// Connect to this address instead of resolving the host (the name
    /// still goes in SNI, the certificate check and `Host`).
    connect_to: Option<IpAddr>,
}

impl Client {
    /// `roots` is required for HTTPS.
    pub fn new(
        endpoint: Endpoint,
        roots: Option<rustls::RootCertStore>,
        connect_to: Option<IpAddr>,
    ) -> Result<Self, String> {
        let tls = match endpoint.scheme {
            Scheme::Http => None,
            Scheme::Https => {
                let roots = roots.ok_or("HTTPS needs trusted roots")?;
                let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
                let config = rustls::ClientConfig::builder_with_provider(provider)
                    .with_safe_default_protocol_versions()
                    .map_err(|error| error.to_string())?
                    .with_root_certificates(roots)
                    .with_no_client_auth();
                Some(Arc::new(config))
            }
        };
        Ok(Self {
            endpoint,
            tls,
            connect_to,
        })
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    fn connect(&self) -> Result<TcpStream, HttpError> {
        let addrs: Vec<SocketAddr> = match self.connect_to {
            Some(ip) => vec![SocketAddr::new(ip, self.endpoint.port)],
            None => (self.endpoint.host.as_str(), self.endpoint.port)
                .to_socket_addrs()
                .map_err(|error| HttpError::Connect(error.to_string()))?
                .collect(),
        };
        let mut last = String::from("no address");
        for addr in addrs {
            match TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT) {
                Ok(stream) => {
                    stream
                        .set_read_timeout(Some(IO_TIMEOUT))
                        .and_then(|()| stream.set_write_timeout(Some(IO_TIMEOUT)))
                        .map_err(|error| HttpError::Connect(error.to_string()))?;
                    return Ok(stream);
                }
                Err(error) => last = error.to_string(),
            }
        }
        Err(HttpError::Connect(last))
    }

    /// Sends one request. `body` is sent as JSON.
    pub fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
    ) -> Result<Response, HttpError> {
        let mut request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nAccept: application/json\r\nUser-Agent: rag-bridge/{}\r\n",
            self.endpoint.host_header(),
            env!("CARGO_PKG_VERSION")
        );
        for (key, value) in headers {
            request.push_str(&format!("{key}: {value}\r\n"));
        }
        let body = body.unwrap_or_default();
        if !body.is_empty() {
            request.push_str("Content-Type: application/json\r\n");
        }
        request.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        let mut wire = request.into_bytes();
        wire.extend_from_slice(body);

        let started = Instant::now();
        let tcp = self.connect()?;
        let raw = match &self.tls {
            None => exchange(tcp, &wire)?,
            Some(config) => {
                let name = ServerName::try_from(self.endpoint.host.clone())
                    .map_err(|error| HttpError::Tls(error.to_string()))?;
                let conn = rustls::ClientConnection::new(Arc::clone(config), name)
                    .map_err(|error| HttpError::Tls(error.to_string()))?;
                exchange(rustls::StreamOwned::new(conn, tcp), &wire)?
            }
        };
        let took = started.elapsed();
        parse_reply(&raw).map(|reply| Response { took, ..reply })
    }
}

fn exchange(mut stream: impl Read + Write, wire: &[u8]) -> Result<Vec<u8>, HttpError> {
    let classify = |error: std::io::Error| {
        if error.kind() == ErrorKind::InvalidData {
            // rustls reports certificate and handshake failures this way.
            HttpError::Tls(error.to_string())
        } else {
            HttpError::Io(error.to_string())
        }
    };
    stream.write_all(wire).map_err(classify)?;
    stream.flush().map_err(classify)?;
    let mut raw = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if raw.len() > MAX_REPLY_BYTES {
                    return Err(HttpError::BadReply("reply too large".into()));
                }
            }
            // A peer that closes without close_notify after a full reply.
            Err(error) if error.kind() == ErrorKind::UnexpectedEof && !raw.is_empty() => break,
            Err(error) => return Err(classify(error)),
        }
    }
    Ok(raw)
}

/// Parses a complete HTTP/1.1 reply (length-delimited, chunked or until
/// close).
pub fn parse_reply(raw: &[u8]) -> Result<Response, HttpError> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| HttpError::BadReply("no header end".into()))?;
    let head = std::str::from_utf8(&raw[..split])
        .map_err(|_| HttpError::BadReply("header is not UTF-8".into()))?;
    let rest = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let mut parts = status_line.split_whitespace();
    if !parts.next().is_some_and(|v| v.starts_with("HTTP/1.")) {
        return Err(HttpError::BadReply("not HTTP/1.x".into()));
    }
    let status = parts
        .next()
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| HttpError::BadReply("no status".into()))?;
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    let find = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    let body = if find("transfer-encoding").is_some_and(|v| v.eq_ignore_ascii_case("chunked")) {
        dechunk(rest)?
    } else if let Some(length) = find("content-length") {
        let length: usize = length
            .parse()
            .map_err(|_| HttpError::BadReply("bad Content-Length".into()))?;
        if rest.len() < length {
            return Err(HttpError::Io("reply cut short".into()));
        }
        rest[..length].to_vec()
    } else {
        rest.to_vec()
    };
    Ok(Response {
        status,
        headers,
        body,
        took: Duration::ZERO,
    })
}

fn dechunk(mut data: &[u8]) -> Result<Vec<u8>, HttpError> {
    let mut out = Vec::new();
    loop {
        let line_end = data
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| HttpError::Io("chunked reply cut short".into()))?;
        let size_text = std::str::from_utf8(&data[..line_end])
            .map_err(|_| HttpError::BadReply("bad chunk size".into()))?;
        let size_text = size_text.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| HttpError::BadReply("bad chunk size".into()))?;
        data = &data[line_end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if data.len() < size + 2 {
            return Err(HttpError::Io("chunked reply cut short".into()));
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_are_https_or_loopback_http_without_a_path() {
        let hub = Endpoint::parse("https://hub.lab.internal:8443/").expect("https");
        assert_eq!(
            (hub.scheme, hub.host.as_str(), hub.port),
            (Scheme::Https, "hub.lab.internal", 8443)
        );
        assert_eq!(hub.url(), "https://hub.lab.internal:8443");
        assert_eq!(
            Endpoint::parse("https://hub.lab.internal")
                .expect("443")
                .port,
            443
        );
        assert_eq!(
            Endpoint::parse("http://127.0.0.1:8080")
                .expect("loopback")
                .url(),
            "http://127.0.0.1:8080"
        );
        let v6 = Endpoint::parse("https://[fd00::5]:8443").expect("v6");
        assert_eq!(
            (v6.host.as_str(), v6.url()),
            ("fd00::5", "https://[fd00::5]:8443".to_owned())
        );
        for bad in [
            "http://192.168.1.10:8080",
            "http://hub.lab.internal",
            "ftp://hub",
            "https://hub/api",
            "https://user@hub",
            "https://hub:0",
            "https://hub:99999",
            "https://",
            "hub.lab.internal",
        ] {
            assert!(Endpoint::parse(bad).is_err(), "{bad} accepted");
        }
    }

    #[test]
    fn replies_are_read_by_length_by_chunks_or_to_the_end() {
        let sized = parse_reply(
            b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 47\r\nRetry-After: 3\r\n\r\n{\"error\":{\"code\":\"token_expired\",\"message\":\"\"}}",
        )
        .expect("sized");
        assert_eq!(sized.status, 401);
        assert_eq!(sized.error_code().as_deref(), Some("token_expired"));
        assert_eq!(sized.retry_after(), Some(3));
        let chunked = parse_reply(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3;x=y\r\n:1}\r\n0\r\n\r\n",
        )
        .expect("chunked");
        assert_eq!(chunked.json(), Some(serde_json::json!({ "a": 1 })));
        let open = parse_reply(b"HTTP/1.1 204 No Content\r\n\r\n").expect("empty");
        assert!(open.body.is_empty());
        assert!(matches!(
            parse_reply(b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nshort"),
            Err(HttpError::Io(_))
        ));
        assert!(parse_reply(b"garbage").is_err());
    }
}
