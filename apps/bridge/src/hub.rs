//! Talking to the Hub as a device: pairing, reads with the binding's access
//! token, and refresh-token rotation.
//!
//! Retries are bounded: at most [`RETRIES`] more attempts after the first,
//! waiting 0.5, 1 and 2 s, or the Hub's `Retry-After` (at most 30 s). A
//! request that changes state on the Hub (claim, redeem, refresh) is sent
//! again only when it cannot have been processed: no connection was made,
//! or the Hub answered 429 or 503 before doing anything. A broken connection
//! after a refresh was sent is not retried, because sending the same refresh
//! token twice makes the Hub revoke the binding.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::http::{Client, Endpoint, HttpError, Response, Scheme, roots_from_pem, system_roots};
use crate::store::{BindingRecord, Home, Purpose, Secrets, valid_binding_id};

pub const EXIT_OK: i32 = 0;
/// The Hub refused the request (not found, invalid, rate limited...).
pub const EXIT_REFUSED: i32 = 1;
/// Bad arguments or input.
pub const EXIT_USAGE: i32 = 2;
/// The Hub could not be reached, or TLS failed.
pub const EXIT_NETWORK: i32 = 3;
/// The credential is revoked, expired or missing: pair this device again.
pub const EXIT_PAIR_AGAIN: i32 = 4;

/// Extra attempts after the first one.
pub const RETRIES: usize = 3;
const BACKOFF_MS: [u64; RETRIES] = [500, 1000, 2000];
const MAX_RETRY_AFTER_SECS: u64 = 30;
/// How long `pair` waits for the person to confirm at most.
pub const PAIR_WAIT: Duration = Duration::from_secs(600);

const CLAIM_PATH: &str = "/api/v1/pairings/claim";
const TOKEN_PATH: &str = "/api/v1/device/token";
const REVOKE_PATH: &str = "/api/v1/device/revoke";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub exit: i32,
    /// The Hub's error code, when it gave one; for a failure without a
    /// reply ([`EXIT_NETWORK`]), the bridge's own: `hub_unreachable`,
    /// `connection_lost`, `tls_failed` or `bad_reply`; for what the bridge
    /// refuses itself, the code given to [`Failure::coded`], if any.
    pub code: Option<String>,
    pub message: String,
}

impl Failure {
    pub fn usage(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_USAGE,
            code: None,
            message: message.into(),
        }
    }

    pub fn local(message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_REFUSED,
            code: None,
            message: message.into(),
        }
    }

    /// A refusal of the bridge itself that a caller may tell apart.
    pub fn coded(code: &str, message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_REFUSED,
            code: Some(code.to_owned()),
            message: message.into(),
        }
    }

    pub fn pair_again(code: Option<String>, message: impl Into<String>) -> Self {
        Self {
            exit: EXIT_PAIR_AGAIN,
            code,
            message: message.into(),
        }
    }

    /// No usable reply. The code is the bridge's own, so a caller can tell
    /// an unreachable Hub from an untrusted certificate.
    pub fn network(error: &HttpError) -> Self {
        let code = match error {
            HttpError::Connect(_) => "hub_unreachable",
            HttpError::Io(_) => "connection_lost",
            HttpError::Tls(_) => "tls_failed",
            HttpError::BadReply(_) => "bad_reply",
        };
        Self {
            exit: EXIT_NETWORK,
            code: Some(code.to_owned()),
            message: error.to_string(),
        }
    }

    /// A reply the caller does not accept, turned into an exit code.
    pub fn from_reply(reply: &Response) -> Self {
        let code = reply.error_code();
        let exit = match (reply.status, code.as_deref()) {
            (
                401,
                Some(
                    "credential_revoked" | "credential_expired" | "invalid_credential"
                    | "token_expired",
                ),
            ) => EXIT_PAIR_AGAIN,
            (502..=504, _) => EXIT_NETWORK,
            _ => EXIT_REFUSED,
        };
        let message = match exit {
            EXIT_PAIR_AGAIN => "this device's credential no longer works: pair it again".to_owned(),
            EXIT_NETWORK => format!("the Hub is not available (HTTP {})", reply.status),
            _ => format!("the Hub refused the request (HTTP {})", reply.status),
        };
        Self {
            exit,
            code,
            message,
        }
    }
}

/// Which failures a request may be sent again after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resend {
    /// Reads: also after a broken connection.
    Idempotent,
    /// Claim, redeem, refresh: only when the Hub cannot have acted.
    NotProcessed,
}

/// The pause before attempt `retry` (0-based), or `None` to stop.
pub fn next_delay(
    retry: usize,
    outcome: &Result<Response, HttpError>,
    resend: Resend,
) -> Option<Duration> {
    if retry >= RETRIES {
        return None;
    }
    let backoff = Duration::from_millis(BACKOFF_MS[retry]);
    match outcome {
        Err(HttpError::Connect(_)) => Some(backoff),
        Err(HttpError::Io(_)) if resend == Resend::Idempotent => Some(backoff),
        Err(_) => None,
        Ok(reply) if reply.status == 429 || reply.status == 503 => {
            Some(reply.retry_after().map_or(backoff, |secs| {
                Duration::from_secs(secs.clamp(1, MAX_RETRY_AFTER_SECS))
            }))
        }
        Ok(_) => None,
    }
}

pub fn send(
    client: &Client,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    resend: Resend,
) -> Result<Response, Failure> {
    let mut retry = 0;
    loop {
        let outcome = client.send(method, path, headers, body);
        match next_delay(retry, &outcome, resend) {
            Some(pause) => {
                std::thread::sleep(pause);
                retry += 1;
            }
            None => return outcome.map_err(|error| Failure::network(&error)),
        }
    }
}

/// Percent-encodes one path segment or query value.
pub fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The client for a Hub address, trusting `ca_file` or the Windows store.
pub fn client_for(
    hub: &str,
    ca_file: Option<&str>,
    resolve: Option<&str>,
) -> Result<Client, Failure> {
    let endpoint = Endpoint::parse(hub).map_err(Failure::usage)?;
    let connect_to = resolve
        .map(|ip| {
            ip.parse::<IpAddr>()
                .map_err(|_| Failure::usage("--resolve must be an IP address"))
        })
        .transpose()?;
    let roots = match (endpoint.scheme, ca_file) {
        (Scheme::Http, _) => None,
        (Scheme::Https, Some(path)) => {
            let pem = std::fs::read(path)
                .map_err(|error| Failure::usage(format!("cannot read the CA file: {error}")))?;
            Some(roots_from_pem(&pem).map_err(Failure::usage)?)
        }
        (Scheme::Https, None) => Some(system_roots().map_err(Failure::local)?),
    };
    Client::new(endpoint, roots, connect_to).map_err(Failure::local)
}

/// Tokens as the Hub hands them out (pairing and refresh).
struct Issued {
    binding_id: String,
    project_id: String,
    /// Absent in the reply of a Hub older than L10.
    project_name: Option<String>,
    channel: String,
    device_label: String,
    access_expires_at: String,
    refresh_expires_at: String,
    secrets: Secrets,
}

fn token_shaped(token: &str, prefix: &str) -> bool {
    token.strip_prefix(prefix).is_some_and(|rest| {
        rest.len() == 64 && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

fn parse_issued(reply: &Response, purpose: Purpose) -> Result<Issued, Failure> {
    let bad = || Failure::local("the Hub sent an unreadable credential");
    let body: Value = reply.json().ok_or_else(bad)?;
    let text = |key: &str| body.get(key).and_then(Value::as_str).map(str::to_owned);
    if text("status").as_deref() != Some("issued")
        || text("token_type").as_deref() != Some("Bearer")
    {
        return Err(bad());
    }
    let access = Zeroizing::new(text("access_token").ok_or_else(bad)?);
    let refresh = Zeroizing::new(text("refresh_token").ok_or_else(bad)?);
    // A credential for something else than was asked is not kept.
    let (access_prefix, refresh_prefix) = purpose.token_prefixes();
    if !token_shaped(&access, access_prefix) || !token_shaped(&refresh, refresh_prefix) {
        return Err(bad());
    }
    let issued = Issued {
        binding_id: text("binding_id").ok_or_else(bad)?,
        project_id: text("project_id").ok_or_else(bad)?,
        project_name: text("project_name").filter(|name| !name.trim().is_empty()),
        channel: text("channel").ok_or_else(bad)?,
        device_label: text("device_label").ok_or_else(bad)?,
        access_expires_at: text("access_expires_at").ok_or_else(bad)?,
        refresh_expires_at: text("refresh_expires_at").ok_or_else(bad)?,
        secrets: Secrets {
            access_token: access,
            refresh_token: refresh,
        },
    };
    if !valid_binding_id(&issued.binding_id) {
        return Err(bad());
    }
    Ok(issued)
}

// ------------------------------------------------------------- pairing ----

pub struct PairRequest<'a> {
    pub hub: &'a str,
    pub project_id: &'a str,
    pub device_name: &'a str,
    pub ca_file: Option<&'a str>,
    pub resolve: Option<&'a str>,
    /// The code the person read on the Web page (from stdin, never argv).
    pub code: &'a str,
    /// The only channel to accept, when the person chose one here: a code
    /// made for another channel is given up before any credential is asked
    /// for (`channel_mismatch`).
    pub channel: Option<&'a str>,
    /// What the credential is for. A code made for something else is
    /// refused and cancelled by the Hub (`purpose_mismatch`).
    pub purpose: Purpose,
}

/// What `pair` tells the person while it waits.
pub trait PairProgress {
    fn claimed(&mut self, device_label: &str, channel: &str);

    /// Whether the person gave up waiting; asked between two attempts.
    fn cancelled(&self) -> bool {
        false
    }
}

/// Claims the code, waits for the person to confirm the device on the Web
/// page, then stores the credential. The claim secret never leaves this
/// process except to redeem: the Hub only ever saw its SHA-256.
pub fn pair(
    home: &Home,
    request: &PairRequest<'_>,
    progress: &mut dyn PairProgress,
    wait: Duration,
) -> Result<BindingRecord, Failure> {
    let client = client_for(request.hub, request.ca_file, request.resolve)?;
    let mut raw = Zeroizing::new([0u8; 32]);
    getrandom::fill(raw.as_mut_slice())
        .map_err(|error| Failure::local(format!("no randomness: {error}")))?;
    let secret = Zeroizing::new(hex(raw.as_slice()));
    let challenge = hex(&Sha256::digest(secret.as_bytes()));

    let mut claim_body = json!({
        "code": request.code,
        "project_id": request.project_id,
        "device_name": request.device_name,
        "claim_challenge": challenge,
    });
    // A Hub older than L11 knows reading only and refuses the field.
    if !request.purpose.is_read() {
        claim_body["purpose"] = json!(request.purpose.as_str());
    }
    let claim_body = claim_body.to_string();
    let claimed = send(
        &client,
        "POST",
        CLAIM_PATH,
        &[],
        Some(claim_body.as_bytes()),
        Resend::NotProcessed,
    )?;
    if claimed.status != 200 {
        return Err(Failure::from_reply(&claimed));
    }
    let pairing = claimed
        .json()
        .and_then(|body| body.get("pairing").cloned())
        .ok_or_else(|| Failure::local("the Hub sent an unreadable claim reply"))?;
    let field = |key: &str| {
        pairing
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let pairing_id = field("id");
    if !valid_binding_id(&pairing_id) {
        return Err(Failure::local("the Hub sent an unreadable claim reply"));
    }
    let claimed_channel = field("channel");
    if request.channel.is_some_and(|only| only != claimed_channel) {
        return Err(Failure::coded(
            "channel_mismatch",
            format!(
                "this code is for channel \"{claimed_channel}\"; no credential was asked for, make a code for the channel you want"
            ),
        ));
    }
    progress.claimed(&field("device_label"), &claimed_channel);

    let redeem_path = format!("/api/v1/pairings/{}/redeem", encode(&pairing_id));
    let redeem_body = Zeroizing::new(json!({ "claim_secret": secret.as_str() }).to_string());
    let started = Instant::now();
    let issued = loop {
        if progress.cancelled() {
            return Err(Failure::coded(
                "pairing_cancelled",
                "pairing was given up on this device; no credential was asked for",
            ));
        }
        let reply = send(
            &client,
            "POST",
            &redeem_path,
            &[],
            Some(redeem_body.as_bytes()),
            Resend::NotProcessed,
        )?;
        match reply.status {
            200 => break parse_issued(&reply, request.purpose)?,
            202 => {
                if started.elapsed() > wait {
                    return Err(Failure::coded(
                        "pairing_timeout",
                        "nobody confirmed this device in time; ask for a new code",
                    ));
                }
                let pause = reply.retry_after().unwrap_or(2).clamp(1, 10);
                std::thread::sleep(Duration::from_secs(pause));
            }
            _ => return Err(Failure::from_reply(&reply)),
        }
    };
    if issued.project_id != request.project_id {
        return Err(Failure::local(
            "the Hub bound this device to another project; it was not stored",
        ));
    }
    let record = BindingRecord {
        binding_id: issued.binding_id.clone(),
        hub: client.endpoint().url(),
        project_id: issued.project_id,
        project_name: issued.project_name,
        channel: issued.channel,
        purpose: request.purpose,
        device_name: request.device_name.trim().to_owned(),
        device_label: issued.device_label,
        ca_file: request.ca_file.map(str::to_owned),
        resolve: request.resolve.map(str::to_owned),
        access_expires_at: issued.access_expires_at,
        refresh_expires_at: issued.refresh_expires_at,
        roots: Vec::new(),
    };
    home.write_secrets(&record.binding_id, &issued.secrets)
        .map_err(Failure::local)?;
    home.upsert(&record).map_err(Failure::local)?;
    Ok(record)
}

// --------------------------------------------------------------- reads ----

/// Debug builds only: waits until the Unix time in milliseconds named by
/// `variable` (at most 5 s ahead), so a test can line several processes up
/// at one instant: `RAG_BRIDGE_TEST_RENEW_AT_MS` before renewing,
/// `RAG_BRIDGE_TEST_READ_AT_MS` between reading the store and the first
/// request of a read. Release builds ignore both.
#[cfg_attr(not(debug_assertions), allow(unused_variables))]
fn test_pause(variable: &str) {
    #[cfg(debug_assertions)]
    if let Some(at) = std::env::var(variable)
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
    {
        let at = std::time::UNIX_EPOCH + Duration::from_millis(at);
        if let Ok(left) = at.duration_since(std::time::SystemTime::now()) {
            std::thread::sleep(left.min(Duration::from_secs(5)));
        }
    }
}

const RENEW_AT: &str = "RAG_BRIDGE_TEST_RENEW_AT_MS";
const READ_AT: &str = "RAG_BRIDGE_TEST_READ_AT_MS";

/// One binding's reads, renewing the access token when the Hub says it
/// expired.
pub struct Session<'a> {
    home: &'a Home,
    record: BindingRecord,
    client: Client,
    trip: Option<Trip>,
}

/// How the last request of a session went: what the Hub calls it in its
/// own log, and where the time went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trip {
    /// The Hub's `x-request-id`.
    pub trace: String,
    /// The connection, the request and the reply, seen from here.
    pub took: Duration,
    /// The part of it the Hub says it worked.
    pub hub: Duration,
}

impl<'a> Session<'a> {
    pub fn open(home: &'a Home, record: BindingRecord) -> Result<Self, Failure> {
        let client = client_for(
            &record.hub,
            record.ca_file.as_deref(),
            record.resolve.as_deref(),
        )?;
        Ok(Self {
            home,
            record,
            client,
            trip: None,
        })
    }

    pub fn record(&self) -> &BindingRecord {
        &self.record
    }

    /// The last request the Hub answered with a time of its own.
    pub fn trip(&self) -> Option<&Trip> {
        self.trip.as_ref()
    }

    fn secrets(&self) -> Result<Secrets, Failure> {
        self.home
            .read_secrets(&self.record.binding_id)
            .map_err(|message| Failure::pair_again(None, message))
    }

    fn authed(
        &self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
        access: &str,
    ) -> Result<Response, Failure> {
        let bearer = Zeroizing::new(format!("Bearer {access}"));
        send(
            &self.client,
            method,
            path,
            &[("Authorization", bearer.as_str())],
            body,
            Resend::Idempotent,
        )
    }

    /// A read (status, search, chunk). Returns the Hub's 200 reply.
    ///
    /// `token_expired` renews the access token. `credential_revoked` may
    /// only mean that another process on this device renewed meanwhile (a
    /// renewal ends the previous access token at once): the store is read
    /// again under the renewal lock, and a newer token is tried before the
    /// device is told to pair again. At most two such recoveries.
    pub fn read(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<Value, Failure> {
        let mut access = self.secrets()?.access_token;
        test_pause(READ_AT);
        let mut recoveries = 0;
        loop {
            let reply = self.authed(method, path, body, &access)?;
            self.trip = reply
                .header("x-request-id")
                .zip(reply.hub_time())
                .map(|(trace, hub)| Trip {
                    trace: trace.chars().take(64).collect(),
                    took: reply.took,
                    hub,
                });
            if reply.status == 401 && recoveries < 2 {
                match reply.error_code().as_deref() {
                    Some("token_expired") => {
                        test_pause(RENEW_AT);
                        access = self.renew_after(&access)?;
                        recoveries += 1;
                        continue;
                    }
                    Some("credential_revoked") => {
                        if let Some(newer) = self.newer_than(&access)? {
                            access = newer;
                            recoveries += 1;
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            if reply.status != 200 {
                return Err(Failure::from_reply(&reply));
            }
            return reply
                .json()
                .ok_or_else(|| Failure::local("the Hub sent an unreadable reply"));
        }
    }

    /// The stored access token, if it is not `used` any more. Waits for a
    /// renewal in progress, which writes the store before it unlocks.
    fn newer_than(&self, used: &str) -> Result<Option<Zeroizing<String>>, Failure> {
        let _lock = self
            .home
            .lock(&self.record.binding_id)
            .map_err(Failure::local)?;
        let current = self.secrets()?.access_token;
        Ok((current.as_str() != used).then_some(current))
    }

    /// Renews after `used` was refused as expired, unless another process
    /// already did (then its new token is used as is).
    fn renew_after(&mut self, used: &str) -> Result<Zeroizing<String>, Failure> {
        let _lock = self
            .home
            .lock(&self.record.binding_id)
            .map_err(Failure::local)?;
        let current = self.secrets()?;
        if current.access_token.as_str() != used {
            return Ok(current.access_token);
        }
        self.rotate(&current)
    }

    /// Revokes this binding at the Hub with its own credential
    /// (`disconnect`). Sending it again is harmless: the Hub then refuses
    /// the credential as `credential_revoked`.
    pub fn revoke(&mut self) -> Result<Value, Failure> {
        self.read("POST", REVOKE_PATH, Some(b"{}"))
    }

    /// Renews the credential now (the `renew` command).
    pub fn renew(&mut self) -> Result<(), Failure> {
        test_pause(RENEW_AT);
        let _lock = self
            .home
            .lock(&self.record.binding_id)
            .map_err(Failure::local)?;
        let current = self.secrets()?;
        self.rotate(&current).map(drop)
    }

    /// Exchanges the refresh token; the caller holds the lock.
    fn rotate(&mut self, current: &Secrets) -> Result<Zeroizing<String>, Failure> {
        let body =
            Zeroizing::new(json!({ "refresh_token": current.refresh_token.as_str() }).to_string());
        let reply = send(
            &self.client,
            "POST",
            TOKEN_PATH,
            &[],
            Some(body.as_bytes()),
            Resend::NotProcessed,
        )?;
        if reply.status != 200 {
            return Err(Failure::from_reply(&reply));
        }
        let issued = parse_issued(&reply, self.record.purpose)?;
        if issued.binding_id != self.record.binding_id {
            return Err(Failure::local("the Hub renewed another binding"));
        }
        self.home
            .write_secrets(&self.record.binding_id, &issued.secrets)
            .map_err(Failure::local)?;
        self.record.access_expires_at = issued.access_expires_at;
        self.record.refresh_expires_at = issued.refresh_expires_at;
        if issued.project_name.is_some() {
            self.record.project_name = issued.project_name;
        }
        // Only the expiry and the shown name change: approved roots written
        // by `connect` since this session read the record are kept.
        let (access, refresh, name) = (
            self.record.access_expires_at.clone(),
            self.record.refresh_expires_at.clone(),
            self.record.project_name.clone(),
        );
        self.home
            .update(&self.record.binding_id, |stored| {
                stored.access_expires_at = access;
                stored.refresh_expires_at = refresh;
                stored.project_name = name;
            })
            .map_err(Failure::local)?;
        Ok(issued.secrets.access_token)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(status: u16, headers: &[(&str, &str)], body: &str) -> Result<Response, HttpError> {
        Ok(Response {
            status,
            headers: headers
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            body: body.as_bytes().to_vec(),
            took: Duration::ZERO,
        })
    }

    #[test]
    fn retries_are_bounded_and_never_resend_what_the_hub_may_have_done() {
        let connect: Result<Response, HttpError> = Err(HttpError::Connect("refused".into()));
        let broken: Result<Response, HttpError> = Err(HttpError::Io("reset".into()));
        let tls: Result<Response, HttpError> = Err(HttpError::Tls("unknown issuer".into()));
        for resend in [Resend::Idempotent, Resend::NotProcessed] {
            let delays: Vec<_> = (0..5).map(|n| next_delay(n, &connect, resend)).collect();
            assert_eq!(
                delays,
                vec![
                    Some(Duration::from_millis(500)),
                    Some(Duration::from_millis(1000)),
                    Some(Duration::from_millis(2000)),
                    None,
                    None
                ]
            );
            assert_eq!(next_delay(0, &tls, resend), None);
            assert_eq!(
                next_delay(0, &reply(429, &[("Retry-After", "7")], ""), resend),
                Some(Duration::from_secs(7))
            );
            assert_eq!(
                next_delay(1, &reply(503, &[("Retry-After", "3600")], ""), resend),
                Some(Duration::from_secs(30))
            );
            assert_eq!(next_delay(3, &reply(503, &[], ""), resend), None);
            for status in [200, 202, 400, 401, 403, 404, 409, 500] {
                assert_eq!(next_delay(0, &reply(status, &[], ""), resend), None);
            }
        }
        assert_eq!(
            next_delay(0, &broken, Resend::Idempotent),
            Some(Duration::from_millis(500))
        );
        assert_eq!(next_delay(0, &broken, Resend::NotProcessed), None);
    }

    #[test]
    fn refusals_map_to_exit_codes() {
        let failure = |status, code: &str| {
            let body = format!("{{\"error\":{{\"code\":\"{code}\",\"message\":\"\"}}}}");
            Failure::from_reply(&reply(status, &[], &body).expect("reply"))
        };
        for code in [
            "credential_revoked",
            "credential_expired",
            "invalid_credential",
        ] {
            assert_eq!(failure(401, code).exit, EXIT_PAIR_AGAIN, "{code}");
        }
        assert_eq!(failure(401, "session_required").exit, EXIT_REFUSED);
        assert_eq!(failure(404, "not_found").exit, EXIT_REFUSED);
        assert_eq!(failure(429, "rate_limited").exit, EXIT_REFUSED);
        assert_eq!(failure(503, "db_starting").exit, EXIT_NETWORK);
        assert_eq!(
            failure(409, "stale_snapshot").code.as_deref(),
            Some("stale_snapshot")
        );
        for (error, code) in [
            (HttpError::Connect("refused".into()), "hub_unreachable"),
            (HttpError::Io("reset".into()), "connection_lost"),
            (HttpError::Tls("unknown issuer".into()), "tls_failed"),
            (HttpError::BadReply("x".into()), "bad_reply"),
        ] {
            let failure = Failure::network(&error);
            assert_eq!(
                (failure.exit, failure.code.as_deref()),
                (EXIT_NETWORK, Some(code))
            );
        }
    }

    #[test]
    fn path_values_are_percent_encoded() {
        assert_eq!(encode("a1-B_2.c~"), "a1-B_2.c~");
        assert_eq!(encode("../x y/?#"), "..%2Fx%20y%2F%3F%23");
        assert_eq!(encode("đ"), "%C4%91");
    }

    #[test]
    fn issued_credentials_must_look_like_device_tokens() {
        let body = |access: &str| {
            json!({
                "status": "issued", "token_type": "Bearer",
                "binding_id": "0b9c7c43-3f37-4a57-9a6b-0d3c3f1c2a11",
                "project_id": "p", "channel": "internal", "device_label": "B",
                "access_token": access, "access_expires_at": "x",
                "refresh_token": format!("rgd_r_{}", "b".repeat(64)), "refresh_expires_at": "y",
            })
            .to_string()
        };
        let good = format!("rgd_a_{}", "a".repeat(64));
        let parse =
            |access: &str| parse_issued(&reply(200, &[], &body(access)).expect("r"), Purpose::Read);
        assert!(parse(&good).is_ok());
        assert!(
            parse_issued(&reply(200, &[], &body(&good)).expect("r"), Purpose::Sync).is_err(),
            "a reading credential is not an uploading one"
        );
        for bad in [
            "rgd_a_short",
            "rgd_r_aaaa",
            &format!("rgd_a_{}", "A".repeat(64)),
        ] {
            assert!(parse(bad).is_err());
        }
    }
}
