//! Restoring (L14-T02, LAN13): documents, sources, drafts and versions come
//! back; rights that were taken away after the backup do not.

mod common;

use std::path::PathBuf;

use common::{Library, OTHER_PASSWORD, PASSWORD, Place, data_root};
use rag_auth::Principal;
use rag_auth::policy::Role;
use rag_backup::container::{self, Kind};
use rag_backup::create::{self, Counts, Manifest};
use rag_backup::restore::{self, AccessFrom, Approval, Report, apply};
use rag_backup::{BackupError, access};
use rag_core::data_root::DataRoot;

const OLD: &str = "# Giữ hàng\n\nGiữ 24 giờ.\n";
const NEW: &str = "# Giữ hàng\n\nGiữ 48 giờ.\n";

/// A library whose backup is older than several changes of rights.
struct Story {
    place: Place,
    library: Library,
    backup: PathBuf,
    operator: Principal,
    admin: Principal,
    /// Removed from the project after the backup.
    removed: Principal,
    /// Account disabled after the backup.
    disabled: Principal,
    /// Editor at the time of the backup, reader afterwards.
    lowered: Principal,
    /// Changed the password after the backup.
    changed: Principal,
    /// Nothing happened to this one.
    kept: Principal,
    project: String,
    /// Withdrawn after the backup.
    withdrawn: String,
    /// Published again after the backup.
    rule: String,
    /// Open draft of the document of the same name.
    draft: String,
    session: String,
    device: String,
}

impl Story {
    fn tell() -> Self {
        let place = Place::new();
        let library = Library::open(&place.root("hub"));
        let operator = library.operator();
        let people = [
            "admin-p", "removed", "disabled", "lowered", "changed", "kept",
        ]
        .map(|login| library.user(&operator, login));
        let [admin, removed, disabled, lowered, changed, kept] = people;
        let project = library.project(&operator, "P", &admin);
        for who in [&removed, &disabled, &changed, &kept] {
            library.add(&admin, &project, who, Role::Reader);
        }
        library.add(&admin, &project, &lowered, Role::Editor);
        let rule = library.published(&admin, &project, "rules/hold.md", OLD);
        let withdrawn = library.published(&admin, &project, "rules/gone.md", "# Cũ\n\nBỏ.\n");
        let (_, draft) = library.draft(
            &lowered,
            &project,
            "rules/next.md",
            "# Nháp\n\nĐang viết.\n",
        );
        let session = library.session(&kept);
        let device = library.device(&kept, &project);
        assert!(library.session_works(&session) && library.device_works(&device));

        let (backup, _) = create::create(&library.root, place.key.backup_key(), &place.backups())
            .expect("backup");

        library.remove(&admin, &project, &removed);
        library.disable(&operator, &disabled);
        library.set_role(&admin, &project, &lowered, Role::Reader);
        library.change_password(&changed);
        library.withdraw(&admin, &project, &withdrawn);
        let edit = library.edit(&admin, &project, &rule, NEW);
        library.publish(&admin, &project, &edit);
        library.published(
            &admin,
            &project,
            "rules/late.md",
            "# Mới\n\nSau bản sao lưu.\n",
        );
        let late = library.user(&operator, "late");
        library.add(&admin, &project, &late, Role::Reader);
        Self {
            place,
            library,
            backup,
            operator,
            admin,
            removed,
            disabled,
            lowered,
            changed,
            kept,
            project,
            withdrawn,
            rule,
            draft,
            session,
            device,
        }
    }

    fn export(&self) -> PathBuf {
        access::export(
            &self.library.root,
            self.place.key.backup_key(),
            &self.place.backups(),
        )
        .expect("export")
        .0
    }

    /// What every restore has in common.
    fn check_library(&self, restored: &Library, live: Option<&str>) {
        assert_eq!(
            restored.served(&self.project, &self.rule).as_deref(),
            Some(OLD)
        );
        assert_eq!(restored.count("SELECT count(*) FROM revisions"), 2);
        let draft: String = restored.read(|conn| {
            conn.query_row(
                "SELECT CAST(b.content AS TEXT) FROM drafts d JOIN blobs b ON b.hash = d.blob_hash
                 WHERE d.id = ?1 AND d.state = 'open'",
                [&self.draft],
                |row| row.get(0),
            )
        });
        assert!(draft.contains("Đang viết"));
        assert!(!restored.session_works(&self.session));
        assert!(!restored.device_works(&self.device));
        for table in ["sessions", "tokens", "bindings"] {
            let live = restored.count(&format!(
                "SELECT count(*) FROM {table} WHERE revoked_at IS NULL"
            ));
            assert_eq!(live, 0, "{table}");
        }
        let new = restored.snapshot(&self.project);
        assert!(
            new.is_some() && new.as_deref() != live,
            "a snapshot no client has seen"
        );
        assert_eq!(
            restored.count("SELECT count(*) FROM snapshots WHERE state = 'active'"),
            1
        );
    }
}

fn kinds(changes: &[restore::Change]) -> Vec<(&str, &str)> {
    let mut found: Vec<_> = changes
        .iter()
        .map(|c| (c.kind.as_str(), c.what.as_str()))
        .collect();
    found.sort_unstable();
    found
}

#[test]
fn with_the_old_library_the_rights_both_agree_on_are_in_force_at_once() {
    let story = Story::tell();
    // Its Hub still runs: it could change a right at any moment.
    let root = story.place.root("restored");
    let from = AccessFrom::OldLibrary(&story.library.root);
    let error = apply(&story.backup, &story.place.key, &root, from).unwrap_err();
    assert!(error.to_string().contains("still in use"), "{error}");
    assert!(!root.db_dir().exists());

    let mut story = story;
    let old = story.library.root.clone();
    let live = story.library.snapshot(&story.project);
    let spare = Library::open(&story.place.root("spare"));
    std::mem::replace(&mut story.library, spare).stop();
    let report = apply(
        &story.backup,
        &story.place.key,
        &root,
        AccessFrom::OldLibrary(&old),
    )
    .expect("restore");

    let restored = Library::open(&root);
    story.check_library(&restored, live.as_deref());
    let project = story.project.as_str();
    assert_eq!(
        restored.role(&story.admin, project),
        Some(Role::ProjectAdmin)
    );
    assert_eq!(restored.role(&story.kept, project), Some(Role::Reader));
    assert_eq!(restored.role(&story.lowered, project), Some(Role::Reader));
    assert_eq!(restored.role(&story.removed, project), None);
    assert_eq!(restored.role(&story.disabled, project), None);
    assert!(restored.can_login("kept", PASSWORD));
    assert!(!restored.can_login("disabled", PASSWORD));
    // Neither the password from the backup nor the one that was lost.
    assert!(!restored.can_login("changed", PASSWORD));
    assert!(!restored.can_login("changed", OTHER_PASSWORD));
    assert_eq!(restored.served(project, &story.withdrawn), None);
    assert_eq!(
        restored.count("SELECT count(*) FROM documents WHERE state = 'withdrawn'"),
        1
    );

    assert_eq!(report.access_source, "library");
    assert_eq!(
        (report.waiting_accounts, report.waiting_memberships),
        (0, 0)
    );
    assert_eq!(
        kinds(&report.taken_away),
        [
            ("account_disabled", "disabled"),
            ("document_withdrawn", "rules/gone.md"),
            ("member_removed", "removed (reader)"),
            ("password_changed", "changed"),
            ("role_lowered", "lowered (editor → reader)"),
        ]
    );
    assert_eq!(
        kinds(&report.lost),
        [
            ("account_created", "late"),
            ("document_created", "rules/late.md"),
            ("member_added", "late (reader)"),
            ("newer_version", "rules/hold.md"),
        ]
    );
    assert!(report.audited_after_backup.is_some_and(|n| n >= 8));
    assert_eq!((report.ended.sessions, report.ended.devices), (1, 1));
    assert!(report.ended.tokens >= 2);
    // The old library is evidence: nothing in it changed.
    let old = Library::open(&old);
    assert_eq!(old.served(project, &story.rule).as_deref(), Some(NEW));
}

#[test]
fn with_an_access_file_nobody_gets_in_before_a_person_confirms() {
    let story = Story::tell();
    let file = story.export();
    let root = story.place.root("restored");
    let report = apply(
        &story.backup,
        &story.place.key,
        &root,
        AccessFrom::File(&file),
    )
    .expect("restore");
    assert_eq!(report.access_source, "access_file");
    assert_eq!(report.taken_away.len(), 5);
    // Without the removed member and the disabled account.
    assert_eq!(
        (report.waiting_accounts, report.waiting_memberships),
        (6, 5)
    );

    let project = story.project.as_str();
    let everyone = [
        &story.admin,
        &story.removed,
        &story.disabled,
        &story.lowered,
        &story.changed,
        &story.kept,
    ];
    let restored = Library::open(&root);
    story.check_library(&restored, story.library.snapshot(&story.project).as_deref());
    for who in everyone {
        assert!(!restored.may_read(who, project), "{}", who.login);
        assert!(!restored.can_login(&who.login, PASSWORD), "{}", who.login);
    }
    // The next backup keeps what waits.
    assert_eq!(
        restored.state().accounts.iter().filter(|a| a.held).count(),
        6
    );
    restored.stop();

    let waiting = restore::waiting_rights(&root).expect("waiting");
    assert_eq!(waiting.access_as_of, report.access_as_of);
    assert_eq!(waiting.projects.len(), 1);
    assert_eq!(
        (waiting.projects[0].documents, waiting.projects[0].withdrawn),
        (2, 1)
    );
    let members: Vec<&str> = waiting.projects[0]
        .members
        .iter()
        .map(|(who, _)| who.as_str())
        .collect();
    assert_eq!(
        members,
        ["admin-p", "changed", "disabled", "kept", "lowered"]
    );
    let known: Vec<&str> = waiting
        .accounts
        .iter()
        .filter(|a| a.2)
        .map(|a| a.0.as_str())
        .collect();
    assert_eq!(known, ["admin-p", "kept", "lowered", "operator", "removed"]);

    // First only the admin, who looks at the project; then everybody but one.
    let first = restore::approve(
        &root,
        &Approval {
            projects: vec![story.project.clone()],
            only: vec!["admin-p".into()],
            ..Approval::default()
        },
    )
    .expect("approve");
    assert_eq!(
        (first.accounts, first.memberships),
        (vec!["admin-p".to_owned()], 1)
    );
    let restored = Library::open(&root);
    assert_eq!(
        restored.role(&story.admin, project),
        Some(Role::ProjectAdmin)
    );
    assert!(restored.can_login("admin-p", PASSWORD));
    assert!(!restored.may_read(&story.kept, project));
    restored.stop();

    let rest = restore::approve(
        &root,
        &Approval {
            all: true,
            without: vec!["lowered".into()],
            ..Approval::default()
        },
    )
    .expect("approve");
    assert_eq!(rest.need_password, ["changed"]);
    assert_eq!((rest.refused, rest.still_waiting), (1, 0));
    let restored = Library::open(&root);
    assert_eq!(restored.role(&story.kept, project), Some(Role::Reader));
    assert!(restored.can_login("kept", PASSWORD));
    assert!(restored.can_login("operator", PASSWORD));
    for who in [&story.removed, &story.disabled, &story.lowered] {
        assert!(!restored.may_read(who, project), "{}", who.login);
    }
    assert!(!restored.can_login("disabled", PASSWORD));
    assert!(!restored.can_login("lowered", PASSWORD));
    assert!(!restored.can_login("changed", PASSWORD));
    restored.stop();
}

/// What the Story does not have: group members, single grants, channels,
/// restrictions, linked identities and operators.
#[test]
fn every_other_right_taken_away_later_is_taken_away_again() {
    let place = Place::new();
    let library = Library::open(&place.root("hub"));
    let operator = library.operator();
    let [admin, second, reader] =
        ["admin-p", "second", "reader"].map(|login| library.user(&operator, login));
    let project = library.project(&operator, "P", &admin);
    let [shared, open] = ["rules/shared.md", "rules/open.md"]
        .map(|path| library.published(&admin, &project, path, &format!("# {path}\n\nMột.\n")));
    let ids = (
        second.user_id.clone(),
        reader.user_id.clone(),
        project.clone(),
        shared.clone(),
    );
    library.write(move |tx| {
        let (second, reader, project, shared) = &ids;
        let now = "2026-12-27T00:00:00.000Z";
        tx.execute("UPDATE users SET hub_operator = 1 WHERE id = ?1", [second])?;
        tx.execute("INSERT INTO groups VALUES ('g1', 'Team', ?1)", [now])?;
        for user in [second, reader] {
            tx.execute(
                "INSERT INTO group_members VALUES ('g1', ?1, ?2)",
                [user, now],
            )?;
        }
        for (id, user) in [("grant-gone", second), ("grant-kept", reader)] {
            tx.execute(
                "INSERT INTO grants (id, project_id, document_id, user_id, permission, policy_rev, created_at)
                 VALUES (?1, ?2, ?3, ?4, 'read', 1, ?5)",
                [id, project, shared, user, now],
            )?;
        }
        tx.execute(
            "UPDATE projects SET cloud_channels = '[\"claude_cloud\",\"openai_cloud\"]'",
            [],
        )?;
        tx.execute(
            "UPDATE documents SET classification = 'cloud_allowed',
                    allowed_channels = '[\"claude_cloud\",\"openai_cloud\"]' WHERE id = ?1",
            [shared],
        )?;
        for (subject, user) in [("s-gone", second), ("s-kept", reader)] {
            tx.execute(
                "INSERT INTO oauth_identities VALUES ('https://id.example', ?1, ?2, ?2, ?3)",
                [subject, user, now],
            )?;
        }
        Ok(())
    });
    let (backup, _) =
        create::create(&library.root, place.key.backup_key(), &place.backups()).expect("backup");

    let (gone, hidden) = (second.user_id.clone(), open.clone());
    library.write(move |tx| {
        tx.execute("UPDATE users SET hub_operator = 0 WHERE id = ?1", [&gone])?;
        tx.execute("DELETE FROM group_members WHERE user_id = ?1", [&gone])?;
        tx.execute(
            "UPDATE grants SET revoked_at = '2026-12-27T01:00:00.000Z' WHERE id = 'grant-gone'",
            [],
        )?;
        tx.execute(
            "UPDATE projects SET cloud_channels = '[\"claude_cloud\"]'",
            [],
        )?;
        tx.execute(
            "UPDATE documents SET allowed_channels = '[\"openai_cloud\"]'
             WHERE classification = 'cloud_allowed'",
            [],
        )?;
        tx.execute(
            "UPDATE documents SET restricted = 1 WHERE id = ?1",
            [&hidden],
        )?;
        tx.execute("DELETE FROM oauth_identities WHERE subject = 's-gone'", [])
    });
    let file = access::export(&library.root, place.key.backup_key(), &place.backups())
        .expect("export")
        .0;
    let old = library.root.clone();
    library.stop();

    for (name, from) in [
        ("from-disk", AccessFrom::OldLibrary(&old)),
        ("from-file", AccessFrom::File(&file)),
    ] {
        let root = place.root(name);
        let report = apply(&backup, &place.key, &root, from).expect("restore");
        assert_eq!(
            kinds(&report.taken_away),
            [
                ("channel_closed", "openai_cloud"),
                ("document_restricted", "rules/open.md"),
                ("document_unshared", "rules/shared.md (claude_cloud)"),
                ("grant_revoked", "second (read)"),
                ("group_member_removed", "second · group g1"),
                ("identity_unlinked", "second"),
                ("operator_removed", "second"),
            ],
            "{name}"
        );
        assert_eq!(kinds(&report.lost), [], "{name}");
        let restored = Library::open(&root);
        let one = |sql: &str| -> String {
            restored.read(|conn| conn.query_row(sql, [], |row| row.get(0)))
        };
        assert_eq!(
            one("SELECT group_concat(id) FROM grants WHERE revoked_at IS NULL"),
            "grant-kept"
        );
        assert_eq!(
            one("SELECT cloud_channels FROM projects"),
            r#"["claude_cloud"]"#
        );
        assert_eq!(
            one("SELECT allowed_channels FROM documents WHERE path = 'rules/shared.md'"),
            r#"["openai_cloud"]"#
        );
        assert_eq!(
            one("SELECT group_concat(path) FROM documents WHERE restricted = 1"),
            "rules/open.md"
        );
        assert_eq!(
            one(
                "SELECT group_concat(u.login) FROM group_members m JOIN users u ON u.id = m.user_id"
            ),
            "reader"
        );
        assert_eq!(
            one("SELECT group_concat(subject) FROM oauth_identities"),
            "s-kept"
        );
        assert_eq!(
            one("SELECT group_concat(login) FROM users WHERE hub_operator = 1"),
            "operator"
        );
    }
}

/// The place that remembers revocations is gone as well (CS329Z, part 6,
/// point 4): nothing is certain, so nothing is allowed.
#[test]
fn with_nothing_to_compare_every_right_and_password_waits() {
    let story = Story::tell();
    let library = &story.library;
    library.write({
        let document = story.rule.clone();
        move |tx| {
            tx.execute(
                "UPDATE projects SET cloud_channels = '[\"claude_cloud\"]'",
                [],
            )?;
            tx.execute(
                "UPDATE documents SET classification = 'cloud_allowed',
                        allowed_channels = '[\"claude_cloud\"]' WHERE id = ?1",
                [document],
            )
        }
    });
    let (backup, _) = create::create(
        &library.root,
        story.place.key.backup_key(),
        &story.place.backups(),
    )
    .expect("backup");
    let root = story.place.root("restored");
    let report = apply(&backup, &story.place.key, &root, AccessFrom::Nothing).expect("restore");
    assert_eq!(
        (report.access_source.as_str(), &report.access_as_of),
        ("none", &None)
    );
    assert_eq!(
        kinds(&report.taken_away),
        [
            ("channel_closed", "claude_cloud"),
            ("document_unshared", "rules/hold.md")
        ]
    );
    assert!(report.lost.is_empty() && report.audited_after_backup.is_none());

    let restored = Library::open(&root);
    assert_eq!(restored.count("SELECT count(*) FROM memberships"), 0);
    assert_eq!(
        restored.count(
            "SELECT count(*) FROM users WHERE status = 'active' OR password_hash IS NOT NULL"
        ),
        0
    );
    assert_eq!(
        restored.count("SELECT count(*) FROM projects WHERE cloud_channels <> '[]'"),
        0
    );
    // An operator who enables an account on the Web does not bring its old
    // password or its projects back.
    restored.write(|tx| {
        tx.execute(
            "UPDATE users SET status = 'active' WHERE login = 'kept'",
            [],
        )
    });
    assert!(!restored.can_login("kept", PASSWORD));
    assert!(!restored.may_read(&story.kept, &story.project));
    restored.stop();

    let done = restore::approve(
        &root,
        &Approval {
            all: true,
            ..Approval::default()
        },
    )
    .expect("approve");
    assert_eq!(done.need_password.len(), done.accounts.len());
    let restored = Library::open(&root);
    assert!(restored.may_read(&story.kept, &story.project));
    assert!(!restored.can_login("kept", PASSWORD));
    restored.change_password(&story.kept);
    assert!(restored.can_login("kept", OTHER_PASSWORD));
    restored.stop();

    // Somebody who knows better may say so.
    let root = story.place.root("restored-2");
    apply(&backup, &story.place.key, &root, AccessFrom::Nothing).expect("restore");
    let done = restore::approve(
        &root,
        &Approval {
            all: true,
            keep_passwords: true,
            ..Approval::default()
        },
    )
    .expect("approve");
    assert!(done.need_password.is_empty());
    let restored = Library::open(&root);
    assert!(restored.can_login("kept", PASSWORD));
    assert!(
        !restored.can_login("disabled", PASSWORD),
        "disabled before this backup"
    );
}

/// A new password set at the console while an account waits is the one that
/// counts afterwards.
#[test]
fn a_password_set_while_waiting_stays() {
    let story = Story::tell();
    let root = story.place.root("restored");
    apply(&story.backup, &story.place.key, &root, AccessFrom::Nothing).expect("restore");
    let restored = Library::open(&root);
    restored.change_password(&story.kept);
    assert!(!restored.can_login("kept", OTHER_PASSWORD), "still waiting");
    restored.stop();
    let done = restore::approve(
        &root,
        &Approval {
            all: true,
            keep_passwords: true,
            ..Approval::default()
        },
    )
    .expect("approve");
    assert!(!done.need_password.contains(&"kept".to_owned()));
    let restored = Library::open(&root);
    assert!(restored.can_login("kept", OTHER_PASSWORD));
    assert!(!restored.can_login("kept", PASSWORD));
}

#[test]
fn a_mistyped_name_confirms_nothing() {
    let story = Story::tell();
    let root = story.place.root("restored");
    apply(&story.backup, &story.place.key, &root, AccessFrom::Nothing).expect("restore");
    let wrong = [
        Approval {
            all: true,
            without: vec!["remoevd".into()],
            ..Approval::default()
        },
        Approval {
            all: true,
            only: vec!["nobody".into()],
            ..Approval::default()
        },
        Approval {
            projects: vec!["no-project".into()],
            ..Approval::default()
        },
        Approval::default(),
        Approval {
            all: true,
            projects: vec![story.project.clone()],
            ..Approval::default()
        },
    ];
    for approval in wrong {
        let error = restore::approve(&root, &approval).unwrap_err();
        assert!(matches!(error, BackupError::Refused(_)), "{error}");
    }
    let restored = Library::open(&root);
    assert_eq!(restored.count("SELECT count(*) FROM memberships"), 0);
    let error = restore::approve(
        &root,
        &Approval {
            all: true,
            ..Approval::default()
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("stop it first"), "{error}");
}

/// A file from before the backup, from another library or from before an
/// earlier restore says nothing about this one.
#[test]
fn access_rights_that_do_not_follow_the_backup_are_refused() {
    let story = Story::tell();
    let key = &story.place.key;
    let early = story.export();
    let kept = early.with_file_name("early.ragb");
    std::fs::rename(&early, &kept).expect("rename");
    let (later, _) = create::create(
        &story.library.root,
        key.backup_key(),
        &story.place.backups(),
    )
    .expect("backup");
    let refuse = |backup: &PathBuf, file: &PathBuf, says: &str| {
        let root = story.place.root("restored");
        let error = apply(backup, key, &root, AccessFrom::File(file)).unwrap_err();
        assert!(error.to_string().contains(says), "{error}");
        assert!(!root.db_dir().exists() && !root.path().join("restore-work").exists());
    };
    refuse(&later, &kept, "older than the backup");

    let other = Library::open(&story.place.root("other"));
    let elsewhere = story.place.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).expect("folder");
    let (foreign, _) = access::export(&other.root, key.backup_key(), &elsewhere).expect("export");
    refuse(&story.backup, &foreign, "another library");

    let root = story.place.root("second");
    apply(&story.backup, key, &root, AccessFrom::Nothing).expect("restore");
    let second = Library::open(&root);
    let (after, _) = access::export(&second.root, key.backup_key(), &elsewhere).expect("export");
    refuse(&story.backup, &after, "restored between");
}

/// Publishing was accepted but not finished when the backup was made. The
/// restored library does not go on with it by itself.
#[test]
fn an_unfinished_publication_is_a_draft_again() {
    let place = Place::new();
    let library = Library::open(&place.root("hub"));
    let operator = library.operator();
    let admin = library.user(&operator, "admin-p");
    let project = library.project(&operator, "P", &admin);
    let rule = library.published(&admin, &project, "rules/hold.md", OLD);
    let edit = library.edit(&admin, &project, &rule, NEW);
    library.request(&admin, &project, &edit);
    let (backup, _) =
        create::create(&library.root, place.key.backup_key(), &place.backups()).expect("backup");
    let root = place.root("restored");
    let report = apply(&backup, &place.key, &root, AccessFrom::Nothing).expect("restore");
    assert_eq!(report.ended.jobs, 1);
    let restored = Library::open(&root);
    restored.work();
    assert_eq!(restored.served(&project, &rule).as_deref(), Some(OLD));
    assert_eq!(
        restored.count("SELECT count(*) FROM drafts WHERE state = 'open'"),
        1
    );
    assert_eq!(
        restored.count("SELECT count(*) FROM jobs WHERE state = 'cancelled' AND error_code = 'library_restored'"),
        1
    );
    restored.stop();
    // Its author can publish it.
    restore::approve(
        &root,
        &Approval {
            all: true,
            keep_passwords: true,
            ..Approval::default()
        },
    )
    .expect("approve");
    let restored = Library::open(&root);
    restored.publish(&admin, &project, &edit);
    assert_eq!(restored.served(&project, &rule).as_deref(), Some(NEW));
}

/// The Hub was killed: its last changes are only in the log beside the
/// database, and they include a revocation.
#[test]
fn a_killed_library_still_says_its_last_word() {
    let story = Story::tell();
    let old = data_root(&story.place.dir.path().join("killed"));
    std::fs::create_dir_all(old.db_dir()).expect("folder");
    let from = story.library.root.db_file();
    let wal = from.with_extension("sqlite3-wal");
    assert!(std::fs::metadata(&wal).expect("log").len() > 0);
    std::fs::copy(&from, old.db_file()).expect("copy");
    std::fs::copy(&wal, old.db_file().with_extension("sqlite3-wal")).expect("copy");
    let root = story.place.root("restored");
    let report = apply(
        &story.backup,
        &story.place.key,
        &root,
        AccessFrom::OldLibrary(&old),
    )
    .expect("restore");
    assert_eq!(report.taken_away.len(), 5);
    let restored = Library::open(&root);
    assert!(!restored.may_read(&story.removed, &story.project));
    assert!(restored.may_read(&story.kept, &story.project));
}

#[test]
fn a_damaged_old_library_is_not_a_source_of_rights() {
    let story = Story::tell();
    let old = data_root(&story.place.dir.path().join("damaged"));
    std::fs::create_dir_all(old.db_dir()).expect("folder");
    let copied = rag_store::copy::copy_library(&story.library.root, &old.db_file(), |_, _| Ok(()));
    copied.expect("copy");
    let mut bytes = std::fs::read(old.db_file()).expect("read");
    let from = bytes.len() / 3;
    bytes[from..from + 40_000].fill(0x5a);
    std::fs::write(old.db_file(), bytes).expect("write");
    let root = story.place.root("restored");
    let error = apply(
        &story.backup,
        &story.place.key,
        &root,
        AccessFrom::OldLibrary(&old),
    )
    .unwrap_err();
    assert!(matches!(error, BackupError::Store(_)), "{error}");
    assert!(!root.db_dir().exists());
}

#[test]
fn a_restore_never_replaces_a_library() {
    let story = Story::tell();
    let key = &story.place.key;
    let running = apply(&story.backup, key, &story.library.root, AccessFrom::Nothing).unwrap_err();
    assert!(running.to_string().contains("running"), "{running}");
    let root = story.place.root("restored");
    let first = apply(&story.backup, key, &root, AccessFrom::Nothing).expect("restore");
    let error = apply(&story.backup, key, &root, AccessFrom::Nothing).unwrap_err();
    assert!(
        error.to_string().contains("holds a library already"),
        "{error}"
    );
    let same = apply(&story.backup, key, &root, AccessFrom::OldLibrary(&root)).unwrap_err();
    assert!(same.to_string().contains("same folder"), "{same}");
    let report: Report = serde_json::from_slice(
        &std::fs::read(root.path().join(restore::REPORT_FILE)).expect("report"),
    )
    .expect("json");
    assert_eq!(report, first);
}

/// What a restore that was killed leaves is not a library: no Hub finds a
/// database there, and the next try starts over.
#[test]
fn a_restore_stopped_half_way_leaves_no_library() {
    let story = Story::tell();
    let root = story.place.root("restored");
    let work = root.path().join("restore-work");
    let staged = data_root(&work);
    std::fs::create_dir_all(staged.db_dir()).expect("folder");
    std::fs::copy(story.library.root.db_file(), staged.db_file()).expect("copy");
    assert!(!root.db_file().exists());
    apply(&story.backup, &story.place.key, &root, AccessFrom::Nothing).expect("restore");
    assert!(!work.exists());
}

/// Seals `manifest` and a database as `create` would.
fn forge(story: &Story, change: impl FnOnce(&mut Manifest, &mut Vec<u8>)) -> PathBuf {
    let copy = story.place.dir.path().join("forged.sqlite3");
    let _ = std::fs::remove_file(&copy);
    rag_store::copy::copy_library(&story.library.root, &copy, |_, _| Ok(())).expect("copy");
    let mut database = std::fs::read(&copy).expect("read");
    let mut manifest = {
        use std::io::Read;
        let mut plain =
            container::open(&story.backup, &story.place.key, Kind::Library).expect("open");
        let mut length = [0; 4];
        plain.read_exact(&mut length).expect("length");
        let mut json = vec![0; u32::from_le_bytes(length) as usize];
        plain.read_exact(&mut json).expect("json");
        let manifest: Manifest = serde_json::from_slice(&json).expect("manifest");
        manifest
    };
    change(&mut manifest, &mut database);
    let measured = story.place.dir.path().join("measured");
    std::fs::write(&measured, &database).expect("write");
    let measured = container::measure(&measured).expect("measure");
    manifest.database_bytes = measured.bytes;
    manifest.database_sha256 = measured.sha256;
    let json = serde_json::to_vec(&manifest).expect("json");
    let mut input = (json.len() as u32).to_le_bytes().to_vec();
    input.extend(json);
    input.extend(database);
    let path = story.place.dir.path().join("forged.ragb");
    let mut out = std::fs::File::create(&path).expect("create");
    container::seal(
        &mut out,
        story.place.key.backup_key(),
        Kind::Library,
        "forged",
        "now",
        &mut input.as_slice(),
    )
    .expect("seal");
    path
}

/// LAN13, "thử hạ phiên bản": this Hub is older than the one that made the
/// backup.
#[test]
fn a_backup_of_a_newer_hub_is_refused_before_anything_is_written() {
    let story = Story::tell();
    let path = forge(&story, |manifest, _| {
        manifest.schema_version = rag_store::latest_version() + 1;
        manifest.hub_version = "9.9.9".into();
    });
    let root = story.place.root("restored");
    let error = apply(&path, &story.place.key, &root, AccessFrom::Nothing).unwrap_err();
    assert!(error.to_string().contains("newer Hub (9.9.9"), "{error}");
    assert!(!root.db_dir().exists());
}

#[test]
fn a_library_that_is_not_the_one_in_the_manifest_is_refused() {
    let story = Story::tell();
    let restore =
        |path: PathBuf, root: &DataRoot| apply(&path, &story.place.key, root, AccessFrom::Nothing);
    let root = story.place.root("restored");
    let counts = forge(&story, |manifest, _| manifest.counts = Counts::default());
    assert!(matches!(
        restore(counts, &root),
        Err(BackupError::Container(_))
    ));
    let damaged = forge(&story, |_, database| {
        let from = database.len() / 2;
        database[from..from + 40_000].fill(0x5a);
    });
    assert!(restore(damaged, &root).is_err());
    let not_sqlite = forge(&story, |_, database| *database = vec![1; 100]);
    assert!(restore(not_sqlite, &root).is_err());
    assert!(!root.db_dir().exists() && !root.path().join("restore-work").exists());
}

/// A backup made while rights were still waiting, then restored with the
/// newest state: a decision taken in between counts.
#[test]
fn a_backup_of_a_waiting_library_follows_the_later_decision() {
    let story = Story::tell();
    let key = &story.place.key;
    let first = story.place.root("first");
    apply(
        &story.backup,
        key,
        &first,
        AccessFrom::File(&story.export()),
    )
    .expect("restore");
    let (backup, _) =
        create::create(&first, key.backup_key(), &story.place.backups()).expect("backup");
    restore::approve(
        &first,
        &Approval {
            all: true,
            without: vec!["lowered".into()],
            ..Approval::default()
        },
    )
    .expect("approve");
    let second = story.place.root("second");
    apply(&backup, key, &second, AccessFrom::OldLibrary(&first)).expect("restore");
    let restored = Library::open(&second);
    assert!(restored.may_read(&story.kept, &story.project));
    assert!(restored.can_login("kept", PASSWORD));
    assert!(!restored.may_read(&story.lowered, &story.project));
    assert!(!restored.can_login("lowered", PASSWORD));
    assert!(!restored.may_read(&story.removed, &story.project));
    assert_eq!(restored.count("SELECT count(*) FROM held_accounts"), 0);
    let _ = &story.operator;
}
