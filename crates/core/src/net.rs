use std::net::SocketAddr;

pub const DEFAULT_BIND: &str = "127.0.0.1:8640";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BindError {
    #[error(
        "bind address {0} is not loopback; the LAN profile is enabled only after TLS and authentication (L02)"
    )]
    NotLoopback(SocketAddr),
}

/// Development profile: the Hub listens on loopback only (PLAN 3.2).
pub fn require_loopback(addr: &SocketAddr) -> Result<(), BindError> {
    if addr.ip().is_loopback() {
        Ok(())
    } else {
        Err(BindError::NotLoopback(*addr))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_is_accepted() {
        for addr in ["127.0.0.1:8640", "127.0.0.1:0", "[::1]:8640"] {
            let addr: SocketAddr = addr.parse().expect("addr");
            assert_eq!(require_loopback(&addr), Ok(()));
        }
    }

    #[test]
    fn non_loopback_is_rejected() {
        for addr in [
            "0.0.0.0:8640",
            "[::]:8640",
            "192.168.1.10:8640",
            "10.0.0.5:443",
        ] {
            let addr: SocketAddr = addr.parse().expect("addr");
            assert_eq!(require_loopback(&addr), Err(BindError::NotLoopback(addr)));
        }
    }

    #[test]
    fn default_bind_is_loopback() {
        let addr: SocketAddr = DEFAULT_BIND.parse().expect("default bind");
        assert_eq!(require_loopback(&addr), Ok(()));
    }
}
