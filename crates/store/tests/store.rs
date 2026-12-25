use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rag_core::data_root::DataRoot;
use rag_store::rusqlite::{Connection, OptionalExtension, params};
use rag_store::{DataRootLock, MIGRATIONS, Migration, Store, StoreError, latest_version};

const NOW: &str = "2026-12-18T00:00:00Z";

fn data_root(dir: &Path) -> DataRoot {
    DataRoot::validate_system(&dir.join("hub")).expect("temp data root is local")
}

fn open(root: &DataRoot) -> (DataRootLock, Store) {
    let lock = DataRootLock::acquire(root).expect("lock");
    let store = Store::open(root, &lock).expect("open store");
    (lock, store)
}

fn table_names(store: &Store) -> Vec<String> {
    store
        .read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name FROM sqlite_schema WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )?;
            Ok(stmt
                .query_map([], |row| row.get(0))?
                .collect::<Result<Vec<String>, _>>()?)
        })
        .expect("tables")
}

fn seed_project(store: &Store) {
    store
        .write(|tx| {
            tx.execute(
                "INSERT INTO projects (id, name, created_at, updated_at) VALUES ('p1', 'P1', ?1, ?1)",
                [NOW],
            )?;
            tx.execute(
                "INSERT INTO users (id, login, display_name, created_at, updated_at) VALUES ('u1', 'editor-a', 'Editor A', ?1, ?1)",
                [NOW],
            )?;
            Ok(())
        })
        .expect("seed");
}

#[test]
fn fresh_store_creates_schema_in_wal_with_foreign_keys() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (_lock, store) = open(&root);

    assert_eq!(store.schema_version(), latest_version());
    assert!(latest_version() >= 1);
    let tables = table_names(&store);
    for expected in [
        "audit",
        "blobs",
        "bindings",
        "chunks",
        "chunks_fts",
        "documents",
        "drafts",
        "grants",
        "group_members",
        "groups",
        "jobs",
        "memberships",
        "outbox",
        "projects",
        "revisions",
        "schema_migrations",
        "sessions",
        "snapshots",
        "tokens",
        "users",
        "embedding_models",
        "rerankers",
        "embeddings",
        "chunk_embeddings",
    ] {
        assert!(
            tables.iter().any(|t| t == expected),
            "missing table {expected}"
        );
    }

    let mode: String = store
        .read(|conn| Ok(conn.query_row("PRAGMA journal_mode", [], |r| r.get(0))?))
        .expect("journal mode");
    assert_eq!(mode.to_ascii_lowercase(), "wal");
    store.integrity_check().expect("integrity ok");
    store.check_ready().expect("ready");
    assert!(root.db_file().is_file());
}

#[test]
fn reopening_does_not_reapply_migrations_and_keeps_data() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    {
        let (_lock, store) = open(&root);
        seed_project(&store);
        store.shutdown(Duration::from_secs(5)).expect("shutdown");
    }
    let (_lock, store) = open(&root);
    let (count, projects): (i64, i64) = store
        .read(|conn| {
            Ok((
                conn.query_row("SELECT COUNT(*) FROM schema_migrations", [], |r| r.get(0))?,
                conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?,
            ))
        })
        .expect("counts");
    assert_eq!(count, i64::try_from(MIGRATIONS.len()).expect("len"));
    assert_eq!(projects, 1, "data survives a restart");
    store.integrity_check().expect("integrity ok after restart");
}

#[test]
fn failed_migration_rolls_back_and_keeps_previous_version() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let lock = DataRootLock::acquire(&root).expect("lock");
    let broken = [
        MIGRATIONS[0],
        Migration {
            version: 2,
            name: "broken",
            sql: "CREATE TABLE half_done (id INTEGER); THIS IS NOT SQL;",
        },
    ];
    let error = Store::open_with(&root, &lock, &broken).expect_err("broken migration must fail");
    assert!(
        matches!(error, StoreError::MigrationFailed { version: 2, .. }),
        "{error:?}"
    );

    let conn = Connection::open(root.db_file()).expect("raw open");
    let version: i64 = conn
        .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
            r.get(0)
        })
        .expect("version");
    assert_eq!(version, 1, "version 2 must not be recorded");
    let half: Option<String> = conn
        .query_row(
            "SELECT name FROM sqlite_schema WHERE name = 'half_done'",
            [],
            |r| r.get(0),
        )
        .optional()
        .expect("query");
    assert_eq!(
        half, None,
        "partial DDL from the failed migration must be rolled back"
    );
    drop(conn);

    // After the bad migration is removed the store opens normally.
    let store = Store::open(&root, &lock).expect("open after fix");
    assert_eq!(store.schema_version(), latest_version());
}

#[test]
fn edited_applied_migration_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let lock = DataRootLock::acquire(&root).expect("lock");
    drop(Store::open(&root, &lock).expect("first open"));
    let edited = [Migration {
        version: 1,
        name: "core_schema",
        sql: "CREATE TABLE something_else (id INTEGER);",
    }];
    let error = Store::open_with(&root, &lock, &edited).expect_err("checksum must differ");
    assert!(
        matches!(error, StoreError::MigrationChecksumMismatch { version: 1 }),
        "{error:?}"
    );
}

#[test]
fn database_from_a_newer_build_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let lock = DataRootLock::acquire(&root).expect("lock");
    drop(Store::open(&root, &lock).expect("first open"));
    let conn = Connection::open(root.db_file()).expect("raw open");
    conn.execute(
        "INSERT INTO schema_migrations (version, name, checksum, applied_at) VALUES (?1, 'future', 'x', ?2)",
        params![latest_version() + 1, NOW],
    )
    .expect("insert future version");
    drop(conn);
    let error = Store::open(&root, &lock).expect_err("downgrade must fail");
    assert!(
        matches!(error, StoreError::DbNewerThanBinary { .. }),
        "{error:?}"
    );
}

#[test]
fn invalid_migration_list_is_refused() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let lock = DataRootLock::acquire(&root).expect("lock");
    let gap = [Migration {
        version: 2,
        name: "gap",
        sql: "SELECT 1;",
    }];
    let error = Store::open_with(&root, &lock, &gap).expect_err("gap must fail");
    assert!(
        matches!(error, StoreError::InvalidMigrationList(_)),
        "{error:?}"
    );
}

#[test]
fn second_lock_on_same_data_root_is_refused_until_released() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let first = DataRootLock::acquire(&root).expect("first lock");
    let second = DataRootLock::acquire(&root).expect_err("second lock must fail");
    assert!(matches!(second, StoreError::DataRootLocked), "{second:?}");
    drop(first);
    DataRootLock::acquire(&root).expect("lock is free after release");
}

#[test]
fn lock_for_another_data_root_cannot_open_the_store() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root_a = DataRoot::validate_system(&dir.path().join("a")).expect("a");
    let root_b = DataRoot::validate_system(&dir.path().join("b")).expect("b");
    let lock_a = DataRootLock::acquire(&root_a).expect("lock a");
    let error = Store::open(&root_b, &lock_a).expect_err("mismatch");
    assert!(matches!(error, StoreError::LockMismatch), "{error:?}");
    assert!(
        !root_b.db_file().exists(),
        "no database is created without the lock"
    );
}

#[test]
fn foreign_keys_and_immutability_are_enforced() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (_lock, store) = open(&root);
    seed_project(&store);

    let orphan = store.write(|tx| {
        tx.execute(
            "INSERT INTO documents (id, project_id, path, etag, created_at, updated_at) VALUES ('d1', 'missing', 'a.md', 'e1', ?1, ?1)",
            [NOW],
        )?;
        Ok(())
    });
    assert!(orphan.is_err(), "document without project must be refused");

    store
        .write(|tx| {
            tx.execute(
                "INSERT INTO blobs (hash, size, content, created_at) VALUES (?1, 3, x'616263', ?2)",
                params!["a".repeat(64), NOW],
            )?;
            tx.execute(
                "INSERT INTO documents (id, project_id, path, etag, created_at, updated_at) VALUES ('d1', 'p1', 'a.md', 'e1', ?1, ?1)",
                [NOW],
            )?;
            tx.execute(
                "INSERT INTO revisions (id, document_id, author_id, blob_hash, state, created_at) VALUES ('r1', 'd1', 'u1', ?1, 'published', ?2)",
                params!["a".repeat(64), NOW],
            )?;
            tx.execute(
                "INSERT INTO audit (at_utc, actor_kind, action, result) VALUES (?1, 'system', 'test', 'ok')",
                [NOW],
            )?;
            Ok(())
        })
        .expect("valid rows");

    let edit_revision = store.write(|tx| {
        tx.execute("UPDATE revisions SET blob_hash = 'x' WHERE id = 'r1'", [])?;
        Ok(())
    });
    assert!(
        edit_revision.is_err(),
        "published revision content is immutable"
    );
    store
        .write(|tx| {
            tx.execute(
                "UPDATE revisions SET state = 'superseded' WHERE id = 'r1'",
                [],
            )?;
            Ok(())
        })
        .expect("state may change");
    let edit_blob = store.write(|tx| {
        tx.execute("UPDATE blobs SET size = 4", [])?;
        Ok(())
    });
    assert!(edit_blob.is_err(), "blobs are immutable");
    let edit_audit = store.write(|tx| {
        tx.execute("UPDATE audit SET result = 'denied'", [])?;
        Ok(())
    });
    assert!(edit_audit.is_err(), "audit is append-only");
}

#[test]
fn failed_write_rolls_back_the_whole_transaction() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (_lock, store) = open(&root);
    let result: Result<(), StoreError> = store.write(|tx| {
        tx.execute(
            "INSERT INTO projects (id, name, created_at, updated_at) VALUES ('p9', 'P9', ?1, ?1)",
            [NOW],
        )?;
        tx.execute("INSERT INTO no_such_table VALUES (1)", [])?;
        Ok(())
    });
    assert!(result.is_err());
    let count: i64 = store
        .read(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM projects", [], |r| r.get(0))?))
        .expect("count");
    assert_eq!(
        count, 0,
        "first insert must be rolled back with the failed one"
    );
}

#[test]
fn fts5_index_follows_chunks_and_folds_diacritics() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (_lock, store) = open(&root);
    seed_project(&store);
    store
        .write(|tx| {
            tx.execute(
                "INSERT INTO blobs (hash, size, content, created_at) VALUES (?1, 1, x'61', ?2)",
                params!["b".repeat(64), NOW],
            )?;
            tx.execute(
                "INSERT INTO documents (id, project_id, path, etag, created_at, updated_at) VALUES ('d1', 'p1', 'kb/D1.md', 'e1', ?1, ?1)",
                [NOW],
            )?;
            tx.execute(
                "INSERT INTO revisions (id, document_id, author_id, blob_hash, state, created_at) VALUES ('r1', 'd1', 'u1', ?1, 'published', ?2)",
                params!["b".repeat(64), NOW],
            )?;
            // Schema 0003: chunk sets hold chunks; the indexer writes the
            // search keys with rowid = chunks.pk (L03, crates/index).
            tx.execute(
                "INSERT INTO chunk_sets (id, project_id, blob_hash, path, chunker, chunk_count, created_at)
                 VALUES ('cs1', 'p1', ?1, 'kb/D1.md', 'test', 1, ?2)",
                params!["b".repeat(64), NOW],
            )?;
            let text = "Đối soát nội bộ chạy lúc 22 giờ, mã PAY-409.";
            tx.execute(
                "INSERT INTO chunks (id, chunk_set_id, ordinal, line_start, line_end, byte_start, byte_end,
                                     orig_start, orig_end, heading, section_path, source_text, index_text,
                                     source_hash, input_hash, len_heading, len_body, len_codes)
                 VALUES ('c1', 'cs1', 0, 3, 3, 0, ?2, 0, ?2, 'Quy trình', 'Quy trình', ?1, ?1, 'h1', 'i1', 2, 11, 0)",
                params![text, text.len() as i64],
            )?;
            tx.execute(
                "INSERT INTO chunks_fts (rowid, heading, body, codes) VALUES (?1, 'Quy trình', ?2, '')",
                params![tx.last_insert_rowid(), text],
            )?;
            Ok(())
        })
        .expect("chunk");

    let find = |query: &'static str| -> Vec<String> {
        store
            .read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT c.id FROM chunks_fts JOIN chunks c ON c.pk = chunks_fts.rowid WHERE chunks_fts MATCH ?1",
                )?;
                Ok(stmt
                    .query_map([query], |row| row.get(0))?
                    .collect::<Result<Vec<String>, _>>()?)
            })
            .expect("fts query")
    };
    assert_eq!(find("soát"), ["c1"]);
    assert_eq!(
        find("soat"),
        ["c1"],
        "unicode61 remove_diacritics folds accents"
    );
    assert_eq!(find("\"noi bo\""), ["c1"]);
    assert_eq!(find("\"PAY-409\""), ["c1"]);
    assert!(find("ZZZ999").is_empty());

    store
        .write(|tx| {
            tx.execute("DELETE FROM chunks WHERE id = 'c1'", [])?;
            Ok(())
        })
        .expect("delete");
    assert!(find("soat").is_empty(), "delete trigger keeps FTS in sync");
    store.integrity_check().expect("integrity ok");
}

#[test]
fn concurrent_writes_are_serialized_by_the_single_writer() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (_lock, store) = open(&root);
    let store = Arc::new(store);
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let store = Arc::clone(&store);
            std::thread::spawn(move || {
                for j in 0..25 {
                    store
                        .write(move |tx| {
                            tx.execute(
                                "INSERT INTO audit (at_utc, actor_kind, action, result) VALUES (?1, 'system', ?2, 'ok')",
                                params![NOW, format!("w{i}-{j}")],
                            )?;
                            Ok(())
                        })
                        .expect("write");
                }
            })
        })
        .collect();
    for handle in handles {
        handle.join().expect("thread");
    }
    let count: i64 = store
        .read(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM audit", [], |r| r.get(0))?))
        .expect("count");
    assert_eq!(count, 200);
}

#[test]
fn shutdown_during_a_write_finishes_it_and_refuses_new_writes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (lock, store) = open(&root);
    let store = Arc::new(store);

    let writer = {
        let store = Arc::clone(&store);
        std::thread::spawn(move || {
            store.write(|tx| {
                for i in 0..50 {
                    tx.execute(
                        "INSERT INTO audit (at_utc, actor_kind, action, result) VALUES (?1, 'system', ?2, 'ok')",
                        params![NOW, format!("slow-{i}")],
                    )?;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(())
            })
        })
    };
    // Let the slow job start before stopping.
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(5) {
        let seen = store.read(|conn| {
            // Uncommitted rows are invisible; wait until the writer holds the lock.
            Ok(conn.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?)
        });
        if seen.is_ok() && started.elapsed() > Duration::from_millis(100) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    store
        .shutdown(Duration::from_secs(10))
        .expect("writer stops in time");
    writer
        .join()
        .expect("join")
        .expect("in-flight job committed");

    let refused = store.write(|_tx| Ok(()));
    assert!(
        matches!(refused, Err(StoreError::ShuttingDown)),
        "{refused:?}"
    );
    drop(store);
    drop(lock);

    // Restart: a single writer again, all 50 rows present, database intact.
    let (_lock, reopened) = open(&root);
    let count: i64 = reopened
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM audit WHERE action LIKE 'slow-%'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("count");
    assert_eq!(count, 50);
    reopened.integrity_check().expect("integrity ok");
}

#[test]
fn shutdown_is_idempotent_and_blocks_reads() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = data_root(dir.path());
    let (_lock, store) = open(&root);
    store.shutdown(Duration::from_secs(5)).expect("first");
    store.shutdown(Duration::from_secs(5)).expect("second");
    assert!(matches!(store.check_ready(), Err(StoreError::ShuttingDown)));
}
