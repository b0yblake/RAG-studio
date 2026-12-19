//! Who may reach the Hub and under which name (L02-T01, ADR 0002).
//!
//! `dev` serves plain HTTP on loopback only, as in L01. `lan` terminates
//! TLS in the Hub, answers only for its public origin and accepts
//! connections only from the subnets an administrator listed.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use ipnet::IpNet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum ProfileName {
    /// Loopback HTTP for development and tests.
    Dev,
    /// HTTPS for an approved LAN: certificate, origin and subnets required.
    Lan,
}

/// `https://host[:port]` the clients use. Lower case, no path, no default
/// port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicOrigin {
    host: String,
    port: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SiteError {
    #[error("public origin must look like https://host[:port] without path, query or user info")]
    BadOrigin,
    #[error("invalid subnet {0}: expected CIDR such as 192.168.10.0/24")]
    BadSubnet(String),
    #[error("subnet {0} allows every address; list the approved subnets")]
    SubnetTooWide(String),
    #[error("the lan profile needs at least one --allow-subnet")]
    NoSubnet,
}

impl PublicOrigin {
    pub fn parse(value: &str) -> Result<Self, SiteError> {
        let rest = value
            .strip_prefix("https://")
            .ok_or(SiteError::BadOrigin)?
            .trim_end_matches('/');
        if rest.is_empty() || rest.contains(['/', '?', '#', '@', ' ', '\\']) {
            return Err(SiteError::BadOrigin);
        }
        let (host, port) = match rest.rsplit_once(':') {
            _ if rest.ends_with(']') => (rest, 443),
            // Bare IPv6 without brackets is ambiguous.
            Some((host, _)) if !host.ends_with(']') && host.contains(':') => {
                return Err(SiteError::BadOrigin);
            }
            Some((host, port)) => (host, port.parse::<u16>().map_err(|_| SiteError::BadOrigin)?),
            None => (rest, 443),
        };
        let host = host.to_ascii_lowercase();
        let valid_name = host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
        let bracketed_ip = host.starts_with('[')
            && host.ends_with(']')
            && host[1..host.len() - 1].parse::<IpAddr>().is_ok();
        if port == 0 || host.len() > 253 || !(valid_name || bracketed_ip) {
            return Err(SiteError::BadOrigin);
        }
        Ok(Self { host, port })
    }

    /// Host name or IP as it appears in the certificate (no brackets).
    pub fn server_name(&self) -> &str {
        self.host.trim_start_matches('[').trim_end_matches(']')
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Value of the `Host` header browsers send for this origin.
    pub fn authority(&self) -> String {
        if self.port == 443 {
            self.host.clone()
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn origin(&self) -> String {
        format!("https://{}", self.authority())
    }
}

/// Parses `--allow-subnet` values. `/0` would allow everything and is
/// refused; so is an empty list.
pub fn parse_subnets(values: &[String]) -> Result<Vec<IpNet>, SiteError> {
    if values.is_empty() {
        return Err(SiteError::NoSubnet);
    }
    values
        .iter()
        .map(|value| {
            let net: IpNet = value
                .trim()
                .parse()
                .map_err(|_| SiteError::BadSubnet(value.clone()))?;
            if net.prefix_len() == 0 {
                return Err(SiteError::SubnetTooWide(value.clone()));
            }
            Ok(net.trunc())
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Dev,
    Lan,
}

/// What the router enforces for every request: accepted `Host` values,
/// accepted `Origin` values for state-changing requests, cookie names.
#[derive(Debug, Clone)]
pub struct Site {
    inner: Arc<SiteInner>,
}

#[derive(Debug)]
struct SiteInner {
    profile: Profile,
    hosts: Vec<String>,
    origins: Vec<String>,
}

impl Site {
    /// Loopback names on the bound port. Other names (DNS rebinding) are
    /// refused even on loopback.
    pub fn dev(port: u16) -> Self {
        let hosts = ["127.0.0.1", "localhost", "[::1]"]
            .map(|host| format!("{host}:{port}"))
            .to_vec();
        let origins = hosts.iter().map(|host| format!("http://{host}")).collect();
        Self {
            inner: Arc::new(SiteInner {
                profile: Profile::Dev,
                hosts,
                origins,
            }),
        }
    }

    pub fn lan(origin: &PublicOrigin) -> Self {
        let mut hosts = vec![origin.authority()];
        if origin.port == 443 {
            hosts.push(format!("{}:443", origin.host));
        }
        Self {
            inner: Arc::new(SiteInner {
                profile: Profile::Lan,
                hosts,
                origins: vec![origin.origin()],
            }),
        }
    }

    pub fn profile(&self) -> Profile {
        self.inner.profile
    }

    /// The Hub's own origin, for links it builds (search `source_url`).
    /// From configuration, never from a request header or a document.
    pub fn base_url(&self) -> &str {
        &self.inner.origins[0]
    }

    pub fn host_allowed(&self, host: &str) -> bool {
        self.inner
            .hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(host))
    }

    pub fn origin_allowed(&self, origin: &str) -> bool {
        self.inner
            .origins
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(origin))
    }

    /// `__Host-` cookies need Secure, so they exist only over TLS.
    pub fn session_cookie(&self) -> &'static str {
        match self.inner.profile {
            Profile::Dev => "rag_session",
            Profile::Lan => "__Host-rag_session",
        }
    }

    pub fn csrf_cookie(&self) -> &'static str {
        match self.inner.profile {
            Profile::Dev => "rag_csrf",
            Profile::Lan => "__Host-rag_csrf",
        }
    }

    pub fn secure_cookies(&self) -> bool {
        self.inner.profile == Profile::Lan
    }
}

/// Connection filter applied right after `accept`, before TLS.
#[derive(Debug, Clone)]
pub enum PeerFilter {
    LoopbackOnly,
    Subnets(Arc<Vec<IpNet>>),
}

impl PeerFilter {
    pub fn allows(&self, peer: SocketAddr) -> bool {
        let ip = peer.ip().to_canonical();
        match self {
            Self::LoopbackOnly => ip.is_loopback(),
            Self::Subnets(nets) => nets.iter().any(|net| net.contains(&ip)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_origin_accepts_names_ports_and_bracketed_ips() {
        let origin = PublicOrigin::parse("https://RAG.Lab.Test:8643/").expect("origin");
        assert_eq!(origin.server_name(), "rag.lab.test");
        assert_eq!(origin.authority(), "rag.lab.test:8643");
        assert_eq!(origin.origin(), "https://rag.lab.test:8643");
        let default_port = PublicOrigin::parse("https://rag.intra.example").expect("origin");
        assert_eq!(default_port.port(), 443);
        assert_eq!(default_port.origin(), "https://rag.intra.example");
        let ip = PublicOrigin::parse("https://[::1]:9443").expect("origin");
        assert_eq!(ip.server_name(), "::1");
    }

    #[test]
    fn public_origin_rejects_http_paths_and_user_info() {
        for value in [
            "http://rag.lab.test",
            "https://",
            "https://rag.lab.test/path",
            "https://user@rag.lab.test",
            "https://rag.lab.test:0",
            "https://rag.lab.test:99999",
            "https://rag..test",
            "https://::1:9443",
            "https://rag.lab.test?x=1",
        ] {
            assert!(PublicOrigin::parse(value).is_err(), "{value}");
        }
    }

    #[test]
    fn subnets_need_a_prefix_and_never_allow_everything() {
        let nets = parse_subnets(&["192.168.10.7/24".into(), "fd00::/8".into()]).expect("subnets");
        assert_eq!(nets[0].to_string(), "192.168.10.0/24");
        assert_eq!(parse_subnets(&[]), Err(SiteError::NoSubnet));
        assert!(matches!(
            parse_subnets(&["0.0.0.0/0".into()]),
            Err(SiteError::SubnetTooWide(_))
        ));
        assert!(matches!(
            parse_subnets(&["::/0".into()]),
            Err(SiteError::SubnetTooWide(_))
        ));
        assert!(matches!(
            parse_subnets(&["192.168.10.300/24".into()]),
            Err(SiteError::BadSubnet(_))
        ));
    }

    #[test]
    fn peer_filter_follows_the_subnets_and_maps_ipv4_in_ipv6() {
        let filter = PeerFilter::Subnets(Arc::new(
            parse_subnets(&["192.168.10.0/24".into()]).expect("subnets"),
        ));
        assert!(filter.allows("192.168.10.20:5000".parse().expect("addr")));
        assert!(filter.allows("[::ffff:192.168.10.20]:5000".parse().expect("addr")));
        assert!(!filter.allows("192.168.11.20:5000".parse().expect("addr")));
        assert!(!filter.allows("127.0.0.1:5000".parse().expect("addr")));
        assert!(PeerFilter::LoopbackOnly.allows("127.0.0.1:1".parse().expect("addr")));
        assert!(!PeerFilter::LoopbackOnly.allows("10.0.0.1:1".parse().expect("addr")));
    }

    #[test]
    fn site_accepts_only_its_own_host_and_origin() {
        let dev = Site::dev(8640);
        assert!(dev.host_allowed("127.0.0.1:8640"));
        assert!(dev.host_allowed("LOCALHOST:8640"));
        assert!(!dev.host_allowed("127.0.0.1:8641"));
        assert!(!dev.host_allowed("evil.example:8640"));
        assert!(dev.origin_allowed("http://localhost:8640"));
        assert!(!dev.origin_allowed("http://evil.example"));
        assert_eq!(dev.session_cookie(), "rag_session");

        let lan = Site::lan(&PublicOrigin::parse("https://rag.lab.test").expect("origin"));
        assert!(lan.host_allowed("rag.lab.test"));
        assert!(lan.host_allowed("rag.lab.test:443"));
        assert!(!lan.host_allowed("192.168.10.5"));
        assert!(lan.origin_allowed("https://rag.lab.test"));
        assert!(!lan.origin_allowed("http://rag.lab.test"));
        assert!(!lan.origin_allowed("null"));
        assert_eq!(lan.session_cookie(), "__Host-rag_session");
        assert!(lan.secure_cookies());
    }
}
