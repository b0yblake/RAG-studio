//! Spotting credentials in text before a file leaves a machine (L11), and
//! again when the Hub receives it from a folder.
//!
//! It knows the fixed shapes of common keys and tokens. It cannot know a
//! password that looks like any other word: the preview a person confirms
//! stays the first protection.

/// Tokens recognised by a fixed prefix: the prefix, how many characters
/// must follow at least, and whether they are all upper case or digits.
const PREFIXES: &[(&str, usize, bool)] = &[
    ("AKIA", 16, true),
    ("ASIA", 16, true),
    ("ghp_", 30, false),
    ("gho_", 30, false),
    ("ghu_", 30, false),
    ("ghs_", 30, false),
    ("ghr_", 30, false),
    ("github_pat_", 30, false),
    ("glpat-", 20, false),
    ("npm_", 36, false),
    ("xoxa-", 20, false),
    ("xoxb-", 20, false),
    ("xoxp-", 20, false),
    ("xoxr-", 20, false),
    ("xoxs-", 20, false),
    ("sk-", 32, false),
    ("sk_live_", 16, false),
    ("rk_live_", 16, false),
    ("AIza", 35, false),
    // This Hub's own device credentials.
    ("rgd_a_", 64, false),
    ("rgd_r_", 64, false),
    ("rgu_a_", 64, false),
    ("rgu_r_", 64, false),
];

fn word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

/// Whether the text holds something shaped like a private key or an access
/// token. The place and the value are never reported.
pub fn holds_secret(text: &str) -> bool {
    holds_private_key(text) || words(text).any(is_token) || holds_jwt(text)
}

/// A PEM, OpenSSH, PGP or PuTTY private key, also inside a string literal.
fn holds_private_key(text: &str) -> bool {
    text.lines().any(|line| {
        line.contains("PuTTY-User-Key-File-")
            || line.split("-----BEGIN ").skip(1).any(|rest| {
                rest.split("-----")
                    .next()
                    .unwrap_or("")
                    .contains("PRIVATE KEY")
            })
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_ascii() && word_char(c as u8)))
        .filter(|word| word.len() >= 20)
}

fn is_token(word: &str) -> bool {
    PREFIXES.iter().any(|(prefix, least, upper)| {
        word.strip_prefix(prefix).is_some_and(|rest| {
            rest.len() >= *least
                && (!upper
                    || rest
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
                // `sk-some-long-kebab-case-name` is a class name, not a key.
                && (*prefix != "sk-" || rest.bytes().any(|b| b.is_ascii_digit()))
        })
    })
}

/// Three base64url parts, the first two starting as JSON objects do.
fn holds_jwt(text: &str) -> bool {
    text.match_indices("eyJ").any(|(at, _)| {
        let end = text[at..]
            .find(|c: char| !(c.is_ascii() && (word_char(c as u8) || c == '.')))
            .map_or(text.len(), |n| at + n);
        let parts: Vec<&str> = text[at..end].split('.').collect();
        parts.len() >= 3
            && parts[0].len() >= 16
            && parts[1].starts_with("eyJ")
            && parts[1].len() >= 16
            && parts[2].len() >= 20
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_key_and_token_shapes_are_found_wherever_they_stand() {
        for text in [
            "-----BEGIN PRIVATE KEY-----\nMII",
            "const k = \"-----BEGIN RSA PRIVATE KEY-----\\nMII\";",
            "PuTTY-User-Key-File-3: ssh-ed25519",
            &format!("aws = AKIA{}", "A1".repeat(8)),
            &format!("token: \"ghp_{}\"", "aB3".repeat(12)),
            &format!("`sk-proj-{}`", "a1".repeat(20)),
            &format!("RAG={}", "rgd_a_".to_owned() + &"0f".repeat(32)),
            &format!("rgu_r_{}", "0f".repeat(32)),
            &format!(
                "Bearer eyJ{}.eyJ{}.{}",
                "a".repeat(20),
                "b".repeat(20),
                "c".repeat(43)
            ),
        ] {
            assert!(holds_secret(text), "{text}");
        }
    }

    #[test]
    fn ordinary_documents_and_code_pass() {
        for text in [
            "Mã PAY-409, ALPHA731 được xử lý sau 24 giờ.",
            "-----BEGIN PUBLIC KEY-----\nMII",
            "class sk-button-with-a-really-long-kebab-case-name",
            "npm_config_registry, ghp_ là tiền tố của token",
            "const AKIA_PREFIX = 'AKIA';",
            "sha256 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
            "đường dẫn eyJ không phải token",
        ] {
            assert!(!holds_secret(text), "{text}");
        }
    }
}
