//! Who may read what, as one small document.
//!
//! A backup is made now and then. A right can be taken away a minute later,
//! and the restored library would give it back. So the current state of all
//! rights and withdrawals is written on its own, much more often, to a place
//! that outlives the Hub's machine: a few kilobytes, encrypted like a
//! backup. It is the whole state and not a list of changes, so the newest
//! file alone is enough and nothing has to be replayed.
//!
//! It also names the published revision and the open drafts of every
//! document, which tells a restore what was lost since the backup.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rag_core::data_root::DataRoot;
use rag_store::StoreError;
use rag_store::rusqlite::{self, Connection};
use serde::{Deserialize, Serialize};

use crate::container::{self, Kind};
use crate::create::Destination;
use crate::key::{BackupKey, RestoreKey};
use crate::{BackupError, Result, sha256};

pub const FORMAT: u32 = 1;
/// The one file each export replaces.
pub const FILE_NAME: &str = "rag-access.ragb";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: String,
    pub login: String,
    pub active: bool,
    pub operator: bool,
    /// SHA-256 of the stored Argon2 string: tells whether the password was
    /// changed, and nothing about it.
    pub password: Option<String>,
    /// Set aside by an earlier restore and not confirmed yet.
    #[serde(default)]
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Membership {
    pub project: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub role: String,
    #[serde(default)]
    pub held: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Grant {
    pub project: String,
    pub document: Option<String>,
    pub user: Option<String>,
    pub group: Option<String>,
    pub permission: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub channels: Vec<String>,
    pub policy_rev: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Withdrawal {
    pub at: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub id: String,
    pub project: String,
    pub path: String,
    pub restricted: bool,
    pub channels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<Withdrawal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub id: String,
    pub document: String,
    pub author: String,
    pub etag: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Identity {
    pub issuer: String,
    pub subject: String,
    pub user: String,
}

/// The state of all rights at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessState {
    pub format: u32,
    pub library_id: String,
    pub lineage: String,
    pub taken_at: String,
    /// Number of the last audit entry: grows with every change of a right.
    pub audit_seq: i64,
    pub accounts: Vec<Account>,
    /// Members of each group.
    pub groups: BTreeMap<String, Vec<String>>,
    pub memberships: Vec<Membership>,
    pub grants: Vec<Grant>,
    pub projects: Vec<Project>,
    pub documents: Vec<Document>,
    pub drafts: Vec<Draft>,
    pub identities: Vec<Identity>,
}

/// Which library a database is, and its place in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub library_id: String,
    pub lineage: String,
    pub audit_seq: i64,
}

pub(crate) fn place(conn: &Connection) -> rusqlite::Result<Place> {
    conn.query_row(
        "SELECT id, lineage, (SELECT coalesce(max(seq), 0) FROM audit) FROM library",
        [],
        |row| {
            Ok(Place {
                library_id: row.get(0)?,
                lineage: row.get(1)?,
                audit_seq: row.get(2)?,
            })
        },
    )
}

fn rows<T>(
    conn: &Connection,
    sql: &str,
    read: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    conn.prepare(sql)?.query_map([], read)?.collect()
}

/// A stored JSON list of channel names. Text that cannot be read opens no
/// channel.
fn channels(row: &rusqlite::Row<'_>, index: usize) -> rusqlite::Result<Vec<String>> {
    let text: String = row.get(index)?;
    Ok(serde_json::from_str(&text).unwrap_or_default())
}

impl AccessState {
    /// Reads the state in the transaction or snapshot `conn` is in.
    pub fn read(conn: &Connection) -> rusqlite::Result<Self> {
        let taken_at: String =
            conn.query_row(&format!("SELECT {}", crate::NOW), [], |row| row.get(0))?;
        let place = place(conn)?;
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (group, user) in rows(
            conn,
            "SELECT g.id, m.user_id FROM groups g LEFT JOIN group_members m ON m.group_id = g.id
             ORDER BY g.id, m.user_id",
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
        )? {
            groups.entry(group).or_default().extend(user);
        }
        Ok(Self {
            format: FORMAT,
            library_id: place.library_id,
            lineage: place.lineage,
            taken_at,
            audit_seq: place.audit_seq,
            accounts: rows(
                conn,
                "SELECT u.id, u.login, u.status = 'active', u.hub_operator = 1,
                        coalesce(u.password_hash, h.password_hash), h.user_id IS NOT NULL
                 FROM users u LEFT JOIN held_accounts h ON h.user_id = u.id ORDER BY u.id",
                |row| {
                    Ok(Account {
                        id: row.get(0)?,
                        login: row.get(1)?,
                        active: row.get(2)?,
                        operator: row.get(3)?,
                        password: row
                            .get::<_, Option<String>>(4)?
                            .map(|phc| sha256(phc.as_bytes())),
                        held: row.get(5)?,
                    })
                },
            )?,
            groups,
            memberships: rows(
                conn,
                "SELECT project_id, user_id, group_id, role, 0 FROM memberships
                 UNION ALL SELECT project_id, user_id, group_id, role, 1 FROM held_memberships
                 ORDER BY 1, 2, 3",
                |row| {
                    Ok(Membership {
                        project: row.get(0)?,
                        user: row.get(1)?,
                        group: row.get(2)?,
                        role: row.get(3)?,
                        held: row.get(4)?,
                    })
                },
            )?,
            grants: rows(
                conn,
                "SELECT DISTINCT project_id, document_id, user_id, group_id, permission
                 FROM grants WHERE revoked_at IS NULL ORDER BY 1, 2, 3, 4, 5",
                |row| {
                    Ok(Grant {
                        project: row.get(0)?,
                        document: row.get(1)?,
                        user: row.get(2)?,
                        group: row.get(3)?,
                        permission: row.get(4)?,
                    })
                },
            )?,
            projects: rows(
                conn,
                "SELECT id, name, cloud_channels, policy_rev FROM projects ORDER BY id",
                |row| {
                    Ok(Project {
                        id: row.get(0)?,
                        name: row.get(1)?,
                        channels: channels(row, 2)?,
                        policy_rev: row.get(3)?,
                    })
                },
            )?,
            documents: rows(
                conn,
                "SELECT id, project_id, path, restricted = 1,
                        CASE classification WHEN 'cloud_allowed' THEN allowed_channels ELSE '[]' END,
                        state = 'withdrawn', coalesce(withdrawn_at, updated_at),
                        coalesce(withdrawn_reason, ''), head_revision_id
                 FROM documents ORDER BY id",
                |row| {
                    Ok(Document {
                        id: row.get(0)?,
                        project: row.get(1)?,
                        path: row.get(2)?,
                        restricted: row.get(3)?,
                        channels: channels(row, 4)?,
                        withdrawn: if row.get(5)? {
                            Some(Withdrawal {
                                at: row.get(6)?,
                                reason: row.get(7)?,
                            })
                        } else {
                            None
                        },
                        head: row.get(8)?,
                    })
                },
            )?,
            drafts: rows(
                conn,
                "SELECT id, document_id, author_id, etag FROM drafts
                 WHERE state IN ('open', 'publishing') ORDER BY id",
                |row| {
                    Ok(Draft {
                        id: row.get(0)?,
                        document: row.get(1)?,
                        author: row.get(2)?,
                        etag: row.get(3)?,
                    })
                },
            )?,
            identities: rows(
                conn,
                "SELECT issuer, subject, user_id FROM oauth_identities ORDER BY 1, 2",
                |row| {
                    Ok(Identity {
                        issuer: row.get(0)?,
                        subject: row.get(1)?,
                        user: row.get(2)?,
                    })
                },
            )?,
        })
    }
}

/// Writes the current state of the library in `root` to `to`, replacing the
/// file of the last time in one step. The Hub may be running.
pub fn export(root: &DataRoot, key: &BackupKey, to: &Path) -> Result<(PathBuf, AccessState)> {
    let destination = Destination::check(root, to)?;
    let state = rag_store::copy::read_library(root, |conn| {
        rag_store::copy::require_schema(conn)?;
        Ok(AccessState::read(conn)?)
    })?;
    let json = serde_json::to_vec(&state).map_err(|_| BackupError::Crypto)?;
    let id = uuid::Uuid::new_v4().to_string();
    let path = destination.write(FILE_NAME, true, |out| {
        container::seal(
            out,
            key,
            Kind::Access,
            &id,
            &state.taken_at,
            &mut json.as_slice(),
        )
    })?;
    Ok((path.0, state))
}

/// Reads an exported state back.
pub fn load(path: &Path, key: &RestoreKey) -> Result<AccessState> {
    let plain = container::open(path, key, Kind::Access)?;
    let state: AccessState = serde_json::from_reader(std::io::BufReader::new(plain))
        .map_err(|_| BackupError::Container("the access rights are not readable"))?;
    if state.format != FORMAT {
        return Err(BackupError::Container(
            "these access rights were written by another version of the Hub",
        ));
    }
    Ok(state)
}

/// The state of a library whose Hub has stopped for good. Holding its lock
/// proves that no right can change any more, so this is the last word.
pub(crate) fn from_stopped_library(root: &DataRoot) -> Result<AccessState> {
    if !root.db_file().is_file() {
        return Err(BackupError::Refused(format!(
            "there is no library in {}",
            root.path().display()
        )));
    }
    let _lock = rag_store::DataRootLock::acquire(root).map_err(|error| match error {
        StoreError::DataRootLocked => {
            BackupError::Refused("the old library is still in use; stop its Hub first".to_owned())
        }
        other => other.into(),
    })?;
    // `integrity_check` reads all of it: rights are not taken from a
    // database that is damaged.
    rag_store::copy::check_copy(&root.db_file())?;
    Ok(rag_store::copy::read_library(root, |conn| {
        rag_store::copy::require_schema(conn)?;
        Ok(AccessState::read(conn)?)
    })?)
}
