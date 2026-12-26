//! Checking one access token (RFC 9068, RFC 8707): signature with the
//! issuer's own key, issuer, audience, times, scope, and which client asked
//! for which person. The token itself goes no further than this check: it
//! is never logged, stored or passed on.

use std::time::{SystemTime, UNIX_EPOCH};

use jsonwebtoken::errors::ErrorKind;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::Deserialize;

use crate::issuer::{Issuer, KeyError};
use crate::resource::SCOPE;

/// Longest token read.
pub const MAX_TOKEN_CHARS: usize = 8 * 1024;
/// A token is refused this long after it was issued, even if the provider
/// gave it a longer life: someone who signed out there cannot get a new
/// one, so this bounds how long the old one works.
pub const MAX_TOKEN_AGE_SECS: u64 = 3600;
/// Clock difference allowed between the provider and the Hub.
pub const LEEWAY_SECS: u64 = 60;

/// Asymmetric signatures only: `none` and shared secrets are never valid.
const ALGORITHMS: [Algorithm; 5] = [
    Algorithm::RS256,
    Algorithm::PS256,
    Algorithm::ES256,
    Algorithm::ES384,
    Algorithm::EdDSA,
];

/// Who a valid token speaks for, in the provider's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub subject: String,
    pub client_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// HTTP 401, with the reason: `invalid_token`, `token_expired`,
    /// `wrong_audience`, `wrong_issuer`.
    Token(&'static str),
    /// HTTP 403: valid, but without the scope.
    Scope,
    /// HTTP 503: the provider's keys are not available, so nothing is accepted.
    IssuerUnavailable,
}

const INVALID: Refusal = Refusal::Token("invalid_token");

/// Scopes come as one spaced string (`scope`) or a list (`scp`).
#[derive(Deserialize)]
#[serde(untagged)]
enum Scopes {
    Text(String),
    List(Vec<String>),
}

impl Scopes {
    fn has(&self, scope: &str) -> bool {
        match self {
            Self::Text(text) => text.split(' ').any(|s| s == scope),
            Self::List(list) => list.iter().any(|s| s == scope),
        }
    }
}

/// `iss`, `aud`, `exp` and `nbf` are checked by `jsonwebtoken`.
#[derive(Deserialize)]
struct Claims {
    sub: String,
    iat: u64,
    client_id: Option<String>,
    azp: Option<String>,
    scope: Option<Scopes>,
    scp: Option<Scopes>,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Checks `token` for the resource at `resource_url`.
pub async fn verify(issuer: &Issuer, token: &str, resource_url: &str) -> Result<Identity, Refusal> {
    if token.len() > MAX_TOKEN_CHARS {
        return Err(INVALID);
    }
    let header = decode_header(token).map_err(|_| INVALID)?;
    if !ALGORITHMS.contains(&header.alg) {
        return Err(INVALID);
    }
    let access_token = header.typ.as_deref().is_none_or(|typ| {
        ["JWT", "at+jwt", "application/at+jwt"]
            .iter()
            .any(|known| typ.eq_ignore_ascii_case(known))
    });
    if !access_token {
        return Err(INVALID);
    }
    let jwk = issuer
        .key(header.kid.as_deref())
        .await
        .map_err(|error| match error {
            KeyError::Unknown => INVALID,
            KeyError::Unavailable => Refusal::IssuerUnavailable,
        })?;
    // A key published for one algorithm is not used with another.
    if jwk
        .common
        .key_algorithm
        .is_some_and(|alg| Algorithm::try_from(alg).ok() != Some(header.alg))
    {
        return Err(INVALID);
    }
    let key = DecodingKey::from_jwk(&jwk).map_err(|_| INVALID)?;
    let mut rules = Validation::new(header.alg);
    rules.leeway = LEEWAY_SECS;
    rules.validate_nbf = true;
    rules.set_issuer(&[issuer.id()]);
    rules.set_audience(&[resource_url]);
    rules.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let claims = decode::<Claims>(token, &key, &rules)
        .map_err(|error| match error.kind() {
            ErrorKind::ExpiredSignature => Refusal::Token("token_expired"),
            ErrorKind::InvalidAudience => Refusal::Token("wrong_audience"),
            ErrorKind::InvalidIssuer => Refusal::Token("wrong_issuer"),
            _ => INVALID,
        })?
        .claims;
    identity(claims, now())
}

/// The checks of ours on claims whose signature, issuer and audience hold.
fn identity(claims: Claims, now: u64) -> Result<Identity, Refusal> {
    if claims.iat > now + LEEWAY_SECS {
        return Err(INVALID);
    }
    if claims.iat + MAX_TOKEN_AGE_SECS + LEEWAY_SECS < now {
        return Err(Refusal::Token("token_expired"));
    }
    let client_id = match (claims.client_id, claims.azp) {
        (Some(id), Some(azp)) if id != azp => return Err(INVALID),
        (Some(id), _) | (None, Some(id)) => id,
        (None, None) => return Err(INVALID),
    };
    if claims.sub.is_empty() || client_id.is_empty() {
        return Err(INVALID);
    }
    let allowed = [&claims.scope, &claims.scp]
        .into_iter()
        .flatten()
        .any(|scopes| scopes.has(SCOPE));
    if !allowed {
        return Err(Refusal::Scope);
    }
    Ok(Identity {
        subject: claims.sub,
        client_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const NOW: u64 = 1_800_000_000;

    fn read(claims: Value) -> Result<Identity, Refusal> {
        identity(serde_json::from_value(claims).expect("claims"), NOW)
    }

    #[test]
    fn a_token_names_its_person_client_and_scope() {
        let ok = Identity {
            subject: "u-b".into(),
            client_id: "app".into(),
        };
        for claims in [
            json!({"sub": "u-b", "iat": NOW, "client_id": "app", "scope": "openid rag:read"}),
            json!({"sub": "u-b", "iat": NOW, "azp": "app", "scp": ["rag:read"]}),
            json!({"sub": "u-b", "iat": NOW, "azp": "app", "client_id": "app", "scp": "rag:read"}),
        ] {
            assert_eq!(read(claims.clone()), Ok(ok.clone()), "{claims}");
        }
        for claims in [
            json!({"sub": "u-b", "iat": NOW, "client_id": "app"}),
            json!({"sub": "u-b", "iat": NOW, "client_id": "app", "scope": "openid"}),
            json!({"sub": "u-b", "iat": NOW, "client_id": "app", "scope": "rag:readwrite"}),
            json!({"sub": "u-b", "iat": NOW, "client_id": "app", "scp": ["RAG:READ"]}),
        ] {
            assert_eq!(read(claims.clone()), Err(Refusal::Scope), "{claims}");
        }
        for claims in [
            json!({"sub": "u-b", "iat": NOW, "scope": "rag:read"}),
            json!({"sub": "", "iat": NOW, "client_id": "app", "scope": "rag:read"}),
            json!({"sub": "u-b", "iat": NOW, "client_id": "", "scope": "rag:read"}),
            json!({"sub": "u-b", "iat": NOW, "client_id": "a", "azp": "b", "scope": "rag:read"}),
        ] {
            assert_eq!(read(claims.clone()), Err(INVALID), "{claims}");
        }
    }

    #[test]
    fn a_token_stops_working_an_hour_after_it_was_issued() {
        let at = |iat: u64| {
            read(json!({"sub": "u-b", "iat": iat, "client_id": "app", "scope": "rag:read"}))
        };
        assert!(at(NOW - MAX_TOKEN_AGE_SECS).is_ok());
        assert_eq!(
            at(NOW - MAX_TOKEN_AGE_SECS - LEEWAY_SECS - 1),
            Err(Refusal::Token("token_expired"))
        );
        assert!(at(NOW + LEEWAY_SECS).is_ok());
        assert_eq!(at(NOW + LEEWAY_SECS + 1), Err(INVALID), "from the future");
    }
}
