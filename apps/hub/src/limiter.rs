//! In-memory attempt limits. The login limit complements the per-account
//! lock stored in the database: the account lock stops guessing one
//! password, this stops one address from trying many accounts. The same
//! counter limits pairing claims and redemptions per address, token
//! refreshes per address and reads per device binding (L05). Resets when
//! the Hub restarts.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const LOGIN_ATTEMPTS_PER_WINDOW: u32 = 20;
pub const LOGIN_WINDOW: Duration = Duration::from_secs(60);
/// Pairing codes typed by devices, per address and minute.
pub const CLAIMS_PER_MINUTE: u32 = 20;
/// Redemption polls (one every 2 s while waiting), per address and minute.
pub const REDEEMS_PER_MINUTE: u32 = 60;
/// Token refreshes, per address and minute.
pub const REFRESHES_PER_MINUTE: u32 = 30;
/// Reads with one device credential, per binding and minute.
pub const DEVICE_READS_PER_MINUTE: u32 = 120;
const MAX_TRACKED: usize = 10_000;

/// A fixed-window counter per key.
#[derive(Debug)]
pub struct Limiter<K> {
    budget: u32,
    window: Duration,
    windows: Mutex<HashMap<K, (Instant, u32)>>,
}

pub type LoginLimiter = Limiter<Option<IpAddr>>;

impl Default for Limiter<Option<IpAddr>> {
    fn default() -> Self {
        Self::new(LOGIN_ATTEMPTS_PER_WINDOW, LOGIN_WINDOW)
    }
}

impl<K: Hash + Eq> Limiter<K> {
    pub fn new(budget: u32, window: Duration) -> Self {
        Self {
            budget,
            window,
            windows: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one attempt. `Err(seconds)` when the key must wait.
    pub fn check(&self, key: K) -> Result<(), u64> {
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() >= MAX_TRACKED {
            windows.retain(|_, (start, _)| now.duration_since(*start) < self.window);
        }
        let window = windows.entry(key).or_insert((now, 0));
        if now.duration_since(window.0) >= self.window {
            *window = (now, 0);
        }
        if window.1 >= self.budget {
            let left = self.window.saturating_sub(now.duration_since(window.0));
            return Err(left.as_secs().max(1));
        }
        window.1 += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_address_has_its_own_budget() {
        let limiter = LoginLimiter::default();
        let a: IpAddr = "192.168.10.2".parse().expect("ip");
        let b: IpAddr = "192.168.10.3".parse().expect("ip");
        for _ in 0..LOGIN_ATTEMPTS_PER_WINDOW {
            assert!(limiter.check(Some(a)).is_ok());
        }
        let wait = limiter.check(Some(a)).expect_err("over budget");
        assert!((1..=LOGIN_WINDOW.as_secs()).contains(&wait));
        assert!(limiter.check(Some(b)).is_ok());
    }

    #[test]
    fn each_device_binding_has_its_own_budget() {
        let limiter = Limiter::new(2, Duration::from_secs(60));
        assert!(limiter.check("b1".to_owned()).is_ok());
        assert!(limiter.check("b1".to_owned()).is_ok());
        assert!(limiter.check("b1".to_owned()).is_err());
        assert!(limiter.check("b2".to_owned()).is_ok());
    }
}
