//! Shared types and rules for RAG Studio Hub.
//!
//! This crate never opens the database or the network. It holds the
//! contracts that the Hub, the store and the tests agree on.

pub mod api;
pub mod data_root;
pub mod net;
pub mod paths;
pub mod secret;
pub mod version;

#[cfg(test)]
mod verify_canary {
    /// Used by `scripts/verify.ps1` self-test to prove that a failing test
    /// turns the gate red. Passes unless `RAG_VERIFY_CANARY=fail`.
    #[test]
    fn verify_canary() {
        assert_ne!(
            std::env::var("RAG_VERIFY_CANARY").as_deref(),
            Ok("fail"),
            "deliberate failure requested by the verify.ps1 self-test"
        );
    }
}
