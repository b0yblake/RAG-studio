#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use rag_core::data_root::DataRoot;

pub fn data_root(dir: &Path) -> DataRoot {
    DataRoot::validate_system(&dir.join("hub")).expect("temp data root is local")
}

/// Minimal HTTP/1.1 client: returns (status, headers, body).
pub fn http(addr: SocketAddr, method: &str, path: &str) -> std::io::Result<(u16, String, String)> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    Ok((status, head.to_owned(), body.to_owned()))
}

pub fn get(addr: SocketAddr, path: &str) -> (u16, String) {
    let (status, _, body) = http(addr, "GET", path).expect("http get");
    (status, body)
}

/// Polls `/readyz` until it is no longer `db_starting`; returns the last body.
pub fn wait_until_settled(addr: SocketAddr) -> (u16, String) {
    let started = Instant::now();
    loop {
        let (status, body) = get(addr, "/readyz");
        if !body.contains("db_starting") || started.elapsed() > Duration::from_secs(20) {
            return (status, body);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---------------------------------------------------------------------------
// HTTP/HTTPS client with headers and body, for the L02 tests.
// ---------------------------------------------------------------------------

use std::sync::Arc;

#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Reply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect()
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("not JSON ({error}): {}", self.body))
    }

    pub fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// `name=value` of a `Set-Cookie` header.
    pub fn cookie(&self, name: &str) -> Option<String> {
        self.all("set-cookie")
            .into_iter()
            .find(|value| value.starts_with(&format!("{name}=")))
            .and_then(|value| value.split(';').next())
            .map(|pair| pair[name.len() + 1..].to_owned())
    }
}

pub struct Tls {
    pub config: Arc<rustls::ClientConfig>,
    pub server_name: String,
}

pub fn tls_client(ca_pem: &str, server_name: &str) -> Tls {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject;
    let mut roots = rustls::RootCertStore::empty();
    for cert in CertificateDer::pem_slice_iter(ca_pem.as_bytes()) {
        roots.add(cert.expect("ca pem")).expect("add root");
    }
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    Tls {
        config: Arc::new(config),
        server_name: server_name.to_owned(),
    }
}

fn parse_reply(raw: &[u8]) -> Reply {
    let text = String::from_utf8_lossy(raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(key, value)| (key.trim().to_owned(), value.trim().to_owned()))
        .collect();
    Reply {
        status,
        headers,
        body: body.to_owned(),
    }
}

/// Sends one request with `Connection: close`. `host` is the `Host` header.
pub fn send(
    addr: SocketAddr,
    tls: Option<&Tls>,
    host: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> std::io::Result<Reply> {
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
    for (key, value) in headers {
        request.push_str(&format!("{key}: {value}\r\n"));
    }
    let body = body.unwrap_or("");
    if !body.is_empty() {
        request.push_str("Content-Type: application/json\r\n");
    }
    request.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));

    let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut raw = Vec::new();
    match tls {
        None => {
            tcp.write_all(request.as_bytes())?;
            tcp.read_to_end(&mut raw)?;
        }
        Some(tls) => {
            let name = rustls::pki_types::ServerName::try_from(tls.server_name.clone())
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            let conn = rustls::ClientConnection::new(Arc::clone(&tls.config), name)
                .map_err(|error| std::io::Error::other(error.to_string()))?;
            let mut stream = rustls::StreamOwned::new(conn, tcp);
            stream.write_all(request.as_bytes())?;
            match stream.read_to_end(&mut raw) {
                Ok(_) => {}
                // A peer that closes without close_notify after a full reply.
                Err(error)
                    if error.kind() == std::io::ErrorKind::UnexpectedEof && !raw.is_empty() => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(parse_reply(&raw))
}

/// A signed-in browser-like client: keeps the session cookie and CSRF
/// token, sends the Hub's own `Origin` on state-changing requests.
pub struct Browser<'a> {
    pub addr: SocketAddr,
    pub tls: Option<&'a Tls>,
    pub host: String,
    pub origin: String,
    pub session_cookie: &'static str,
    pub session: Option<String>,
    pub csrf: Option<String>,
}

impl<'a> Browser<'a> {
    pub fn dev(addr: SocketAddr) -> Self {
        Self {
            addr,
            tls: None,
            host: addr.to_string(),
            origin: format!("http://{addr}"),
            session_cookie: "rag_session",
            session: None,
            csrf: None,
        }
    }

    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> Reply {
        self.request_with(method, path, &[], body)
    }

    /// Like [`Browser::request`], with extra headers such as `If-Match`.
    pub fn request_with(
        &self,
        method: &str,
        path: &str,
        extra: &[(&str, &str)],
        body: Option<&str>,
    ) -> Reply {
        let cookie = self
            .session
            .as_ref()
            .map(|token| format!("{}={token}", self.session_cookie));
        let mut headers: Vec<(&str, &str)> = extra.to_vec();
        if let Some(cookie) = &cookie {
            headers.push(("Cookie", cookie));
        }
        if method != "GET" && method != "HEAD" {
            headers.push(("Origin", &self.origin));
            if let Some(csrf) = &self.csrf {
                headers.push(("X-CSRF-Token", csrf));
            }
        }
        send(
            self.addr, self.tls, &self.host, method, path, &headers, body,
        )
        .expect("request")
    }

    pub fn login(&mut self, login: &str, password: &str) -> Reply {
        let body = serde_json::json!({ "login": login, "password": password }).to_string();
        let reply = self.request("POST", "/api/v1/auth/login", Some(&body));
        if reply.status == 200 {
            self.session = reply.cookie(self.session_cookie);
            self.csrf = reply.json()["csrf_token"].as_str().map(str::to_owned);
        }
        reply
    }
}

// ---------------------------------------------------------------------------
// Lab PKI generated per test run. Never installed in a certificate store.
// ---------------------------------------------------------------------------

pub mod pki {
    use rcgen::{
        BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair,
        KeyUsagePurpose, date_time_ymd,
    };

    pub struct LabCa {
        issuer: CertifiedIssuer<'static, KeyPair>,
    }

    pub struct Leaf {
        pub cert_pem: String,
        pub key_pem: String,
    }

    impl LabCa {
        pub fn new(name: &str) -> Self {
            let mut params = CertificateParams::new(Vec::<String>::new()).expect("params");
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
            params.distinguished_name.push(DnType::CommonName, name);
            let key = KeyPair::generate().expect("key");
            Self {
                issuer: CertifiedIssuer::self_signed(params, key).expect("ca"),
            }
        }

        pub fn pem(&self) -> String {
            self.issuer.pem()
        }

        /// A server certificate for `names`; `expired` puts its validity in
        /// the past.
        pub fn leaf(&self, names: &[&str], expired: bool) -> Leaf {
            let mut params = CertificateParams::new(
                names
                    .iter()
                    .map(|name| (*name).to_owned())
                    .collect::<Vec<_>>(),
            )
            .expect("params");
            params
                .distinguished_name
                .push(DnType::CommonName, names.first().copied().unwrap_or("lab"));
            if expired {
                params.not_before = date_time_ymd(2020, 1, 1);
                params.not_after = date_time_ymd(2021, 1, 1);
            }
            let key = KeyPair::generate().expect("key");
            let cert = params.signed_by(&key, &*self.issuer).expect("sign");
            Leaf {
                cert_pem: cert.pem(),
                key_pem: key.serialize_pem(),
            }
        }
    }
}
