//! In-memory attempt limits. The login limit complements the per-account
//! lock stored in the database: the account lock stops guessing one
//! password, this stops one address from trying many accounts. The same
//! counter limits pairing claims and redemptions per address, token
//! refreshes per address and reads per device binding (L05), reads per
//! person and bytes read per person, channel and project (L08). Resets when
//! the Hub restarts.

use std::collections::HashMap;
use std::hash::Hash;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const LOGIN_ATTEMPTS_PER_WINDOW: u64 = 20;
pub const LOGIN_WINDOW: Duration = Duration::from_secs(60);
/// Pairing codes typed by devices, per address and minute.
pub const CLAIMS_PER_MINUTE: u64 = 20;
/// Redemption polls (one every 2 s while waiting), per address and minute.
pub const REDEEMS_PER_MINUTE: u64 = 60;
/// Token refreshes, per address and minute.
pub const REFRESHES_PER_MINUTE: u64 = 30;
/// Reads with one device credential, per binding and minute.
pub const DEVICE_READS_PER_MINUTE: u64 = 120;
/// MCP messages over HTTPS of one allowed client, per binding and minute:
/// each tool call comes with a few others (`initialize`, `tools/list`). The
/// reads themselves count against [`DEVICE_READS_PER_MINUTE`] too.
pub const MCP_MESSAGES_PER_MINUTE: u64 = 600;
/// Searches, status and chunk reads of one signed-in person, per minute.
/// Provisional like the byte budget: L13 sets both from measured load.
pub const PERSON_READS_PER_MINUTE: u64 = 240;
/// Bytes of search, status and chunk replies sent to one person on one
/// channel of one project, per minute: about 85 times the 12 KiB target of
/// one question (K06), so it stops a client that loops, not one that works.
pub const READ_BYTES_PER_MINUTE: u64 = 1024 * 1024;
const MAX_TRACKED: usize = 10_000;

/// A fixed-window counter per key: of attempts, or of any amount spent.
#[derive(Debug)]
pub struct Limiter<K> {
    budget: AtomicU64,
    window: Duration,
    windows: Mutex<HashMap<K, (Instant, u64)>>,
}

pub type LoginLimiter = Limiter<Option<IpAddr>>;

impl Default for Limiter<Option<IpAddr>> {
    fn default() -> Self {
        Self::new(LOGIN_ATTEMPTS_PER_WINDOW, LOGIN_WINDOW)
    }
}

impl<K: Hash + Eq> Limiter<K> {
    pub fn new(budget: u64, window: Duration) -> Self {
        Self {
            budget: AtomicU64::new(budget),
            window,
            windows: Mutex::new(HashMap::new()),
        }
    }

    /// Counts one attempt. `Err(seconds)` when the key must wait.
    pub fn check(&self, key: K) -> Result<(), u64> {
        self.admit(key, 1)
    }

    /// Whether the key has budget left, without spending any: for an
    /// amount known only afterwards, which [`Limiter::spend`] then adds.
    pub fn has_budget(&self, key: K) -> Result<(), u64> {
        self.admit(key, 0)
    }

    fn admit(&self, key: K, amount: u64) -> Result<(), u64> {
        let budget = self.budget.load(Ordering::Relaxed);
        self.with_window(key, |spent, left| {
            if *spent >= budget {
                return Err(left.as_secs().max(1));
            }
            *spent = spent.saturating_add(amount);
            Ok(())
        })
    }

    /// Adds what an admitted request turned out to cost. The last one of a
    /// window may go over the budget; the next one waits.
    pub fn spend(&self, key: K, amount: u64) {
        self.with_window(key, |spent, _| *spent = spent.saturating_add(amount));
    }

    /// Changes the budget (tests).
    #[cfg(debug_assertions)]
    pub(crate) fn set_budget(&self, budget: u64) {
        self.budget.store(budget, Ordering::Relaxed);
    }

    /// Runs `f` on what the key spent in its window and the time left in it.
    fn with_window<T>(&self, key: K, f: impl FnOnce(&mut u64, Duration) -> T) -> T {
        let now = Instant::now();
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if windows.len() >= MAX_TRACKED {
            windows.retain(|_, (start, _)| now.duration_since(*start) < self.window);
        }
        let window = windows.entry(key).or_insert((now, 0));
        if now.duration_since(window.0) >= self.window {
            *window = (now, 0);
        }
        let left = self.window.saturating_sub(now.duration_since(window.0));
        f(&mut window.1, left)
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

    #[test]
    fn a_byte_budget_admits_until_it_is_spent_and_starts_again() {
        let limiter = Limiter::new(1000, Duration::from_millis(300));
        assert!(limiter.has_budget("a").is_ok());
        assert!(limiter.has_budget("a").is_ok(), "asking spends nothing");
        limiter.spend("a", 900);
        assert!(limiter.has_budget("a").is_ok());
        limiter.spend("a", 900);
        assert_eq!(limiter.has_budget("a"), Err(1));
        assert!(limiter.has_budget("b").is_ok());
        std::thread::sleep(Duration::from_millis(350));
        assert!(limiter.has_budget("a").is_ok(), "a new window");
    }
}
