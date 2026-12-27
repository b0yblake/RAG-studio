//! Makes one encrypted backup of a library, which may be in use.

use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use aws_lc_rs::digest;
use rag_core::data_root::{DataRoot, free_bytes};
use rag_store::copy::{check_copy, copy_library, read_copy};
use rag_store::rusqlite::{self, Connection};
use serde::{Deserialize, Serialize};

use crate::container::{self, Kind, Written};
use crate::key::BackupKey;
use crate::{BackupError, Result, access, hex};

pub const FORMAT: u32 = 1;
/// Migration 0011 gave libraries their identity.
const FIRST_SCHEMA: i64 = 11;
/// Folder of the readable copy inside the data root, gone after each run.
const WORK_DIR: &str = "backup-work";
/// Left free on the drive of the library, so that a backup never takes the
/// space the Hub needs to go on working.
const KEEP_FREE: u64 = 512 * 1024 * 1024;

/// What a library contains, counted in the copy itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub projects: i64,
    pub accounts: i64,
    pub memberships: i64,
    pub documents: i64,
    pub revisions: i64,
    pub drafts: i64,
    pub snapshots: i64,
    pub chunks: i64,
    pub vectors: i64,
}

/// Every stored text, checked against the SHA-256 it is filed under.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blobs {
    pub count: i64,
    pub bytes: i64,
    /// Different texts a revision, draft, job or chunk set names.
    pub referenced: i64,
    /// SHA-256 over the sorted list of hashes and sizes.
    pub digest: String,
}

/// A model the library uses. Its files are not in the backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUse {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub state: String,
}

/// What the backup holds. Encrypted with it, in front of the database.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub hub_version: String,
    pub library_id: String,
    pub lineage: String,
    pub schema_version: i64,
    /// Everything committed before this moment is in the backup.
    pub cut_at: String,
    pub audit_seq: i64,
    pub database_bytes: u64,
    pub database_sha256: String,
    pub counts: Counts,
    pub blobs: Blobs,
    pub models: Vec<ModelUse>,
}

/// The report beside a backup. No name, path or text of a document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub file: String,
    pub id: String,
    pub cut_at: String,
    pub bytes: u64,
    pub sha256: String,
    pub key_id: String,
    pub hub_version: String,
    pub schema_version: i64,
    pub counts: Counts,
    pub blobs_checked: i64,
    pub blobs_referenced: i64,
    pub seconds: f64,
}

fn count(conn: &Connection, sql: &str) -> rusqlite::Result<i64> {
    conn.query_row(sql, [], |row| row.get(0))
}

pub(crate) fn counts(conn: &Connection) -> rusqlite::Result<Counts> {
    let table = |name: &str| count(conn, &format!("SELECT count(*) FROM {name}"));
    Ok(Counts {
        projects: table("projects")?,
        accounts: table("users")?,
        memberships: table("memberships")?,
        documents: table("documents")?,
        revisions: table("revisions")?,
        drafts: table("drafts")?,
        snapshots: table("snapshots")?,
        chunks: table("chunks")?,
        vectors: table("embeddings")?,
    })
}

const REFERENCES: &str = "SELECT blob_hash FROM revisions UNION SELECT blob_hash FROM drafts
     UNION SELECT blob_hash FROM jobs WHERE blob_hash IS NOT NULL
     UNION SELECT blob_hash FROM chunk_sets";

/// Hashes every stored text again and looks up every reference to one.
pub(crate) fn check_blobs(conn: &Connection) -> std::result::Result<Blobs, BackupError> {
    let read = |error: rusqlite::Error| BackupError::Store(error.into());
    let mut blobs = Blobs::default();
    let mut list = digest::Context::new(&digest::SHA256);
    let mut damaged = 0u64;
    {
        let mut stmt = conn
            .prepare("SELECT hash, size, content FROM blobs ORDER BY hash")
            .map_err(read)?;
        let mut rows = stmt.query([]).map_err(read)?;
        while let Some(row) = rows.next().map_err(read)? {
            let (hash, size): (String, i64) =
                (row.get(0).map_err(read)?, row.get(1).map_err(read)?);
            let content = row
                .get_ref(2)
                .map_err(read)?
                .as_blob()
                .map_err(|error| read(error.into()))?;
            if crate::sha256(content) != hash || content.len() as i64 != size {
                damaged += 1;
            }
            list.update(format!("{hash} {size}\n").as_bytes());
            blobs.count += 1;
            blobs.bytes += size;
        }
    }
    blobs.digest = hex(list.finish().as_ref());
    blobs.referenced =
        count(conn, &format!("SELECT count(*) FROM ({REFERENCES})")).map_err(read)?;
    let missing = count(
        conn,
        &format!(
            "SELECT count(*) FROM ({REFERENCES}) r
             WHERE NOT EXISTS (SELECT 1 FROM blobs b WHERE b.hash = r.blob_hash)"
        ),
    )
    .map_err(read)?;
    if damaged > 0 || missing > 0 {
        return Err(BackupError::Damaged(format!(
            "{damaged} stored texts do not match their hash, {missing} are missing"
        )));
    }
    Ok(blobs)
}

fn models(conn: &Connection) -> rusqlite::Result<Vec<ModelUse>> {
    conn.prepare(
        "SELECT id, name, 'embedding', state FROM embedding_models
         UNION ALL SELECT id, name, 'reranker', state FROM rerankers ORDER BY 3, 1",
    )?
    .query_map([], |row| {
        Ok(ModelUse {
            id: row.get(0)?,
            name: row.get(1)?,
            kind: row.get(2)?,
            state: row.get(3)?,
        })
    })?
    .collect()
}

/// A folder that backups go to: any folder but the library's own.
pub(crate) struct Destination {
    dir: PathBuf,
}

impl Destination {
    pub(crate) fn check(root: &DataRoot, to: &Path) -> Result<Self> {
        let real = |path: &Path| {
            std::fs::canonicalize(path)
                .map_err(BackupError::io(format!("cannot open {}", path.display())))
        };
        if !root.db_file().is_file() {
            return Err(BackupError::Refused(format!(
                "there is no library in {}",
                root.path().display()
            )));
        }
        let dir = real(to)?;
        if !dir.is_dir() {
            return Err(BackupError::Refused(format!(
                "{} is not a folder",
                to.display()
            )));
        }
        if dir.starts_with(real(root.path())?) {
            return Err(BackupError::Refused(
                "the backup must not lie in the data root it protects".to_owned(),
            ));
        }
        Ok(Self { dir })
    }

    /// Writes `name` as a whole or not at all: under another name first,
    /// flushed, read back from the disk and only then renamed.
    pub(crate) fn write(
        &self,
        name: &str,
        replace: bool,
        fill: impl FnOnce(&mut dyn Write) -> Result<Written>,
    ) -> Result<(PathBuf, Written)> {
        let path = self.dir.join(name);
        if !replace && path.exists() {
            return Err(BackupError::Refused(format!(
                "{} exists already",
                path.display()
            )));
        }
        let partial = self.dir.join(format!("{name}.partial"));
        let done = (|| {
            let file = File::create(&partial).map_err(BackupError::io(format!(
                "cannot create {}",
                partial.display()
            )))?;
            let mut out = BufWriter::new(file);
            let written = fill(&mut out)?;
            let file = out
                .into_inner()
                .map_err(|error| error.into_error())
                .map_err(BackupError::io("cannot write the backup"))?;
            file.sync_all()
                .map_err(BackupError::io("cannot write the backup"))?;
            drop(file);
            if container::measure(&partial)? != written {
                return Err(BackupError::Damaged(
                    "the backup reads back differently from what was written".to_owned(),
                ));
            }
            std::fs::rename(&partial, &path)
                .map_err(BackupError::io(format!("cannot create {}", path.display())))?;
            Ok(written)
        })();
        if done.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
        done.map(|written| (path, written))
    }
}

/// The work folder of one run. Removed when the run ends, however it ends;
/// what a killed run left behind is removed by the next.
struct Work {
    dir: PathBuf,
    _lock: File,
}

impl Work {
    fn start(root: &DataRoot) -> Result<Self> {
        let lock_path = root.path().join("backup.lock");
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(BackupError::io(format!(
                "cannot open {}",
                lock_path.display()
            )))?;
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                BackupError::Refused("another backup of this library is running".to_owned())
            }
            std::fs::TryLockError::Error(source) => {
                BackupError::io("cannot lock the backup")(source)
            }
        })?;
        let dir = root.path().join(WORK_DIR);
        if dir.exists() {
            std::fs::remove_dir_all(&dir)
                .map_err(BackupError::io(format!("cannot clear {}", dir.display())))?;
        }
        std::fs::create_dir(&dir)
            .map_err(BackupError::io(format!("cannot create {}", dir.display())))?;
        Ok(Self { dir, _lock: lock })
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn room_for_copy(root: &DataRoot) -> Result<()> {
    let size = |path: PathBuf| std::fs::metadata(path).map_or(0, |meta| meta.len());
    let db = root.db_file();
    let need = size(db.clone()) + size(db.with_extension("sqlite3-wal")) + KEEP_FREE;
    let free = free_bytes(root.path())
        .map_err(BackupError::io("cannot read the free space of the drive"))?;
    if free < need {
        return Err(BackupError::Refused(format!(
            "not enough free space on the drive of the library: {} MiB free, {} MiB needed for the copy",
            free / 1024 / 1024,
            need / 1024 / 1024
        )));
    }
    Ok(())
}

/// Copies, checks, encrypts and writes. Returns the file and its report,
/// which is also written beside it as `<file>.json`.
pub fn create(root: &DataRoot, key: &BackupKey, to: &Path) -> Result<(PathBuf, Report)> {
    let started = Instant::now();
    let destination = Destination::check(root, to)?;
    let work = Work::start(root)?;
    room_for_copy(root)?;

    let copy = work.dir.join("library.sqlite3");
    let copied = copy_library(root, &copy, |_, _| Ok(()))?;
    // An older library than this Hub may be backed up before it is upgraded,
    // as far back as libraries have an identity.
    if !(FIRST_SCHEMA..=rag_store::latest_version()).contains(&copied.schema_version) {
        return Err(BackupError::Refused(format!(
            "the library has schema {}; this Hub backs up schema {FIRST_SCHEMA} to {}",
            copied.schema_version,
            rag_store::latest_version()
        )));
    }
    check_copy(&copy)?;
    let id = uuid::Uuid::new_v4().to_string();
    let database = container::measure(&copy)?;
    let mut manifest = None;
    let mut damage = None;
    read_copy(&copy, |conn| {
        let place = access::place(conn)?;
        let blobs = match check_blobs(conn) {
            Ok(blobs) => blobs,
            Err(error) => {
                damage = Some(error);
                return Ok(());
            }
        };
        manifest = Some(Manifest {
            format: FORMAT,
            id: id.clone(),
            hub_version: env!("CARGO_PKG_VERSION").to_owned(),
            library_id: place.library_id,
            lineage: place.lineage,
            schema_version: copied.schema_version,
            cut_at: copied.cut_at.clone(),
            audit_seq: place.audit_seq,
            database_bytes: database.bytes,
            database_sha256: database.sha256.clone(),
            counts: counts(conn)?,
            blobs,
            models: models(conn)?,
        });
        Ok(())
    })?;
    if let Some(error) = damage {
        return Err(error);
    }
    let manifest = manifest.ok_or(BackupError::Crypto)?;
    let head = serde_json::to_vec(&manifest).map_err(|_| BackupError::Crypto)?;

    // 2026-12-27T03:04:05.678Z → 20261227-030405
    let stamp: String = manifest
        .cut_at
        .chars()
        .take(19)
        .filter_map(|c| match c {
            'T' => Some('-'),
            c if c.is_ascii_digit() => Some(c),
            _ => None,
        })
        .collect();
    let name = format!("rag-backup-{stamp}-{}.ragb", &id[..8]);
    let (path, written) = destination.write(&name, false, |out| {
        let database = File::open(&copy).map_err(BackupError::io("cannot read the copy"))?;
        let length = (head.len() as u32).to_le_bytes();
        let mut input = length.as_slice().chain(head.as_slice()).chain(database);
        container::seal(out, key, Kind::Library, &id, &manifest.cut_at, &mut input)
    })?;
    drop(work);

    let report = Report {
        file: name.clone(),
        id,
        cut_at: manifest.cut_at,
        bytes: written.bytes,
        sha256: written.sha256,
        key_id: key.id(),
        hub_version: manifest.hub_version,
        schema_version: manifest.schema_version,
        counts: manifest.counts,
        blobs_checked: manifest.blobs.count,
        blobs_referenced: manifest.blobs.referenced,
        seconds: (started.elapsed().as_secs_f64() * 100.0).round() / 100.0,
    };
    let json = serde_json::to_vec_pretty(&report).map_err(|_| BackupError::Crypto)?;
    let beside = path.with_file_name(format!("{name}.json"));
    std::fs::write(&beside, json).map_err(BackupError::io(format!(
        "cannot write {}",
        beside.display()
    )))?;
    Ok((path, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A drive with room for `left` more bytes.
    struct Full<'a> {
        out: &'a mut dyn Write,
        left: usize,
    }

    impl Write for Full<'_> {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.left == 0 {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            let n = bytes.len().min(self.left);
            self.left -= n;
            self.out.write(&bytes[..n])
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.out.flush()
        }
    }

    #[test]
    fn a_full_drive_leaves_the_last_backup_and_nothing_else() {
        let dir = tempfile::tempdir().expect("tempdir");
        let to = Destination {
            dir: dir.path().to_path_buf(),
        };
        let key = crate::key::generate().expect("keys");
        let text = vec![1; 3 * 1024 * 1024];
        let write = |room: usize| {
            to.write("rag-access.ragb", true, |out| {
                let mut out = Full { out, left: room };
                container::seal(
                    &mut out,
                    key.backup_key(),
                    Kind::Access,
                    "id",
                    "now",
                    &mut text.as_slice(),
                )
            })
        };
        let (path, good) = write(usize::MAX).expect("room enough");
        for room in [0, 100, 2_000_000] {
            let error = write(room).unwrap_err();
            assert!(error.is_full(), "{error}");
        }
        assert_eq!(container::measure(&path).expect("measure"), good);
        assert_eq!(std::fs::read_dir(dir.path()).expect("dir").count(), 1);
    }

    #[test]
    fn an_existing_backup_is_never_written_over() {
        let dir = tempfile::tempdir().expect("tempdir");
        let to = Destination {
            dir: dir.path().to_path_buf(),
        };
        std::fs::write(dir.path().join("a.ragb"), b"kept").expect("write");
        let error = to
            .write("a.ragb", false, |_| unreachable!("not asked to write"))
            .unwrap_err();
        assert!(error.to_string().contains("exists already"), "{error}");
        assert_eq!(
            std::fs::read(dir.path().join("a.ragb")).expect("read"),
            b"kept"
        );
    }
}
