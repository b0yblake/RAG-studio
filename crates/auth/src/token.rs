//! Session and CSRF secrets: 32 random bytes, sent as 64 hex characters,
//! stored only as a SHA-256 verifier and compared in constant time.

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::AuthError;

pub const SECRET_HEX_LEN: usize = 64;

pub struct Secret {
    /// Sent to the client once. Never stored, logged or put in a URL.
    pub plain: String,
    pub verifier: [u8; 32],
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(redacted)")
    }
}

pub fn new_secret() -> Result<Secret, AuthError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|error| AuthError::Internal(error.to_string()))?;
    let plain = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let verifier = verifier(&plain);
    Ok(Secret { plain, verifier })
}

pub fn verifier(plain: &str) -> [u8; 32] {
    Sha256::digest(plain.as_bytes()).into()
}

/// A presented secret must look like one we issued before any lookup.
pub fn well_formed(plain: &str) -> bool {
    plain.len() == SECRET_HEX_LEN
        && plain
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn matches(plain: &str, stored_verifier: &[u8]) -> bool {
    well_formed(plain) && bool::from(verifier(plain).as_slice().ct_eq(stored_verifier))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_random_hex_and_verified_by_hash_only() {
        let a = new_secret().expect("secret");
        let b = new_secret().expect("secret");
        assert_ne!(a.plain, b.plain);
        assert!(well_formed(&a.plain));
        assert!(matches(&a.plain, &a.verifier));
        assert!(!matches(&b.plain, &a.verifier));
        assert!(!matches("", &a.verifier));
        assert!(!matches(&a.plain.to_uppercase(), &a.verifier));
        assert_eq!(format!("{a:?}"), "Secret(redacted)");
    }
}
