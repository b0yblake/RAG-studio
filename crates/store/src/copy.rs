//! A consistent copy of a library that may be in use (L14-T01).
//!
//! The copy is made with SQLite's online backup, never by copying the file:
//! what was committed last may still be only in the `-wal` file. It runs in
//! any process that may read the data root, beside the Hub.
//!
//! The source connection first opens a read transaction and keeps it until
//! the last page is copied. That one moment is what the copy contains:
//! later writes go on as usual and are not in it, and rows the clean-up
//! deletes meanwhile are still there for this reader. The price is that the
//! `-wal` file cannot be reset until the copy is done.

use std::path::Path;
use std::time::Duration;

use rag_core::data_root::DataRoot;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OpenFlags};

use crate::{BUSY_TIMEOUT, StoreError, migrate};

/// Pages copied between two calls of `progress` (8 MiB with 4 KiB pages).
const PAGES_PER_STEP: i32 = 2048;
/// How often a busy destination is tried again before giving up.
const BUSY_RETRIES: u32 = 100;

/// What a finished copy contains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    /// UTC. Everything committed before this moment is in the copy.
    pub cut_at: String,
    pub schema_version: i64,
}

fn read_only(path: &Path) -> Result<Connection, StoreError> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// Runs `f` on the database of `root` as it is at one moment, read-only.
/// The Hub may be running.
pub fn read_library<T>(
    root: &DataRoot,
    f: impl FnOnce(&Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let conn = read_only(&root.db_file())?;
    let tx = conn.unchecked_transaction()?;
    f(&tx)
}

/// Runs `f` on a copy made by [`copy_library`].
pub fn read_copy<T>(
    path: &Path,
    f: impl FnOnce(&Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    f(&read_only(path)?)
}

/// Copies the database of `root` to the new file `to`. `progress` gets the
/// pages copied and the pages in all after every step, and may stop the
/// copy with an error. A copy that failed is not a library: delete it.
pub fn copy_library(
    root: &DataRoot,
    to: &Path,
    mut progress: impl FnMut(u64, u64) -> Result<(), StoreError>,
) -> Result<Copied, StoreError> {
    let source = read_only(&root.db_file())?;
    // Taken before the first read: a write that is later than this time may
    // be in the copy, one that is earlier always is.
    let cut_at: String =
        source.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ', 'now')", [], |row| {
            row.get(0)
        })?;
    let pinned = source.unchecked_transaction()?;
    let schema_version = migrate::current_version(&pinned)?;

    let mut copy = Connection::open_with_flags(
        to,
        OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_CREATE
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    {
        let backup = Backup::new(&pinned, &mut copy)?;
        let mut busy = 0;
        loop {
            match backup.step(PAGES_PER_STEP)? {
                StepResult::Done => break,
                StepResult::More => busy = 0,
                _ if busy < BUSY_RETRIES => {
                    busy += 1;
                    std::thread::sleep(Duration::from_millis(50));
                }
                _ => {
                    return Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                        None,
                    )));
                }
            }
            let at = backup.progress();
            let (all, left) = (at.pagecount.max(0) as u64, at.remaining.max(0) as u64);
            progress(all.saturating_sub(left), all)?;
        }
    }
    drop(pinned);
    // The copy is one file: no `-wal` beside it that could be left behind.
    let mode: String = copy.query_row("PRAGMA journal_mode = DELETE", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("delete") {
        return Err(StoreError::NotWal(mode));
    }
    copy.close().map_err(|(_, error)| error)?;
    Ok(Copied {
        cut_at,
        schema_version,
    })
}

/// The whole of a copy is sound: every page, index and search key
/// (`integrity_check` covers the FTS5 tables too) and every reference.
pub fn check_copy(path: &Path) -> Result<(), StoreError> {
    read_copy(path, |conn| {
        let rows: Vec<String> = conn
            .prepare("PRAGMA integrity_check")?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?;
        if rows != ["ok"] {
            return Err(StoreError::IntegrityCheckFailed);
        }
        if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(StoreError::ForeignKeyCheckFailed);
        }
        Ok(())
    })
}

/// The database was written by exactly this version of the Hub. Reading the
/// rights of another one could miss what they mean there.
pub fn require_schema(conn: &Connection) -> Result<(), StoreError> {
    let (actual, expected) = (migrate::current_version(conn)?, crate::latest_version());
    if actual == expected {
        Ok(())
    } else {
        Err(StoreError::SchemaMismatch { expected, actual })
    }
}
