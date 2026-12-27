//! Making a backup (L14-T01): one moment of a library in use, every text
//! checked, encrypted for a key that is somewhere else.

mod common;

use std::io::Read;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use common::{Library, Place};
use rag_auth::policy::Role;
use rag_backup::container::{self, Kind};
use rag_backup::create::{self, Manifest};
use rag_backup::key::{self, BackupKey, RestoreKey};
use rag_backup::{BackupError, access};
use rag_store::StoreError;
use rag_store::copy::{check_copy, copy_library, read_copy};
use rag_store::rusqlite::Connection;

fn files(place: &Place) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(place.backups())
        .expect("folder")
        .map(|entry| entry.expect("entry").file_name().to_string_lossy().into())
        .collect();
    names.sort();
    names
}

fn manifest(place: &Place, path: &std::path::Path) -> Manifest {
    let mut plain = container::open(path, &place.key, Kind::Library).expect("open");
    let mut length = [0; 4];
    plain.read_exact(&mut length).expect("length");
    let mut json = vec![0; u32::from_le_bytes(length) as usize];
    plain.read_exact(&mut json).expect("manifest");
    serde_json::from_slice(&json).expect("json")
}

fn has(bytes: &[u8], text: &str) -> bool {
    bytes
        .windows(text.len())
        .any(|part| part == text.as_bytes())
}

#[test]
fn a_backup_holds_what_is_only_in_the_wal() {
    let place = Place::new();
    let root = place.root("hub");
    let library = Library::open(&root);
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let project = library.project(&operator, "P", &admin);
    // Keep the log from being folded back into the database file.
    let reader = Connection::open(root.db_file()).expect("reader");
    reader
        .execute_batch("BEGIN; SELECT count(*) FROM documents;")
        .expect("pin");
    library.published(
        &admin,
        &project,
        "rules/hold.md",
        "# Giữ hàng\n\nGiữ 48 giờ.\n",
    );

    // What copying the file alone would have given.
    let naive = place.dir.path().join("naive.sqlite3");
    std::fs::copy(root.db_file(), &naive).expect("copy");
    let lost = Connection::open(&naive)
        .and_then(|conn| conn.query_row("SELECT count(*) FROM documents", [], |row| row.get(0)))
        .unwrap_or(0i64);
    assert_eq!(lost, 0, "the test needs the document to be in the log only");

    let copy = place.dir.path().join("copy.sqlite3");
    copy_library(&root, &copy, |_, _| Ok(())).expect("copy");
    check_copy(&copy).expect("sound");
    let found = read_copy(&copy, |conn| {
        Ok(conn.query_row("SELECT count(*) FROM documents", [], |row| {
            row.get::<_, i64>(0)
        })?)
    })
    .expect("read");
    assert_eq!(found, 1);
    assert!(!copy.with_extension("sqlite3-wal").exists());
}

/// Between two steps of the copy the library changes, is cleaned up and
/// keeps answering. The copy is the moment it began.
#[test]
fn the_copy_is_one_moment_while_people_go_on_working() {
    let place = Place::new();
    let root = place.root("hub");
    let library = Library::open(&root);
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let project = library.project(&operator, "P", &admin);
    let rule = library.published(
        &admin,
        &project,
        "rules/hold.md",
        "# Giữ hàng\n\nGiữ 24 giờ.\n",
    );
    // Enough pages for several steps.
    for n in 0..24 {
        let text = format!(
            "# Ghi chú {n}\n\n{}",
            format!("dòng {n} abc\n").repeat(40_000)
        );
        library.draft(&admin, &project, &format!("notes/{n}.md"), &text);
    }
    let before = library.count("SELECT count(*) FROM audit");
    let snapshot = library.snapshot(&project);

    let copy = place.dir.path().join("copy.sqlite3");
    let mut left_at_change = 0;
    copy_library(&root, &copy, |done, all| {
        if left_at_change == 0 {
            left_at_change = all - done;
            let draft = library.edit(&admin, &project, &rule, "# Giữ hàng\n\nGiữ 48 giờ.\n");
            library.publish(&admin, &project, &draft);
            // The clean-up removes index rows the copy has yet to read.
            library
                .store
                .write(|tx| Ok(rag_index_cleanup(tx)?))
                .expect("clean-up");
        }
        Ok(())
    })
    .expect("copy");
    assert!(left_at_change > 0, "the change did not fall in between");
    assert_eq!(
        library.served(&project, &rule).as_deref(),
        Some("# Giữ hàng\n\nGiữ 48 giờ.\n")
    );
    assert!(library.count("SELECT count(*) FROM audit") > before);

    check_copy(&copy).expect("sound");
    let (audits, active, text) = read_copy(&copy, |conn| {
        Ok((
            conn.query_row("SELECT count(*) FROM audit", [], |row| row.get::<_, i64>(0))?,
            conn.query_row("SELECT active_snapshot_id FROM projects", [], |row| {
                row.get::<_, Option<String>>(0)
            })?,
            conn.query_row(
                "SELECT c.source_text FROM projects p
                 JOIN snapshot_entries e ON e.snapshot_id = p.active_snapshot_id
                 JOIN chunks c ON c.chunk_set_id = e.chunk_set_id",
                [],
                |row| row.get::<_, String>(0),
            )?,
        ))
    })
    .expect("read");
    // A copy stopped half way says why; the caller throws it away.
    let stopped = copy_library(&root, &place.dir.path().join("half.sqlite3"), |_, _| {
        Err(StoreError::Io(std::io::ErrorKind::StorageFull.into()))
    });
    assert!(BackupError::from(stopped.unwrap_err()).is_full());
    assert_eq!(audits, before);
    assert_eq!(active, snapshot);
    assert!(text.contains("24 giờ"), "{text}");
}

/// Everything old goes: what the clean-up does a day later.
fn rag_index_cleanup(
    tx: &rag_store::rusqlite::Transaction<'_>,
) -> rag_store::rusqlite::Result<usize> {
    tx.execute(
        "DELETE FROM snapshot_entries WHERE snapshot_id NOT IN
             (SELECT active_snapshot_id FROM projects WHERE active_snapshot_id IS NOT NULL)",
        [],
    )?;
    tx.execute("UPDATE jobs SET chunk_set_id = NULL", [])?;
    let gone = tx.execute(
        "DELETE FROM chunk_sets WHERE id NOT IN (SELECT chunk_set_id FROM snapshot_entries)",
        [],
    )?;
    assert!(gone > 0);
    Ok(gone)
}

/// A writes and publishes without a pause while backups are made. In every
/// backup each published document has exactly the text its number says, and
/// what is served is the head: no backup caught half a publication.
#[test]
fn backups_made_while_a_publishes_are_whole() {
    let place = Place::new();
    let root = place.root("hub");
    let library = Library::open(&root);
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let project = library.project(&operator, "P", &admin);
    let text = |n: u64| format!("# Phiên bản\n\nBản thứ {n}.\n");
    let document = library.published(&admin, &project, "rules/n.md", &text(0));

    let stop = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicU64::new(0));
    let mut cuts = Vec::new();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut n = 0;
            while !stop.load(Ordering::Acquire) {
                n += 1;
                let draft = library.edit(&admin, &project, &document, &text(n));
                library.publish(&admin, &project, &draft);
                done.store(n, Ordering::Release);
            }
        });
        for _ in 0..4 {
            let from = done.load(Ordering::Acquire);
            let (path, report) =
                create::create(&root, place.key.backup_key(), &place.backups()).expect("backup");
            let to = done.load(Ordering::Acquire);
            cuts.push((path, report, from, to));
        }
        stop.store(true, Ordering::Release);
    });
    assert!(
        cuts.iter().any(|(_, _, from, to)| to > from),
        "nothing was published meanwhile"
    );

    for (n, (path, report, from, _)) in cuts.iter().enumerate() {
        let restored = place.root(&format!("restored-{n}"));
        rag_backup::restore::apply(
            path,
            &place.key,
            &restored,
            rag_backup::restore::AccessFrom::Nothing,
        )
        .expect("restore");
        let copy = Library::open(&restored);
        let versions = copy.count("SELECT count(*) FROM revisions") as u64;
        assert!(
            versions > *from,
            "{versions} versions, {from} were published before"
        );
        assert_eq!(copy.served(&project, &document), Some(text(versions - 1)));
        assert_eq!(report.counts.revisions as u64, versions);
        assert_eq!(
            copy.count(
                "SELECT count(*) FROM documents d JOIN projects p ON p.id = d.project_id
                 JOIN snapshot_entries e ON e.snapshot_id = p.active_snapshot_id
                      AND e.document_id = d.id AND e.revision_id = d.head_revision_id"
            ),
            1
        );
        copy.stop();
    }
}

#[test]
fn the_report_counts_and_names_nothing() {
    let place = Place::new();
    let library = Library::open(&place.root("hub"));
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let project = library.project(&operator, "Dự án bí mật", &admin);
    library.published(
        &admin,
        &project,
        "rules/hold.md",
        "# Giữ hàng\n\nGiữ 24 giờ.\n",
    );
    library.draft(
        &admin,
        &project,
        "rules/next.md",
        "# Nháp\n\nChưa công bố.\n",
    );

    let (path, report) =
        create::create(&library.root, place.key.backup_key(), &place.backups()).expect("backup");
    assert_eq!(
        files(&place),
        [report.file.clone(), format!("{}.json", report.file)]
    );
    assert_eq!((report.blobs_checked, report.blobs_referenced), (2, 2));
    assert_eq!((report.counts.documents, report.counts.drafts), (2, 2));
    assert_eq!(report.key_id, place.key.backup_key().id());
    let on_disk = container::measure(&path).expect("measure");
    assert_eq!(
        (on_disk.bytes, on_disk.sha256),
        (report.bytes, report.sha256.clone())
    );

    let beside =
        std::fs::read(place.backups().join(format!("{}.json", report.file))).expect("json");
    let sealed = std::fs::read(&path).expect("backup");
    for text in [
        "Giữ 24 giờ",
        "rules/hold.md",
        "admin-p",
        "Dự án bí mật",
        "SQLite format",
        "argon2",
    ] {
        assert!(!has(&beside, text), "{text} in the report");
        assert!(!has(&sealed, text), "{text} readable in the backup");
    }

    let manifest = manifest(&place, &path);
    assert_eq!(manifest.id, report.id);
    assert_eq!(manifest.blobs.count, 2);
    assert_eq!(manifest.schema_version, rag_store::latest_version());
    // Nothing readable is left in the data root.
    assert!(!library.root.path().join("backup-work").exists());
}

#[test]
fn a_damaged_text_stops_the_backup() {
    let place = Place::new();
    let root = place.root("hub");
    let library = Library::open(&root);
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let project = library.project(&operator, "P", &admin);
    library.published(
        &admin,
        &project,
        "rules/hold.md",
        "# Giữ hàng\n\nGiữ 24 giờ.\n",
    );
    library.write(|tx| {
        tx.execute_batch("DROP TRIGGER blobs_immutable; UPDATE blobs SET content = zeroblob(size);")
    });
    let error = create::create(&root, place.key.backup_key(), &place.backups()).unwrap_err();
    assert!(matches!(error, BackupError::Damaged(_)), "{error}");
    assert!(files(&place).is_empty());
    assert!(!root.path().join("backup-work").exists());
}

#[test]
fn a_backup_needs_a_place_outside_and_runs_alone() {
    let place = Place::new();
    let root = place.root("hub");
    let library = Library::open(&root);
    let key = place.key.backup_key();

    let inside = root.path().join("backups");
    std::fs::create_dir(&inside).expect("folder");
    for to in [inside.as_path(), root.path()] {
        let error = create::create(&root, key, to).unwrap_err();
        assert!(
            error.to_string().contains("must not lie in the data root"),
            "{error}"
        );
        assert!(access::export(&root, key, to).is_err());
    }
    assert!(create::create(&root, key, &place.dir.path().join("missing")).is_err());
    assert!(create::create(&place.root("no-hub"), key, &place.backups()).is_err());

    // What a killed backup left is cleared; a running one is respected.
    let work = root.path().join("backup-work");
    std::fs::create_dir(&work).expect("folder");
    std::fs::write(work.join("library.sqlite3"), b"left over").expect("file");
    create::create(&root, key, &place.backups()).expect("backup");
    assert!(!work.exists());
    let running = std::fs::File::open(root.path().join("backup.lock")).expect("lock file");
    running.try_lock().expect("lock");
    let error = create::create(&root, key, &place.backups()).unwrap_err();
    assert!(error.to_string().contains("another backup"), "{error}");
    drop(library);
}

#[test]
fn a_stopped_library_can_be_backed_up_too() {
    let place = Place::new();
    let root = place.root("hub");
    let library = Library::open(&root);
    library.operator();
    library.stop();
    assert!(!root.db_file().with_extension("sqlite3-wal").exists());
    let (_, report) =
        create::create(&root, place.key.backup_key(), &place.backups()).expect("backup");
    assert_eq!(report.counts.accounts, 1);
}

// ------------------------------------------------------------------ keys ----

#[test]
fn the_key_on_the_hub_cannot_read_backups() {
    let place = Place::new();
    let (backup, restore) = (
        place.dir.path().join("b.key"),
        place.dir.path().join("r.key"),
    );
    place.key.backup_key().save(&backup).expect("save");
    place.key.save(&restore).expect("save");
    assert_eq!(
        BackupKey::load(&backup).expect("load").id(),
        place.key.backup_key().id()
    );
    assert_eq!(
        RestoreKey::load(&restore).expect("load").backup_key().id(),
        place.key.backup_key().id()
    );
    // Each only does its own work, and no file is ever replaced.
    let error = RestoreKey::load(&backup).unwrap_err();
    assert!(
        error.to_string().contains("needs the restore key"),
        "{error}"
    );
    let error = BackupKey::load(&restore).unwrap_err();
    assert!(
        error.to_string().contains("must not lie on this machine"),
        "{error}"
    );
    assert!(place.key.save(&restore).is_err());
    assert!(place.key.backup_key().save(&backup).is_err());

    let private = std::fs::read_to_string(&restore).expect("text");
    let private = private
        .lines()
        .nth(1)
        .and_then(|l| l.split(' ').nth(1))
        .expect("private");
    assert!(
        !std::fs::read_to_string(&backup)
            .expect("text")
            .contains(private)
    );
    assert!(!format!("{:?}", place.key).contains(private));

    // Halves of two pairs are not a key.
    let other = key::generate().expect("keys");
    let other_path = place.dir.path().join("o.key");
    other.save(&other_path).expect("save");
    let mixed: Vec<String> = std::fs::read_to_string(&other_path)
        .expect("text")
        .lines()
        .map(|line| match line.strip_prefix("private ") {
            Some(_) => format!("private {private}"),
            None => line.to_owned(),
        })
        .collect();
    std::fs::write(&other_path, mixed.join("\n")).expect("write");
    let error = RestoreKey::load(&other_path).unwrap_err();
    assert!(error.to_string().contains("damaged"), "{error}");
}

fn seal(key: &BackupKey, text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    container::seal(&mut out, key, Kind::Library, "id", "now", &mut &text[..]).expect("seal");
    out
}

fn open(place: &Place, key: &RestoreKey, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let path = place.dir.path().join("file");
    std::fs::write(&path, bytes).expect("write");
    let mut plain = container::open(&path, key, Kind::Library).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    plain.read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

#[test]
fn a_container_gives_back_every_length() {
    let place = Place::new();
    const FRAME: usize = 1024 * 1024;
    for length in [0, 1, FRAME - 1, FRAME, FRAME + 1, 2 * FRAME, 2 * FRAME + 7] {
        let text: Vec<u8> = (0..length).map(|n| (n % 251) as u8).collect();
        let sealed = seal(place.key.backup_key(), &text);
        assert!(
            open(&place, &place.key, &sealed) == Ok(text),
            "{length} bytes"
        );
    }
}

#[test]
fn a_changed_or_foreign_container_is_refused() {
    let place = Place::new();
    let text = vec![7; 3 * 1024 * 1024];
    let sealed = seal(place.key.backup_key(), &text);
    for at in [0, 9, 40, 2_000_000, sealed.len() - 1] {
        let mut changed = sealed.clone();
        changed[at] ^= 1;
        assert!(open(&place, &place.key, &changed).is_err(), "byte {at}");
    }
    for keep in [0, 5, 32, 1000, 2_000_000, sealed.len() - 1] {
        assert!(
            open(&place, &place.key, &sealed[..keep]).is_err(),
            "{keep} bytes"
        );
    }
    let mut longer = sealed.clone();
    longer.push(0);
    assert!(open(&place, &place.key, &longer).is_err());

    // Another pair; and one that knows the public key but not the mark, as
    // somebody would who planted a backup.
    let other = key::generate().expect("keys");
    assert!(open(&place, &other, &sealed).is_err());
    let path = place.dir.path().join("planted.key");
    place.key.backup_key().save(&path).expect("save");
    let planted = std::fs::read_to_string(&path).expect("text");
    let mark = planted.lines().nth(2).expect("mark").to_owned();
    std::fs::write(
        &path,
        planted.replace(&mark, &format!("mark {}", "ab".repeat(32))),
    )
    .expect("write");
    let planted = seal(&BackupKey::load(&path).expect("load"), &text);
    let error = open(&place, &place.key, &planted).unwrap_err();
    assert!(error.contains("made with another key"), "{error}");
}

#[test]
fn a_file_of_the_other_kind_is_refused() {
    let place = Place::new();
    let library = Library::open(&place.root("hub"));
    let (path, _) =
        access::export(&library.root, place.key.backup_key(), &place.backups()).expect("export");
    let error = container::open(&path, &place.key, Kind::Library).unwrap_err();
    assert!(error.to_string().contains("not a library"), "{error}");
    let (path, _) =
        create::create(&library.root, place.key.backup_key(), &place.backups()).expect("backup");
    assert!(access::load(&path, &place.key).is_err());
}

// ---------------------------------------------------------- access rights ----

#[test]
fn the_access_file_is_the_newest_state_and_replaces_the_last() {
    let place = Place::new();
    let library = Library::open(&place.root("hub"));
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let bob = library.user(&operator, "reader-b");
    let project = library.project(&operator, "P", &admin);
    library.add(&admin, &project, &bob, Role::Reader);
    let key = place.key.backup_key();
    let (path, first) = access::export(&library.root, key, &place.backups()).expect("export");
    library.remove(&admin, &project, &bob);
    let (again, second) = access::export(&library.root, key, &place.backups()).expect("export");
    assert_eq!(path, again);
    assert_eq!(files(&place), [access::FILE_NAME]);
    let state = access::load(&path, &place.key).expect("load");
    assert_eq!(state, second);
    assert_eq!((first.memberships.len(), state.memberships.len()), (2, 1));
    assert!(state.audit_seq > first.audit_seq);
    assert!(!has(&std::fs::read(&path).expect("file"), "reader-b"));
    let phc: String = library.read(|conn| {
        conn.query_row("SELECT password_hash FROM users LIMIT 1", [], |row| {
            row.get(0)
        })
    });
    assert!(!serde_json::to_string(&state).expect("json").contains(&phc));
}
