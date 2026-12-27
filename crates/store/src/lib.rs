//! SQLite store owned by the Hub.
//!
//! * Only a process that holds the [`DataRootLock`] can open the store, so
//!   a second Hub on the same data root fails instead of becoming a second
//!   writer.
//! * One writer thread owns the read-write connection. Every write is a
//!   short `BEGIN IMMEDIATE` transaction submitted through a bounded queue.
//! * Reads open their own read-only connection (WAL lets them run beside
//!   the writer).

pub mod copy;
mod lock;
mod migrate;

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rag_core::data_root::DataRoot;
use rusqlite::{Connection, OpenFlags, TransactionBehavior};

pub use lock::DataRootLock;
pub use migrate::{MIGRATIONS, Migration, latest_version};
pub use rusqlite;

const QUEUE_CAPACITY: usize = 256;
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("another Hub process already holds this data root")]
    DataRootLocked,
    #[error("the data root lock belongs to a different data root")]
    LockMismatch,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("migration {version} failed: {source}")]
    MigrationFailed {
        version: i64,
        source: rusqlite::Error,
    },
    #[error("applied migration {version} differs from this build")]
    MigrationChecksumMismatch { version: i64 },
    #[error("database schema {db} is newer than this build ({binary}); refusing to downgrade")]
    DbNewerThanBinary { db: i64, binary: i64 },
    #[error("database contains unknown migration {0}")]
    UnknownMigration(i64),
    #[error("migration list is invalid: {0}")]
    InvalidMigrationList(&'static str),
    #[error("journal mode is {0}, expected wal")]
    NotWal(String),
    #[error("foreign keys are not enforced")]
    ForeignKeysOff,
    #[error("integrity check failed")]
    IntegrityCheckFailed,
    #[error("foreign key check failed")]
    ForeignKeyCheckFailed,
    #[error("schema version {actual} does not match expected {expected}")]
    SchemaMismatch { expected: i64, actual: i64 },
    #[error("store is shutting down")]
    ShuttingDown,
    #[error("writer is unavailable")]
    WriterUnavailable,
    #[error("writer did not stop within the timeout")]
    ShutdownTimeout,
}

impl StoreError {
    /// The disk has no room left. What was asked for is not stored.
    pub fn is_full(&self) -> bool {
        match self {
            Self::Io(error) => error.kind() == std::io::ErrorKind::StorageFull,
            Self::Sqlite(error) | Self::MigrationFailed { source: error, .. } => {
                error.sqlite_error_code() == Some(rusqlite::ErrorCode::DiskFull)
            }
            _ => false,
        }
    }
}

type Job = Box<dyn FnOnce(&mut Connection) + Send + 'static>;

pub struct Store {
    db_path: PathBuf,
    schema_version: i64,
    sender: Mutex<Option<SyncSender<Job>>>,
    writer_done: Mutex<Option<Receiver<()>>>,
    closed: AtomicBool,
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("schema_version", &self.schema_version)
            .finish_non_exhaustive()
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Store {
    /// Opens (creating if needed) the database of `root` and applies the
    /// built-in migrations. `lock` proves this process owns the data root.
    pub fn open(root: &DataRoot, lock: &DataRootLock) -> Result<Self, StoreError> {
        Self::open_with(root, lock, MIGRATIONS)
    }

    pub fn open_with(
        root: &DataRoot,
        lock: &DataRootLock,
        migrations: &[Migration],
    ) -> Result<Self, StoreError> {
        if lock.data_root() != root.path() {
            return Err(StoreError::LockMismatch);
        }
        std::fs::create_dir_all(root.db_dir())?;
        let db_path = root.db_file();
        let mut conn = Connection::open_with_flags(
            &db_path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        configure_writer(&conn)?;
        let schema_version = migrate::apply(&mut conn, migrations)?;
        check_integrity(&conn)?;

        let (sender, receiver) = sync_channel::<Job>(QUEUE_CAPACITY);
        let (done_tx, done_rx) = sync_channel::<()>(1);
        std::thread::Builder::new()
            .name("rag-store-writer".into())
            .spawn(move || {
                let mut conn = conn;
                for job in receiver {
                    // A panicking job rolls back its transaction on unwind;
                    // the writer keeps serving the queue.
                    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| job(&mut conn)));
                }
                drop(conn);
                let _ = done_tx.send(());
            })?;

        Ok(Self {
            db_path,
            schema_version,
            sender: Mutex::new(Some(sender)),
            writer_done: Mutex::new(Some(done_rx)),
            closed: AtomicBool::new(false),
        })
    }

    pub fn schema_version(&self) -> i64 {
        self.schema_version
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Runs `f` inside one `BEGIN IMMEDIATE` transaction on the writer
    /// thread. Commits when `f` returns `Ok`, rolls back otherwise. Blocks
    /// the caller; async callers use `spawn_blocking`.
    pub fn write<T, F>(&self, f: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&rusqlite::Transaction<'_>) -> Result<T, StoreError> + Send + 'static,
    {
        let sender = locked(&self.sender)
            .clone()
            .ok_or(StoreError::ShuttingDown)?;
        let (reply_tx, reply_rx) = sync_channel::<Result<T, StoreError>>(1);
        let job: Job = Box::new(move |conn: &mut Connection| {
            let result = (|| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let value = f(&tx)?;
                tx.commit()?;
                Ok(value)
            })();
            let _ = reply_tx.send(result);
        });
        sender.send(job).map_err(|_| StoreError::ShuttingDown)?;
        drop(sender);
        reply_rx.recv().map_err(|_| StoreError::WriterUnavailable)?
    }

    /// Runs `f` on a fresh read-only connection.
    pub fn read<T>(
        &self,
        f: impl FnOnce(&Connection) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(StoreError::ShuttingDown);
        }
        let conn = Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        f(&conn)
    }

    /// Readiness probe: the database answers and its schema matches.
    pub fn check_ready(&self) -> Result<(), StoreError> {
        let expected = self.schema_version;
        let actual = self.read(migrate::current_version)?;
        if actual == expected {
            Ok(())
        } else {
            Err(StoreError::SchemaMismatch { expected, actual })
        }
    }

    /// Full `PRAGMA integrity_check`; `Ok` only when SQLite reports "ok".
    pub fn integrity_check(&self) -> Result<(), StoreError> {
        self.read(|conn| {
            let mut stmt = conn.prepare("PRAGMA integrity_check")?;
            let rows: Vec<String> = stmt
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            if rows == ["ok"] {
                Ok(())
            } else {
                Err(StoreError::IntegrityCheckFailed)
            }
        })
    }

    /// Stops accepting writes, lets queued writes finish and waits for the
    /// writer to close the connection. Safe to call more than once.
    pub fn shutdown(&self, timeout: Duration) -> Result<(), StoreError> {
        self.closed.store(true, Ordering::Release);
        drop(locked(&self.sender).take());
        let Some(done) = locked(&self.writer_done).take() else {
            return Ok(());
        };
        match done.recv_timeout(timeout) {
            Ok(()) => Ok(()),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Ok(()),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(StoreError::ShutdownTimeout),
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // Close the queue; the writer drains what was accepted and exits.
        drop(locked(&self.sender).take());
    }
}

fn configure_writer(conn: &Connection) -> Result<(), StoreError> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError::NotWal(mode));
    }
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA synchronous = FULL;
         PRAGMA trusted_schema = OFF;",
    )?;
    let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
    if fk != 1 {
        return Err(StoreError::ForeignKeysOff);
    }
    Ok(())
}

fn check_integrity(conn: &Connection) -> Result<(), StoreError> {
    let quick: String = conn.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if quick != "ok" {
        return Err(StoreError::IntegrityCheckFailed);
    }
    let mut stmt = conn.prepare("PRAGMA foreign_key_check")?;
    if stmt.exists([])? {
        return Err(StoreError::ForeignKeyCheckFailed);
    }
    Ok(())
}
