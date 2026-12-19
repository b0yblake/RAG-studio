//! L03-T01: create and update documents through the service, on a
//! temporary store with two projects that share a name and a file path.

mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::service::{self, NewDocument};
use rag_documents::{DocError, IfMatch, MAX_DOCUMENT_BYTES, sha256_hex};

/// Line 4 carries the code and the deadline (PLAN 5.1).
const P1_TEXT: &str =
    "# Thanh toán\r\n\r\n## Đối soát nội bộ\r\nMã ALPHA731: hoàn tiền trong 24 giờ.\r\n";
const P2_TEXT: &str = "# Thanh toán\n\n## Đối soát nội bộ\nMã BRAVO942: hoàn tiền trong 10 phút.\n";
const PATH: &str = "business/payment.md";

struct Team {
    lab: Lab,
    op: Principal,
    admin1: Principal,
    admin2: Principal,
    editor_a: Principal,
    editor_e: Principal,
    reader_b: Principal,
    reader_c: Principal,
    p1: String,
    p2: String,
}

/// P1 and P2 are both called "Payments". A edits P1, B reads P1, C only
/// reads P2, E is a second P1 editor.
fn team() -> Team {
    let lab = Lab::new();
    let op = lab.operator();
    let admin1 = lab.user(&op, "admin1");
    let admin2 = lab.user(&op, "admin2");
    let editor_a = lab.user(&op, "editor-a");
    let editor_e = lab.user(&op, "editor-e");
    let reader_b = lab.user(&op, "reader-b");
    let reader_c = lab.user(&op, "reader-c");
    let p1 = lab.project(&op, "Payments", &admin1);
    let p2 = lab.project(&op, "Payments", &admin2);
    lab.add(&admin1, &p1, &editor_a, Role::Editor);
    lab.add(&admin1, &p1, &editor_e, Role::Editor);
    lab.add(&admin1, &p1, &reader_b, Role::Reader);
    lab.add(&admin2, &p2, &reader_c, Role::Reader);
    Team {
        lab,
        op,
        admin1,
        admin2,
        editor_a,
        editor_e,
        reader_b,
        reader_c,
        p1,
        p2,
    }
}

fn new_doc<'a>(path: &'a str, content: &'a str) -> NewDocument<'a> {
    NewDocument {
        path,
        media_type: None,
        content,
        sha256: None,
        restricted: false,
    }
}

impl Team {
    fn create(
        &self,
        who: &Principal,
        project: &str,
        path: &str,
        content: &str,
    ) -> Result<(service::DocumentView, service::DraftView), DocError> {
        self.create_with(who, project, path, content, None, false)
    }

    fn create_with(
        &self,
        who: &Principal,
        project: &str,
        path: &str,
        content: &str,
        sha256: Option<&str>,
        restricted: bool,
    ) -> Result<(service::DocumentView, service::DraftView), DocError> {
        let (who, project, path, content, sha256) = (
            who.clone(),
            project.to_owned(),
            path.to_owned(),
            content.to_owned(),
            sha256.map(str::to_owned),
        );
        self.lab.write(move |tx| {
            service::create_document(
                tx,
                &who,
                &project,
                &NewDocument {
                    sha256: sha256.as_deref(),
                    restricted,
                    ..new_doc(&path, &content)
                },
                Some("req-test"),
            )
        })
    }

    fn get_draft(&self, who: &Principal, project: &str, draft: &str) -> Result<String, DocError> {
        self.lab
            .read(|conn| service::get_draft(conn, who, project, draft))
            .map(|opened| opened.content.unwrap_or_default())
    }

    fn get_doc(
        &self,
        who: &Principal,
        project: &str,
        doc: &str,
    ) -> Result<service::Opened<service::DocumentView>, DocError> {
        self.lab
            .read(|conn| service::get_document(conn, who, project, doc))
    }

    fn source(
        &self,
        who: &Principal,
        project: &str,
        doc: &str,
    ) -> Result<service::Source, DocError> {
        self.lab
            .read(|conn| service::get_source(conn, who, project, doc))
    }

    fn save(
        &self,
        who: &Principal,
        project: &str,
        draft: &str,
        if_match: IfMatch,
        content: &str,
    ) -> Result<service::DraftView, DocError> {
        let (who, project, draft, content) = (
            who.clone(),
            project.to_owned(),
            draft.to_owned(),
            content.to_owned(),
        );
        self.lab.write(move |tx| {
            service::save_draft(tx, &who, &project, &draft, &if_match, &content, None, None)
        })
    }
}

fn not_found<T: std::fmt::Debug>(result: Result<T, DocError>) {
    assert!(
        matches!(result, Err(DocError::Auth(AuthError::NotFound))),
        "expected not found, got {result:?}"
    );
}

fn tag(etag: &str) -> IfMatch {
    IfMatch::Tags(vec![etag.to_owned()])
}

#[test]
fn two_projects_with_the_same_name_and_path_keep_documents_apart() {
    let t = team();
    let (d1, draft1) = t
        .create(&t.editor_a, &t.p1, PATH, P1_TEXT)
        .expect("P1 document");
    let (d2, draft2) = t
        .create(&t.admin2, &t.p2, PATH, P2_TEXT)
        .expect("P2 document");
    assert_ne!(d1.id, d2.id);
    assert_eq!((d1.path.as_str(), d2.path.as_str()), (PATH, PATH));
    assert_eq!(
        t.get_draft(&t.editor_a, &t.p1, &draft1.id).as_deref(),
        Ok(P1_TEXT)
    );
    assert_eq!(
        t.get_draft(&t.admin2, &t.p2, &draft2.id).as_deref(),
        Ok(P2_TEXT)
    );

    // IDs from the other project lead nowhere, under either project.
    not_found(t.get_draft(&t.editor_a, &t.p1, &draft2.id));
    not_found(t.get_draft(&t.editor_a, &t.p2, &draft2.id));
    not_found(t.get_doc(&t.editor_a, &t.p1, &d2.id));
    not_found(t.get_doc(&t.reader_c, &t.p2, &d1.id));
    not_found(t.get_doc(&t.reader_c, &t.p1, &d1.id));
    // Same path in another project is not a conflict; in the same project,
    // whatever the ASCII case, it is.
    assert_eq!(
        t.create(&t.editor_a, &t.p1, "Business/Payment.MD", P1_TEXT)
            .map(|_| ()),
        Err(DocError::Conflict("path_exists"))
    );
}

#[test]
fn drafts_stay_private_and_out_of_the_index_until_published() {
    let t = team();
    let (doc, draft) = t
        .create(&t.editor_a, &t.p1, PATH, P1_TEXT)
        .expect("document");
    assert!(doc.head.is_none());

    // The author and the project admin see the draft; nobody else does.
    assert!(t.get_draft(&t.editor_a, &t.p1, &draft.id).is_ok());
    assert!(t.get_draft(&t.admin1, &t.p1, &draft.id).is_ok());
    for who in [&t.reader_b, &t.editor_e, &t.reader_c, &t.op] {
        not_found(t.get_draft(who, &t.p1, &draft.id));
    }
    // A never-published document does not exist for readers.
    for who in [&t.reader_b, &t.reader_c, &t.op] {
        not_found(t.get_doc(who, &t.p1, &doc.id));
        not_found(t.source(who, &t.p1, &doc.id));
    }
    // Its author sees the metadata, but there is no published text.
    let opened = t.get_doc(&t.editor_a, &t.p1, &doc.id).expect("author view");
    assert!(opened.view.head.is_none() && opened.content.is_none());
    not_found(t.source(&t.editor_a, &t.p1, &doc.id));

    // Nothing derived from a draft reaches the search tables.
    assert_eq!(t.lab.count("SELECT count(*) FROM chunks"), 0);
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 0);
}

#[test]
fn every_open_decides_access_again() {
    let t = team();
    let (doc, draft) = t
        .create(&t.editor_a, &t.p1, PATH, P1_TEXT)
        .expect("document");
    t.lab.publish(&draft.id);
    assert!(t.source(&t.reader_b, &t.p1, &doc.id).is_ok());
    assert!(t.get_draft(&t.editor_a, &t.p1, &draft.id).is_ok());

    t.lab.remove(&t.admin1, &t.p1, &t.reader_b);
    not_found(t.source(&t.reader_b, &t.p1, &doc.id));
    not_found(t.get_doc(&t.reader_b, &t.p1, &doc.id));

    // A demoted to reader loses the draft on the next open.
    t.lab.remove(&t.admin1, &t.p1, &t.editor_a);
    t.lab.add(&t.admin1, &t.p1, &t.editor_a, Role::Reader);
    not_found(t.get_draft(&t.editor_a, &t.p1, &draft.id));
    assert!(t.source(&t.editor_a, &t.p1, &doc.id).is_ok());

    t.lab.disable(&t.op, &t.editor_a);
    assert!(matches!(
        t.source(&t.editor_a, &t.p1, &doc.id),
        Err(DocError::Auth(AuthError::Unauthenticated))
    ));
}

#[test]
fn published_text_and_source_are_the_exact_bytes() {
    let t = team();
    let (doc, draft) = t
        .create(&t.editor_a, &t.p1, PATH, P1_TEXT)
        .expect("document");
    let revision = t.lab.publish(&draft.id);
    let opened = t.get_doc(&t.reader_b, &t.p1, &doc.id).expect("reader view");
    assert_eq!(opened.content.as_deref(), Some(P1_TEXT));
    let head = opened.view.head.expect("head");
    assert_eq!(head.revision_id, revision);
    assert_eq!(head.sha256, sha256_hex(P1_TEXT.as_bytes()));
    assert_eq!(head.size, P1_TEXT.len() as i64);

    let source = t.source(&t.reader_b, &t.p1, &doc.id).expect("source");
    assert_eq!(source.bytes, P1_TEXT.as_bytes(), "CRLF and accents kept");
    assert_eq!(source.file_name, "payment.md");
    assert_eq!(source.etag, opened.view.etag);

    // Withdrawn: gone for readers, metadata without text for the admin.
    let id = doc.id.clone();
    t.lab.write(move |tx| {
        tx.execute(
            "UPDATE documents SET state = 'withdrawn' WHERE id = ?1",
            [&id],
        )
    });
    not_found(t.get_doc(&t.reader_b, &t.p1, &doc.id));
    not_found(t.source(&t.reader_b, &t.p1, &doc.id));
    not_found(t.source(&t.admin1, &t.p1, &doc.id));
    let admin_view = t.get_doc(&t.admin1, &t.p1, &doc.id).expect("admin view");
    assert_eq!(admin_view.view.state, "withdrawn");
    assert!(admin_view.content.is_none());
}

#[test]
fn saving_a_draft_needs_its_current_etag() {
    let t = team();
    let (_, draft) = t
        .create(&t.editor_a, &t.p1, PATH, P1_TEXT)
        .expect("document");
    let v2 = P1_TEXT.replace("24 giờ", "48 giờ");

    assert_eq!(
        t.save(&t.editor_a, &t.p1, &draft.id, IfMatch::Missing, &v2),
        Err(DocError::PreconditionRequired)
    );
    assert_eq!(
        t.save(&t.editor_a, &t.p1, &draft.id, IfMatch::Any, &v2),
        Err(DocError::PreconditionRequired)
    );
    assert_eq!(
        t.save(&t.editor_a, &t.p1, &draft.id, tag("stale"), &v2),
        Err(DocError::PreconditionFailed {
            current_etag: draft.etag.clone()
        })
    );
    let saved = t
        .save(&t.editor_a, &t.p1, &draft.id, tag(&draft.etag), &v2)
        .expect("save");
    assert_ne!(saved.etag, draft.etag);
    assert_eq!(saved.sha256, sha256_hex(v2.as_bytes()));
    assert_eq!(
        t.get_draft(&t.editor_a, &t.p1, &draft.id).as_deref(),
        Ok(v2.as_str())
    );
    // The ETag the first save used is now stale.
    assert!(matches!(
        t.save(&t.editor_a, &t.p1, &draft.id, tag(&draft.etag), P1_TEXT),
        Err(DocError::PreconditionFailed { .. })
    ));
    // Another editor cannot even see it; a reader neither.
    not_found(t.save(&t.editor_e, &t.p1, &draft.id, tag(&saved.etag), P1_TEXT));
    not_found(t.save(&t.reader_b, &t.p1, &draft.id, tag(&saved.etag), P1_TEXT));
}

#[test]
fn a_new_draft_starts_from_the_published_head() {
    let t = team();
    let (doc, first) = t
        .create(&t.editor_a, &t.p1, PATH, P1_TEXT)
        .expect("document");
    let revision = t.lab.publish(&first.id);
    let (who, project, id) = (t.editor_e.clone(), t.p1.clone(), doc.id.clone());
    let second = t
        .lab
        .write(move |tx| service::create_draft(tx, &who, &project, &id, None, None, None))
        .expect("draft from head");
    assert_eq!(second.base_revision_id.as_deref(), Some(revision.as_str()));
    assert_eq!(
        t.get_draft(&t.editor_e, &t.p1, &second.id).as_deref(),
        Ok(P1_TEXT)
    );
    // Readers cannot start drafts.
    let (who, project, id) = (t.reader_b.clone(), t.p1.clone(), doc.id.clone());
    let refused = t
        .lab
        .write(move |tx| service::create_draft(tx, &who, &project, &id, None, None, None));
    assert_eq!(
        refused,
        Err(DocError::Auth(AuthError::Forbidden("role_required")))
    );
}

#[test]
fn unsafe_or_unsupported_content_is_refused_before_anything_is_stored() {
    let t = team();
    let big = "a".repeat(MAX_DOCUMENT_BYTES + 1);
    let cases: Vec<(&str, &str, Option<&str>, DocError)> = vec![
        (
            "../escape.md",
            "x",
            None,
            DocError::Invalid("path_outside_project"),
        ),
        (
            "C:/Windows/x.md",
            "x",
            None,
            DocError::Invalid("path_outside_project"),
        ),
        (
            "a\\b.md",
            "x",
            None,
            DocError::Invalid("path_outside_project"),
        ),
        ("con.md", "x", None, DocError::Invalid("invalid_path")),
        (
            "page.html",
            "x",
            None,
            DocError::UnsupportedMediaType("unsupported_file_type"),
        ),
        (
            "tool.exe",
            "x",
            None,
            DocError::UnsupportedMediaType("unsupported_file_type"),
        ),
        (
            "x.md",
            "<script>alert(1)</script>",
            None,
            DocError::Unsafe("executable_html"),
        ),
        (
            "x.md",
            "[a](javascript:alert(1))",
            None,
            DocError::Unsafe("executable_html"),
        ),
        (
            "x.md",
            "-----BEGIN PRIVATE KEY-----\nMIIfake\n-----END PRIVATE KEY-----\n",
            None,
            DocError::Unsafe("private_key_detected"),
        ),
        ("x.md", &big, None, DocError::TooLarge),
        (
            "x.md",
            "bad\u{0}byte",
            None,
            DocError::Invalid("invalid_characters"),
        ),
        (
            "x.md",
            "ok",
            Some("00"),
            DocError::Invalid("sha256_mismatch"),
        ),
    ];
    let blobs = t.lab.count("SELECT count(*) FROM blobs");
    for (path, content, sha, expected) in cases {
        let result = t.create_with(&t.editor_a, &t.p1, path, content, sha, false);
        assert_eq!(result.map(|_| ()), Err(expected), "{path}");
    }
    assert_eq!(t.lab.count("SELECT count(*) FROM blobs"), blobs);
    assert_eq!(t.lab.count("SELECT count(*) FROM documents"), 0);
    assert_eq!(t.lab.count("SELECT count(*) FROM drafts"), 0);
    // The right hash is accepted.
    let hash = sha256_hex(b"ok");
    assert!(
        t.create_with(&t.editor_a, &t.p1, "ok.md", "ok", Some(&hash), false)
            .is_ok()
    );
}

#[test]
fn writing_needs_a_writer_and_restriction_needs_an_admin() {
    let t = team();
    assert_eq!(
        t.create(&t.reader_b, &t.p1, PATH, P1_TEXT).map(|_| ()),
        Err(DocError::Auth(AuthError::Forbidden("role_required")))
    );
    not_found(t.create(&t.reader_c, &t.p1, PATH, P1_TEXT));
    not_found(t.create(&t.op, &t.p1, PATH, P1_TEXT));
    assert_eq!(
        t.create_with(&t.editor_a, &t.p1, "secret.md", "x", None, true)
            .map(|_| ()),
        Err(DocError::Auth(AuthError::Forbidden(
            "restricted_needs_admin"
        )))
    );
    let (doc, _) = t
        .create_with(&t.admin1, &t.p1, "secret.md", "x", None, true)
        .expect("admin creates a restricted document");
    assert!(doc.restricted);
    // Every refusal above is in the audit, none of the content is.
    let denied = t
        .lab
        .count("SELECT count(*) FROM audit WHERE action = 'document.create' AND result = 'denied'");
    assert_eq!(denied, 4);
    let leaked = t.lab.count(
        "SELECT count(*) FROM audit WHERE coalesce(reason, '') LIKE '%ALPHA731%'
            OR coalesce(object_id, '') LIKE '%payment%'",
    );
    assert_eq!(leaked, 0);
}
