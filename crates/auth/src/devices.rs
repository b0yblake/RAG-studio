//! Device pairing and read-only AI credentials (L05, ADR 0007).
//!
//! A person signed in on the Web asks for a one-time code for one project,
//! one channel and a device label. The device (the bridge on machine B)
//! sends the code with the project it expects and a SHA-256 challenge of a
//! secret it keeps; the person then confirms on the Web the device that
//! claimed the code; the device presents its secret and receives a
//! short-lived access token and a rotating refresh token bound to that
//! binding. The Hub keeps only verifiers of the code, the claim secret and
//! the tokens.
//!
//! The device never receives the person's session or CSRF token, and its
//! credential reads only (status, search, chunk of the bound project). Every
//! request re-reads the binding, the account and the membership, so a
//! revocation applies to the next request. Times are UTC
//! `YYYY-MM-DDTHH:MM:SSZ` from the request's clock (`now`).

use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::audit::{self, Event, Outcome};
use crate::policy::{self, Action, Decision};
use crate::projects::decision_error;
use crate::{AuthError, DbResult, Principal, new_id, token};

/// A pairing code is valid for at most five minutes (PLAN L05-T01).
pub const CODE_TTL_SECS: i64 = 300;
/// After the person confirms, the device has this long to take its
/// credential.
pub const REDEEM_GRACE_SECS: i64 = 120;
/// Access tokens are short-lived (PLAN L05-T02).
pub const ACCESS_TTL_SECS: i64 = 3600;
/// A binding ends after this many days; the device must pair again.
pub const BINDING_TTL_DAYS: i64 = 30;
/// Pairings one person may open within [`ISSUE_WINDOW_SECS`].
pub const ISSUES_PER_WINDOW: i64 = 10;
pub const ISSUE_WINDOW_SECS: i64 = 600;
/// Pairings one person may have open at the same time.
pub const MAX_OPEN_PAIRINGS: i64 = 3;
/// Wrong claim secrets before a pairing is cancelled.
pub const MAX_FAILED_REDEEMS: i64 = 5;
/// `last_used_at` is refreshed at most this often.
pub const TOUCH_SECS: i64 = 60;

/// Channels a device can be paired for. ChatGPT reaches the Hub through
/// OAuth on MCP over HTTPS (L09), never through a device pairing.
pub const PAIRING_CHANNELS: &[&str] = &["internal", "claude_cloud"];
/// Channels a project admin may open for a project or share a document
/// with. `internal` is always open.
pub const CLOUD_CHANNELS: &[&str] = &["claude_cloud", "chatgpt"];

const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE_LEN: usize = 10;

/// What a credential is for. The two never mix: a device that reads for an
/// AI client cannot write, and the uploader of the desktop app cannot read
/// a document (L11, ADR 0013).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Status, search and chunks of the bound project.
    Read,
    /// Comparing and sending drafts of files a person approved. Never
    /// publishes, never returns a text.
    Sync,
}

impl Purpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Sync => "sync",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "read" => Some(Self::Read),
            "sync" => Some(Self::Sync),
            _ => None,
        }
    }

    /// Each kind of token has its own prefix, so that a leaked one says
    /// what it opens and a wrong one is refused before any lookup.
    fn prefixes(self) -> (&'static str, &'static str) {
        match self {
            Self::Read => ("rgd_a_", "rgd_r_"),
            Self::Sync => ("rgu_a_", "rgu_r_"),
        }
    }

    /// What the person must be allowed to do for such a credential to exist
    /// and to work.
    fn action(self) -> Action<'static> {
        match self {
            Self::Read => Action::ViewProject,
            Self::Sync => Action::WriteDocument { document_id: None },
        }
    }

    fn denied(self) -> &'static str {
        match self {
            Self::Read => "not_visible",
            Self::Sync => "role_required",
        }
    }
}

const PURPOSES: [Purpose; 2] = [Purpose::Read, Purpose::Sync];

fn purpose_column(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Purpose> {
    let value: String = row.get(index)?;
    Purpose::parse(&value).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            format!("unknown purpose {value}").into(),
        )
    })
}

// ------------------------------------------------------------ secrets ----

/// A pairing code: 10 Crockford base32 symbols (50 bits), shown as
/// `XXXXX-XXXXX`.
fn new_code() -> Result<String, AuthError> {
    let mut bytes = [0u8; CODE_LEN];
    getrandom::fill(&mut bytes).map_err(|error| AuthError::Internal(error.to_string()))?;
    let symbols: String = bytes
        .iter()
        .map(|b| char::from(CODE_ALPHABET[usize::from(b & 31)]))
        .collect();
    Ok(format!("{}-{}", &symbols[..5], &symbols[5..]))
}

/// The canonical form of a typed code: separators dropped, upper case,
/// O read as 0 and I or L as 1. `None` if it cannot be a code.
pub fn normalize_code(typed: &str) -> Option<String> {
    let mut out = String::with_capacity(CODE_LEN);
    for c in typed.chars() {
        let c = match c.to_ascii_uppercase() {
            '-' | ' ' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !c.is_ascii() || !CODE_ALPHABET.contains(&(c as u8)) {
            return None;
        }
        out.push(c);
        if out.len() > CODE_LEN {
            return None;
        }
    }
    (out.len() == CODE_LEN).then_some(out)
}

fn code_verifier(normalized: &str) -> [u8; 32] {
    Sha256::digest(normalized.as_bytes()).into()
}

fn sha256(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn hex_decode_32(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// A device token: a fixed prefix (so a leak is easy to spot) and 64 hex.
struct DeviceToken {
    plain: String,
    verifier: [u8; 32],
}

fn new_token(prefix: &str) -> Result<DeviceToken, AuthError> {
    let secret = token::new_secret()?;
    let plain = format!("{prefix}{}", secret.plain);
    let verifier = sha256(&plain);
    Ok(DeviceToken { plain, verifier })
}

fn token_well_formed(plain: &str, prefix: &str) -> bool {
    plain.strip_prefix(prefix).is_some_and(token::well_formed)
}

/// Whether a bearer value looks like a device access token. Callers use it
/// to refuse anything else before a lookup.
pub fn is_access_token(plain: &str) -> bool {
    PURPOSES
        .iter()
        .any(|purpose| token_well_formed(plain, purpose.prefixes().0))
}

// -------------------------------------------------------------- input ----

fn normalize_label(label: &str, code: &'static str) -> Result<String, AuthError> {
    let label = label.trim();
    let len = label.chars().count();
    if !(1..=64).contains(&len) || label.chars().any(char::is_control) {
        return Err(AuthError::Invalid(code));
    }
    Ok(label.to_owned())
}

/// A JSON array of channel names, as stored in `projects.cloud_channels`
/// and `documents.allowed_channels`.
pub fn channels_json(channels: &[&str]) -> String {
    let items: Vec<String> = channels.iter().map(|c| format!("\"{c}\"")).collect();
    format!("[{}]", items.join(","))
}

/// The cloud channels open for a project.
pub fn project_cloud_channels(
    conn: &Connection,
    project_id: &str,
) -> rusqlite::Result<Option<Vec<String>>> {
    let json: Option<String> = conn
        .query_row(
            "SELECT cloud_channels FROM projects WHERE id = ?1",
            [project_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(json.map(|json| {
        CLOUD_CHANNELS
            .iter()
            .filter(|c| json.contains(&format!("\"{c}\"")))
            .map(|c| (*c).to_owned())
            .collect()
    }))
}

// -------------------------------------------------------------- audit ----

/// Who did what to which object, for the audit.
#[derive(Clone, Copy)]
struct Note<'a> {
    request_id: Option<&'a str>,
    actor: Option<&'a Principal>,
    action: &'a str,
    project_id: Option<&'a str>,
    object_id: Option<&'a str>,
}

impl Note<'_> {
    fn record(
        self,
        conn: &Connection,
        outcome: Outcome,
        reason: Option<&str>,
    ) -> rusqlite::Result<()> {
        audit::record(
            conn,
            &Event {
                request_id: self.request_id,
                actor: self.actor,
                action: self.action,
                project_id: self.project_id,
                object_id: self.object_id,
                reason,
                device_id: None,
            },
            outcome,
        )
    }
}

// ------------------------------------------------------------ pairing ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPairing<'a> {
    pub project_id: &'a str,
    pub channel: &'a str,
    pub purpose: Purpose,
    pub device_label: &'a str,
}

/// A pairing just issued. `code` is shown to the person once and never
/// stored.
#[derive(Clone, PartialEq, Eq)]
pub struct IssuedPairing {
    pub id: String,
    pub code: String,
    pub project_id: String,
    pub channel: String,
    pub purpose: Purpose,
    pub device_label: String,
    pub expires_at: String,
}

impl std::fmt::Debug for IssuedPairing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedPairing")
            .field("id", &self.id)
            .field("code", &"(redacted)")
            .field("project_id", &self.project_id)
            .field("channel", &self.channel)
            .field("purpose", &self.purpose)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingView {
    pub id: String,
    pub project_id: String,
    pub channel: String,
    pub purpose: Purpose,
    pub device_label: String,
    /// issued, claimed, confirmed, completed, cancelled or expired.
    pub state: String,
    /// Name the device reported when it claimed the code.
    pub device_name: Option<String>,
    /// Address the claim came from, for the person to check.
    pub claim_peer: Option<String>,
    pub expires_at: String,
    pub binding_id: Option<String>,
}

pub(crate) fn after(conn: &Connection, now: &str, seconds: i64) -> rusqlite::Result<String> {
    conn.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%SZ', ?1, ?2)",
        params![now, format!("{seconds:+} seconds")],
        |row| row.get(0),
    )
}

/// Seconds from `now` until `later` (at least 1).
fn seconds_until(conn: &Connection, now: &str, later: &str) -> rusqlite::Result<u64> {
    let secs: i64 = conn.query_row(
        "SELECT CAST(strftime('%s', ?2) AS INTEGER) - CAST(strftime('%s', ?1) AS INTEGER)",
        params![now, later],
        |row| row.get(0),
    )?;
    Ok(u64::try_from(secs.max(1)).unwrap_or(1))
}

/// Issues a one-time code for `actor` to pair a device with one project and
/// one channel. Any member may pair a device that reads: the credential
/// only reads what the member may read, on that channel. A device that sends
/// drafts needs a person who may write in the project.
pub fn issue_pairing(
    tx: &Transaction<'_>,
    actor: &Principal,
    request: &NewPairing<'_>,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<IssuedPairing> {
    let note = Note {
        request_id,
        actor: Some(actor),
        action: "pairing.issue",
        project_id: Some(request.project_id),
        object_id: None,
    };
    let deny = |reason: &str| note.record(tx, Outcome::Denied, Some(reason));
    match policy::authorize(tx, actor, request.project_id, request.purpose.action())? {
        Decision::Allow { .. } => {}
        decision => {
            deny(request.purpose.denied())?;
            return Ok(Err(decision_error(decision)));
        }
    }
    if !PAIRING_CHANNELS.contains(&request.channel)
        || (request.purpose == Purpose::Sync && request.channel != "internal")
    {
        return Ok(Err(AuthError::Invalid("invalid_channel")));
    }
    let label = match normalize_label(request.device_label, "invalid_device_label") {
        Ok(label) => label,
        Err(error) => return Ok(Err(error)),
    };
    if request.channel != "internal" {
        let open = project_cloud_channels(tx, request.project_id)?.unwrap_or_default();
        if !open.iter().any(|c| c == request.channel) {
            deny("channel_not_enabled")?;
            return Ok(Err(AuthError::Forbidden("channel_not_enabled")));
        }
    }
    let window_start = after(tx, now, -ISSUE_WINDOW_SECS)?;
    let (recent, open, oldest): (i64, i64, Option<String>) = tx.query_row(
        "SELECT
            (SELECT COUNT(*) FROM pairings WHERE user_id = ?1 AND created_at > ?2),
            (SELECT COUNT(*) FROM pairings WHERE user_id = ?1 AND expires_at > ?3
                AND state IN ('issued', 'claimed', 'confirmed')),
            (SELECT MIN(created_at) FROM pairings WHERE user_id = ?1 AND created_at > ?2)",
        params![actor.user_id, window_start, now],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if recent >= ISSUES_PER_WINDOW || open >= MAX_OPEN_PAIRINGS {
        deny("rate_limited")?;
        let retry_after_secs = match oldest {
            Some(oldest) if recent >= ISSUES_PER_WINDOW => {
                let free_at = after(tx, &oldest, ISSUE_WINDOW_SECS)?;
                seconds_until(tx, now, &free_at)?
            }
            _ => 60,
        };
        return Ok(Err(AuthError::RateLimited { retry_after_secs }));
    }
    let code = match new_code() {
        Ok(code) => code,
        Err(error) => return Ok(Err(error)),
    };
    let normalized = normalize_code(&code).unwrap_or_default();
    let id = new_id();
    let expires_at = after(tx, now, CODE_TTL_SECS)?;
    tx.execute(
        "INSERT INTO pairings (id, user_id, project_id, channel, device_label, code_hash, created_at,
                               expires_at, purpose)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            actor.user_id,
            request.project_id,
            request.channel,
            label,
            code_verifier(&normalized).as_slice(),
            now,
            expires_at,
            request.purpose.as_str()
        ],
    )?;
    Note {
        object_id: Some(&id),
        ..note
    }
    .record(tx, Outcome::Ok, None)?;
    Ok(Ok(IssuedPairing {
        id,
        code,
        project_id: request.project_id.to_owned(),
        channel: request.channel.to_owned(),
        purpose: request.purpose,
        device_label: label,
        expires_at,
    }))
}

struct PairingRow {
    id: String,
    user_id: String,
    project_id: String,
    channel: String,
    purpose: Purpose,
    device_label: String,
    state: String,
    claim_hash: Option<Vec<u8>>,
    device_name: Option<String>,
    claim_peer: Option<String>,
    failed_redeems: i64,
    binding_id: Option<String>,
    expires_at: String,
    confirmed_at: Option<String>,
}

const PAIRING_COLUMNS: &str = "id, user_id, project_id, channel, device_label, state, claim_hash, \
     device_name, claim_peer, failed_redeems, binding_id, expires_at, confirmed_at, purpose";

fn pairing_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<PairingRow> {
    Ok(PairingRow {
        id: row.get(0)?,
        user_id: row.get(1)?,
        project_id: row.get(2)?,
        channel: row.get(3)?,
        device_label: row.get(4)?,
        state: row.get(5)?,
        claim_hash: row.get(6)?,
        device_name: row.get(7)?,
        claim_peer: row.get(8)?,
        failed_redeems: row.get(9)?,
        binding_id: row.get(10)?,
        expires_at: row.get(11)?,
        confirmed_at: row.get(12)?,
        purpose: purpose_column(row, 13)?,
    })
}

fn load_pairing(conn: &Connection, id: &str) -> rusqlite::Result<Option<PairingRow>> {
    conn.query_row(
        &format!("SELECT {PAIRING_COLUMNS} FROM pairings WHERE id = ?1"),
        [id],
        pairing_row,
    )
    .optional()
}

fn is_open(state: &str) -> bool {
    matches!(state, "issued" | "claimed" | "confirmed")
}

impl PairingRow {
    /// The state as the person should see it: an open pairing past its
    /// deadline is expired even before anything wrote it down.
    fn shown_state(&self, now: &str) -> String {
        if is_open(&self.state) && self.expires_at.as_str() <= now && self.state != "confirmed" {
            "expired".to_owned()
        } else {
            self.state.clone()
        }
    }

    fn view(&self, now: &str) -> PairingView {
        PairingView {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            channel: self.channel.clone(),
            purpose: self.purpose,
            device_label: self.device_label.clone(),
            state: self.shown_state(now),
            device_name: self.device_name.clone(),
            claim_peer: self.claim_peer.clone(),
            expires_at: self.expires_at.clone(),
            binding_id: self.binding_id.clone(),
        }
    }
}

fn close(tx: &Transaction<'_>, id: &str, state: &str, now: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE pairings SET state = ?2, closed_at = ?3 WHERE id = ?1",
        params![id, state, now],
    )?;
    Ok(())
}

/// A pairing as its owner sees it. Anyone else gets "not found".
pub fn get_pairing(
    conn: &Connection,
    actor: &Principal,
    pairing_id: &str,
    now: &str,
) -> DbResult<PairingView> {
    match load_pairing(conn, pairing_id)? {
        Some(row) if row.user_id == actor.user_id => Ok(Ok(row.view(now))),
        _ => Ok(Err(AuthError::NotFound)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim<'a> {
    pub code: &'a str,
    /// The project the device expects to be paired with.
    pub project_id: &'a str,
    /// What the device will use the credential for.
    pub purpose: Purpose,
    pub device_name: &'a str,
    /// Lower-case hex SHA-256 of a secret the device keeps for
    /// [`redeem`].
    pub claim_challenge: &'a str,
    pub peer: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedPairing {
    pub id: String,
    pub project_id: String,
    pub channel: String,
    pub purpose: Purpose,
    pub device_label: String,
    pub expires_at: String,
}

/// The device sends the code it was given. Unknown, malformed, used and
/// expired codes all answer `invalid_code`; a code issued for another
/// project or another purpose is cancelled and answers `project_mismatch` or
/// `purpose_mismatch`.
pub fn claim(
    tx: &Transaction<'_>,
    request: &Claim<'_>,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<ClaimedPairing> {
    let note = Note {
        request_id,
        actor: None,
        action: "pairing.claim",
        project_id: None,
        object_id: None,
    };
    let denied = |object_id: Option<&str>, reason: &str| {
        Note { object_id, ..note }.record(tx, Outcome::Denied, Some(reason))
    };
    let invalid = Ok(Err(AuthError::Invalid("invalid_code")));
    let Some(normalized) = normalize_code(request.code) else {
        denied(None, "invalid_code")?;
        return invalid;
    };
    let Some(challenge) = hex_decode_32(request.claim_challenge) else {
        return Ok(Err(AuthError::Invalid("invalid_claim_challenge")));
    };
    let device_name = match normalize_label(request.device_name, "invalid_device_name") {
        Ok(name) => name,
        Err(error) => return Ok(Err(error)),
    };
    let row = tx
        .query_row(
            &format!("SELECT {PAIRING_COLUMNS} FROM pairings WHERE code_hash = ?1"),
            [code_verifier(&normalized).as_slice()],
            pairing_row,
        )
        .optional()?;
    let Some(row) = row else {
        denied(None, "invalid_code")?;
        return invalid;
    };
    if row.state != "issued" {
        denied(Some(&row.id), "code_used")?;
        return invalid;
    }
    if row.expires_at.as_str() <= now {
        close(tx, &row.id, "expired", now)?;
        denied(Some(&row.id), "code_expired")?;
        return invalid;
    }
    if row.project_id != request.project_id {
        close(tx, &row.id, "cancelled", now)?;
        denied(Some(&row.id), "project_mismatch")?;
        return Ok(Err(AuthError::Conflict("project_mismatch")));
    }
    // A program that reads for an AI never ends up with the right to write,
    // nor the other way round.
    if row.purpose != request.purpose {
        close(tx, &row.id, "cancelled", now)?;
        denied(Some(&row.id), "purpose_mismatch")?;
        return Ok(Err(AuthError::Conflict("purpose_mismatch")));
    }
    // The person who asked for the code must still be allowed what it is
    // for; otherwise the code is dead.
    let owner = owner_principal(tx, &row.user_id)?;
    let allowed = match &owner {
        Some(owner) => {
            policy::authorize(tx, owner, &row.project_id, row.purpose.action())?.is_allowed()
        }
        None => false,
    };
    if !allowed {
        close(tx, &row.id, "cancelled", now)?;
        denied(Some(&row.id), "owner_lost_access")?;
        return invalid;
    }
    tx.execute(
        "UPDATE pairings SET state = 'claimed', claim_hash = ?2, device_name = ?3, claim_peer = ?4,
                claimed_at = ?5
         WHERE id = ?1 AND state = 'issued'",
        params![row.id, challenge.as_slice(), device_name, request.peer, now],
    )?;
    Note {
        project_id: Some(&row.project_id),
        object_id: Some(&row.id),
        ..note
    }
    .record(tx, Outcome::Ok, None)?;
    Ok(Ok(ClaimedPairing {
        id: row.id,
        project_id: row.project_id,
        channel: row.channel,
        purpose: row.purpose,
        device_label: row.device_label,
        expires_at: row.expires_at,
    }))
}

pub(crate) fn owner_principal(
    conn: &Connection,
    user_id: &str,
) -> rusqlite::Result<Option<Principal>> {
    conn.query_row(
        "SELECT id, login, display_name FROM users WHERE id = ?1 AND status = 'active'",
        [user_id],
        |row| {
            Ok(Principal {
                user_id: row.get(0)?,
                login: row.get(1)?,
                display_name: row.get(2)?,
                // A device never acts as a Hub operator.
                hub_operator: false,
            })
        },
    )
    .optional()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingView {
    pub id: String,
    pub user_id: String,
    pub project_id: String,
    /// `None` when the caller can no longer see the project.
    pub project_name: Option<String>,
    pub channel: String,
    pub purpose: Purpose,
    pub device_label: String,
    pub device_name: Option<String>,
    /// pending (confirmed, credential not taken yet), active, revoked or
    /// expired.
    pub status: String,
    pub created_at: String,
    pub expires_at: Option<String>,
    pub last_used_at: Option<String>,
    pub revoked_at: Option<String>,
    /// An AI client that signs in with OAuth, not a paired device.
    pub oauth: bool,
}

/// The person confirms, on the Web, the device that claimed the code. The
/// page sends the project it shows; a different project cancels the
/// pairing.
pub fn confirm(
    tx: &Transaction<'_>,
    actor: &Principal,
    pairing_id: &str,
    project_id: &str,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<BindingView> {
    let Some(row) = load_pairing(tx, pairing_id)? else {
        return Ok(Err(AuthError::NotFound));
    };
    if row.user_id != actor.user_id {
        return Ok(Err(AuthError::NotFound));
    }
    let note = Note {
        request_id,
        actor: Some(actor),
        action: "pairing.confirm",
        project_id: Some(&row.project_id),
        object_id: Some(&row.id),
    };
    let deny = |reason: &str| note.record(tx, Outcome::Denied, Some(reason));
    if row.state == "issued" && row.expires_at.as_str() > now {
        return Ok(Err(AuthError::Conflict("pairing_not_claimed")));
    }
    if row.state != "claimed" {
        return Ok(Err(AuthError::Conflict("pairing_closed")));
    }
    if row.expires_at.as_str() <= now {
        close(tx, &row.id, "expired", now)?;
        deny("code_expired")?;
        return Ok(Err(AuthError::Conflict("pairing_closed")));
    }
    if row.project_id != project_id {
        close(tx, &row.id, "cancelled", now)?;
        deny("project_mismatch")?;
        return Ok(Err(AuthError::Conflict("project_mismatch")));
    }
    match policy::authorize(tx, actor, &row.project_id, row.purpose.action())? {
        Decision::Allow { .. } => {}
        decision => {
            close(tx, &row.id, "cancelled", now)?;
            deny(row.purpose.denied())?;
            return Ok(Err(decision_error(decision)));
        }
    }
    if row.channel != "internal" {
        let open = project_cloud_channels(tx, &row.project_id)?.unwrap_or_default();
        if !open.contains(&row.channel) {
            close(tx, &row.id, "cancelled", now)?;
            deny("channel_not_enabled")?;
            return Ok(Err(AuthError::Forbidden("channel_not_enabled")));
        }
    }
    let binding_id = new_id();
    let expires_at = after(tx, now, BINDING_TTL_DAYS * 86_400)?;
    tx.execute(
        "INSERT INTO bindings (id, user_id, project_id, device_label, device_name, channel, scope, status,
                               created_at, expires_at, purpose)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'read', 'pending', ?7, ?8, ?9)",
        params![
            binding_id,
            row.user_id,
            row.project_id,
            row.device_label,
            row.device_name,
            row.channel,
            now,
            expires_at,
            row.purpose.as_str()
        ],
    )?;
    tx.execute(
        "UPDATE pairings SET state = 'confirmed', binding_id = ?2, confirmed_at = ?3 WHERE id = ?1",
        params![row.id, binding_id, now],
    )?;
    Note {
        action: "binding.create",
        object_id: Some(&binding_id),
        ..note
    }
    .record(tx, Outcome::Ok, None)?;
    match load_binding_view(tx, &binding_id, actor, now)? {
        Some(view) => Ok(Ok(view)),
        None => Ok(Err(AuthError::Internal("binding vanished".into()))),
    }
}

/// The owner cancels an open pairing (closing the page also lets it
/// expire). A confirmed pairing whose device has not taken its credential
/// yet takes its pending binding with it.
pub fn cancel(
    tx: &Transaction<'_>,
    actor: &Principal,
    pairing_id: &str,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<PairingView> {
    let Some(row) = load_pairing(tx, pairing_id)? else {
        return Ok(Err(AuthError::NotFound));
    };
    if row.user_id != actor.user_id {
        return Ok(Err(AuthError::NotFound));
    }
    if is_open(&row.state) {
        if let Some(binding_id) = &row.binding_id {
            revoke_tokens_and_binding(tx, binding_id, "pairing_cancelled", now)?;
        }
        close(tx, &row.id, "cancelled", now)?;
        Note {
            request_id,
            actor: Some(actor),
            action: "pairing.cancel",
            project_id: Some(&row.project_id),
            object_id: Some(&row.id),
        }
        .record(tx, Outcome::Ok, None)?;
    }
    match load_pairing(tx, pairing_id)? {
        Some(row) => Ok(Ok(row.view(now))),
        None => Ok(Err(AuthError::NotFound)),
    }
}

// --------------------------------------------------------- credential ----

/// What a device receives once: never stored in plain text by the Hub.
#[derive(Clone, PartialEq, Eq)]
pub struct Credentials {
    pub binding_id: String,
    pub project_id: String,
    /// The project's name now, for the person at the device (L10).
    pub project_name: String,
    pub channel: String,
    pub purpose: Purpose,
    pub device_label: String,
    pub access_token: String,
    pub access_expires_at: String,
    pub refresh_token: String,
    pub refresh_expires_at: String,
}

impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Credentials")
            .field("binding_id", &self.binding_id)
            .field("project_id", &self.project_id)
            .field("channel", &self.channel)
            .field("access_expires_at", &self.access_expires_at)
            .field("refresh_expires_at", &self.refresh_expires_at)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Redeemed {
    /// The person has not confirmed the device yet; ask again shortly.
    Pending {
        expires_at: String,
    },
    Issued(Credentials),
}

struct BindingRow {
    id: String,
    user_id: String,
    project_id: String,
    channel: String,
    purpose: Purpose,
    device_label: String,
    status: String,
    expires_at: Option<String>,
}

fn load_binding(conn: &Connection, id: &str) -> rusqlite::Result<Option<BindingRow>> {
    conn.query_row(
        "SELECT id, user_id, project_id, channel, device_label, status, expires_at, purpose
         FROM bindings WHERE id = ?1",
        [id],
        |row| {
            Ok(BindingRow {
                id: row.get(0)?,
                user_id: row.get(1)?,
                project_id: row.get(2)?,
                channel: row.get(3)?,
                device_label: row.get(4)?,
                status: row.get(5)?,
                expires_at: row.get(6)?,
                purpose: purpose_column(row, 7)?,
            })
        },
    )
    .optional()
}

impl BindingRow {
    fn usable(&self, now: &str) -> bool {
        self.status == "active" && self.expires_at.as_deref().is_none_or(|end| end > now)
    }
}

/// Issues a fresh access token and refresh token for a binding and revokes
/// its older access tokens.
fn issue_tokens(
    tx: &Transaction<'_>,
    binding: &BindingRow,
    now: &str,
) -> rusqlite::Result<Result<Credentials, AuthError>> {
    let (access_prefix, refresh_prefix) = binding.purpose.prefixes();
    let (access, refresh) = match (new_token(access_prefix), new_token(refresh_prefix)) {
        (Ok(access), Ok(refresh)) => (access, refresh),
        (Err(error), _) | (_, Err(error)) => return Ok(Err(error)),
    };
    tx.execute(
        "UPDATE tokens SET revoked_at = ?2
         WHERE binding_id = ?1 AND kind = 'access' AND revoked_at IS NULL",
        params![binding.id, now],
    )?;
    let access_expires_at = after(tx, now, ACCESS_TTL_SECS)?;
    let refresh_expires_at =
        binding
            .expires_at
            .clone()
            .unwrap_or(after(tx, now, BINDING_TTL_DAYS * 86_400)?);
    for (token, kind, expires) in [
        (&access, "access", &access_expires_at),
        (&refresh, "refresh", &refresh_expires_at),
    ] {
        tx.execute(
            "INSERT INTO tokens (id, binding_id, token_hash, kind, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                new_id(),
                binding.id,
                token.verifier.as_slice(),
                kind,
                now,
                expires
            ],
        )?;
    }
    let project_name = tx.query_row(
        "SELECT name FROM projects WHERE id = ?1",
        [&binding.project_id],
        |row| row.get(0),
    )?;
    Ok(Ok(Credentials {
        binding_id: binding.id.clone(),
        project_id: binding.project_id.clone(),
        project_name,
        channel: binding.channel.clone(),
        purpose: binding.purpose,
        device_label: binding.device_label.clone(),
        access_token: access.plain,
        access_expires_at,
        refresh_token: refresh.plain,
        refresh_expires_at,
    }))
}

/// The device presents its claim secret. Before the person confirms it
/// gets [`Redeemed::Pending`]; afterwards, once, its credential. Wrong
/// secrets answer `invalid_claim` and, past [`MAX_FAILED_REDEEMS`], cancel
/// the pairing.
pub fn redeem(
    tx: &Transaction<'_>,
    pairing_id: &str,
    claim_secret: &str,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<Redeemed> {
    let invalid = Ok(Err(AuthError::Invalid("invalid_claim")));
    let closed = Ok(Err(AuthError::Conflict("pairing_closed")));
    let Some(row) = load_pairing(tx, pairing_id)? else {
        return invalid;
    };
    let secret_ok = token::well_formed(claim_secret)
        && row
            .claim_hash
            .as_deref()
            .is_some_and(|stored| bool::from(sha256(claim_secret).as_slice().ct_eq(stored)));
    if !secret_ok {
        if is_open(&row.state) {
            let failed = row.failed_redeems + 1;
            tx.execute(
                "UPDATE pairings SET failed_redeems = ?2 WHERE id = ?1",
                params![row.id, failed],
            )?;
            if failed >= MAX_FAILED_REDEEMS {
                if let Some(binding_id) = &row.binding_id {
                    revoke_tokens_and_binding(tx, binding_id, "invalid_claim", now)?;
                }
                close(tx, &row.id, "cancelled", now)?;
            }
        }
        Note {
            request_id,
            actor: None,
            action: "pairing.redeem",
            project_id: None,
            object_id: Some(&row.id),
        }
        .record(tx, Outcome::Denied, Some("invalid_claim"))?;
        return invalid;
    }
    match row.state.as_str() {
        "claimed" if row.expires_at.as_str() > now => Ok(Ok(Redeemed::Pending {
            expires_at: row.expires_at,
        })),
        "claimed" => {
            close(tx, &row.id, "expired", now)?;
            closed
        }
        "confirmed" => {
            let deadline = after(
                tx,
                row.confirmed_at.as_deref().unwrap_or(now),
                REDEEM_GRACE_SECS,
            )?;
            let binding = match &row.binding_id {
                Some(id) => load_binding(tx, id)?,
                None => None,
            };
            // The binding waits, `pending`, for this one redemption; too
            // late, or its owner gone, and it is revoked unused.
            let owner_active = owner_principal(tx, &row.user_id)?.is_some();
            let Some(binding) = binding.filter(|b| {
                b.status == "pending"
                    && b.expires_at.as_deref().is_none_or(|end| end > now)
                    && deadline.as_str() > now
                    && owner_active
            }) else {
                if let Some(binding_id) = &row.binding_id {
                    revoke_tokens_and_binding(tx, binding_id, "not_redeemed", now)?;
                }
                close(tx, &row.id, "expired", now)?;
                return closed;
            };
            let credentials = match issue_tokens(tx, &binding, now)? {
                Ok(credentials) => credentials,
                Err(error) => return Ok(Err(error)),
            };
            tx.execute(
                "UPDATE bindings SET status = 'active' WHERE id = ?1 AND status = 'pending'",
                [&binding.id],
            )?;
            close(tx, &row.id, "completed", now)?;
            audit::record_device(
                tx,
                &Event {
                    request_id,
                    action: "binding.credential",
                    project_id: Some(&binding.project_id),
                    object_id: Some(&binding.id),
                    ..Event::default()
                },
                &binding.user_id,
                &binding.id,
                Outcome::Ok,
            )?;
            Ok(Ok(Redeemed::Issued(credentials)))
        }
        _ => closed,
    }
}

struct RefreshRow {
    token_id: String,
    binding_id: String,
    expires_at: String,
    used_at: Option<String>,
    revoked_at: Option<String>,
}

/// Exchanges a refresh token for new tokens. Each refresh token works once;
/// presenting a used one again revokes the whole binding (someone else may
/// hold a copy). Failures answer [`AuthError::CredentialRejected`].
pub fn refresh(
    tx: &Transaction<'_>,
    refresh_token: &str,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<Credentials> {
    let rejected = |code| Ok(Err(AuthError::CredentialRejected(code)));
    if !PURPOSES
        .iter()
        .any(|purpose| token_well_formed(refresh_token, purpose.prefixes().1))
    {
        return rejected("invalid_credential");
    }
    let row = tx
        .query_row(
            "SELECT id, binding_id, expires_at, used_at, revoked_at FROM tokens
             WHERE token_hash = ?1 AND kind = 'refresh'",
            [sha256(refresh_token).as_slice()],
            |row| {
                Ok(RefreshRow {
                    token_id: row.get(0)?,
                    binding_id: row.get(1)?,
                    expires_at: row.get(2)?,
                    used_at: row.get(3)?,
                    revoked_at: row.get(4)?,
                })
            },
        )
        .optional()?;
    let Some(RefreshRow {
        token_id,
        binding_id,
        expires_at,
        used_at,
        revoked_at,
    }) = row
    else {
        return rejected("invalid_credential");
    };
    let Some(binding) = load_binding(tx, &binding_id)? else {
        return rejected("invalid_credential");
    };
    let event = |outcome, reason| {
        audit::record_device(
            tx,
            &Event {
                request_id,
                action: "device.refresh",
                project_id: Some(&binding.project_id),
                object_id: Some(&binding.id),
                reason,
                ..Event::default()
            },
            &binding.user_id,
            &binding.id,
            outcome,
        )
    };
    if used_at.is_some() && revoked_at.is_none() && binding.status == "active" {
        revoke_tokens_and_binding(tx, &binding.id, "refresh_reused", now)?;
        event(Outcome::Denied, Some("refresh_reused"))?;
        return rejected("credential_revoked");
    }
    if used_at.is_some() || revoked_at.is_some() || binding.status != "active" {
        event(Outcome::Denied, Some("credential_revoked"))?;
        return rejected("credential_revoked");
    }
    if expires_at.as_str() <= now || !binding.usable(now) {
        event(Outcome::Denied, Some("credential_expired"))?;
        return rejected("credential_expired");
    }
    if owner_principal(tx, &binding.user_id)?.is_none() {
        event(Outcome::Denied, Some("inactive_account"))?;
        return rejected("credential_revoked");
    }
    tx.execute(
        "UPDATE tokens SET used_at = ?2 WHERE id = ?1",
        params![token_id, now],
    )?;
    let credentials = match issue_tokens(tx, &binding, now)? {
        Ok(credentials) => credentials,
        Err(error) => return Ok(Err(error)),
    };
    event(Outcome::Ok, None)?;
    Ok(Ok(credentials))
}

pub(crate) fn revoke_tokens_and_binding(
    tx: &Transaction<'_>,
    binding_id: &str,
    reason: &str,
    now: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE bindings SET status = 'revoked', revoked_at = ?2, revoke_reason = ?3
         WHERE id = ?1 AND status <> 'revoked'",
        params![binding_id, now, reason],
    )?;
    tx.execute(
        "UPDATE tokens SET revoked_at = ?2 WHERE binding_id = ?1 AND revoked_at IS NULL",
        params![binding_id, now],
    )?;
    tx.execute(
        "UPDATE pairings SET state = 'cancelled', closed_at = ?2
         WHERE binding_id = ?1 AND state IN ('issued', 'claimed', 'confirmed')",
        params![binding_id, now],
    )?;
    Ok(())
}

// ------------------------------------------------------ authentication ----

/// A request that presented a valid access token: a paired device's, or one
/// of the identity provider for an allowed AI client. Built only by
/// [`authenticate`] and [`crate::oauth::authenticate`]; the project and
/// channel come from the binding, never from the request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceSession {
    pub binding_id: String,
    pub project_id: String,
    pub channel: String,
    /// Endpoints that read refuse `Sync`, those that write refuse `Read`.
    pub purpose: Purpose,
    /// The person the binding belongs to, never a Hub operator.
    pub principal: Principal,
    /// `last_used_at` is older than [`TOUCH_SECS`].
    pub needs_touch: bool,
}

/// Validates an access token. `Ok(Err(code))` names why it was refused:
/// `invalid_credential`, `token_expired` (refresh and retry) or
/// `credential_revoked` (pair again).
pub fn authenticate(
    conn: &Connection,
    access_token: &str,
    now: &str,
) -> rusqlite::Result<Result<DeviceSession, &'static str>> {
    if !is_access_token(access_token) {
        return Ok(Err("invalid_credential"));
    }
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT binding_id, CASE WHEN revoked_at IS NULL THEN expires_at END FROM tokens
             WHERE token_hash = ?1 AND kind = 'access'",
            [sha256(access_token).as_slice()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((binding_id, live_until)) = row else {
        return Ok(Err("invalid_credential"));
    };
    let Some(binding) = load_binding(conn, &binding_id)? else {
        return Ok(Err("invalid_credential"));
    };
    if binding.status != "active" {
        return Ok(Err("credential_revoked"));
    }
    if !binding.usable(now) {
        return Ok(Err("credential_expired"));
    }
    match live_until {
        None => return Ok(Err("credential_revoked")),
        Some(until) if until.as_str() <= now => return Ok(Err("token_expired")),
        Some(_) => {}
    }
    let Some(principal) = owner_principal(conn, &binding.user_id)? else {
        return Ok(Err("credential_revoked"));
    };
    let needs_touch = needs_touch(conn, &binding.id, now)?;
    Ok(Ok(DeviceSession {
        binding_id: binding.id,
        project_id: binding.project_id,
        channel: binding.channel,
        purpose: binding.purpose,
        principal,
        needs_touch,
    }))
}

pub(crate) fn needs_touch(
    conn: &Connection,
    binding_id: &str,
    now: &str,
) -> rusqlite::Result<bool> {
    let last_used: Option<String> = conn.query_row(
        "SELECT last_used_at FROM bindings WHERE id = ?1",
        [binding_id],
        |row| row.get(0),
    )?;
    let stale_before = after(conn, now, -TOUCH_SECS)?;
    Ok(last_used.is_none_or(|at| at < stale_before))
}

/// Whether a binding authenticated earlier in this request may still read:
/// asked again before an answer that took long to make leaves the Hub.
pub fn still_usable(conn: &Connection, binding_id: &str, now: &str) -> rusqlite::Result<bool> {
    Ok(load_binding(conn, binding_id)?.is_some_and(|b| b.usable(now)))
}

pub fn touch(tx: &Transaction<'_>, binding_id: &str, now: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE bindings SET last_used_at = ?2 WHERE id = ?1",
        params![binding_id, now],
    )?;
    Ok(())
}

// ----------------------------------------------------------- bindings ----

pub(crate) fn load_binding_view(
    conn: &Connection,
    binding_id: &str,
    viewer: &Principal,
    now: &str,
) -> rusqlite::Result<Option<BindingView>> {
    let view = conn
        .query_row(
            "SELECT b.id, b.user_id, b.project_id, p.name, b.channel, b.device_label, b.device_name,
                    b.status, b.created_at, b.expires_at, b.last_used_at, b.revoked_at,
                    b.oauth_client IS NOT NULL, b.purpose
             FROM bindings b LEFT JOIN projects p ON p.id = b.project_id
             WHERE b.id = ?1",
            [binding_id],
            |row| {
                Ok(BindingView {
                    id: row.get(0)?,
                    user_id: row.get(1)?,
                    project_id: row.get(2)?,
                    project_name: row.get(3)?,
                    channel: row.get(4)?,
                    device_label: row.get(5)?,
                    device_name: row.get(6)?,
                    status: row.get(7)?,
                    created_at: row.get(8)?,
                    expires_at: row.get(9)?,
                    last_used_at: row.get(10)?,
                    revoked_at: row.get(11)?,
                    oauth: row.get(12)?,
                    purpose: purpose_column(row, 13)?,
                })
            },
        )
        .optional()?;
    let Some(mut view) = view else {
        return Ok(None);
    };
    if view.status == "active" && view.expires_at.as_deref().is_some_and(|end| end <= now) {
        view.status = "expired".to_owned();
    }
    // A pending binding whose device never came back is dead already.
    if view.status == "pending" && after(conn, &view.created_at, REDEEM_GRACE_SECS)?.as_str() <= now
    {
        view.status = "expired".to_owned();
    }
    // The project's name only while the viewer may still see the project.
    if !policy::authorize(conn, viewer, &view.project_id, Action::ViewProject)?.is_allowed() {
        view.project_name = None;
    }
    Ok(Some(view))
}

/// The caller's own bindings, newest first.
pub fn list_bindings(
    conn: &Connection,
    actor: &Principal,
    now: &str,
) -> rusqlite::Result<Vec<BindingView>> {
    let ids: Vec<String> = {
        let mut stmt = conn.prepare_cached(
            "SELECT id FROM bindings WHERE user_id = ?1 ORDER BY created_at DESC, id",
        )?;
        let rows = stmt.query_map([&actor.user_id], |row| row.get::<_, String>(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let mut views = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(view) = load_binding_view(conn, &id, actor, now)? {
            views.push(view);
        }
    }
    Ok(views)
}

/// Revokes a binding: its owner, or an admin of its project (to cut off a
/// lost device). The next request with any of its tokens is refused; other
/// bindings of the same person are not touched.
pub fn revoke_binding(
    tx: &Transaction<'_>,
    actor: &Principal,
    binding_id: &str,
    now: &str,
    request_id: Option<&str>,
) -> DbResult<BindingView> {
    let Some(binding) = load_binding(tx, binding_id)? else {
        return Ok(Err(AuthError::NotFound));
    };
    let is_owner = binding.user_id == actor.user_id;
    let is_admin =
        policy::authorize(tx, actor, &binding.project_id, Action::ManageChannels)?.is_allowed();
    let note = Note {
        request_id,
        actor: Some(actor),
        action: "binding.revoke",
        project_id: None,
        object_id: None,
    };
    if !is_owner && !is_admin {
        note.record(tx, Outcome::Denied, Some("not_visible"))?;
        return Ok(Err(AuthError::NotFound));
    }
    revoke_tokens_and_binding(tx, &binding.id, "revoked_by_person", now)?;
    Note {
        project_id: Some(&binding.project_id),
        object_id: Some(&binding.id),
        ..note
    }
    .record(tx, Outcome::Ok, None)?;
    match load_binding_view(tx, &binding.id, actor, now)? {
        Some(view) => Ok(Ok(view)),
        None => Ok(Err(AuthError::NotFound)),
    }
}

/// Revokes the binding of an authenticated device at its own request
/// (`rag-bridge disconnect` on that machine). Audited as the device. Other
/// bindings of the same person are not touched.
pub fn revoke_own(
    tx: &Transaction<'_>,
    session: &DeviceSession,
    now: &str,
    request_id: Option<&str>,
) -> rusqlite::Result<()> {
    revoke_tokens_and_binding(tx, &session.binding_id, "revoked_by_device", now)?;
    audit::record_device(
        tx,
        &audit::Event {
            request_id,
            action: "binding.revoke",
            project_id: Some(&session.project_id),
            object_id: Some(&session.binding_id),
            ..audit::Event::default()
        },
        &session.principal.user_id,
        &session.binding_id,
        Outcome::Ok,
    )
}

// ------------------------------------------------------ channel policy ----

/// Opens or closes cloud channels for a project (project admins). Each
/// change raises the project's policy revision.
pub fn set_project_channels(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    channels: &[String],
    request_id: Option<&str>,
) -> DbResult<Vec<String>> {
    let note = Note {
        request_id,
        actor: Some(actor),
        action: "project.channels",
        project_id: Some(project_id),
        object_id: None,
    };
    match policy::authorize(tx, actor, project_id, Action::ManageChannels)? {
        Decision::Allow { .. } => {}
        decision => {
            note.record(tx, Outcome::Denied, Some("role_required"))?;
            return Ok(Err(decision_error(decision)));
        }
    }
    let mut picked: Vec<&str> = Vec::new();
    for channel in channels {
        let Some(known) = CLOUD_CHANNELS.iter().find(|c| **c == channel.as_str()) else {
            return Ok(Err(AuthError::Invalid("invalid_channel")));
        };
        if !picked.contains(known) {
            picked.push(known);
        }
    }
    picked.sort_unstable();
    tx.execute(
        "UPDATE projects SET cloud_channels = ?2, policy_rev = policy_rev + 1,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1",
        params![project_id, channels_json(&picked)],
    )?;
    note.record(tx, Outcome::Ok, None)?;
    Ok(Ok(picked.iter().map(|c| (*c).to_owned()).collect()))
}

/// The cloud channels open for a project, for any member (the Connections
/// screen offers only those).
pub fn get_project_channels(
    conn: &Connection,
    actor: &Principal,
    project_id: &str,
) -> DbResult<Vec<String>> {
    match policy::authorize(conn, actor, project_id, Action::ViewProject)? {
        Decision::Allow { .. } => Ok(Ok(
            project_cloud_channels(conn, project_id)?.unwrap_or_default()
        )),
        decision => Ok(Err(decision_error(decision))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocumentChannels {
    pub document_id: String,
    /// `internal_only` or `cloud_allowed`.
    pub classification: String,
    pub allowed_channels: Vec<String>,
}

/// The cloud channels each document of a project is shared with. Documents
/// that are `internal_only` have an empty list. For project admins: the
/// caller decides that first.
pub fn shared_documents(
    conn: &Connection,
    project_id: &str,
) -> rusqlite::Result<std::collections::HashMap<String, Vec<String>>> {
    let mut stmt = conn.prepare_cached(
        "SELECT d.id, c.value FROM documents d
         LEFT JOIN json_each(d.allowed_channels) c ON d.classification = 'cloud_allowed'
         WHERE d.project_id = ?1 ORDER BY d.id, c.value",
    )?;
    let rows = stmt.query_map([project_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
    })?;
    let mut out = std::collections::HashMap::<String, Vec<String>>::new();
    for row in rows {
        let (id, channel) = row?;
        out.entry(id).or_default().extend(channel);
    }
    Ok(out)
}

/// Shares a document with cloud channels the project has opened, or makes
/// it `internal_only` again with an empty list (project admins). The text
/// and its ETag do not change; the next request of a cloud channel sees
/// the new decision.
pub fn set_document_channels(
    tx: &Transaction<'_>,
    actor: &Principal,
    project_id: &str,
    document_id: &str,
    channels: &[String],
    request_id: Option<&str>,
) -> DbResult<DocumentChannels> {
    let note = Note {
        request_id,
        actor: Some(actor),
        action: "document.channels",
        project_id: Some(project_id),
        object_id: Some(document_id),
    };
    match policy::authorize(tx, actor, project_id, Action::ShareDocument { document_id })? {
        Decision::Allow { .. } => {}
        decision => {
            note.record(tx, Outcome::Denied, Some("role_required"))?;
            return Ok(Err(decision_error(decision)));
        }
    }
    let open = project_cloud_channels(tx, project_id)?.unwrap_or_default();
    let mut picked: Vec<&str> = Vec::new();
    for channel in channels {
        let Some(known) = CLOUD_CHANNELS.iter().find(|c| **c == channel.as_str()) else {
            return Ok(Err(AuthError::Invalid("invalid_channel")));
        };
        if !open.iter().any(|c| c == known) {
            note.record(tx, Outcome::Denied, Some("channel_not_enabled"))?;
            return Ok(Err(AuthError::Forbidden("channel_not_enabled")));
        }
        if !picked.contains(known) {
            picked.push(known);
        }
    }
    picked.sort_unstable();
    let classification = if picked.is_empty() {
        "internal_only"
    } else {
        "cloud_allowed"
    };
    tx.execute(
        "UPDATE documents SET classification = ?3, allowed_channels = ?4,
                updated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
         WHERE id = ?1 AND project_id = ?2",
        params![
            document_id,
            project_id,
            classification,
            channels_json(&picked)
        ],
    )?;
    tx.execute(
        "UPDATE projects SET policy_rev = policy_rev + 1 WHERE id = ?1",
        [project_id],
    )?;
    note.record(tx, Outcome::Ok, None)?;
    Ok(Ok(DocumentChannels {
        document_id: document_id.to_owned(),
        classification: classification.to_owned(),
        allowed_channels: picked.iter().map(|c| (*c).to_owned()).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_ten_crockford_symbols_and_typing_slips_are_forgiven() {
        let code = new_code().expect("code");
        assert_eq!(code.len(), 11);
        assert_eq!(&code[5..6], "-");
        let normalized = normalize_code(&code).expect("normalized");
        assert_eq!(normalized.len(), CODE_LEN);
        assert_eq!(normalize_code(&code.to_lowercase()), Some(normalized));
        assert_eq!(normalize_code("o1il0-abcde"), Some("01110ABCDE".to_owned()));
        for bad in [
            "",
            "ABCDE",
            "ABCDE-FGHJK-M",
            "ABCDE-FGHJU",
            "ÀBCDE-FGHJK",
            "ABCDE_FGHJK",
        ] {
            assert_eq!(normalize_code(bad), None, "{bad}");
        }
    }

    #[test]
    fn tokens_carry_a_prefix_and_only_access_tokens_authenticate() {
        for purpose in PURPOSES {
            let (access_prefix, refresh_prefix) = purpose.prefixes();
            let access = new_token(access_prefix).expect("token");
            let refresh = new_token(refresh_prefix).expect("token");
            assert!(is_access_token(&access.plain));
            assert!(!is_access_token(&refresh.plain));
            assert!(token_well_formed(&refresh.plain, refresh_prefix));
            assert_eq!(access.verifier, sha256(&access.plain));
            assert_eq!(Purpose::parse(purpose.as_str()), Some(purpose));
        }
        assert!(!is_access_token("rgd_a_XYZ"));
        assert!(!is_access_token(&format!("rgx_a_{}", "0".repeat(64))));
    }

    #[test]
    fn secrets_are_redacted_from_debug_output() {
        let issued = IssuedPairing {
            id: "p".into(),
            code: "ABCDE-FGHJK".into(),
            project_id: "x".into(),
            channel: "internal".into(),
            purpose: Purpose::Read,
            device_label: "B".into(),
            expires_at: "t".into(),
        };
        assert!(!format!("{issued:?}").contains("ABCDE"));
        let credentials = Credentials {
            binding_id: "b".into(),
            project_id: "x".into(),
            project_name: "X".into(),
            channel: "internal".into(),
            purpose: Purpose::Read,
            device_label: "B".into(),
            access_token: "rgd_a_secret".into(),
            access_expires_at: "t".into(),
            refresh_token: "rgd_r_secret".into(),
            refresh_expires_at: "t".into(),
        };
        assert!(!format!("{credentials:?}").contains("secret"));
    }

    #[test]
    fn claim_challenges_must_be_lower_case_sha256_hex() {
        assert!(hex_decode_32(&"a".repeat(64)).is_some());
        assert!(hex_decode_32(&"A".repeat(64)).is_none());
        assert!(hex_decode_32(&"a".repeat(63)).is_none());
        assert!(hex_decode_32(&"g".repeat(64)).is_none());
    }
}
