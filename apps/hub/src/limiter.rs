//! In-memory limit on login attempts per client address. It complements
//! the per-account lock stored in the database: the account lock stops
//! guessing one password, this stops one address from trying many
//! accounts. Resets when the Hub restarts.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const LOGIN_ATTEMPTS_PER_WINDOW: u32 = 20;
pub const LOGIN_WINDOW: Duration = Duration::from_secs(60);
const MAX_TRACKED: usize = 10_000;

#[derive(Debug, Default)]
pub struct LoginLimiter {
    windows: Mutex<HashMap<Option<IpAddr>, (Instant, u32)>>,
}

impl LoginLimiter {
    /// Counts one attempt. `Err(seconds)` when the address must wait.
    pub fn check(&self, peer: Option<IpAddr>) -> Result<(), u64> {
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() >= MAX_TRACKED {
            windows.retain(|_, (start, _)| now.duration_since(*start) < LOGIN_WINDOW);
        }
        let window = windows.entry(peer).or_insert((now, 0));
        if now.duration_since(window.0) >= LOGIN_WINDOW {
            *window = (now, 0);
        }
        if window.1 >= LOGIN_ATTEMPTS_PER_WINDOW {
            let left = LOGIN_WINDOW.saturating_sub(now.duration_since(window.0));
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
}
