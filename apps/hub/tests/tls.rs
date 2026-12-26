//! L02-T01: dev and lan profiles, certificate checks on both sides, Host
//! and Origin rules, no CORS, request limits, no internal endpoints.
//! Loopback only; certificates are generated per run and never installed.

mod common;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use common::pki::LabCa;
use common::{Browser, Tls, send, tls_client};
use rag_hub::config::{ConfigError, DataRootArg, HubArgs};
use rag_hub::runtime::NetProfile;
use rag_hub::site::ProfileName;
use rag_hub::{Hub, HubConfig, HubError, RunningHub};

const PASSWORD: &str = "lab only passphrase 0001";
const NAME: &str = "rag.lab.test";
const EXE: &str = env!("CARGO_BIN_EXE_rag-hub");

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .expect("runtime")
}

fn write(dir: &Path, name: &str, content: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, content).expect("write lab file");
    path
}

/// A lab CA, a valid leaf for `rag.lab.test` and the data root.
struct Lab {
    dir: tempfile::TempDir,
    ca: LabCa,
    ca_file: PathBuf,
    cert_file: PathBuf,
    key_file: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let ca = LabCa::new("RAG Studio lab CA");
        let leaf = ca.leaf(&[NAME], false);
        let ca_file = write(dir.path(), "ca.pem", &ca.pem());
        let cert_file = write(dir.path(), "server.pem", &leaf.cert_pem);
        let key_file = write(dir.path(), "server.key", &leaf.key_pem);
        Self {
            dir,
            ca,
            ca_file,
            cert_file,
            key_file,
        }
    }

    fn root(&self) -> PathBuf {
        self.dir.path().join("hub")
    }

    fn args(&self, port: u16, subnets: &[&str]) -> HubArgs {
        HubArgs {
            data_root: DataRootArg {
                data_root: Some(self.root()),
            },
            bind: "127.0.0.1:0".parse().expect("bind"),
            web_dir: None,
            profile: ProfileName::Lan,
            tls_cert: Some(self.cert_file.clone()),
            tls_key: Some(self.key_file.clone()),
            tls_ca: Some(self.ca_file.clone()),
            public_origin: Some(format!("https://{NAME}:{port}")),
            oauth_issuer: None,
            oauth_ca: None,
            oauth_clients: Vec::new(),
            allow_subnets: subnets.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn create_operator(&self) {
        let root = common::data_root(self.dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
    }

    fn client(&self) -> Tls {
        tls_client(&self.ca.pem(), NAME)
    }
}

/// Picks a free loopback port so the public origin can name it.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .expect("probe")
        .local_addr()
        .expect("addr")
        .port()
}

fn start(rt: &tokio::runtime::Runtime, config: HubConfig) -> RunningHub {
    rt.block_on(Hub::start(config)).expect("hub starts")
}

fn lan_hub(rt: &tokio::runtime::Runtime, lab: &Lab, subnets: &[&str]) -> (RunningHub, SocketAddr) {
    lab.create_operator();
    let port = free_port();
    let mut args = lab.args(port, subnets);
    args.bind = format!("127.0.0.1:{port}").parse().expect("bind");
    let hub = start(rt, args.resolve().expect("lan config is valid"));
    let addr = hub.local_addr();
    (hub, addr)
}

fn tls_browser<'a>(addr: SocketAddr, tls: &'a Tls) -> Browser<'a> {
    Browser {
        addr,
        tls: Some(tls),
        host: format!("{NAME}:{}", addr.port()),
        origin: format!("https://{NAME}:{}", addr.port()),
        session_cookie: "__Host-rag_session",
        session: None,
        csrf: None,
    }
}

#[test]
fn lan_profile_refuses_wrong_certificates_and_settings() {
    let lab = Lab::new();
    let other_ca = LabCa::new("Unrelated CA");
    let untrusted = other_ca.leaf(&[NAME], false);
    let wrong_name = lab.ca.leaf(&["other.lab.test"], false);
    let expired = lab.ca.leaf(&[NAME], true);
    let second = lab.ca.leaf(&[NAME], false);
    let d = lab.dir.path();
    let files = |name: &str, leaf: &common::pki::Leaf| {
        (
            write(d, &format!("{name}.pem"), &leaf.cert_pem),
            write(d, &format!("{name}.key"), &leaf.key_pem),
        )
    };
    let (untrusted_cert, untrusted_key) = files("untrusted", &untrusted);
    let (wrong_cert, wrong_key) = files("wrong-name", &wrong_name);
    let (expired_cert, expired_key) = files("expired", &expired);
    let (_, other_key) = files("second", &second);

    let mut cases: Vec<(&str, HubArgs)> = Vec::new();
    let mut add = |label: &'static str, change: &dyn Fn(&mut HubArgs)| {
        let mut args = lab.args(8643, &["127.0.0.0/8"]);
        change(&mut args);
        cases.push((label, args));
    };
    add("chain from another CA", &|a| {
        (a.tls_cert, a.tls_key) = (Some(untrusted_cert.clone()), Some(untrusted_key.clone()))
    });
    add("name does not match", &|a| {
        (a.tls_cert, a.tls_key) = (Some(wrong_cert.clone()), Some(wrong_key.clone()))
    });
    add("expired", &|a| {
        (a.tls_cert, a.tls_key) = (Some(expired_cert.clone()), Some(expired_key.clone()))
    });
    add("key of another certificate", &|a| {
        a.tls_key = Some(other_key.clone())
    });
    add("missing CA file", &|a| {
        a.tls_ca = Some(d.join("missing.pem"))
    });
    add("no public origin", &|a| a.public_origin = None);
    add("http origin", &|a| {
        a.public_origin = Some(format!("http://{NAME}"))
    });
    add("no subnet", &|a| a.allow_subnets.clear());
    add("subnet /0", &|a| a.allow_subnets = vec!["0.0.0.0/0".into()]);
    add("TLS option on dev", &|a| a.profile = ProfileName::Dev);

    for (label, args) in cases {
        match args.resolve() {
            Ok(_) => panic!("{label}: accepted"),
            Err(error) => {
                let expected = match label {
                    "chain from another CA" | "name does not match" | "expired" => {
                        matches!(
                            &error,
                            ConfigError::Tls(rag_hub::tls::TlsError::Untrusted { .. })
                        )
                    }
                    "key of another certificate" => matches!(
                        &error,
                        ConfigError::Tls(rag_hub::tls::TlsError::KeyMismatch(_))
                    ),
                    "missing CA file" => matches!(
                        &error,
                        ConfigError::Tls(rag_hub::tls::TlsError::Read { .. })
                    ),
                    "no public origin" => matches!(&error, ConfigError::Missing(_)),
                    "TLS option on dev" => matches!(&error, ConfigError::LanOnly(_)),
                    _ => matches!(&error, ConfigError::Site(_)),
                };
                assert!(expected, "{label}: unexpected error {error}");
            }
        }
    }

    // The executable maps these to exit code 4 before touching anything.
    let output = std::process::Command::new(EXE)
        .args([
            "run",
            "--profile",
            "lan",
            "--bind",
            "127.0.0.1:0",
            "--allow-subnet",
            "127.0.0.0/8",
        ])
        .args(["--public-origin", &format!("https://{NAME}")])
        .arg("--tls-cert")
        .arg(&expired_cert)
        .arg("--tls-key")
        .arg(&expired_key)
        .arg("--tls-ca")
        .arg(&lab.ca_file)
        .arg("--data-root")
        .arg(lab.root())
        .env_remove("RAG_HUB_DATA_ROOT")
        .output()
        .expect("run");
    assert_eq!(
        output.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !lab.root().join("db").exists(),
        "nothing created before the configuration is valid"
    );
}

/// L09: the identity provider, its CA and the clients come together, on
/// `lan` only; anything less is refused, not run without checks.
#[test]
fn oauth_options_come_together_and_on_lan_only() {
    let lab = Lab::new();
    let port = free_port();
    let with = |issuer: Option<&str>, ca: bool, clients: &[&str]| {
        let mut args = lab.args(port, &["127.0.0.0/8"]);
        args.oauth_issuer = issuer.map(str::to_owned);
        args.oauth_ca = ca.then(|| lab.ca_file.clone());
        args.oauth_clients = clients.iter().map(|c| (*c).to_owned()).collect();
        args
    };
    let idp = Some("https://idp.lab.test");
    with(None, false, &[]).resolve().expect("off");
    with(idp, true, &["chatgpt=app-1", "claude_cloud=app-2"])
        .resolve()
        .expect("on");

    for args in [
        with(None, true, &[]),
        with(None, false, &["chatgpt=app-1"]),
        with(idp, false, &["chatgpt=app-1"]),
        with(idp, true, &[]),
    ] {
        let error = args.resolve().expect_err("incomplete");
        assert!(matches!(error, ConfigError::Missing(_)), "{error}");
    }
    for clients in [
        &["app-1"][..],
        &["chatgpt="],
        &["chatgpt=a b"],
        // Nothing that signs in from a cloud is internal.
        &["internal=app-1"],
        &["chatgpt=app-1", "claude_cloud=app-1"],
    ] {
        let error = with(idp, true, clients).resolve().expect_err("client");
        assert!(matches!(error, ConfigError::BadClient(_)), "{error}");
    }
    let error = with(Some("http://idp.lab.test"), true, &["chatgpt=a"])
        .resolve()
        .expect_err("plain http");
    assert!(matches!(error, ConfigError::Issuer(_)), "{error}");

    let mut dev = with(idp, true, &["chatgpt=app-1"]);
    dev.profile = ProfileName::Dev;
    (dev.tls_cert, dev.tls_key, dev.tls_ca) = (None, None, None);
    dev.public_origin = None;
    dev.allow_subnets.clear();
    let error = dev.resolve().expect_err("dev");
    assert!(
        matches!(error, ConfigError::LanOnly("--oauth-issuer")),
        "{error}"
    );
}

/// L09: without a provider the endpoint is off, not open.
#[test]
fn mcp_over_https_is_off_unless_configured() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["127.0.0.0/8"]);
    let tls = lab.client();
    let host = format!("{NAME}:{}", addr.port());
    let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let accept = ("Accept", "application/json, text/event-stream");
    for (method, path, headers, body) in [
        ("POST", "/mcp/projects/p-1", &[accept][..], Some(body)),
        (
            "POST",
            "/mcp/projects/p-1",
            &[accept, ("Authorization", "Bearer x")],
            Some(body),
        ),
        (
            "GET",
            "/.well-known/oauth-protected-resource/mcp/projects/p-1",
            &[],
            None,
        ),
    ] {
        let reply = send(addr, Some(&tls), &host, method, path, headers, body).expect("send");
        assert_eq!((reply.status, reply.code().as_str()), (501, "mcp_off"));
    }
    rt.block_on(hub.shutdown()).expect("shutdown");
}

#[test]
fn lan_profile_without_an_operator_refuses_to_start() {
    let lab = Lab::new();
    let rt = runtime();
    let config = lab
        .args(free_port(), &["127.0.0.0/8"])
        .resolve()
        .expect("config");
    let error = rt
        .block_on(Hub::start(config.clone()))
        .err()
        .expect("must refuse");
    assert!(matches!(error, HubError::NoOperator), "{error:?}");
    assert_eq!(error.exit_code(), 4);
    // The data root is free again.
    rag_store::DataRootLock::acquire(&config.data_root).expect("lock released");
}

#[test]
fn lan_hub_serves_https_only_to_clients_that_trust_its_certificate() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["127.0.0.0/8"]);
    let host = format!("{NAME}:{}", addr.port());

    let good = lab.client();
    let reply = send(addr, Some(&good), &host, "GET", "/healthz", &[], None).expect("https");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, r#"{"status":"ok"}"#);
    assert_eq!(
        reply.header("strict-transport-security"),
        Some("max-age=31536000")
    );
    assert_eq!(
        send(addr, Some(&good), &host, "GET", "/readyz", &[], None)
            .expect("https")
            .status,
        200
    );

    let other_ca = LabCa::new("Unrelated CA");
    let distrusting = tls_client(&other_ca.pem(), NAME);
    assert!(
        send(
            addr,
            Some(&distrusting),
            &host,
            "GET",
            "/healthz",
            &[],
            None
        )
        .is_err(),
        "unknown CA must fail"
    );
    let wrong_name = tls_client(&lab.ca.pem(), "other.lab.test");
    assert!(
        send(addr, Some(&wrong_name), &host, "GET", "/healthz", &[], None).is_err(),
        "wrong name must fail"
    );

    // Plain HTTP to the TLS port gets no HTTP answer.
    let plain = send(addr, None, &host, "GET", "/healthz", &[], None);
    assert!(plain.map(|reply| reply.status != 200).unwrap_or(true));

    rt.block_on(hub.shutdown()).expect("stop");
}

#[test]
fn requests_for_other_hosts_or_from_other_origins_are_refused_without_cors() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["127.0.0.0/8"]);
    let tls = lab.client();
    let host = format!("{NAME}:{}", addr.port());
    let origin = format!("https://{NAME}:{}", addr.port());
    let body = serde_json::json!({ "login": "operator", "password": PASSWORD }).to_string();

    for bad_host in ["evil.example", &addr.to_string(), "rag.lab.test:1"] {
        let reply = send(addr, Some(&tls), bad_host, "GET", "/healthz", &[], None).expect("https");
        assert_eq!(reply.status, 421, "Host {bad_host}");
        assert_eq!(reply.code(), "invalid_host");
    }

    for (label, headers) in [
        ("foreign origin", vec![("Origin", "https://evil.example")]),
        ("no origin", vec![]),
        ("http origin", vec![("Origin", "http://rag.lab.test")]),
        (
            "cross-site fetch",
            vec![
                ("Origin", origin.as_str()),
                ("Sec-Fetch-Site", "cross-site"),
            ],
        ),
    ] {
        let reply = send(
            addr,
            Some(&tls),
            &host,
            "POST",
            "/api/v1/auth/login",
            &headers,
            Some(&body),
        )
        .expect("https");
        assert_eq!(reply.status, 403, "{label}: {}", reply.body);
        assert_eq!(reply.code(), "origin_rejected", "{label}");
        assert!(
            reply.cookie("__Host-rag_session").is_none(),
            "{label}: no session"
        );
    }

    let preflight = send(
        addr,
        Some(&tls),
        &host,
        "OPTIONS",
        "/api/v1/auth/login",
        &[
            ("Origin", "https://evil.example"),
            ("Access-Control-Request-Method", "POST"),
        ],
        None,
    )
    .expect("https");
    assert!(
        preflight.status >= 400,
        "preflight status {}",
        preflight.status
    );
    for reply in [&preflight] {
        for header in [
            "access-control-allow-origin",
            "access-control-allow-credentials",
            "access-control-allow-methods",
        ] {
            assert!(
                reply.header(header).is_none(),
                "{header} must never be sent"
            );
        }
    }

    let ok = send(
        addr,
        Some(&tls),
        &host,
        "POST",
        "/api/v1/auth/login",
        &[("Origin", origin.as_str())],
        Some(&body),
    )
    .expect("https");
    assert_eq!(ok.status, 200, "{}", ok.body);
    assert!(ok.header("access-control-allow-origin").is_none());
    rt.block_on(hub.shutdown()).expect("stop");
}

#[test]
fn session_cookies_over_tls_are_host_prefixed_secure_http_only_and_strict() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["127.0.0.0/8"]);
    let tls = lab.client();
    let mut browser = tls_browser(addr, &tls);
    let reply = browser.login("operator", PASSWORD);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let cookies = reply.all("set-cookie");
    let session = cookies
        .iter()
        .find(|c| c.starts_with("__Host-rag_session="))
        .expect("session cookie");
    let csrf = cookies
        .iter()
        .find(|c| c.starts_with("__Host-rag_csrf="))
        .expect("csrf cookie");
    for flag in [
        "Path=/",
        "Secure",
        "HttpOnly",
        "SameSite=Strict",
        "Max-Age=43200",
    ] {
        assert!(
            session.split("; ").any(|part| part == flag),
            "session cookie lacks {flag}: {session}"
        );
    }
    assert!(!session.contains("Domain="), "host-only cookie");
    assert!(
        csrf.contains("; Secure") && csrf.contains("SameSite=Strict"),
        "{csrf}"
    );
    assert!(!csrf.contains("HttpOnly"), "the page reads the CSRF cookie");
    assert_eq!(
        browser.request("GET", "/api/v1/me", None).json()["user"]["login"],
        "operator"
    );
    assert_eq!(
        browser.request("POST", "/api/v1/auth/logout", None).status,
        204
    );
    assert_eq!(browser.request("GET", "/api/v1/me", None).status, 401);
    rt.block_on(hub.shutdown()).expect("stop");
}

#[test]
fn connections_from_outside_the_allowed_subnets_are_dropped() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["10.255.255.0/24"]);
    let tls = lab.client();
    let host = format!("{NAME}:{}", addr.port());
    let reply = send(addr, Some(&tls), &host, "GET", "/healthz", &[], None);
    assert!(
        reply.is_err() || reply.is_ok_and(|r| r.status == 0),
        "loopback is not in the allowed subnet"
    );
    rt.block_on(hub.shutdown()).expect("stop");
}

#[test]
fn only_approved_endpoints_are_exposed() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["127.0.0.0/8"]);
    let tls = lab.client();
    let host = format!("{NAME}:{}", addr.port());
    for path in [
        "/internal",
        "/internal/worker/jobs",
        "/debug/vars",
        "/metrics",
        "/admin",
        "/db",
        "/api/v1/internal/jobs",
        "/api/v1/admin",
        "/api/v1/embedding",
        // Documents are routes since L03; their storage internals are not.
        "/api/v1/projects/x/blobs",
        "/api/v1/projects/x/chunks",
        // The list of revisions is a route since L12; one revision has only
        // its text, and going back has no shortcut past a draft.
        "/api/v1/projects/x/documents/y/revisions/z",
        "/api/v1/projects/x/documents/y/rollback",
        "/api/v1/projects/x/rules",
    ] {
        let reply = send(addr, Some(&tls), &host, "GET", path, &[], None).expect("https");
        assert_eq!(reply.status, 404, "{path}: {}", reply.body);
    }
    rt.block_on(hub.shutdown()).expect("stop");
}

#[test]
fn oversized_bodies_and_headers_are_refused() {
    let lab = Lab::new();
    let rt = runtime();
    let (hub, addr) = lan_hub(&rt, &lab, &["127.0.0.0/8"]);
    let tls = lab.client();
    let host = format!("{NAME}:{}", addr.port());
    let origin = format!("https://{NAME}:{}", addr.port());
    let big = format!(
        r#"{{"login":"operator","password":"{}"}}"#,
        "x".repeat(100 * 1024)
    );
    let reply = send(
        addr,
        Some(&tls),
        &host,
        "POST",
        "/api/v1/auth/login",
        &[("Origin", &origin)],
        Some(&big),
    )
    .expect("https");
    assert_eq!(reply.status, 413, "{}", reply.body);
    assert_eq!(reply.code(), "payload_too_large");
    assert!(!reply.body.contains("xxxx"), "input is not echoed");

    let huge_header = "y".repeat(20 * 1024);
    let reply = send(
        addr,
        Some(&tls),
        &host,
        "GET",
        "/healthz",
        &[("X-Filler", &huge_header)],
        None,
    );
    assert!(
        reply.is_err() || reply.is_ok_and(|r| r.status == 431),
        "oversized headers refused"
    );
    rt.block_on(hub.shutdown()).expect("stop");
}

#[test]
fn dev_profile_refuses_rebinding_hosts_on_loopback() {
    let dir = tempfile::tempdir().expect("tempdir");
    let rt = runtime();
    let config = HubConfig {
        data_root: common::data_root(dir.path()),
        bind: "127.0.0.1:0".parse().expect("bind"),
        web_dir: None,
        net: NetProfile::Dev,
    };
    let hub = start(&rt, config);
    let addr = hub.local_addr();
    let reply = send(
        addr,
        None,
        &format!("evil.example:{}", addr.port()),
        "GET",
        "/healthz",
        &[],
        None,
    )
    .expect("http");
    assert_eq!(reply.status, 421);
    let reply = send(
        addr,
        None,
        &format!("localhost:{}", addr.port()),
        "GET",
        "/healthz",
        &[],
        None,
    )
    .expect("http");
    assert_eq!(reply.status, 200);
    assert!(
        reply.header("strict-transport-security").is_none(),
        "no HSTS over loopback HTTP"
    );
    rt.block_on(hub.shutdown()).expect("stop");
}
