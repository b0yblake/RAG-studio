//! Brings a backup to an empty data root, without its old rights.
//!
//! Everything happens in a folder of its own inside the new data root. The
//! library moves to its place only when it is checked and reconciled, by
//! one rename: a restore that is stopped half way leaves nothing a Hub
//! would open.
//!
//! What was taken away after the backup is learnt from one of
//!
//! 1. the old library, if its database is still whole and its Hub stopped:
//!    its state is final, so rights that both agree on are in force at once;
//! 2. the newest access file: rights that both agree on are set aside until
//!    a person confirms that nothing changed after it ([`approve`]);
//! 3. nothing: every right is set aside, and no password is trusted.
//!
//! In every case the restored rights are at most those of the backup, no
//! session or device keeps working, and what was granted after the backup
//! is listed, not granted again.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use aws_lc_rs::digest;
use rag_core::data_root::DataRoot;
use rag_store::copy::{check_copy, read_copy};
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction, params};
use rag_store::{DataRootLock, Store, StoreError, latest_version};
use serde::{Deserialize, Serialize};

use crate::access::{self, AccessState, Membership};
use crate::container::{self, Kind};
use crate::create::{Counts, FORMAT, Manifest, ModelUse, check_blobs, counts};
use crate::key::RestoreKey;
use crate::{BackupError, NOW, Result, hex};

const WORK_DIR: &str = "restore-work";
pub const REPORT_FILE: &str = "restore-report.json";
const MAX_MANIFEST: usize = 64 * 1024 * 1024;
const STOP: Duration = Duration::from_secs(60);

/// Where the state of the rights after the backup comes from.
#[derive(Debug, Clone, Copy)]
pub enum AccessFrom<'a> {
    /// Data root of the library that was backed up. Its Hub is stopped.
    OldLibrary(&'a DataRoot),
    /// File of [`access::export`].
    File(&'a Path),
    Nothing,
}

/// One difference between the backup and the newest known state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub what: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ended {
    pub sessions: usize,
    pub devices: usize,
    pub tokens: usize,
    pub pairings: usize,
    pub jobs: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Seconds {
    /// Reading, decrypting and checking the backup.
    pub check: f64,
    pub reconcile: f64,
    pub total: f64,
}

/// What a restore did. Names accounts and documents, so it stays in the
/// data root of the restored library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub restore_id: String,
    pub backup_id: String,
    /// Everything committed before this moment is back.
    pub cut_at: String,
    pub restored_at: String,
    /// `library`, `access_file` or `none`.
    pub access_source: String,
    pub access_as_of: Option<String>,
    pub counts: Counts,
    pub blobs_checked: i64,
    pub ended: Ended,
    /// Rights and documents taken away after the backup, taken away again.
    pub taken_away: Vec<Change>,
    /// Made after the backup and not in it: to be done again by people.
    pub lost: Vec<Change>,
    /// Audited actions between the backup and the newest known state.
    pub audited_after_backup: Option<i64>,
    pub waiting_accounts: usize,
    pub waiting_memberships: usize,
    /// Files to put back under `models\`.
    pub models: Vec<ModelUse>,
    pub seconds: Seconds,
}

fn refused(text: impl Into<String>) -> BackupError {
    BackupError::Refused(text.into())
}

fn stream(error: std::io::Error) -> BackupError {
    if error.kind() == std::io::ErrorKind::InvalidData
        || error.kind() == std::io::ErrorKind::UnexpectedEof
    {
        BackupError::Container("a part of it does not open")
    } else {
        BackupError::io("cannot unpack the backup")(error)
    }
}

/// Reads the manifest at the front of a backup.
fn manifest(plain: &mut impl Read) -> Result<Manifest> {
    let mut length = [0; 4];
    plain.read_exact(&mut length).map_err(stream)?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_MANIFEST {
        return Err(BackupError::Container("manifest too long"));
    }
    let mut json = vec![0; length];
    plain.read_exact(&mut json).map_err(stream)?;
    let manifest: Manifest = serde_json::from_slice(&json)
        .map_err(|_| BackupError::Container("manifest not readable"))?;
    if manifest.format != FORMAT {
        return Err(BackupError::Container("made by another version of the Hub"));
    }
    if manifest.schema_version > latest_version() {
        return Err(refused(format!(
            "this backup comes from a newer Hub ({}, schema {}); this one knows schema {} and would lose data. Restore it with that Hub or a newer one",
            manifest.hub_version,
            manifest.schema_version,
            latest_version()
        )));
    }
    Ok(manifest)
}

/// Writes the database of the backup to `to` and compares it with what the
/// manifest says: bytes, hash, every stored text, every count.
fn unpack(plain: &mut impl Read, manifest: &Manifest, to: &Path) -> Result<()> {
    let cannot = || BackupError::io(format!("cannot write {}", to.display()));
    let mut out = BufWriter::new(File::create(to).map_err(cannot())?);
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; 1024 * 1024];
    let mut bytes = 0u64;
    loop {
        let n = plain.read(&mut buffer).map_err(stream)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        out.write_all(&buffer[..n]).map_err(cannot())?;
        bytes += n as u64;
    }
    out.into_inner()
        .map_err(|error| error.into_error())
        .and_then(|file| file.sync_all())
        .map_err(cannot())?;
    if bytes != manifest.database_bytes || hex(hash.finish().as_ref()) != manifest.database_sha256 {
        return Err(BackupError::Container(
            "the database is not the one in the manifest",
        ));
    }
    check_copy(to)?;
    let mut found = None;
    read_copy(to, |conn| {
        found = Some((check_blobs(conn), counts(conn)?));
        Ok(())
    })?;
    match found {
        Some((Ok(blobs), counts)) if blobs == manifest.blobs && counts == manifest.counts => Ok(()),
        Some((Err(error), _)) => Err(error),
        _ => Err(BackupError::Container(
            "the library does not match the manifest",
        )),
    }
}

/// Restores `backup` into `root`, which must not hold a library.
pub fn apply(
    backup: &Path,
    key: &RestoreKey,
    root: &DataRoot,
    from: AccessFrom<'_>,
) -> Result<Report> {
    let started = Instant::now();
    if let AccessFrom::OldLibrary(old) = from
        && old.path() == root.path()
    {
        return Err(refused(
            "the old library and the new data root are the same folder",
        ));
    }
    let lock = DataRootLock::acquire(root).map_err(|error| match error {
        StoreError::DataRootLocked => refused("a Hub is running on this data root"),
        other => other.into(),
    })?;
    if root.db_dir().exists() {
        return Err(refused(format!(
            "{} holds a library already; a restore never replaces one. Give an empty data root",
            root.path().display()
        )));
    }
    let work = root.path().join(WORK_DIR);
    if work.exists() {
        std::fs::remove_dir_all(&work)
            .map_err(BackupError::io(format!("cannot clear {}", work.display())))?;
    }
    let done = apply_in(backup, key, root, from, &work, started);
    let _ = std::fs::remove_dir_all(&work);
    drop(lock);
    done
}

fn apply_in(
    backup: &Path,
    key: &RestoreKey,
    root: &DataRoot,
    from: AccessFrom<'_>,
    work: &Path,
    started: Instant,
) -> Result<Report> {
    let mut plain = container::open(backup, key, Kind::Library)?;
    let manifest = manifest(&mut plain)?;
    let (source, state) = match from {
        AccessFrom::OldLibrary(old) => ("library", Some(access::from_stopped_library(old)?)),
        AccessFrom::File(path) => ("access_file", Some(access::load(path, key)?)),
        AccessFrom::Nothing => ("none", None),
    };
    if let Some(state) = &state {
        follows(&manifest, state)?;
    }

    let staged = DataRoot::validate_system(work).map_err(|error| refused(error.to_string()))?;
    std::fs::create_dir_all(staged.db_dir())
        .map_err(BackupError::io(format!("cannot create {}", work.display())))?;
    unpack(&mut plain, &manifest, &staged.db_file())?;
    let check = started.elapsed();

    let staged_lock = DataRootLock::acquire(&staged)?;
    // Brings an older backup up to this version's schema.
    let store = Store::open(&staged, &staged_lock)?;
    let restore_id = uuid::Uuid::new_v4().to_string();
    let mut report = store.write({
        let (manifest, restore_id) = (manifest.clone(), restore_id.clone());
        move |tx| {
            Ok(reconcile(
                tx,
                &manifest,
                &restore_id,
                source,
                state.as_ref(),
            )?)
        }
    })?;
    store.integrity_check()?;
    store.shutdown(STOP)?;
    drop(store);
    drop(staged_lock);
    if staged.db_file().with_extension("sqlite3-wal").exists() {
        return Err(refused("the restored library did not close cleanly"));
    }
    std::fs::rename(staged.db_dir(), root.db_dir()).map_err(BackupError::io(format!(
        "cannot move the library to {}",
        root.db_dir().display()
    )))?;

    let seconds = |time: Duration| (time.as_secs_f64() * 100.0).round() / 100.0;
    report.seconds = Seconds {
        check: seconds(check),
        reconcile: seconds(started.elapsed() - check),
        total: seconds(started.elapsed()),
    };
    let path = root.path().join(REPORT_FILE);
    let json = serde_json::to_vec_pretty(&report).map_err(|_| BackupError::Crypto)?;
    std::fs::write(&path, json)
        .map_err(BackupError::io(format!("cannot write {}", path.display())))?;
    Ok(report)
}

/// The state is one of the same library, later than the backup, with no
/// restore in between.
fn follows(manifest: &Manifest, state: &AccessState) -> Result<()> {
    if state.library_id != manifest.library_id {
        return Err(refused("these access rights belong to another library"));
    }
    if state.lineage != manifest.lineage {
        return Err(refused(
            "the library was restored between this backup and these access rights; use two that belong together",
        ));
    }
    if state.taken_at < manifest.cut_at || state.audit_seq < manifest.audit_seq {
        return Err(refused(format!(
            "these access rights ({}) are older than the backup ({}) and say nothing about what was taken away since. Give a newer file, or none",
            state.taken_at, manifest.cut_at
        )));
    }
    Ok(())
}

/// Works through the differences between the backup (in `tx`) and the
/// newest known state.
struct Reconcile<'a> {
    tx: &'a Transaction<'a>,
    taken_away: Vec<Change>,
    lost: Vec<Change>,
    projects: HashMap<String, String>,
    logins: HashMap<String, String>,
}

fn sorted(mut channels: Vec<String>) -> Vec<String> {
    channels.sort();
    channels.dedup();
    channels
}

fn both(a: &[String], b: &[String]) -> Vec<String> {
    a.iter().filter(|c| b.contains(c)).cloned().collect()
}

/// A JSON list of channel names, as the store keeps it.
fn json(channels: &[String]) -> String {
    serde_json::to_string(channels).unwrap_or_else(|_| "[]".to_owned())
}

/// Reader below editor below admin.
fn rank(role: &str) -> u8 {
    match role {
        "project_admin" => 3,
        "editor" => 2,
        "reader" => 1,
        _ => 0,
    }
}

impl Reconcile<'_> {
    fn took(&mut self, kind: &str, project: Option<&str>, what: impl Into<String>) {
        let change = self.change(kind, project, what);
        self.taken_away.push(change);
    }

    fn gone(&mut self, kind: &str, project: Option<&str>, what: impl Into<String>) {
        let change = self.change(kind, project, what);
        self.lost.push(change);
    }

    fn change(&self, kind: &str, project: Option<&str>, what: impl Into<String>) -> Change {
        Change {
            kind: kind.to_owned(),
            project: project.map(|id| self.projects.get(id).cloned().unwrap_or(id.to_owned())),
            what: what.into(),
        }
    }

    fn who(&self, user: Option<&str>, group: Option<&str>) -> String {
        match (user, group) {
            (Some(user), _) => self.logins.get(user).cloned().unwrap_or(user.to_owned()),
            (None, Some(group)) => format!("group {group}"),
            (None, None) => String::new(),
        }
    }

    fn accounts(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        let known: HashMap<&str, &access::Account> =
            new.accounts.iter().map(|a| (a.id.as_str(), a)).collect();
        for was in &old.accounts {
            let now = known.get(was.id.as_str()).copied();
            let held = now.is_some_and(|a| a.held);
            if was.active && !held && !now.is_some_and(|a| a.active) {
                self.tx.execute(
                    &format!(
                        "UPDATE users SET status = 'disabled', updated_at = {NOW} WHERE id = ?1"
                    ),
                    [&was.id],
                )?;
                self.took("account_disabled", None, was.login.clone());
            }
            if !was.active && now.is_some_and(|a| a.active) {
                self.gone("account_enabled", None, was.login.clone());
            }
            if was.operator && !now.is_some_and(|a| a.operator) {
                self.tx
                    .execute("UPDATE users SET hub_operator = 0 WHERE id = ?1", [&was.id])?;
                self.took("operator_removed", None, was.login.clone());
            }
            if was.password.is_some()
                && now.and_then(|a| a.password.as_ref()) != was.password.as_ref()
            {
                self.tx.execute(
                    "UPDATE users SET password_hash = NULL WHERE id = ?1",
                    [&was.id],
                )?;
                self.took("password_changed", None, was.login.clone());
            }
            if was.active && held {
                hold_accounts(self.tx, "id = ?1", [&was.id], false)?;
            }
        }
        let had: HashSet<&str> = old.accounts.iter().map(|a| a.id.as_str()).collect();
        for account in new.accounts.iter().filter(|a| !had.contains(a.id.as_str())) {
            self.gone("account_created", None, account.login.clone());
        }
        Ok(())
    }

    fn groups(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        let nobody = Vec::new();
        for (group, members) in &old.groups {
            let now = new.groups.get(group).unwrap_or(&nobody);
            for user in members.iter().filter(|user| !now.contains(user)) {
                self.tx.execute(
                    "DELETE FROM group_members WHERE group_id = ?1 AND user_id = ?2",
                    params![group, user],
                )?;
                let who = self.who(Some(user), None);
                self.took(
                    "group_member_removed",
                    None,
                    format!("{who} · group {group}"),
                );
            }
        }
        Ok(())
    }

    fn memberships(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        type Key<'k> = (&'k str, Option<&'k str>, Option<&'k str>);
        fn key(m: &Membership) -> Key<'_> {
            (m.project.as_str(), m.user.as_deref(), m.group.as_deref())
        }
        let now: HashMap<Key<'_>, &Membership> =
            new.memberships.iter().map(|m| (key(m), m)).collect();
        for was in &old.memberships {
            let same = "project_id = ?1 AND user_id IS ?2 AND group_id IS ?3";
            let who = self.who(was.user.as_deref(), was.group.as_deref());
            let args = params![was.project, was.user, was.group];
            match now.get(&key(was)) {
                None => {
                    self.tx
                        .execute(&format!("DELETE FROM memberships WHERE {same}"), args)?;
                    self.took(
                        "member_removed",
                        Some(&was.project),
                        format!("{who} ({})", was.role),
                    );
                }
                Some(is) => {
                    if rank(&is.role) < rank(&was.role) {
                        self.tx.execute(
                            &format!("UPDATE memberships SET role = ?4 WHERE {same}"),
                            params![was.project, was.user, was.group, is.role],
                        )?;
                        self.took(
                            "role_lowered",
                            Some(&was.project),
                            format!("{who} ({} → {})", was.role, is.role),
                        );
                    } else if rank(&is.role) > rank(&was.role) {
                        self.gone(
                            "role_raised",
                            Some(&was.project),
                            format!("{who} ({} → {})", was.role, is.role),
                        );
                    }
                    if is.held {
                        hold_memberships(self.tx, same, args)?;
                    }
                }
            }
        }
        let had: HashSet<Key<'_>> = old.memberships.iter().map(key).collect();
        for m in new.memberships.iter().filter(|m| !had.contains(&key(m))) {
            let who = self.who(m.user.as_deref(), m.group.as_deref());
            self.gone(
                "member_added",
                Some(&m.project),
                format!("{who} ({})", m.role),
            );
        }
        Ok(())
    }

    fn grants(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        let now: BTreeSet<&access::Grant> = new.grants.iter().collect();
        for was in old.grants.iter().filter(|grant| !now.contains(grant)) {
            self.tx.execute(
                &format!(
                    "UPDATE grants SET revoked_at = {NOW}
                     WHERE revoked_at IS NULL AND project_id = ?1 AND document_id IS ?2
                       AND user_id IS ?3 AND group_id IS ?4 AND permission = ?5"
                ),
                params![
                    was.project,
                    was.document,
                    was.user,
                    was.group,
                    was.permission
                ],
            )?;
            let who = self.who(was.user.as_deref(), was.group.as_deref());
            self.took(
                "grant_revoked",
                Some(&was.project),
                format!("{who} ({})", was.permission),
            );
        }
        let had: BTreeSet<&access::Grant> = old.grants.iter().collect();
        for grant in new.grants.iter().filter(|grant| !had.contains(grant)) {
            let who = self.who(grant.user.as_deref(), grant.group.as_deref());
            self.gone(
                "grant_given",
                Some(&grant.project),
                format!("{who} ({})", grant.permission),
            );
        }
        Ok(())
    }

    fn projects(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        let now: HashMap<&str, &access::Project> =
            new.projects.iter().map(|p| (p.id.as_str(), p)).collect();
        for was in &old.projects {
            let is = now.get(was.id.as_str());
            let left = both(&was.channels, is.map_or(&[], |p| p.channels.as_slice()));
            // Past every value the old library handed out as well.
            let rev = was.policy_rev.max(is.map_or(0, |p| p.policy_rev));
            self.tx.execute(
                &format!(
                    "UPDATE projects SET cloud_channels = ?2, policy_rev = ?3, updated_at = {NOW}
                     WHERE id = ?1"
                ),
                params![was.id, json(&left), rev],
            )?;
            for channel in was.channels.iter().filter(|c| !left.contains(c)) {
                self.took("channel_closed", Some(&was.id), channel.clone());
            }
        }
        let had: HashSet<&str> = old.projects.iter().map(|p| p.id.as_str()).collect();
        for project in new.projects.iter().filter(|p| !had.contains(p.id.as_str())) {
            self.gone("project_created", None, project.name.clone());
        }
        Ok(())
    }

    fn documents(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        let now: HashMap<&str, &access::Document> =
            new.documents.iter().map(|d| (d.id.as_str(), d)).collect();
        for was in &old.documents {
            let is = now.get(was.id.as_str()).copied();
            if was.withdrawn.is_none()
                && let Some(gone) = is.and_then(|d| d.withdrawn.as_ref())
            {
                rag_documents::restored::withdraw_again(self.tx, &was.id, &gone.at, &gone.reason)?;
                self.took("document_withdrawn", Some(&was.project), was.path.clone());
                continue;
            }
            if !was.restricted && is.is_some_and(|d| d.restricted) {
                self.tx.execute(
                    "UPDATE documents SET restricted = 1 WHERE id = ?1",
                    [&was.id],
                )?;
                self.took("document_restricted", Some(&was.project), was.path.clone());
            }
            let left = both(&was.channels, is.map_or(&[], |d| d.channels.as_slice()));
            if left != was.channels {
                set_channels(self.tx, &was.id, &left)?;
                for channel in was.channels.iter().filter(|c| !left.contains(c)) {
                    self.took(
                        "document_unshared",
                        Some(&was.project),
                        format!("{} ({channel})", was.path),
                    );
                }
            }
            if let Some(is) = is
                && is.head != was.head
                && is.withdrawn.is_none()
            {
                self.gone("newer_version", Some(&was.project), was.path.clone());
            }
        }
        let had: HashSet<&str> = old.documents.iter().map(|d| d.id.as_str()).collect();
        for document in new
            .documents
            .iter()
            .filter(|d| !had.contains(d.id.as_str()))
        {
            self.gone(
                "document_created",
                Some(&document.project),
                document.path.clone(),
            );
        }
        Ok(())
    }

    fn drafts(&mut self, old: &AccessState, new: &AccessState) {
        let paths: HashMap<&str, (&str, &str)> = new
            .documents
            .iter()
            .chain(&old.documents)
            .map(|d| (d.id.as_str(), (d.project.as_str(), d.path.as_str())))
            .collect();
        let had: HashMap<&str, &str> = old
            .drafts
            .iter()
            .map(|d| (d.id.as_str(), d.etag.as_str()))
            .collect();
        for draft in &new.drafts {
            if had.get(draft.id.as_str()) == Some(&draft.etag.as_str()) {
                continue;
            }
            if let Some((project, path)) = paths.get(draft.document.as_str()) {
                let who = self.who(Some(&draft.author), None);
                self.gone("draft_text", Some(project), format!("{path} ({who})"));
            }
        }
    }

    fn identities(&mut self, old: &AccessState, new: &AccessState) -> rusqlite::Result<()> {
        for was in old
            .identities
            .iter()
            .filter(|i| !new.identities.contains(i))
        {
            self.tx.execute(
                "DELETE FROM oauth_identities WHERE issuer = ?1 AND subject = ?2",
                params![was.issuer, was.subject],
            )?;
            let who = self.who(Some(&was.user), None);
            self.took("identity_unlinked", None, who);
        }
        Ok(())
    }
}

fn set_channels(tx: &Transaction<'_>, document: &str, left: &[String]) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "UPDATE documents SET classification = ?2, allowed_channels = ?3, updated_at = {NOW}
             WHERE id = ?1"
        ),
        params![
            document,
            if left.is_empty() {
                "internal_only"
            } else {
                "cloud_allowed"
            },
            json(left)
        ],
    )?;
    Ok(())
}

/// Moves memberships out of the reach of every permission check.
fn hold_memberships(
    tx: &Transaction<'_>,
    filter: &str,
    args: impl rusqlite::Params + Copy,
) -> rusqlite::Result<usize> {
    let held = tx.execute(
        &format!(
            "INSERT INTO held_memberships (id, project_id, user_id, group_id, role, created_at)
             SELECT id, project_id, user_id, group_id, role, created_at FROM memberships
             WHERE {filter}"
        ),
        args,
    )?;
    tx.execute(&format!("DELETE FROM memberships WHERE {filter}"), args)?;
    Ok(held)
}

/// Disables active accounts and puts their password away.
fn hold_accounts(
    tx: &Transaction<'_>,
    filter: &str,
    args: impl rusqlite::Params + Copy,
    password_known: bool,
) -> rusqlite::Result<()> {
    let known = i64::from(password_known);
    tx.execute(
        &format!(
            "INSERT INTO held_accounts (user_id, password_hash, password_known)
             SELECT id, password_hash, {known} FROM users WHERE status = 'active' AND {filter}"
        ),
        args,
    )?;
    tx.execute(
        &format!(
            "UPDATE users SET status = 'disabled', password_hash = NULL, updated_at = {NOW}
             WHERE status = 'active' AND {filter}"
        ),
        args,
    )?;
    Ok(())
}

/// Any password may have been changed since, also that of an account that
/// was disabled or waiting already: enabling it again must not bring an old
/// one back.
fn forget_passwords(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE held_accounts SET password_known = 0, password_hash = coalesce(
             (SELECT u.password_hash FROM users u WHERE u.id = held_accounts.user_id),
             password_hash)",
        [],
    )?;
    tx.execute(
        "UPDATE users SET password_hash = NULL WHERE status <> 'active'",
        [],
    )?;
    Ok(())
}

/// Puts back what an earlier restore had set aside when the backup was
/// made, so that it is compared with the newest state like everything else.
fn release_all(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE users SET status = 'active', password_hash = coalesce(
             (SELECT h.password_hash FROM held_accounts h WHERE h.user_id = users.id),
             password_hash)
         WHERE id IN (SELECT user_id FROM held_accounts)",
        [],
    )?;
    tx.execute("DELETE FROM held_accounts", [])?;
    tx.execute(
        "INSERT INTO memberships (id, project_id, user_id, group_id, role, policy_rev, created_at)
         SELECT h.id, h.project_id, h.user_id, h.group_id, h.role, p.policy_rev, h.created_at
         FROM held_memberships h JOIN projects p ON p.id = h.project_id",
        [],
    )?;
    tx.execute("DELETE FROM held_memberships", [])?;
    Ok(())
}

fn system_audit(
    tx: &Transaction<'_>,
    action: &str,
    object: Option<&str>,
    reason: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        &format!(
            "INSERT INTO audit (at_utc, actor_kind, action, object_id, result, reason)
             VALUES ({NOW}, 'system', ?1, ?2, 'ok', ?3)"
        ),
        params![action, object, reason],
    )?;
    Ok(())
}

fn waiting(conn: &Connection) -> rusqlite::Result<(usize, usize)> {
    conn.query_row(
        "SELECT (SELECT count(*) FROM held_accounts), (SELECT count(*) FROM held_memberships)",
        [],
        |row| {
            Ok((
                row.get::<_, u32>(0)? as usize,
                row.get::<_, u32>(1)? as usize,
            ))
        },
    )
}

fn reconcile(
    tx: &Transaction<'_>,
    manifest: &Manifest,
    restore_id: &str,
    source: &str,
    state: Option<&AccessState>,
) -> rusqlite::Result<Report> {
    let ended = rag_auth::restored::end_credentials(tx)?;
    let jobs = rag_documents::restored::stop_jobs(tx)?;
    if state.is_some() {
        release_all(tx)?;
    }
    let old = AccessState::read(tx)?;
    let mut work = Reconcile {
        tx,
        taken_away: Vec::new(),
        lost: Vec::new(),
        projects: state
            .iter()
            .flat_map(|s| &s.projects)
            .chain(&old.projects)
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect(),
        logins: state
            .iter()
            .flat_map(|s| &s.accounts)
            .chain(&old.accounts)
            .map(|a| (a.id.clone(), a.login.clone()))
            .collect(),
    };
    match state {
        Some(new) => {
            work.accounts(&old, new)?;
            work.groups(&old, new)?;
            work.memberships(&old, new)?;
            work.grants(&old, new)?;
            work.projects(&old, new)?;
            work.documents(&old, new)?;
            work.drafts(&old, new);
            work.identities(&old, new)?;
        }
        None => {
            // Nobody can say which of these were closed since.
            for project in old.projects.iter().filter(|p| !p.channels.is_empty()) {
                work.took(
                    "channel_closed",
                    Some(&project.id),
                    sorted(project.channels.clone()).join(", "),
                );
            }
            tx.execute("UPDATE projects SET cloud_channels = '[]'", [])?;
            for document in old.documents.iter().filter(|d| !d.channels.is_empty()) {
                set_channels(tx, &document.id, &[])?;
                work.took(
                    "document_unshared",
                    Some(&document.project),
                    document.path.clone(),
                );
            }
            for identity in &old.identities {
                let who = work.who(Some(&identity.user), None);
                work.took("identity_unlinked", None, who);
            }
            tx.execute("DELETE FROM oauth_identities", [])?;
        }
    }
    let Reconcile {
        taken_away, lost, ..
    } = work;
    // Only a stopped library is certain to have said its last word.
    if source != "library" {
        if state.is_none() {
            forget_passwords(tx)?;
        }
        hold_accounts(tx, "1 = 1", [], state.is_some())?;
        hold_memberships(tx, "1 = 1", [])?;
    }
    tx.execute("UPDATE projects SET policy_rev = policy_rev + 1", [])?;
    for project in &old.projects {
        rag_documents::restored::fresh_snapshot(tx, &project.id)?;
    }

    tx.execute(
        "UPDATE library SET lineage = lower(hex(randomblob(16)))",
        [],
    )?;
    let as_of = state.map(|s| s.taken_at.clone());
    let restored_at: String = tx.query_row(
        &format!(
            "INSERT INTO restores (id, backup_id, cut_at, restored_at, access_source, access_as_of)
             VALUES (?1, ?2, ?3, {NOW}, ?4, ?5) RETURNING restored_at"
        ),
        params![restore_id, manifest.id, manifest.cut_at, source, as_of],
        |row| row.get(0),
    )?;
    system_audit(tx, "library.restore", Some(restore_id), source)?;
    let (waiting_accounts, waiting_memberships) = waiting(tx)?;
    Ok(Report {
        restore_id: restore_id.to_owned(),
        backup_id: manifest.id.clone(),
        cut_at: manifest.cut_at.clone(),
        restored_at,
        access_source: source.to_owned(),
        access_as_of: as_of,
        counts: manifest.counts.clone(),
        blobs_checked: manifest.blobs.count,
        ended: Ended {
            sessions: ended.sessions,
            devices: ended.bindings,
            tokens: ended.tokens,
            pairings: ended.pairings,
            jobs,
        },
        taken_away,
        lost,
        audited_after_backup: state.map(|s| s.audit_seq - manifest.audit_seq),
        waiting_accounts,
        waiting_memberships,
        models: manifest.models.clone(),
        seconds: Seconds {
            check: 0.0,
            reconcile: 0.0,
            total: 0.0,
        },
    })
}

// ------------------------------------------------- confirming by a person ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingProject {
    pub id: String,
    pub name: String,
    /// Login (or group) and role.
    pub members: Vec<(String, String)>,
    pub documents: i64,
    pub withdrawn: i64,
}

/// What a restored library still waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// `access_file` or `none`; `None` when the library was never restored.
    pub access_source: Option<String>,
    pub access_as_of: Option<String>,
    pub cut_at: Option<String>,
    pub projects: Vec<WaitingProject>,
    /// Login, operator, password still known.
    pub accounts: Vec<(String, bool, bool)>,
}

const LATEST: &str = "SELECT access_source, access_as_of, cut_at FROM restores
     ORDER BY restored_at DESC, rowid DESC LIMIT 1";

fn read_waiting(conn: &Connection) -> rusqlite::Result<Waiting> {
    let latest = conn
        .query_row(LATEST, [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    let (access_source, access_as_of, cut_at) =
        latest.map_or((None, None, None), |(a, b, c)| (Some(a), b, Some(c)));
    let mut projects: BTreeMap<String, WaitingProject> = BTreeMap::new();
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, coalesce(u.login, 'group ' || g.name), h.role,
                (SELECT count(*) FROM documents d WHERE d.project_id = p.id AND d.state = 'active'),
                (SELECT count(*) FROM documents d WHERE d.project_id = p.id AND d.state = 'withdrawn')
         FROM held_memberships h JOIN projects p ON p.id = h.project_id
         LEFT JOIN users u ON u.id = h.user_id LEFT JOIN groups g ON g.id = h.group_id
         ORDER BY p.name, p.id, 3",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let project = projects.entry(id.clone()).or_insert(WaitingProject {
            id,
            name: row.get(1)?,
            members: Vec::new(),
            documents: row.get(4)?,
            withdrawn: row.get(5)?,
        });
        project.members.push((row.get(2)?, row.get(3)?));
    }
    let accounts = conn
        .prepare(
            "SELECT u.login, u.hub_operator = 1,
                    h.password_known = 1 AND (h.password_hash IS NOT NULL OR u.password_hash IS NOT NULL)
             FROM held_accounts h JOIN users u ON u.id = h.user_id ORDER BY u.login",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Waiting {
        access_source,
        access_as_of,
        cut_at,
        projects: projects.into_values().collect(),
        accounts,
    })
}

/// Which waiting rights a person confirms.
#[derive(Debug, Clone, Default)]
pub struct Approval {
    /// Every project and account that waits.
    pub all: bool,
    /// Or these projects, by id.
    pub projects: Vec<String>,
    /// Only these logins now; the others go on waiting.
    pub only: Vec<String>,
    /// Never these logins: they lose the waiting right for good.
    pub without: Vec<String>,
    /// The person knows that no password was changed since the backup.
    pub keep_passwords: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Approved {
    pub accounts: Vec<String>,
    pub memberships: usize,
    pub refused: usize,
    /// Enabled, but without a password that is known to be the last one.
    pub need_password: Vec<String>,
    pub still_waiting: usize,
}

fn on_store<T: Send + 'static>(root: &DataRoot, f: impl FnOnce(&Store) -> Result<T>) -> Result<T> {
    if !root.db_file().is_file() {
        return Err(refused(format!(
            "there is no library in {}",
            root.path().display()
        )));
    }
    let lock = DataRootLock::acquire(root).map_err(|error| match error {
        StoreError::DataRootLocked => {
            refused("the Hub is running on this data root; stop it first")
        }
        other => other.into(),
    })?;
    let store = Store::open(root, &lock)?;
    let done = f(&store)?;
    store.shutdown(STOP)?;
    drop(lock);
    Ok(done)
}

/// Lists what waits. The Hub is stopped.
pub fn waiting_rights(root: &DataRoot) -> Result<Waiting> {
    on_store(
        root,
        |store| Ok(store.read(|conn| Ok(read_waiting(conn)?))?),
    )
}

/// Puts confirmed rights back in force. The Hub is stopped, so whoever does
/// this has the machine, not only an account that may itself be out of date.
pub fn approve(root: &DataRoot, approval: &Approval) -> Result<Approved> {
    if approval.all == !approval.projects.is_empty() {
        return Err(refused("name the projects to confirm, or all of them"));
    }
    let approval = approval.clone();
    on_store(root, |store| {
        store
            .write(move |tx| Ok(confirm(tx, &approval)?))?
            .map_err(refused)
    })
}

fn confirm(
    tx: &Transaction<'_>,
    approval: &Approval,
) -> rusqlite::Result<std::result::Result<Approved, String>> {
    // Every name is checked before anything changes: a mistyped `without`
    // must not let the person in.
    let mut ids: HashMap<&str, String> = HashMap::new();
    for login in approval.only.iter().chain(&approval.without) {
        let id = tx
            .query_row(
                "SELECT u.id FROM users u JOIN held_accounts h ON h.user_id = u.id
                 WHERE u.login = ?1
                 UNION SELECT u.id FROM users u JOIN held_memberships h ON h.user_id = u.id
                 WHERE u.login = ?1",
                [login],
                |row| row.get(0),
            )
            .optional()?;
        match id {
            Some(id) => ids.insert(login, id),
            None => return Ok(Err(format!("nothing waits for the account {login:?}"))),
        };
    }
    let pick = |logins: &[String]| -> HashSet<String> {
        logins
            .iter()
            .filter_map(|l| ids.get(l.as_str()).cloned())
            .collect()
    };
    let (only, without) = (pick(&approval.only), pick(&approval.without));
    for project in &approval.projects {
        let known: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM held_memberships WHERE project_id = ?1)",
            [project],
            |row| row.get(0),
        )?;
        if !known {
            return Ok(Err(format!("nothing waits in the project {project:?}")));
        }
    }

    let mut done = Approved::default();
    let held: Vec<(String, String, Option<String>)> = tx
        .prepare("SELECT id, project_id, user_id FROM held_memberships")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut touched = BTreeSet::new();
    for (id, project, user) in held {
        if !approval.all && !approval.projects.contains(&project) {
            continue;
        }
        if user.as_ref().is_some_and(|user| without.contains(user)) {
            done.refused += tx.execute("DELETE FROM held_memberships WHERE id = ?1", [&id])?;
            continue;
        }
        if !only.is_empty() && !user.as_ref().is_some_and(|user| only.contains(user)) {
            continue;
        }
        tx.execute(
            "INSERT INTO memberships (id, project_id, user_id, group_id, role, policy_rev, created_at)
             SELECT h.id, h.project_id, h.user_id, h.group_id, h.role, p.policy_rev + 1, h.created_at
             FROM held_memberships h JOIN projects p ON p.id = h.project_id WHERE h.id = ?1",
            [&id],
        )?;
        tx.execute("DELETE FROM held_memberships WHERE id = ?1", [&id])?;
        done.memberships += 1;
        touched.insert(project);
    }
    for project in &touched {
        tx.execute(
            &format!(
                "UPDATE projects SET policy_rev = policy_rev + 1, updated_at = {NOW} WHERE id = ?1"
            ),
            [project],
        )?;
    }

    let accounts: Vec<(String, String, bool)> = tx
        .prepare(
            "SELECT u.id, u.login,
                    EXISTS (SELECT 1 FROM memberships m WHERE m.user_id = u.id
                            OR m.group_id IN (SELECT group_id FROM group_members g WHERE g.user_id = u.id))
             FROM held_accounts h JOIN users u ON u.id = h.user_id ORDER BY u.login",
        )?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, login, member) in accounts {
        if without.contains(&id) {
            if approval.all {
                tx.execute("DELETE FROM held_accounts WHERE user_id = ?1", [&id])?;
            }
            continue;
        }
        if !only.is_empty() && !only.contains(&id) {
            continue;
        }
        if !approval.all && !member {
            continue;
        }
        let password: bool = tx.query_row(
            &format!(
                "UPDATE users SET status = 'active', updated_at = {NOW},
                        password_hash = coalesce(
                            (SELECT h.password_hash FROM held_accounts h
                             WHERE h.user_id = ?1 AND (h.password_known = 1 OR ?2)),
                            password_hash)
                 WHERE id = ?1 RETURNING password_hash IS NOT NULL"
            ),
            params![id, approval.keep_passwords],
            |row| row.get(0),
        )?;
        tx.execute("DELETE FROM held_accounts WHERE user_id = ?1", [&id])?;
        if !password {
            done.need_password.push(login.clone());
        }
        done.accounts.push(login);
    }
    system_audit(
        tx,
        "library.restore.approve",
        None,
        if approval.all { "all" } else { "projects" },
    )?;
    let (accounts, memberships) = waiting(tx)?;
    done.still_waiting = accounts + memberships;
    Ok(Ok(done))
}
