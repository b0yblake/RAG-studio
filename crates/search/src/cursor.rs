//! Continuation cursors of `get_chunk` (K04).
//!
//! A cursor carries only a byte offset inside one chunk and an expiry. An
//! HMAC-SHA256 under a key held in the Hub's memory binds it to the
//! project, person, channel, snapshot, revision and chunk it was issued
//! for: any edit, or use anywhere else, makes it invalid, and a Hub restart
//! invalidates every cursor (search again). Access is decided on every call
//! before a cursor is even looked at, so a cursor never carries a right.

use sha2::{Digest, Sha256};

/// How long a cursor stays usable.
pub const CURSOR_TTL_SECONDS: i64 = 600;
/// Longest accepted cursor text.
pub const MAX_CURSOR_CHARS: usize = 128;

const BLOCK: usize = 64;
const DOMAIN: &str = "rag-chunk-cursor-v1";

/// Secret key of the cursors. Never leaves the process.
#[derive(Clone)]
pub struct CursorKey([u8; 32]);

impl CursorKey {
    /// A fresh random key (one per Hub process).
    pub fn generate() -> Result<Self, getrandom::Error> {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key)?;
        Ok(Self(key))
    }

    pub fn from_bytes(key: [u8; 32]) -> Self {
        Self(key)
    }
}

impl std::fmt::Debug for CursorKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CursorKey(..)")
    }
}

/// What a cursor is bound to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Binding<'a> {
    pub project_id: &'a str,
    pub user_id: &'a str,
    pub channel: &'a str,
    pub snapshot: &'a str,
    pub revision: &'a str,
    pub chunk_id: &'a str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CursorError {
    /// Malformed, edited, or issued for something else.
    Invalid,
    Expired,
}

/// HMAC-SHA256 (RFC 2104).
pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut block = [0u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

fn mac(key: &CursorKey, binding: &Binding<'_>, offset: usize, expires: i64) -> [u8; 32] {
    let (offset, expires) = (offset.to_string(), expires.to_string());
    let mut message = Vec::new();
    for part in [
        DOMAIN,
        binding.project_id,
        binding.user_id,
        binding.channel,
        binding.snapshot,
        binding.revision,
        binding.chunk_id,
        &offset,
        &expires,
    ] {
        message.extend_from_slice(part.as_bytes());
        message.push(0);
    }
    hmac_sha256(&key.0, &message)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A cursor for reading on from `offset` until `expires` (Unix seconds).
pub(crate) fn issue(key: &CursorKey, binding: &Binding<'_>, offset: usize, expires: i64) -> String {
    format!(
        "{offset}.{expires}.{}",
        hex(&mac(key, binding, offset, expires))
    )
}

/// Canonical decimal: digits only, no sign, no leading zero.
fn number<T: std::str::FromStr + ToString>(text: &str) -> Option<T> {
    if text.is_empty() || text.len() > 19 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value: T = text.parse().ok()?;
    (value.to_string() == text).then_some(value)
}

/// The offset a cursor stands for, if it was issued by this key for exactly
/// this binding and has not expired at `now` (Unix seconds).
pub(crate) fn open(
    key: &CursorKey,
    binding: &Binding<'_>,
    cursor: &str,
    now: i64,
) -> Result<usize, CursorError> {
    if cursor.len() > MAX_CURSOR_CHARS {
        return Err(CursorError::Invalid);
    }
    let mut parts = cursor.split('.');
    let (Some(offset), Some(expires), Some(tag), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(CursorError::Invalid);
    };
    let (Some(offset), Some(expires)) = (number::<usize>(offset), number::<i64>(expires)) else {
        return Err(CursorError::Invalid);
    };
    let expected = hex(&mac(key, binding, offset, expires));
    // Constant time over the whole tag.
    if tag.len() != expected.len()
        || tag
            .bytes()
            .zip(expected.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            != 0
    {
        return Err(CursorError::Invalid);
    }
    if now >= expires {
        return Err(CursorError::Expired);
    }
    Ok(offset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc_4231() {
        // Test case 2.
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block is hashed first.
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    fn binding() -> Binding<'static> {
        Binding {
            project_id: "p1",
            user_id: "u1",
            channel: "internal",
            snapshot: "s1",
            revision: "r1",
            chunk_id: "c1",
        }
    }

    #[test]
    fn a_cursor_opens_only_unchanged_for_its_binding_and_in_time() {
        let key = CursorKey::from_bytes([7; 32]);
        let cursor = issue(&key, &binding(), 120, 1_000);
        assert_eq!(open(&key, &binding(), &cursor, 999), Ok(120));
        assert_eq!(
            open(&key, &binding(), &cursor, 1_000),
            Err(CursorError::Expired)
        );
        let edited = cursor.replacen("120.", "121.", 1);
        let padded = cursor.replacen("120.", "0120.", 1);
        let later = cursor.replacen(".1000.", ".9000.", 1);
        for bad in [&edited, &padded, &later, "", "1.2", "1.2.3.4", "-1.5.00"] {
            assert_eq!(
                open(&key, &binding(), bad, 0),
                Err(CursorError::Invalid),
                "{bad}"
            );
        }
        for other in [
            Binding {
                user_id: "u2",
                ..binding()
            },
            Binding {
                channel: "chatgpt",
                ..binding()
            },
            Binding {
                snapshot: "s2",
                ..binding()
            },
            Binding {
                revision: "r2",
                ..binding()
            },
            Binding {
                chunk_id: "c2",
                ..binding()
            },
            Binding {
                project_id: "p2",
                ..binding()
            },
        ] {
            assert_eq!(open(&key, &other, &cursor, 0), Err(CursorError::Invalid));
        }
        let other_key = CursorKey::from_bytes([8; 32]);
        assert_eq!(
            open(&other_key, &binding(), &cursor, 0),
            Err(CursorError::Invalid)
        );
    }
}
