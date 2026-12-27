use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};

use crate::StoreError;

/// One schema step. Versions start at 1 and increase by exactly 1.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

pub static MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "core_schema",
        sql: include_str!("../migrations/0001_core_schema.sql"),
    },
    Migration {
        version: 2,
        name: "access",
        sql: include_str!("../migrations/0002_access.sql"),
    },
    Migration {
        version: 3,
        name: "documents",
        sql: include_str!("../migrations/0003_documents.sql"),
    },
    Migration {
        version: 4,
        name: "devices",
        sql: include_str!("../migrations/0004_devices.sql"),
    },
    Migration {
        version: 5,
        name: "embeddings",
        sql: include_str!("../migrations/0005_embeddings.sql"),
    },
    Migration {
        version: 6,
        name: "rerankers",
        sql: include_str!("../migrations/0006_rerankers.sql"),
    },
    Migration {
        version: 7,
        name: "index_runs",
        sql: include_str!("../migrations/0007_index_runs.sql"),
    },
    Migration {
        version: 8,
        name: "oauth",
        sql: include_str!("../migrations/0008_oauth.sql"),
    },
    Migration {
        version: 9,
        name: "folder_sync",
        sql: include_str!("../migrations/0009_folder_sync.sql"),
    },
    Migration {
        version: 10,
        name: "knowledge",
        sql: include_str!("../migrations/0010_knowledge.sql"),
    },
    Migration {
        version: 11,
        name: "restore",
        sql: include_str!("../migrations/0011_restore.sql"),
    },
];

pub fn latest_version() -> i64 {
    MIGRATIONS.last().map_or(0, |m| m.version)
}

const LEDGER_DDL: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (
    version    INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    checksum   TEXT NOT NULL,
    applied_at TEXT NOT NULL
) STRICT";

/// SHA-256 of the migration text with line endings normalised to LF, so a
/// checkout that converts to CRLF does not look like an edited migration.
fn checksum(sql: &str) -> String {
    Sha256::digest(sql.replace("\r\n", "\n").as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn validate_list(migrations: &[Migration]) -> Result<(), StoreError> {
    for (index, migration) in migrations.iter().enumerate() {
        let expected =
            i64::try_from(index).map_err(|_| StoreError::InvalidMigrationList("too many"))? + 1;
        if migration.version != expected {
            return Err(StoreError::InvalidMigrationList(
                "versions must start at 1 and increase by 1",
            ));
        }
    }
    Ok(())
}

pub(crate) fn current_version(conn: &Connection) -> Result<i64, StoreError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'schema_migrations'",
            [],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_none() {
        return Ok(0);
    }
    Ok(conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?)
}

/// Verifies already-applied migrations, then applies the missing ones,
/// each in its own transaction. Returns the resulting schema version.
pub(crate) fn apply(conn: &mut Connection, migrations: &[Migration]) -> Result<i64, StoreError> {
    validate_list(migrations)?;
    conn.execute_batch(LEDGER_DDL)?;
    let known = migrations.last().map_or(0, |m| m.version);

    let applied: Vec<(i64, String)> = {
        let mut stmt =
            conn.prepare("SELECT version, checksum FROM schema_migrations ORDER BY version")?;
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    for (version, stored) in &applied {
        let Some(migration) = usize::try_from(*version - 1)
            .ok()
            .and_then(|index| migrations.get(index))
        else {
            return Err(if *version > known {
                StoreError::DbNewerThanBinary {
                    db: *version,
                    binary: known,
                }
            } else {
                StoreError::UnknownMigration(*version)
            });
        };
        if checksum(migration.sql) != *stored {
            return Err(StoreError::MigrationChecksumMismatch { version: *version });
        }
    }

    let current = applied.last().map_or(0, |(version, _)| *version);
    for migration in migrations.iter().filter(|m| m.version > current) {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(migration.sql)
            .map_err(|source| StoreError::MigrationFailed {
                version: migration.version,
                source,
            })?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, checksum, applied_at)
             VALUES (?1, ?2, ?3, strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))",
            (migration.version, migration.name, checksum(migration.sql)),
        )?;
        tx.commit()?;
    }
    current_version(conn)
}
