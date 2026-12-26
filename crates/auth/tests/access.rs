//! L02-T02..T04: accounts, sessions, the permission matrix of PLAN 3.3,
//! revocation and audit, on a temporary store. No real accounts or data.

use std::path::Path;
use std::sync::OnceLock;

use rag_auth::accounts::{self, NewUser, Status};
use rag_auth::policy::{self, Action, Decision, Role};
use rag_auth::sessions::{self, NewSession};
use rag_auth::{AuthError, Principal, projects};
use rag_core::data_root::DataRoot;
use rag_store::rusqlite::{self, Connection, params};
use rag_store::{DataRootLock, Store, StoreError};

const PASSWORD: &str = "lab only passphrase 0001";
const NOW: &str = "2026-12-18T00:00:00Z";

/// One real Argon2id hash shared by fixture accounts.
fn fixture_phc() -> &'static str {
    static PHC: OnceLock<String> = OnceLock::new();
    PHC.get_or_init(|| rag_auth::password::hash(PASSWORD).expect("hash"))
}

struct Lab {
    _dir: tempfile::TempDir,
    _lock: DataRootLock,
    store: Store,
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = data_root(dir.path());
        let lock = DataRootLock::acquire(&root).expect("lock");
        let store = Store::open(&root, &lock).expect("store");
        Self {
            _dir: dir,
            _lock: lock,
            store,
        }
    }

    fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, rusqlite::Error> + Send + 'static,
    ) -> T {
        self.store
            .write(move |tx| f(tx).map_err(StoreError::from))
            .expect("write")
    }

    fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T, rusqlite::Error>) -> T {
        self.store
            .read(|conn| f(conn).map_err(StoreError::from))
            .expect("read")
    }

    fn operator(&self) -> Principal {
        let user = self
            .write(|tx| accounts::bootstrap_operator(tx, "operator", "Operator", fixture_phc()))
            .expect("bootstrap");
        principal(&user)
    }

    fn user(&self, operator: &Principal, login: &str) -> Principal {
        let operator = operator.clone();
        let login = login.to_owned();
        let user = self
            .write(move |tx| {
                accounts::create_user(
                    tx,
                    &operator,
                    &NewUser {
                        login: &login,
                        display_name: &login,
                        password_phc: fixture_phc(),
                        hub_operator: false,
                    },
                    None,
                )
            })
            .expect("create user");
        principal(&user)
    }

    fn login(&self, login: &str, password: &str) -> Result<(Principal, NewSession), AuthError> {
        let candidate = self.read(|conn| accounts::login_lookup(conn, login));
        let ok = candidate.verify(password);
        self.write(move |tx| accounts::login_finish(tx, &candidate, ok, Some("req-login")))
    }

    fn session(&self, token: &str) -> Option<sessions::ActiveSession> {
        self.read(|conn| sessions::validate(conn, token))
    }

    fn authorize(&self, who: &Principal, project: &str, action: Action<'_>) -> Decision {
        self.read(|conn| policy::authorize(conn, who, project, action))
    }

    fn policy_rev(&self, project: &str) -> i64 {
        self.read(|conn| projects::policy_rev(conn, project))
            .expect("project")
    }

    fn sql(&self, sql: &'static str, args: Vec<String>) {
        self.write(move |tx| {
            tx.execute(sql, rusqlite::params_from_iter(args.iter()))
                .map(|_| ())
        });
    }
}

fn data_root(dir: &Path) -> DataRoot {
    DataRoot::validate_system(&dir.join("hub")).expect("temp data root is local")
}

fn principal(user: &accounts::UserView) -> Principal {
    Principal {
        user_id: user.id.clone(),
        login: user.login.clone(),
        display_name: user.display_name.clone(),
        hub_operator: user.hub_operator,
    }
}

/// A project with an admin, an editor, a reader, an outsider; one open
/// document, one restricted document and two drafts.
struct Fixture {
    lab: Lab,
    op: Principal,
    admin: Principal,
    editor: Principal,
    reader: Principal,
    outsider: Principal,
    project: String,
}

fn fixture() -> Fixture {
    let lab = Lab::new();
    let op = lab.operator();
    let admin = lab.user(&op, "admin1");
    let editor = lab.user(&op, "editor1");
    let reader = lab.user(&op, "reader1");
    let outsider = lab.user(&op, "outsider1");
    let (op2, admin_id) = (op.clone(), admin.user_id.clone());
    let project = lab
        .write(move |tx| projects::create_project(tx, &op2, "Lab project", &admin_id, None))
        .expect("project")
        .id;
    for (who, role) in [(&editor, Role::Editor), (&reader, Role::Reader)] {
        let (admin, project, login) = (admin.clone(), project.clone(), who.login.clone());
        lab.write(move |tx| projects::add_member(tx, &admin, &project, &login, role, None))
            .expect("member");
    }
    let p = project.clone();
    let (admin_id, editor_id) = (admin.user_id.clone(), editor.user_id.clone());
    lab.write(move |tx| {
        tx.execute(
            "INSERT INTO blobs (hash, size, content, created_at) VALUES (?1, 1, x'41', ?2)",
            params!["a".repeat(64), NOW],
        )?;
        for (id, restricted) in [("doc-open", 0), ("doc-restricted", 1)] {
            tx.execute(
                "INSERT INTO documents (id, project_id, path, etag, restricted, created_at, updated_at)
                 VALUES (?1, ?2, ?1, 'e1', ?3, ?4, ?4)",
                params![id, p, restricted, NOW],
            )?;
        }
        for (id, doc, author) in [("draft-editor", "doc-open", &editor_id), ("draft-admin", "doc-open", &admin_id)] {
            tx.execute(
                "INSERT INTO drafts (id, document_id, author_id, blob_hash, etag, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, 'e1', ?5, ?5)",
                params![id, doc, author, "a".repeat(64), NOW],
            )?;
        }
        Ok(())
    });
    Fixture {
        lab,
        op,
        admin,
        editor,
        reader,
        outsider,
        project,
    }
}

fn short(decision: Decision) -> &'static str {
    match decision {
        Decision::Allow { .. } => "allow",
        Decision::NotFound => "404",
        Decision::Forbidden => "403",
        Decision::Unauthenticated => "401",
    }
}

// ---------------------------------------------------------------- T02 ----

#[test]
fn first_operator_logs_in_and_session_resolves_to_the_account() {
    let lab = Lab::new();
    let op = lab.operator();
    assert!(op.hub_operator);
    let (who, session) = lab
        .login("OPERATOR", PASSWORD)
        .expect("login is case-insensitive on the login");
    assert_eq!(who.user_id, op.user_id);
    let active = lab.session(&session.token.plain).expect("valid session");
    assert_eq!(active.principal, op);
    assert!(active.csrf_matches(&session.csrf.plain));
    assert!(
        !active.csrf_matches(&session.token.plain),
        "session token is not a CSRF token"
    );
    let stored: Vec<u8> =
        lab.read(|c| c.query_row("SELECT token_hash FROM sessions", [], |r| r.get(0)));
    assert_eq!(
        stored,
        session.token.verifier.to_vec(),
        "only the hash is stored"
    );
}

#[test]
fn wrong_passwords_lock_the_account_with_the_same_answer_as_unknown_logins() {
    let lab = Lab::new();
    let op = lab.operator();
    let _alice = lab.user(&op, "alice");
    assert_eq!(
        lab.login("nobody", PASSWORD).unwrap_err(),
        AuthError::InvalidCredentials
    );
    assert_eq!(
        lab.login("bad login!", PASSWORD).unwrap_err(),
        AuthError::InvalidCredentials
    );
    for _ in 0..accounts::MAX_FAILED_LOGINS {
        assert_eq!(
            lab.login("alice", "wrong passphrase 12345").unwrap_err(),
            AuthError::InvalidCredentials
        );
    }
    assert_eq!(
        lab.login("alice", PASSWORD).unwrap_err(),
        AuthError::InvalidCredentials,
        "locked account rejects even the right password, with the generic answer"
    );
    let locked: i64 = lab.read(|c| {
        c.query_row(
            "SELECT count(*) FROM audit WHERE action = 'auth.login' AND reason = 'account_locked'",
            [],
            |r| r.get(0),
        )
    });
    assert_eq!(locked, 1);
    lab.sql(
        "UPDATE users SET locked_until = '2000-01-01T00:00:00.000Z' WHERE login = ?1",
        vec!["alice".into()],
    );
    assert!(lab.login("alice", PASSWORD).is_ok(), "lock expires");
}

#[test]
fn two_users_log_in_and_out_independently() {
    let lab = Lab::new();
    let op = lab.operator();
    lab.user(&op, "usera");
    lab.user(&op, "userb");
    let (_, a) = lab.login("usera", PASSWORD).expect("A");
    let (_, b) = lab.login("userb", PASSWORD).expect("B");
    let a_id = lab.session(&a.token.plain).expect("A valid").session_id;
    assert!(lab.write(move |tx| sessions::revoke(tx, &a_id)));
    assert!(lab.session(&a.token.plain).is_none(), "A logged out");
    assert!(lab.session(&b.token.plain).is_some(), "B unaffected");
    assert!(lab.session("not-a-token").is_none());
    assert!(lab.session(&"0".repeat(64)).is_none());
}

#[test]
fn disabling_an_account_ends_its_sessions_and_raises_policy_rev() {
    let f = fixture();
    let (_, session) = f.lab.login("reader1", PASSWORD).expect("login");
    let before = f.lab.policy_rev(&f.project);
    let (op, reader_id) = (f.op.clone(), f.reader.user_id.clone());
    f.lab
        .write(move |tx| accounts::set_status(tx, &op, &reader_id, Status::Disabled, None))
        .expect("disable");
    assert!(
        f.lab.session(&session.token.plain).is_none(),
        "existing session blocked"
    );
    assert!(f.lab.policy_rev(&f.project) > before);
    assert_eq!(
        short(f.lab.authorize(&f.reader, &f.project, Action::ViewProject)),
        "401"
    );
    assert_eq!(
        f.lab.login("reader1", PASSWORD).unwrap_err(),
        AuthError::InvalidCredentials
    );

    let op = f.op.clone();
    let op_id = op.user_id.clone();
    let denied = f
        .lab
        .write(move |tx| accounts::set_status(tx, &op, &op_id, Status::Disabled, None));
    assert_eq!(denied.unwrap_err(), AuthError::Forbidden("self_change"));
    let admin = f.admin.clone();
    let target = f.editor.user_id.clone();
    let denied = f
        .lab
        .write(move |tx| accounts::set_status(tx, &admin, &target, Status::Disabled, None));
    assert_eq!(
        denied.unwrap_err(),
        AuthError::Forbidden("operator_required")
    );
}

#[test]
fn sessions_end_after_idle_timeout_and_absolute_deadline() {
    let lab = Lab::new();
    lab.operator();
    let (_, idle) = lab.login("operator", PASSWORD).expect("login");
    let (_, old) = lab.login("operator", PASSWORD).expect("login");
    let (_, fresh) = lab.login("operator", PASSWORD).expect("login");
    let ids = |token: &str| lab.session(token).expect("valid").session_id;
    let (idle_id, old_id, fresh_id) = (
        ids(&idle.token.plain),
        ids(&old.token.plain),
        ids(&fresh.token.plain),
    );
    assert!(!lab.session(&fresh.token.plain).expect("valid").needs_touch);

    lab.sql(
        "UPDATE sessions SET last_seen_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-31 minutes') WHERE id = ?1",
        vec![idle_id],
    );
    lab.sql(
        "UPDATE sessions SET expires_at = '2000-01-01T00:00:00.000Z' WHERE id = ?1",
        vec![old_id],
    );
    lab.sql(
        "UPDATE sessions SET last_seen_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-2 minutes') WHERE id = ?1",
        vec![fresh_id.clone()],
    );
    assert!(lab.session(&idle.token.plain).is_none(), "idle timeout");
    assert!(lab.session(&old.token.plain).is_none(), "absolute deadline");
    assert!(
        lab.session(&fresh.token.plain)
            .expect("still valid")
            .needs_touch
    );
    lab.write(move |tx| sessions::touch(tx, &fresh_id));
    assert!(!lab.session(&fresh.token.plain).expect("valid").needs_touch);
}

#[test]
fn password_change_needs_the_current_password_and_ends_other_sessions() {
    let lab = Lab::new();
    let op = lab.operator();
    let (_, keep) = lab.login("operator", PASSWORD).expect("login");
    let (_, other) = lab.login("operator", PASSWORD).expect("login");
    let keep_id = lab.session(&keep.token.plain).expect("valid").session_id;
    let new_password = "another lab passphrase 0002";
    let new_phc = accounts::prepare_password("operator", new_password).expect("policy");

    let seen = lab
        .read(|c| accounts::password_hash_of(c, &op.user_id))
        .expect("hash");
    let wrong_ok = rag_auth::password::verify("not the current one!!", &seen);
    let (o, k, s, n) = (op.clone(), keep_id.clone(), seen.clone(), new_phc.clone());
    let denied = lab.write(move |tx| accounts::change_password(tx, &o, &k, &s, wrong_ok, &n, None));
    assert_eq!(denied.unwrap_err(), AuthError::InvalidCredentials);

    let ok = rag_auth::password::verify(PASSWORD, &seen);
    let (o, k) = (op.clone(), keep_id.clone());
    lab.write(move |tx| accounts::change_password(tx, &o, &k, &seen, ok, &new_phc, None))
        .expect("changed");
    assert!(
        lab.session(&keep.token.plain).is_some(),
        "calling session stays"
    );
    assert!(
        lab.session(&other.token.plain).is_none(),
        "other sessions end"
    );
    assert!(lab.login("operator", PASSWORD).is_err());
    assert!(lab.login("operator", new_password).is_ok());
    assert!(matches!(
        accounts::prepare_password("operator", "short"),
        Err(AuthError::Invalid("password_too_short"))
    ));
}

// ---------------------------------------------------------------- T03 ----

#[test]
fn permission_matrix_of_plan_3_3_for_every_role() {
    let f = fixture();
    let p = f.project.as_str();
    let editor_id = f.editor.user_id.clone();
    let reader_id = f.reader.user_id.clone();
    let actions: Vec<(&str, Action<'_>)> = vec![
        ("view project", Action::ViewProject),
        (
            "read open doc",
            Action::ReadDocument {
                document_id: "doc-open",
            },
        ),
        (
            "read restricted doc",
            Action::ReadDocument {
                document_id: "doc-restricted",
            },
        ),
        (
            "read unknown doc",
            Action::ReadDocument {
                document_id: "doc-missing",
            },
        ),
        ("create doc", Action::WriteDocument { document_id: None }),
        (
            "edit open doc",
            Action::WriteDocument {
                document_id: Some("doc-open"),
            },
        ),
        (
            "edit restricted doc",
            Action::WriteDocument {
                document_id: Some("doc-restricted"),
            },
        ),
        (
            "read own/editor draft",
            Action::ReadDraft {
                draft_id: "draft-editor",
            },
        ),
        (
            "read admin draft",
            Action::ReadDraft {
                draft_id: "draft-admin",
            },
        ),
        (
            "withdraw open doc",
            Action::WithdrawDocument {
                document_id: "doc-open",
            },
        ),
        ("rename project", Action::RenameProject),
        ("view members", Action::ViewMembers),
        (
            "manage editor",
            Action::ManageMember {
                target_user_id: &editor_id,
            },
        ),
        (
            "manage reader",
            Action::ManageMember {
                target_user_id: &reader_id,
            },
        ),
    ];
    // Expected decision per role: admin, editor, reader, outsider, operator
    // (not a member).
    let expected: [[&str; 5]; 14] = [
        ["allow", "allow", "allow", "404", "404"],
        ["allow", "allow", "allow", "404", "404"],
        ["allow", "404", "404", "404", "404"],
        ["404", "404", "404", "404", "404"],
        ["allow", "allow", "403", "404", "404"],
        ["allow", "allow", "403", "404", "404"],
        ["allow", "404", "404", "404", "404"],
        ["allow", "allow", "404", "404", "404"],
        ["allow", "404", "404", "404", "404"],
        ["allow", "403", "403", "404", "404"],
        ["allow", "403", "403", "404", "404"],
        ["allow", "403", "403", "404", "404"],
        ["allow", "403", "403", "404", "404"],
        ["allow", "403", "403", "404", "404"],
    ];
    let people = [&f.admin, &f.editor, &f.reader, &f.outsider, &f.op];
    let mut mismatches = Vec::new();
    for ((name, action), row) in actions.iter().zip(expected.iter()) {
        for (who, want) in people.iter().zip(row.iter()) {
            let got = short(f.lab.authorize(who, p, *action));
            if got != *want {
                mismatches.push(format!("{name} as {}: got {got}, want {want}", who.login));
            }
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");

    // Self-management is refused even to an admin.
    let admin_id = f.admin.user_id.clone();
    assert_eq!(
        short(f.lab.authorize(
            &f.admin,
            p,
            Action::ManageMember {
                target_user_id: &admin_id
            }
        )),
        "403"
    );
}

#[test]
fn grants_open_restricted_documents_directly_or_through_a_group() {
    let f = fixture();
    let p = f.project.clone();
    let restricted = Action::ReadDocument {
        document_id: "doc-restricted",
    };
    let edit_restricted = Action::WriteDocument {
        document_id: Some("doc-restricted"),
    };
    let (pp, reader_id, editor_id) = (
        p.clone(),
        f.reader.user_id.clone(),
        f.editor.user_id.clone(),
    );
    f.lab.write(move |tx| {
        tx.execute("INSERT INTO groups (id, name, created_at) VALUES ('g1', 'writers', ?1)", [NOW])?;
        tx.execute("INSERT INTO group_members (group_id, user_id, created_at) VALUES ('g1', ?1, ?2)", params![editor_id, NOW])?;
        tx.execute(
            "INSERT INTO grants (id, project_id, document_id, user_id, permission, policy_rev, created_at)
             VALUES ('gr1', ?1, 'doc-restricted', ?2, 'read', 1, ?3)",
            params![pp, reader_id, NOW],
        )?;
        tx.execute(
            "INSERT INTO grants (id, project_id, document_id, group_id, permission, policy_rev, created_at)
             VALUES ('gr2', ?1, 'doc-restricted', 'g1', 'write', 1, ?2)",
            params![pp, NOW],
        )?;
        Ok(())
    });
    assert_eq!(short(f.lab.authorize(&f.reader, &p, restricted)), "allow");
    assert_eq!(
        short(f.lab.authorize(&f.reader, &p, edit_restricted)),
        "403",
        "reader stays read-only"
    );
    assert_eq!(short(f.lab.authorize(&f.editor, &p, restricted)), "allow");
    assert_eq!(
        short(f.lab.authorize(&f.editor, &p, edit_restricted)),
        "allow"
    );
    assert_eq!(
        short(f.lab.authorize(&f.outsider, &p, restricted)),
        "404",
        "a grant without membership opens nothing"
    );

    f.lab.sql(
        "UPDATE grants SET revoked_at = ?1 WHERE id = 'gr1'",
        vec![NOW.into()],
    );
    assert_eq!(
        short(f.lab.authorize(&f.reader, &p, restricted)),
        "404",
        "revoked grant applies to the next check"
    );

    // A group membership gives a project role.
    let (pp, outsider_id) = (p.clone(), f.outsider.user_id.clone());
    f.lab.write(move |tx| {
        tx.execute("INSERT INTO groups (id, name, created_at) VALUES ('g2', 'readers', ?1)", [NOW])?;
        tx.execute("INSERT INTO group_members (group_id, user_id, created_at) VALUES ('g2', ?1, ?2)", params![outsider_id, NOW])?;
        tx.execute(
            "INSERT INTO memberships (id, project_id, group_id, role, policy_rev, created_at) VALUES ('m-g2', ?1, 'g2', 'reader', 1, ?2)",
            params![pp, NOW],
        )?;
        Ok(())
    });
    assert_eq!(
        short(f.lab.authorize(&f.outsider, &p, Action::ViewProject)),
        "allow"
    );
    let listed = f.lab.read(|c| projects::list_projects(c, &f.outsider));
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].role, Role::Reader);
}

#[test]
fn nobody_raises_their_own_rights() {
    let f = fixture();
    let op = f.op.clone();
    let op_id = op.user_id.clone();
    let denied = f
        .lab
        .write(move |tx| projects::create_project(tx, &op, "Mine", &op_id, None));
    assert_eq!(denied.unwrap_err(), AuthError::Forbidden("self_grant"));

    let admin = f.admin.clone();
    let editor_id = f.editor.user_id.clone();
    let denied = f
        .lab
        .write(move |tx| projects::create_project(tx, &admin, "Other", &editor_id, None));
    assert_eq!(
        denied.unwrap_err(),
        AuthError::Forbidden("operator_required")
    );

    for (actor, target, role) in [
        (&f.editor, f.editor.user_id.clone(), Role::ProjectAdmin),
        (&f.reader, f.reader.user_id.clone(), Role::Editor),
        (&f.editor, f.reader.user_id.clone(), Role::Editor),
    ] {
        let (actor, project) = (actor.clone(), f.project.clone());
        let denied = f
            .lab
            .write(move |tx| projects::set_member_role(tx, &actor, &project, &target, role, None));
        assert_eq!(denied.unwrap_err(), AuthError::Forbidden("role_required"));
    }
    let (admin, project, admin_id) = (f.admin.clone(), f.project.clone(), f.admin.user_id.clone());
    let denied = f.lab.write(move |tx| {
        projects::set_member_role(tx, &admin, &project, &admin_id, Role::Reader, None)
    });
    assert_eq!(
        denied.unwrap_err(),
        AuthError::Forbidden("role_required"),
        "admin cannot change own membership"
    );

    // The operator adding itself to a project it does not administer.
    let (op, project) = (f.op.clone(), f.project.clone());
    let denied = f.lab.write(move |tx| {
        projects::add_member(tx, &op, &project, "operator", Role::ProjectAdmin, None)
    });
    assert_eq!(denied.unwrap_err(), AuthError::NotFound);
    assert_eq!(
        f.lab
            .read(|c| policy::effective_role(c, &f.op.user_id, &f.project)),
        None
    );
}

#[test]
fn rename_keeps_the_project_id() {
    let f = fixture();
    let (admin, project) = (f.admin.clone(), f.project.clone());
    let renamed = f
        .lab
        .write(move |tx| projects::rename_project(tx, &admin, &project, "  Renamed lab  ", None))
        .expect("rename");
    assert_eq!(renamed.id, f.project);
    assert_eq!(renamed.name, "Renamed lab");
    let got = f
        .lab
        .read(|c| projects::get_project(c, &f.reader, &f.project))
        .expect("visible");
    assert_eq!(
        (got.id.as_str(), got.name.as_str()),
        (f.project.as_str(), "Renamed lab")
    );
    let (editor, project) = (f.editor.clone(), f.project.clone());
    let denied = f
        .lab
        .write(move |tx| projects::rename_project(tx, &editor, &project, "Hijack", None));
    assert_eq!(denied.unwrap_err(), AuthError::Forbidden("role_required"));
}

#[test]
fn lists_counts_and_guessed_ids_reveal_nothing_of_other_projects() {
    let f = fixture();
    let p = f.project.clone();
    assert!(
        f.lab
            .read(|c| projects::list_projects(c, &f.outsider))
            .is_empty()
    );
    assert!(
        f.lab.read(|c| projects::list_projects(c, &f.op)).is_empty(),
        "operation gives no content"
    );
    let listed = f.lab.read(|c| projects::list_projects(c, &f.reader));
    assert_eq!(
        listed.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(),
        [p.as_str()]
    );

    let missing = "00000000-0000-4000-8000-000000000000";
    for id in [p.as_str(), missing] {
        let got = f.lab.read(|c| projects::get_project(c, &f.outsider, id));
        assert_eq!(got.unwrap_err(), AuthError::NotFound, "{id}");
        let got = f.lab.read(|c| projects::list_members(c, &f.outsider, id));
        assert_eq!(got.unwrap_err(), AuthError::NotFound, "{id}");
        let (o, pid) = (f.outsider.clone(), id.to_owned());
        let got = f
            .lab
            .write(move |tx| projects::rename_project(tx, &o, &pid, "x", None));
        assert_eq!(got.unwrap_err(), AuthError::NotFound, "{id}");
        let (o, pid, target) = (f.outsider.clone(), id.to_owned(), f.reader.user_id.clone());
        let got = f
            .lab
            .write(move |tx| projects::remove_member(tx, &o, &pid, &target, None));
        assert_eq!(got.unwrap_err(), AuthError::NotFound, "{id}");
    }
    // Readers do not learn who else is a member.
    let got = f.lab.read(|c| projects::list_members(c, &f.reader, &p));
    assert_eq!(got.unwrap_err(), AuthError::Forbidden("role_required"));
    let members = f
        .lab
        .read(|c| projects::list_members(c, &f.admin, &p))
        .expect("admin lists");
    assert_eq!(members.len(), 3);
    // Non-admins cannot probe for accounts through add_member.
    let (r, pid) = (f.reader.clone(), p.clone());
    let got = f
        .lab
        .write(move |tx| projects::add_member(tx, &r, &pid, "no-such-user", Role::Reader, None));
    assert_eq!(got.unwrap_err(), AuthError::Forbidden("role_required"));
}

// ---------------------------------------------------------------- T04 ----

#[test]
fn membership_changes_raise_policy_rev_and_apply_to_the_next_check() {
    let f = fixture();
    let p = f.project.clone();
    let rev0 = f.lab.policy_rev(&p);
    let (admin, pid, editor_id) = (f.admin.clone(), p.clone(), f.editor.user_id.clone());
    f.lab
        .write(move |tx| {
            projects::set_member_role(tx, &admin, &pid, &editor_id, Role::Reader, None)
        })
        .expect("demote");
    let rev1 = f.lab.policy_rev(&p);
    assert!(rev1 > rev0);
    assert_eq!(
        short(
            f.lab
                .authorize(&f.editor, &p, Action::WriteDocument { document_id: None })
        ),
        "403"
    );
    assert_eq!(
        short(f.lab.authorize(
            &f.editor,
            &p,
            Action::ReadDraft {
                draft_id: "draft-editor"
            }
        )),
        "404"
    );

    let (admin, pid, reader_id) = (f.admin.clone(), p.clone(), f.reader.user_id.clone());
    f.lab
        .write(move |tx| projects::remove_member(tx, &admin, &pid, &reader_id, None))
        .expect("remove");
    assert!(f.lab.policy_rev(&p) > rev1);
    assert_eq!(
        short(f.lab.authorize(&f.reader, &p, Action::ViewProject)),
        "404"
    );
    assert_eq!(
        short(f.lab.authorize(
            &f.reader,
            &p,
            Action::ReadDocument {
                document_id: "doc-open"
            }
        )),
        "404"
    );
    assert!(
        f.lab
            .read(|c| projects::list_projects(c, &f.reader))
            .is_empty()
    );
    let membership_rev: i64 = f.lab.read(|c| {
        c.query_row(
            "SELECT policy_rev FROM memberships WHERE project_id = ?1 AND user_id = ?2",
            params![p, f.editor.user_id],
            |r| r.get(0),
        )
    });
    assert_eq!(
        membership_rev, rev1,
        "membership records the revision that created it"
    );
}

#[test]
fn permission_lookup_errors_deny_instead_of_allowing() {
    // A connection without the schema stands for a failed lookup: every
    // check returns an error, never an allow and never a session.
    let broken = Connection::open_in_memory().expect("memory db");
    let who = Principal {
        user_id: "u".into(),
        login: "u".into(),
        display_name: "u".into(),
        hub_operator: true,
    };
    assert!(policy::authorize(&broken, &who, "p", Action::ViewProject).is_err());
    assert!(policy::effective_role(&broken, "u", "p").is_err());
    assert!(sessions::validate(&broken, &"a".repeat(64)).is_err());
    assert!(projects::list_projects(&broken, &who).is_err());
}

#[test]
fn denials_are_audited_and_no_secret_reaches_the_audit() {
    let f = fixture();
    let (_, session) = f.lab.login("editor1", PASSWORD).expect("login");
    let _ = f.lab.login("editor1", "wrong passphrase 98765");
    let (editor, project) = (f.editor.clone(), f.project.clone());
    let _ = f
        .lab
        .write(move |tx| projects::rename_project(tx, &editor, &project, "nope", None));
    let (outsider, project) = (f.outsider.clone(), f.project.clone());
    let _ = f
        .lab
        .write(move |tx| projects::remove_member(tx, &outsider, &project, "x", None));

    let rows: Vec<(String, String, Option<String>)> = f.lab.read(|c| {
        let mut stmt = c.prepare("SELECT action, result, reason FROM audit ORDER BY seq")?;
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect()
    });
    let has = |action: &str, result: &str, reason: &str| {
        rows.iter()
            .any(|(a, r, why)| a == action && r == result && why.as_deref() == Some(reason))
    };
    assert!(
        has("auth.login", "denied", "invalid_credentials"),
        "{rows:#?}"
    );
    assert!(
        has("project.rename", "denied", "role_required"),
        "{rows:#?}"
    );
    assert!(has("member.remove", "denied", "not_visible"), "{rows:#?}");
    assert!(rows.iter().any(|(a, r, _)| a == "auth.login" && r == "ok"));

    let dump: String = f.lab.read(|c| {
        let mut stmt = c.prepare(
            "SELECT coalesce(request_id,'') || '|' || actor_kind || '|' || coalesce(actor_id,'') || '|' || action
                    || '|' || coalesce(project_id,'') || '|' || coalesce(object_id,'') || '|' || result
                    || '|' || coalesce(reason,'') FROM audit",
        )?;
        let lines: Vec<String> = stmt.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(lines.join("\n"))
    });
    for secret in [
        PASSWORD,
        "wrong passphrase 98765",
        session.token.plain.as_str(),
        session.csrf.plain.as_str(),
        fixture_phc(),
    ] {
        assert!(!dump.contains(secret), "audit leaks a secret");
    }
    // Audit rows cannot be rewritten.
    let tampered = f.lab.store.write(|tx| {
        tx.execute("UPDATE audit SET result = 'ok'", [])
            .map_err(StoreError::from)
    });
    assert!(tampered.is_err());
}

#[test]
fn accounts_need_a_valid_unique_login_and_display_name() {
    let lab = Lab::new();
    let op = lab.operator();
    for (login, name, code) in [
        ("x", "X", "invalid_login"),
        ("bad login", "B", "invalid_login"),
        ("valid.name", " ", "invalid_display_name"),
    ] {
        let (o, l, n) = (op.clone(), login.to_owned(), name.to_owned());
        let got = lab.write(move |tx| {
            accounts::create_user(
                tx,
                &o,
                &NewUser {
                    login: &l,
                    display_name: &n,
                    password_phc: fixture_phc(),
                    hub_operator: false,
                },
                None,
            )
        });
        assert_eq!(got.unwrap_err(), AuthError::Invalid(code), "{login:?}");
    }
    lab.user(&op, "Carol");
    let o = op.clone();
    let got = lab.write(move |tx| {
        accounts::create_user(
            tx,
            &o,
            &NewUser {
                login: "CAROL",
                display_name: "C",
                password_phc: fixture_phc(),
                hub_operator: false,
            },
            None,
        )
    });
    assert_eq!(got.unwrap_err(), AuthError::Conflict("login_taken"));
    let listed = lab
        .read(|c| accounts::list_users(c, &op))
        .expect("operator lists users");
    assert_eq!(
        listed.iter().map(|u| u.login.as_str()).collect::<Vec<_>>(),
        ["carol", "operator"]
    );
}

#[test]
fn a_disabled_account_is_refused_even_if_a_session_was_not_revoked() {
    // Second layer: session validation itself requires an active account,
    // so a status change that bypassed revocation still blocks the request.
    let lab = Lab::new();
    let op = lab.operator();
    lab.user(&op, "dave");
    let (_, session) = lab.login("dave", PASSWORD).expect("login");
    lab.sql(
        "UPDATE users SET status = 'disabled' WHERE login = ?1",
        vec!["dave".into()],
    );
    let open: i64 = lab.read(|c| c.query_row("SELECT count(*) FROM sessions WHERE revoked_at IS NULL AND user_id = (SELECT id FROM users WHERE login = 'dave')", [], |r| r.get(0)));
    assert_eq!(open, 1, "the session row is still open");
    assert!(lab.session(&session.token.plain).is_none());
}

// ------------------------------------------- AI clients over OAuth (L09) ----

/// A permission ends after its 30 days, and does not follow a client the
/// operator moves to another channel.
#[test]
fn a_client_permission_ends_and_stays_on_its_channel() {
    use rag_auth::devices;
    use rag_auth::oauth::{self, Bearer, Client};

    const ISSUER: &str = "https://idp.lab.test";
    let Fixture {
        lab,
        op,
        admin,
        reader,
        project,
        ..
    } = fixture();
    let client = |channel: &'static str| Client {
        id: "app".into(),
        channel,
        label: "App",
    };
    let (who, id) = (admin.clone(), project.clone());
    lab.write(move |tx| {
        let open = ["chatgpt".to_owned(), "claude_cloud".to_owned()];
        devices::set_project_channels(tx, &who, &id, &open, None)
    })
    .expect("channels");
    let (who, user) = (op.clone(), reader.user_id.clone());
    lab.write(move |tx| oauth::set_identity(tx, &who, &user, ISSUER, Some("sub-1"), NOW, None))
        .expect("link");
    let allow = |channel: &'static str, now: &'static str| {
        let (who, id, client) = (reader.clone(), project.clone(), client(channel));
        lab.write(move |tx| oauth::allow(tx, &who, &id, &client, ISSUER, now, None))
            .expect("allow")
            .id
    };
    let read = |channel: &'static str, now: &str| {
        let client = client(channel);
        let bearer = Bearer {
            issuer: ISSUER,
            subject: "sub-1",
            client: &client,
        };
        lab.read(|conn| oauth::authenticate(conn, &bearer, &project, now))
            .map(|session| (session.binding_id, session.channel))
    };

    // NOW is 2026-12-18: thirty days end on 2027-01-17.
    let first = allow("chatgpt", NOW);
    assert_eq!(
        read("chatgpt", "2027-01-16T23:59:59Z"),
        Ok((first.clone(), "chatgpt".into()))
    );
    assert_eq!(
        read("chatgpt", "2027-01-17T00:00:00Z"),
        Err("client_not_allowed")
    );
    // Allowed again in time: the same permission, thirty days more.
    assert_eq!(allow("chatgpt", "2027-01-10T00:00:00Z"), first);
    assert!(read("chatgpt", "2027-02-08T00:00:00Z").is_ok());

    // The same client on another channel would send the text elsewhere: the
    // person has to allow that, and the old permission ends.
    assert_eq!(
        read("claude_cloud", "2027-01-11T00:00:00Z"),
        Err("client_not_allowed")
    );
    let second = allow("claude_cloud", "2027-01-11T00:00:00Z");
    assert_ne!(second, first);
    assert_eq!(
        read("chatgpt", "2027-01-11T00:00:00Z"),
        Err("client_not_allowed")
    );
    // Another issuer's person of the same name is someone else.
    let client = client("claude_cloud");
    let bearer = Bearer {
        issuer: "https://idp.other.test",
        subject: "sub-1",
        client: &client,
    };
    let other = lab.read(|conn| oauth::authenticate(conn, &bearer, &project, NOW));
    assert_eq!(other.err(), Some("identity_not_linked"));
}
