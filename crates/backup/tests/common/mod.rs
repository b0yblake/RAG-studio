//! A library with people, projects and documents, made through the same
//! functions the Hub uses. Every name and text is a lab fixture.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rag_auth::accounts::{self, NewUser, Status};
use rag_auth::devices::{self, Claim, NewPairing, Purpose, Redeemed};
use rag_auth::policy::{Action, Decision, Role};
use rag_auth::{Principal, policy, projects, sessions};
use rag_backup::access::AccessState;
use rag_backup::key::{self, RestoreKey};
use rag_core::data_root::DataRoot;
use rag_documents::service::{self, NewDocument};
use rag_documents::{IfMatch, publish, worker};
use rag_store::rusqlite::{self, Connection, OptionalExtension, Transaction};
use rag_store::{DataRootLock, Store, StoreError};

pub const PASSWORD: &str = "lab only passphrase 0001";
pub const OTHER_PASSWORD: &str = "lab only passphrase 0002";

pub fn phc(password: &'static str) -> String {
    static FIRST: OnceLock<String> = OnceLock::new();
    let hash = || rag_auth::password::hash(password).expect("hash");
    if password == PASSWORD {
        FIRST.get_or_init(hash).clone()
    } else {
        hash()
    }
}

pub fn data_root(path: &Path) -> DataRoot {
    DataRoot::validate_system(path).expect("local data root")
}

/// A folder with keys and places for backups and restored libraries.
pub struct Place {
    pub dir: tempfile::TempDir,
    pub key: RestoreKey,
}

impl Place {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("backups")).expect("folder");
        Self {
            dir,
            key: key::generate().expect("keys"),
        }
    }

    pub fn backups(&self) -> PathBuf {
        self.dir.path().join("backups")
    }

    pub fn root(&self, name: &str) -> DataRoot {
        data_root(&self.dir.path().join(name))
    }
}

pub struct Library {
    pub root: DataRoot,
    pub store: Store,
    _lock: DataRootLock,
}

pub fn person(id: &str, login: &str, operator: bool) -> Principal {
    Principal {
        user_id: id.to_owned(),
        login: login.to_owned(),
        display_name: login.to_owned(),
        hub_operator: operator,
    }
}

impl Library {
    pub fn open(root: &DataRoot) -> Self {
        let lock = DataRootLock::acquire(root).expect("lock");
        let store = Store::open(root, &lock).expect("store");
        Self {
            root: root.clone(),
            store,
            _lock: lock,
        }
    }

    /// Closes the database as a stopped Hub does.
    pub fn stop(self) {
        self.store
            .shutdown(std::time::Duration::from_secs(10))
            .expect("shutdown");
    }

    pub fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    ) -> T {
        self.store
            .write(move |tx| f(tx).map_err(StoreError::from))
            .expect("write")
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> T {
        self.store
            .read(|conn| f(conn).map_err(StoreError::from))
            .expect("read")
    }

    pub fn count(&self, sql: &str) -> i64 {
        self.read(|conn| conn.query_row(sql, [], |row| row.get(0)))
    }

    pub fn state(&self) -> AccessState {
        self.read(AccessState::read)
    }

    pub fn operator(&self) -> Principal {
        let user = self
            .write(|tx| accounts::bootstrap_operator(tx, "operator", "Operator", &phc(PASSWORD)))
            .expect("operator");
        person(&user.id, &user.login, true)
    }

    pub fn user(&self, operator: &Principal, login: &str) -> Principal {
        let (operator, name) = (operator.clone(), login.to_owned());
        let user = self
            .write(move |tx| {
                accounts::create_user(
                    tx,
                    &operator,
                    &NewUser {
                        login: &name,
                        display_name: &name,
                        password_phc: &phc(PASSWORD),
                        hub_operator: false,
                    },
                    None,
                )
            })
            .expect("user");
        person(&user.id, &user.login, false)
    }

    pub fn project(&self, operator: &Principal, name: &str, admin: &Principal) -> String {
        let (operator, name, admin) = (operator.clone(), name.to_owned(), admin.user_id.clone());
        self.write(move |tx| projects::create_project(tx, &operator, &name, &admin, None))
            .expect("project")
            .id
    }

    pub fn add(&self, admin: &Principal, project: &str, who: &Principal, role: Role) {
        let (admin, project, login) = (admin.clone(), project.to_owned(), who.login.clone());
        self.write(move |tx| projects::add_member(tx, &admin, &project, &login, role, None))
            .expect("member");
    }

    pub fn set_role(&self, admin: &Principal, project: &str, who: &Principal, role: Role) {
        let (admin, project, user) = (admin.clone(), project.to_owned(), who.user_id.clone());
        self.write(move |tx| projects::set_member_role(tx, &admin, &project, &user, role, None))
            .expect("role");
    }

    pub fn remove(&self, admin: &Principal, project: &str, who: &Principal) {
        let (admin, project, user) = (admin.clone(), project.to_owned(), who.user_id.clone());
        self.write(move |tx| projects::remove_member(tx, &admin, &project, &user, None))
            .expect("remove");
    }

    pub fn disable(&self, operator: &Principal, who: &Principal) {
        let (operator, user) = (operator.clone(), who.user_id.clone());
        self.write(move |tx| accounts::set_status(tx, &operator, &user, Status::Disabled, None))
            .expect("disable");
    }

    pub fn change_password(&self, who: &Principal) {
        let login = who.login.clone();
        self.write(move |tx| rag_auth::restored::set_password(tx, &login, &phc(OTHER_PASSWORD)))
            .expect("password");
    }

    pub fn can_login(&self, login: &str, password: &str) -> bool {
        self.read(|conn| accounts::login_lookup(conn, login))
            .verify(password)
    }

    /// A new document with an open draft. Returns both ids.
    pub fn draft(
        &self,
        who: &Principal,
        project: &str,
        path: &str,
        text: &str,
    ) -> (String, String) {
        let (who, project) = (who.clone(), project.to_owned());
        let (path, text) = (path.to_owned(), text.to_owned());
        let (document, draft) = self
            .write(move |tx| {
                service::create_document(
                    tx,
                    &who,
                    &project,
                    &NewDocument {
                        path: &path,
                        media_type: None,
                        content: &text,
                        sha256: None,
                        restricted: false,
                    },
                    None,
                )
            })
            .expect("document");
        (document.id, draft.id)
    }

    pub fn edit(&self, who: &Principal, project: &str, document: &str, text: &str) -> String {
        let (who, project) = (who.clone(), project.to_owned());
        let (document, text) = (document.to_owned(), text.to_owned());
        self.write(move |tx| {
            service::create_draft(tx, &who, &project, &document, Some(&text), None, None)
        })
        .expect("draft")
        .id
    }

    /// Asks for a draft to be published. The worker has not run yet.
    pub fn request(&self, who: &Principal, project: &str, draft: &str) -> String {
        let (who, project, draft) = (who.clone(), project.to_owned(), draft.to_owned());
        let (document, base, etag): (String, Option<String>, String) = self.read(|conn| {
            conn.query_row(
                "SELECT d.document_id, d.base_revision_id, doc.etag
                 FROM drafts d JOIN documents doc ON doc.id = d.document_id WHERE d.id = ?1",
                [&draft],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
        });
        self.write(move |tx| {
            publish::request_publish(
                tx,
                &who,
                &project,
                &publish::PublishRequest {
                    document_id: &document,
                    draft_id: &draft,
                    base_revision_id: base.as_deref(),
                    if_match: &IfMatch::parse(Some(&format!("\"{etag}\""))),
                    idempotency_key: Some(&uuid::Uuid::new_v4().to_string()),
                },
                None,
            )
        })
        .expect("accepted")
        .job
        .id
    }

    pub fn work(&self) {
        worker::run_until_idle(&self.store, 100).expect("worker");
    }

    pub fn publish(&self, who: &Principal, project: &str, draft: &str) {
        self.request(who, project, draft);
        self.work();
    }

    /// Creates and publishes a document. Returns its id.
    pub fn published(&self, who: &Principal, project: &str, path: &str, text: &str) -> String {
        let (document, draft) = self.draft(who, project, path, text);
        self.publish(who, project, &draft);
        document
    }

    pub fn withdraw(&self, admin: &Principal, project: &str, document: &str) {
        let etag: String = self.read(|conn| {
            conn.query_row(
                "SELECT etag FROM documents WHERE id = ?1",
                [document],
                |r| r.get(0),
            )
        });
        let (admin, project, document) = (admin.clone(), project.to_owned(), document.to_owned());
        self.write(move |tx| {
            publish::withdraw(
                tx,
                &admin,
                &project,
                &document,
                &IfMatch::parse(Some(&format!("\"{etag}\""))),
                "replaced elsewhere",
                None,
            )
        })
        .expect("withdraw");
        self.work();
    }

    /// Opens a Web session; returns its cookie value.
    pub fn session(&self, who: &Principal) -> String {
        let user = who.user_id.clone();
        self.write(move |tx| sessions::create(tx, &user))
            .expect("session")
            .token
            .plain
            .clone()
    }

    pub fn session_works(&self, cookie: &str) -> bool {
        self.read(|conn| sessions::validate(conn, cookie)).is_some()
    }

    /// Pairs a device for reading; returns its access token.
    pub fn device(&self, who: &Principal, project: &str) -> String {
        let now = self.now();
        let (person, id, at) = (who.clone(), project.to_owned(), now.clone());
        let issued = self
            .write(move |tx| {
                devices::issue_pairing(
                    tx,
                    &person,
                    &NewPairing {
                        project_id: &id,
                        channel: "internal",
                        device_label: "Lab B",
                        purpose: Purpose::Read,
                    },
                    &at,
                    None,
                )
            })
            .expect("pairing");
        let secret = rag_auth::token::new_secret().expect("secret");
        let challenge: String = secret.verifier.iter().map(|b| format!("{b:02x}")).collect();
        let (code, id, at) = (issued.code.clone(), project.to_owned(), now.clone());
        let claimed = self
            .write(move |tx| {
                devices::claim(
                    tx,
                    &Claim {
                        code: &code,
                        project_id: &id,
                        purpose: Purpose::Read,
                        device_name: "lab-b",
                        claim_challenge: &challenge,
                        peer: None,
                    },
                    &at,
                    None,
                )
            })
            .expect("claim");
        let (person, id, at) = (who.clone(), project.to_owned(), now.clone());
        let pairing = claimed.id.clone();
        self.write(move |tx| devices::confirm(tx, &person, &pairing, &id, &at, None))
            .expect("confirm");
        let (pairing, plain) = (claimed.id, secret.plain.clone());
        match self
            .write(move |tx| devices::redeem(tx, &pairing, &plain, &now, None))
            .expect("redeem")
        {
            Redeemed::Issued(credentials) => credentials.access_token,
            Redeemed::Pending { .. } => panic!("the pairing was confirmed"),
        }
    }

    pub fn device_works(&self, token: &str) -> bool {
        let now = self.now();
        self.read(|conn| devices::authenticate(conn, token, &now))
            .is_ok()
    }

    fn now(&self) -> String {
        self.read(|conn| {
            conn.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%SZ', 'now')", [], |row| {
                row.get(0)
            })
        })
    }

    pub fn may_read(&self, who: &Principal, project: &str) -> bool {
        self.read(|conn| policy::authorize(conn, who, project, Action::ViewProject))
            .is_allowed()
    }

    pub fn role(&self, who: &Principal, project: &str) -> Option<Role> {
        match self.read(|conn| policy::authorize(conn, who, project, Action::ViewProject)) {
            Decision::Allow { role } => Some(role),
            _ => None,
        }
    }

    /// The text the active snapshot serves for a document.
    pub fn served(&self, project: &str, document: &str) -> Option<String> {
        self.read(|conn| {
            conn.query_row(
                "SELECT b.content FROM projects p
                 JOIN snapshot_entries e ON e.snapshot_id = p.active_snapshot_id
                 JOIN revisions r ON r.id = e.revision_id JOIN blobs b ON b.hash = r.blob_hash
                 WHERE p.id = ?1 AND e.document_id = ?2",
                [project, document],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()
        })
        .map(|bytes| String::from_utf8(bytes).expect("text"))
    }

    pub fn snapshot(&self, project: &str) -> Option<String> {
        self.read(|conn| {
            conn.query_row(
                "SELECT active_snapshot_id FROM projects WHERE id = ?1",
                [project],
                |row| row.get(0),
            )
        })
    }
}
