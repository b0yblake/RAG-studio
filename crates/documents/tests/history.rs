//! L12-T02: who changed what, and bringing an earlier text back as a new
//! revision. Lab data only.

mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::history::{self, History};
use rag_documents::service::{self, DraftView, NewDocument};
use rag_documents::{DocError, IfMatch, publish};

const OLD: &str = "# Lưu kết quả\n\nGiữ kết quả trong 24 giờ.\n";
const NEW: &str = "# Lưu kết quả\n\nGiữ kết quả trong 48 giờ.\n";

struct Fx {
    lab: Lab,
    op: Principal,
    admin: Principal,
    a: Principal,
    e: Principal,
    reader: Principal,
    p1: String,
    doc: String,
    first: String,
    second: String,
}

impl Fx {
    /// A wrote 24 hours, E changed it to 48.
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let a = lab.user(&op, "editor-a");
        let e = lab.user(&op, "editor-e");
        let reader = lab.user(&op, "reader-b");
        let p1 = lab.project(&op, "Payments", &admin);
        for (who, role) in [
            (&a, Role::Editor),
            (&e, Role::Editor),
            (&reader, Role::Reader),
        ] {
            lab.add(&admin, &p1, who, role);
        }
        let (who, project) = (a.clone(), p1.clone());
        let (doc, draft) = lab
            .write(move |tx| {
                service::create_document(
                    tx,
                    &who,
                    &project,
                    &NewDocument {
                        path: "business/luu.md",
                        media_type: None,
                        content: OLD,
                        sha256: None,
                        restricted: false,
                    },
                    None,
                )
            })
            .expect("create");
        let first = lab.publish(&draft.id);
        let mut fx = Self {
            lab,
            op,
            admin,
            a,
            e,
            reader,
            p1,
            doc: doc.id,
            first,
            second: String::new(),
        };
        let draft = fx.draft(&fx.e, NEW);
        fx.second = fx.lab.publish(&draft.id);
        fx
    }

    fn draft(&self, who: &Principal, text: &str) -> DraftView {
        let (who, project, doc, text) = (
            who.clone(),
            self.p1.clone(),
            self.doc.clone(),
            text.to_owned(),
        );
        self.lab
            .write(move |tx| {
                service::create_draft(tx, &who, &project, &doc, Some(&text), None, None)
            })
            .expect("draft")
    }

    /// Restricts the document to admins and people with a grant (set at
    /// creation in the product; there is no service that changes it).
    fn restrict(&self) {
        let doc = self.doc.clone();
        self.lab.write(move |tx| {
            tx.execute("UPDATE documents SET restricted = 1 WHERE id = ?1", [&doc])
        });
    }

    /// Everything that decides who reads the document, as one text.
    fn rights(&self) -> String {
        self.lab.read(|conn| {
            conn.query_row(
                "SELECT d.restricted || d.classification || d.allowed_channels
                     || (SELECT count(*) FROM memberships) || (SELECT count(*) FROM grants)
                 FROM documents d WHERE d.id = ?1",
                [&self.doc],
                |row| row.get(0),
            )
        })
    }

    fn list(&self, who: &Principal) -> Result<History, DocError> {
        self.lab
            .read(|conn| history::list_revisions(conn, who, &self.p1, &self.doc))
    }

    fn restore(
        &self,
        who: &Principal,
        revision: &str,
        discard: Option<&str>,
    ) -> Result<DraftView, DocError> {
        let (who, project, doc, revision) = (
            who.clone(),
            self.p1.clone(),
            self.doc.clone(),
            revision.to_owned(),
        );
        let discard = discard.map(str::to_owned);
        self.lab.write(move |tx| {
            history::restore_draft(
                tx,
                &who,
                &project,
                &doc,
                &revision,
                discard.as_deref(),
                None,
            )
        })
    }

    fn head_text(&self) -> String {
        self.lab.read(|conn| {
            conn.query_row(
                "SELECT CAST(b.content AS TEXT) FROM documents d
                 JOIN revisions r ON r.id = d.head_revision_id
                 JOIN blobs b ON b.hash = r.blob_hash WHERE d.id = ?1",
                [&self.doc],
                |row| row.get(0),
            )
        })
    }
}

#[test]
fn history_tells_writers_who_changed_what_and_readers_nothing() {
    let f = Fx::new();
    let seen = f.list(&f.a).expect("history");
    let rows: Vec<_> = seen
        .revisions
        .iter()
        .map(|r| {
            (
                r.number,
                r.revision_id.as_str(),
                r.author_name.as_str(),
                r.publisher_name.as_deref(),
                r.state.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                2,
                f.second.as_str(),
                "editor-e",
                Some("editor-e"),
                "published"
            ),
            (
                1,
                f.first.as_str(),
                "editor-a",
                Some("editor-a"),
                "superseded"
            ),
        ]
    );
    assert_eq!(seen.head_revision_id.as_deref(), Some(f.second.as_str()));
    assert_eq!(
        f.list(&f.reader).unwrap_err(),
        AuthError::Forbidden("role_required").into()
    );
    assert_eq!(f.list(&f.op).unwrap_err(), AuthError::NotFound.into());
    assert_eq!(
        f.restore(&f.reader, &f.first, None).unwrap_err(),
        AuthError::Forbidden("role_required").into()
    );

    // Restricted later: the history closes with the document.
    f.restrict();
    assert_eq!(f.list(&f.e).unwrap_err(), AuthError::NotFound.into());
    assert_eq!(
        f.restore(&f.e, &f.first, None).unwrap_err(),
        AuthError::NotFound.into()
    );
    assert_eq!(f.list(&f.admin).expect("admin").total, 2);
}

#[test]
fn an_earlier_text_comes_back_as_a_third_revision_under_the_rights_of_today() {
    let f = Fx::new();
    // Rights that shrank since the first revision: E left, the document is
    // restricted.
    f.lab.remove(&f.admin, &f.p1, &f.e);
    f.restrict();
    let before = f.rights();

    let draft = f.restore(&f.admin, &f.first, None).expect("restored");
    assert_eq!(draft.restored_from.as_deref(), Some(f.first.as_str()));
    assert_eq!(draft.base_revision_id.as_deref(), Some(f.second.as_str()));
    assert_eq!(draft.size, OLD.len() as i64);
    assert_eq!(f.head_text(), NEW, "nothing changed until it is published");

    let third = f.lab.publish(&draft.id);
    assert!(third != f.first && third != f.second);
    assert_eq!(f.head_text(), OLD);
    let seen = f.list(&f.admin).expect("history");
    assert_eq!(seen.total, 3);
    let newest = &seen.revisions[0];
    assert_eq!(
        (
            newest.number,
            newest.revision_id.as_str(),
            newest.author_name.as_str()
        ),
        (3, third.as_str(), "admin1")
    );
    assert_eq!(newest.origin.source, "rollback");
    assert_eq!(newest.restored_from.as_deref(), Some(f.first.as_str()));
    assert_eq!(seen.revisions[2].revision_id, f.first, "the old one stays");
    assert_eq!(f.rights(), before, "no right came back");
    assert_eq!(f.list(&f.a).unwrap_err(), AuthError::NotFound.into());
}

#[test]
fn a_restored_text_that_was_edited_is_an_ordinary_change() {
    let f = Fx::new();
    let draft = f.restore(&f.a, &f.first, None).expect("restored");
    let save = |draft: &DraftView, text: &str| {
        let (who, project, id, text) =
            (f.a.clone(), f.p1.clone(), draft.id.clone(), text.to_owned());
        let tag = IfMatch::Tags(vec![draft.etag.clone()]);
        f.lab
            .write(move |tx| service::save_draft(tx, &who, &project, &id, &tag, &text, None, None))
            .expect("saved")
    };
    let same = save(&draft, OLD);
    assert_eq!(same.restored_from.as_deref(), Some(f.first.as_str()));
    let edited = save(&same, "# Lưu kết quả\n\nGiữ kết quả trong 36 giờ.\n");
    assert_eq!(edited.restored_from, None);
    f.lab.publish(&edited.id);
    let seen = f.list(&f.a).expect("history");
    assert_eq!(seen.revisions[0].origin.source, "web");
    assert_eq!(seen.revisions[0].restored_from, None);
}

#[test]
fn restoring_never_sets_a_draft_aside_unasked() {
    let f = Fx::new();
    let conflict = |result: Result<DraftView, DocError>| match result {
        Err(DocError::Conflict(code)) => code,
        other => panic!("not a conflict: {other:?}"),
    };
    assert_eq!(conflict(f.restore(&f.a, &f.second, None)), "already_head");
    let mine = f.draft(&f.a, "# Đang viết dở\n");
    let theirs = f.draft(&f.e, "# Của E\n");
    for wrong in [None, Some("not-it"), Some(theirs.etag.as_str())] {
        assert_eq!(conflict(f.restore(&f.a, &f.first, wrong)), "draft_exists");
    }
    let restored = f
        .restore(&f.a, &f.first, Some(&mine.etag))
        .expect("restored");
    assert_ne!(restored.id, mine.id);
    assert_eq!(
        f.lab
            .count("SELECT count(*) FROM drafts WHERE state = 'open'"),
        2,
        "E's draft is not touched"
    );

    // An id from elsewhere is not a revision of this document.
    let (who, project) = (f.a.clone(), f.p1.clone());
    let (_, other) = f
        .lab
        .write(move |tx| {
            service::create_document(
                tx,
                &who,
                &project,
                &NewDocument {
                    path: "business/khac.md",
                    media_type: None,
                    content: "# Khác\n",
                    sha256: None,
                    restricted: false,
                },
                None,
            )
        })
        .expect("create");
    let elsewhere = f.lab.publish(&other.id);
    for id in [elsewhere.as_str(), "nope"] {
        assert_eq!(
            f.restore(&f.a, id, Some(&restored.etag)).unwrap_err(),
            AuthError::NotFound.into()
        );
    }

    // Withdrawn: admins still see that it was there, nobody brings it back.
    let (admin, project, doc) = (f.admin.clone(), f.p1.clone(), f.doc.clone());
    f.lab
        .write(move |tx| {
            let etag: String =
                tx.query_row("SELECT etag FROM documents WHERE id = ?1", [&doc], |row| {
                    row.get(0)
                })?;
            publish::withdraw(
                tx,
                &admin,
                &project,
                &doc,
                &IfMatch::Tags(vec![etag]),
                "lab",
                None,
            )
        })
        .expect("withdrawn");
    f.lab.run_worker();
    assert_eq!(f.list(&f.admin).expect("admin").state, "withdrawn");
    assert_eq!(f.list(&f.a).unwrap_err(), AuthError::NotFound.into());
    assert!(f.restore(&f.admin, &f.first, None).is_err());
}
