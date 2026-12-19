//! Temporary store with accounts and projects for document tests. No real
//! accounts or data: every value here is a lab fixture.

#![allow(dead_code)]

use std::sync::OnceLock;

use rag_auth::accounts::{self, NewUser, Status};
use rag_auth::policy::Role;
use rag_auth::{Principal, projects};
use rag_core::data_root::DataRoot;
use rag_documents::publish::{self, PublishRequest};
use rag_documents::{IfMatch, worker};
use rag_store::rusqlite::{self, Connection};
use rag_store::{DataRootLock, Store, StoreError};

pub const PASSWORD: &str = "lab only passphrase 0001";

fn fixture_phc() -> &'static str {
    static PHC: OnceLock<String> = OnceLock::new();
    PHC.get_or_init(|| rag_auth::password::hash(PASSWORD).expect("hash"))
}

pub struct Lab {
    _dir: tempfile::TempDir,
    _lock: DataRootLock,
    pub store: Store,
}

impl Lab {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = DataRoot::validate_system(&dir.path().join("hub")).expect("local data root");
        let lock = DataRootLock::acquire(&root).expect("lock");
        let store = Store::open(&root, &lock).expect("store");
        Self {
            _dir: dir,
            _lock: lock,
            store,
        }
    }

    pub fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, rusqlite::Error> + Send + 'static,
    ) -> T {
        self.store
            .write(move |tx| f(tx).map_err(StoreError::from))
            .expect("write")
    }

    pub fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T, rusqlite::Error>) -> T {
        self.store
            .read(|conn| f(conn).map_err(StoreError::from))
            .expect("read")
    }

    pub fn count(&self, sql: &str) -> i64 {
        self.read(|conn| conn.query_row(sql, [], |row| row.get(0)))
    }

    pub fn operator(&self) -> Principal {
        let user = self
            .write(|tx| accounts::bootstrap_operator(tx, "operator", "Operator", fixture_phc()))
            .expect("bootstrap");
        principal(&user)
    }

    pub fn user(&self, operator: &Principal, login: &str) -> Principal {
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

    pub fn project(&self, operator: &Principal, name: &str, admin: &Principal) -> String {
        let (operator, name, admin_id) = (operator.clone(), name.to_owned(), admin.user_id.clone());
        self.write(move |tx| projects::create_project(tx, &operator, &name, &admin_id, None))
            .expect("project")
            .id
    }

    pub fn add(&self, admin: &Principal, project: &str, who: &Principal, role: Role) {
        let (admin, project, login) = (admin.clone(), project.to_owned(), who.login.clone());
        self.write(move |tx| projects::add_member(tx, &admin, &project, &login, role, None))
            .expect("member");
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

    /// Publishes a draft through the real pipeline: its author requests it
    /// with the document's current ETag and a fresh key, then the worker
    /// runs until idle. Returns the new revision.
    pub fn publish(&self, draft_id: &str) -> String {
        let draft = draft_id.to_owned();
        type Row = (Principal, String, String, Option<String>, String);
        let (author, project, document, base, etag): Row = self.read(|conn| {
            conn.query_row(
                "SELECT u.id, u.login, u.display_name, doc.project_id, d.document_id,
                        d.base_revision_id, doc.etag
                 FROM drafts d JOIN documents doc ON doc.id = d.document_id
                 JOIN users u ON u.id = d.author_id WHERE d.id = ?1",
                [&draft],
                |row| {
                    Ok((
                        Principal {
                            user_id: row.get(0)?,
                            login: row.get(1)?,
                            display_name: row.get(2)?,
                            hub_operator: false,
                        },
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                        row.get(6)?,
                    ))
                },
            )
        });
        let job = self
            .write(move |tx| {
                publish::request_publish(
                    tx,
                    &author,
                    &project,
                    &PublishRequest {
                        document_id: &document,
                        draft_id: &draft,
                        base_revision_id: base.as_deref(),
                        if_match: &IfMatch::Tags(vec![etag]),
                        idempotency_key: Some(&format!("fixture-{}", uuid::Uuid::new_v4())),
                    },
                    None,
                )
            })
            .expect("publish accepted")
            .job;
        self.run_worker();
        let (state, revision): (String, Option<String>) = self.read(|conn| {
            conn.query_row(
                "SELECT state, result_revision_id FROM jobs WHERE id = ?1",
                [&job.id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        });
        assert_eq!(state, "published", "job {}", job.id);
        revision.expect("revision")
    }

    pub fn run_worker(&self) -> usize {
        worker::run_until_idle(&self.store, 1000).expect("worker")
    }
}

pub fn principal(user: &accounts::UserView) -> Principal {
    Principal {
        user_id: user.id.clone(),
        login: user.login.clone(),
        display_name: user.display_name.clone(),
        hub_operator: user.hub_operator,
    }
}
