//! Password storage: Argon2id with the OWASP minimum parameters
//! (19 MiB memory, 2 iterations, 1 lane), a random 16-byte salt per hash,
//! PHC string format. Only the PHC string is stored.

use std::sync::OnceLock;

use argon2::{Algorithm, Argon2, Params, PasswordHasher, PasswordVerifier, Version};

use crate::AuthError;

/// Without a second factor OWASP and NIST SP 800-63B ask for at least 15
/// characters; long passphrases up to 128 characters are accepted.
pub const MIN_LEN: usize = 15;
pub const MAX_LEN: usize = 128;

const M_COST_KIB: u32 = 19 * 1024;
const T_COST: u32 = 2;
const P_COST: u32 = 1;

fn hasher() -> Argon2<'static> {
    let params = Params::new(M_COST_KIB, T_COST, P_COST, None)
        .unwrap_or_else(|_| unreachable!("constant Argon2 parameters are valid"));
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
}

/// Checks a new password against the policy. Returns a stable reason code.
pub fn check_policy(login: &str, password: &str) -> Result<(), AuthError> {
    let chars = password.chars().count();
    if chars < MIN_LEN {
        return Err(AuthError::Invalid("password_too_short"));
    }
    if chars > MAX_LEN {
        return Err(AuthError::Invalid("password_too_long"));
    }
    if password.chars().any(char::is_control) {
        return Err(AuthError::Invalid("password_control_character"));
    }
    let lowered = password.to_lowercase();
    if !login.is_empty() && lowered.contains(&login.to_lowercase()) {
        return Err(AuthError::Invalid("password_contains_login"));
    }
    let mut distinct: Vec<char> = password.chars().collect();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() < 4 {
        return Err(AuthError::Invalid("password_too_simple"));
    }
    Ok(())
}

/// Hashes a password to a PHC string with a fresh random salt.
pub fn hash(password: &str) -> Result<String, AuthError> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|error| AuthError::Internal(error.to_string()))?;
    hasher()
        .hash_password_with_salt(password.as_bytes(), &salt)
        .map(|phc| phc.to_string())
        .map_err(|error| AuthError::Internal(error.to_string()))
}

/// Verifies a password against a stored PHC string. Any malformed hash is a
/// failed verification, never a panic.
pub fn verify(password: &str, phc: &str) -> bool {
    hasher().verify_password(password.as_bytes(), phc).is_ok()
}

/// Spends the same work as a real verification so an unknown or disabled
/// account cannot be told apart by response time.
pub fn verify_dummy(password: &str) {
    static DUMMY: OnceLock<Option<String>> = OnceLock::new();
    if let Some(phc) = DUMMY.get_or_init(|| hash("dummy-account-password-never-valid").ok()) {
        let _ = verify(password, phc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_argon2id_with_owasp_parameters_and_random_salt() {
        let a = hash("correct horse battery staple").expect("hash");
        let b = hash("correct horse battery staple").expect("hash");
        assert!(a.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{a}");
        assert_ne!(a, b, "salt must differ");
        assert!(!a.contains("correct horse"));
    }

    #[test]
    fn verify_accepts_the_password_and_rejects_others() {
        let phc = hash("correct horse battery staple").expect("hash");
        assert!(verify("correct horse battery staple", &phc));
        assert!(!verify("correct horse battery stapl", &phc));
        assert!(!verify("correct horse battery staple", "not-a-phc-string"));
    }

    #[test]
    fn policy_rejects_short_long_login_based_and_trivial_passwords() {
        assert!(check_policy("alice", "a-long-enough-passphrase").is_ok());
        for (password, code) in [
            ("short-pass", "password_too_short"),
            ("alice-likes-long-phrases", "password_contains_login"),
            ("aaaaaaaaaaaaaaaaaaaa", "password_too_simple"),
            ("tab\tinside-a-passphrase", "password_control_character"),
        ] {
            match check_policy("alice", password) {
                Err(AuthError::Invalid(found)) => assert_eq!(found, code, "{password}"),
                other => panic!("{password}: {other:?}"),
            }
        }
        let long = "x".repeat(60) + &"yz01".repeat(20);
        assert!(matches!(
            check_policy("alice", &long),
            Err(AuthError::Invalid("password_too_long"))
        ));
    }
}
