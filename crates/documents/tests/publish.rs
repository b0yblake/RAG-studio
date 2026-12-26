//! L03-T02: no lost updates and no duplicate publishes. Two people editing
//! one base, retries after a timeout, idempotency keys bound to actor,
//! project, operation and payload. Temporary store, lab accounts only.

mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::publish::{self, Accepted, PublishRequest};
use rag_documents::service::{self, NewDocument};
use rag_documents::{DocError, IfMatch, worker};

const PATH: &str = "business/payment.md";
const V1: &str = "# Thanh toán\n\n## Hoàn tiền\nHoàn tiền trong 24 giờ.\n";
const KEY: &str = "retry-key-0001";

struct Team {
    lab: Lab,
    admin: Principal,
    editor_a: Principal,
    editor_e: Principal,
    reader_b: Principal,
    p1: String,
}

fn team() -> Team {
    let lab = Lab::new();
    let op = lab.operator();
    let admin = lab.user(&op, "admin1");
    let editor_a = lab.user(&op, "editor-a");
    let editor_e = lab.user(&op, "editor-e");
    let reader_b = lab.user(&op, "reader-b");
    let p1 = lab.project(&op, "Payments", &admin);
    lab.add(&admin, &p1, &editor_a, Role::Editor);
    lab.add(&admin, &p1, &editor_e, Role::Editor);
    lab.add(&admin, &p1, &reader_b, Role::Reader);
    Team {
        lab,
        admin,
        editor_a,
        editor_e,
        reader_b,
        p1,
    }
}

impl Team {
    /// Creates `path` with `text`; returns (document, first draft).
    fn create(&self, who: &Principal, path: &str, text: &str) -> (String, String) {
        let (who, project, path, text) = (
            who.clone(),
            self.p1.clone(),
            path.to_owned(),
            text.to_owned(),
        );
        let (doc, draft) = self
            .lab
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
            .expect("create");
        (doc.id, draft.id)
    }

    fn new_draft(&self, who: &Principal, doc: &str) -> service::DraftView {
        let (who, project, doc) = (who.clone(), self.p1.clone(), doc.to_owned());
        self.lab
            .write(move |tx| service::create_draft(tx, &who, &project, &doc, None, None, None))
            .expect("draft")
    }

    fn save(
        &self,
        who: &Principal,
        draft: &service::DraftView,
        text: &str,
    ) -> Result<service::DraftView, DocError> {
        let (who, project, id, etag, text) = (
            who.clone(),
            self.p1.clone(),
            draft.id.clone(),
            draft.etag.clone(),
            text.to_owned(),
        );
        self.lab.write(move |tx| {
            service::save_draft(
                tx,
                &who,
                &project,
                &id,
                &IfMatch::Tags(vec![etag]),
                &text,
                None,
                None,
            )
        })
    }

    fn draft_text(&self, who: &Principal, draft: &str) -> String {
        self.lab
            .read(|conn| service::get_draft(conn, who, &self.p1, draft))
            .expect("draft")
            .content
            .expect("content")
    }

    /// (head revision, ETag) of the document.
    fn head(&self, doc: &str) -> (Option<String>, String) {
        let doc = doc.to_owned();
        self.lab.read(move |conn| {
            conn.query_row(
                "SELECT head_revision_id, etag FROM documents WHERE id = ?1",
                [&doc],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn request(
        &self,
        who: &Principal,
        doc: &str,
        draft: &str,
        base: Option<&str>,
        if_match: IfMatch,
        key: Option<&str>,
    ) -> Result<Accepted, DocError> {
        let (who, project, doc, draft, base, key) = (
            who.clone(),
            self.p1.clone(),
            doc.to_owned(),
            draft.to_owned(),
            base.map(str::to_owned),
            key.map(str::to_owned),
        );
        self.lab.write(move |tx| {
            publish::request_publish(
                tx,
                &who,
                &project,
                &PublishRequest {
                    document_id: &doc,
                    draft_id: &draft,
                    base_revision_id: base.as_deref(),
                    if_match: &if_match,
                    idempotency_key: key.as_deref(),
                },
                Some("req-test"),
            )
        })
    }

    fn job(&self, who: &Principal, job: &str) -> Result<publish::JobView, DocError> {
        self.lab
            .read(|conn| publish::get_job(conn, who, &self.p1, job))
    }
}

fn tag(etag: &str) -> IfMatch {
    IfMatch::Tags(vec![etag.to_owned()])
}

#[test]
fn of_two_drafts_of_one_base_only_one_becomes_the_head_without_a_merge() {
    let t = team();
    let (doc, first) = t.create(&t.editor_a, PATH, V1);
    let r1 = t.lab.publish(&first);
    let (_, etag0) = t.head(&doc);

    let da = t.new_draft(&t.editor_a, &doc);
    let de = t.new_draft(&t.editor_e, &doc);
    assert_eq!(da.base_revision_id.as_deref(), Some(r1.as_str()));
    assert_eq!(de.base_revision_id.as_deref(), Some(r1.as_str()));
    let a_text = V1.replace("24 giờ", "48 giờ");
    let e_text = V1.replace("Hoàn tiền trong", "Hoàn tiền tối đa trong");
    t.save(&t.editor_a, &da, &a_text).expect("A saves");
    t.save(&t.editor_e, &de, &e_text).expect("E saves");

    // A asks first; while A's job is pending, E cannot queue a competitor.
    let job_a = t
        .request(
            &t.editor_a,
            &doc,
            &da.id,
            Some(&r1),
            tag(&etag0),
            Some("key-a-000001"),
        )
        .expect("A accepted")
        .job;
    assert_eq!(job_a.state, "queued");
    assert_eq!(
        t.request(
            &t.editor_e,
            &doc,
            &de.id,
            Some(&r1),
            tag(&etag0),
            Some("key-e-000001")
        )
        .unwrap_err(),
        DocError::Conflict("publish_in_progress")
    );
    t.lab.run_worker();
    let (head, etag1) = t.head(&doc);
    let ra = head.expect("head");
    assert_ne!(ra, r1);
    assert_ne!(etag1, etag0);
    assert_eq!(
        t.job(&t.editor_a, &job_a.id).expect("job").state,
        "published"
    );

    // E, still holding the old ETag, is told the current one...
    assert_eq!(
        t.request(
            &t.editor_e,
            &doc,
            &de.id,
            Some(&r1),
            tag(&etag0),
            Some("key-e-000002")
        )
        .unwrap_err(),
        DocError::PreconditionFailed {
            current_etag: etag1.clone()
        }
    );
    // ...and with it, that the draft's base is no longer the head.
    assert_eq!(
        t.request(
            &t.editor_e,
            &doc,
            &de.id,
            Some(&r1),
            tag(&etag1),
            Some("key-e-000003")
        )
        .unwrap_err(),
        DocError::BaseChanged {
            head_revision_id: Some(ra.clone()),
            etag: etag1.clone()
        }
    );
    // E's text is kept for comparison; nothing was merged or lost.
    assert_eq!(t.draft_text(&t.editor_e, &de.id), e_text);
    assert_eq!(t.draft_text(&t.editor_a, &da.id), a_text);
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 2);

    // E redoes the change on the new head and publishes it.
    let rebased = t.new_draft(&t.editor_e, &doc);
    let merged = a_text.replace("Hoàn tiền trong", "Hoàn tiền tối đa trong");
    let rebased = t.save(&t.editor_e, &rebased, &merged).expect("save");
    let job_e = t
        .request(
            &t.editor_e,
            &doc,
            &rebased.id,
            Some(&ra),
            tag(&etag1),
            Some("key-e-000004"),
        )
        .expect("E accepted")
        .job;
    t.lab.run_worker();
    let job_e = t.job(&t.editor_e, &job_e.id).expect("job");
    assert_eq!(job_e.state, "published");
    let re = job_e.revision_id.expect("revision");
    let parent: Option<String> = t.lab.read(|conn| {
        conn.query_row(
            "SELECT parent_revision_id FROM revisions WHERE id = ?1",
            [&re],
            |row| row.get(0),
        )
    });
    assert_eq!(parent.as_deref(), Some(ra.as_str()), "history stays linear");
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 3);
}

#[test]
fn the_worker_refuses_a_job_whose_base_moved_after_it_was_accepted() {
    let t = team();
    let (doc, first) = t.create(&t.editor_a, PATH, V1);
    let r1 = t.lab.publish(&first);
    let (_, etag) = t.head(&doc);
    let draft = t.new_draft(&t.editor_a, &doc);
    t.save(&t.editor_a, &draft, "# Khác\n").expect("save");
    let job = t
        .request(
            &t.editor_a,
            &doc,
            &draft.id,
            Some(&r1),
            tag(&etag),
            Some("key-a-000009"),
        )
        .expect("accepted")
        .job;
    // Another head appears between acceptance and activation.
    let moved = doc.clone();
    t.lab.write(move |tx| {
        tx.execute(
            "UPDATE documents SET etag = 'moved-elsewhere' WHERE id = ?1",
            [&moved],
        )
    });
    t.lab.run_worker();
    let job = t.job(&t.editor_a, &job.id).expect("job");
    assert_eq!(
        (job.state.as_str(), job.error_code.as_deref()),
        ("conflict", Some("base_changed"))
    );
    assert_eq!(
        t.head(&doc).0.as_deref(),
        Some(r1.as_str()),
        "head unchanged"
    );
    // The draft is open again with its text, ready to be redone.
    assert_eq!(t.draft_text(&t.editor_a, &draft.id), "# Khác\n");
    let reopened: String = t.lab.read(|conn| {
        conn.query_row(
            "SELECT state FROM drafts WHERE id = ?1",
            [&draft.id],
            |row| row.get(0),
        )
    });
    assert_eq!(reopened, "open");
}

#[test]
fn retrying_after_a_timeout_creates_one_job_and_one_revision() {
    let t = team();
    let (doc, draft) = t.create(&t.editor_a, PATH, V1);
    let (_, etag) = t.head(&doc);

    let first = t
        .request(&t.editor_a, &doc, &draft, None, tag(&etag), Some(KEY))
        .expect("accepted");
    assert!(!first.replayed);
    // The reply was lost; the client sends exactly the same request again.
    let again = t
        .request(&t.editor_a, &doc, &draft, None, tag(&etag), Some(KEY))
        .expect("replayed");
    assert!(again.replayed);
    assert_eq!(again.job.id, first.job.id);

    t.lab.run_worker();
    // After publishing, the ETag changed; a late retry still gets the job.
    let late = t
        .request(&t.editor_a, &doc, &draft, None, tag(&etag), Some(KEY))
        .expect("replayed after publish");
    assert!(late.replayed);
    assert_eq!(late.job.id, first.job.id);
    assert_eq!(late.job.state, "published");
    assert!(late.job.revision_id.is_some());

    assert_eq!(t.lab.count("SELECT count(*) FROM jobs"), 1);
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 1);
    assert_eq!(
        t.lab
            .count("SELECT count(*) FROM outbox WHERE delivered_at IS NOT NULL"),
        1
    );

    // The same key for something else is refused, not silently reused.
    let other = t.new_draft(&t.editor_a, &doc);
    let (head, etag1) = t.head(&doc);
    assert_eq!(
        t.request(
            &t.editor_a,
            &doc,
            &other.id,
            head.as_deref(),
            tag(&etag1),
            Some(KEY)
        )
        .unwrap_err(),
        DocError::Conflict("idempotency_key_reused")
    );
    // Keys belong to one actor: another person's identical key is theirs.
    let (doc2, draft2) = t.create(&t.editor_e, "business/refund.md", V1);
    let (_, etag2) = t.head(&doc2);
    let theirs = t
        .request(&t.editor_e, &doc2, &draft2, None, tag(&etag2), Some(KEY))
        .expect("other actor");
    assert!(!theirs.replayed);

    // The key itself is never stored or audited, only a hash of it.
    let leaked = t.lab.count(
        "SELECT (SELECT count(*) FROM jobs WHERE idempotency_key_hash LIKE '%retry-key%'
                    OR payload_hash LIKE '%retry-key%')
              + (SELECT count(*) FROM outbox WHERE payload LIKE '%retry-key%')
              + (SELECT count(*) FROM audit WHERE coalesce(reason, '') LIKE '%retry-key%'
                    OR coalesce(request_id, '') LIKE '%retry-key%')",
    );
    assert_eq!(leaked, 0);

    // A replay decides access again: once removed, A learns nothing.
    t.lab.remove(&t.admin, &t.p1, &t.editor_a);
    assert_eq!(
        t.request(&t.editor_a, &doc, &draft, None, tag(&etag), Some(KEY))
            .unwrap_err(),
        DocError::Auth(AuthError::NotFound)
    );
}

#[test]
fn publishing_needs_a_key_the_current_etag_and_an_open_draft() {
    let t = team();
    let (doc, draft) = t.create(&t.editor_a, PATH, V1);
    let (_, etag) = t.head(&doc);
    for (key, expected) in [
        (None, DocError::Invalid("idempotency_key_required")),
        (Some("short"), DocError::Invalid("invalid_idempotency_key")),
        (
            Some("has space 1234"),
            DocError::Invalid("invalid_idempotency_key"),
        ),
    ] {
        assert_eq!(
            t.request(&t.editor_a, &doc, &draft, None, tag(&etag), key)
                .unwrap_err(),
            expected,
            "{key:?}"
        );
    }
    for (if_match, expected) in [
        (IfMatch::Missing, DocError::PreconditionRequired),
        (IfMatch::Any, DocError::PreconditionRequired),
        (
            tag("stale"),
            DocError::PreconditionFailed {
                current_etag: etag.clone(),
            },
        ),
    ] {
        assert_eq!(
            t.request(
                &t.editor_a,
                &doc,
                &draft,
                None,
                if_match,
                Some("key-pre-000001")
            )
            .unwrap_err(),
            expected
        );
    }
    // Readers cannot publish; nobody publishes a draft they cannot open.
    assert_eq!(
        t.request(
            &t.reader_b,
            &doc,
            &draft,
            None,
            tag(&etag),
            Some("key-b-000001")
        )
        .unwrap_err(),
        DocError::Auth(AuthError::Forbidden("role_required"))
    );
    assert_eq!(
        t.request(
            &t.editor_e,
            &doc,
            &draft,
            None,
            tag(&etag),
            Some("key-e-000001")
        )
        .unwrap_err(),
        DocError::Auth(AuthError::NotFound)
    );

    // While the job is pending the draft is locked: what was accepted is
    // what gets published.
    let accepted = t
        .request(
            &t.editor_a,
            &doc,
            &draft,
            None,
            tag(&etag),
            Some("key-a-000001"),
        )
        .expect("accepted");
    let view = t
        .lab
        .read(|conn| service::get_draft(conn, &t.editor_a, &t.p1, &draft))
        .expect("draft")
        .view;
    assert_eq!(view.state, "publishing");
    assert_eq!(
        t.save(&t.editor_a, &view, "# đổi sau khi gửi\n")
            .unwrap_err(),
        DocError::Conflict("publish_in_progress")
    );
    t.lab.run_worker();
    let job = t.job(&t.editor_a, &accepted.job.id).expect("job");
    assert_eq!(job.state, "published");
    let source = t
        .lab
        .read(|conn| service::get_source(conn, &t.reader_b, &t.p1, &doc))
        .expect("source");
    assert_eq!(source.bytes, V1.as_bytes());
    // Jobs are visible to their requester and project admins only.
    assert!(t.job(&t.admin, &job.id).is_ok());
    for who in [&t.editor_e, &t.reader_b] {
        assert_eq!(
            t.job(who, &job.id).unwrap_err(),
            DocError::Auth(AuthError::NotFound)
        );
    }
    assert_eq!(worker::run_until_idle(&t.lab.store, 10).expect("idle"), 0);
}

// ------------------------------------------------------------- L03-T04 ----

const V2: &str = "# Thanh toán\n\n## Hoàn tiền\nHoàn tiền trong 48 giờ.\n";

impl Team {
    /// The active snapshot and its (document, revision) entries.
    fn active(&self) -> (Option<String>, Vec<(String, String)>) {
        let project = self.p1.clone();
        self.lab.read(move |conn| {
            let snapshot: Option<String> = conn.query_row(
                "SELECT active_snapshot_id FROM projects WHERE id = ?1",
                [&project],
                |row| row.get(0),
            )?;
            let mut stmt = conn.prepare(
                "SELECT document_id, revision_id FROM snapshot_entries
                 WHERE snapshot_id = ?1 ORDER BY document_id",
            )?;
            let entries = stmt
                .query_map([&snapshot], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rag_store::rusqlite::Result<Vec<_>>>()?;
            Ok((snapshot, entries))
        })
    }

    /// Publishes `text` as a new head of `doc` through the worker.
    fn publish_text(&self, doc: &str, text: &str) -> String {
        let draft = self.new_draft(&self.editor_a, doc);
        self.save(&self.editor_a, &draft, text).expect("save");
        self.lab.publish(&draft.id)
    }

    /// Requests a publish of `text` on `doc` and returns the job id; the
    /// worker does not run.
    fn queue(&self, doc: &str, text: &str, key: &str) -> String {
        let draft = self.new_draft(&self.editor_a, doc);
        self.save(&self.editor_a, &draft, text).expect("save");
        let (head, etag) = self.head(doc);
        self.request(
            &self.editor_a,
            doc,
            &draft.id,
            head.as_deref(),
            tag(&etag),
            Some(key),
        )
        .expect("accepted")
        .job
        .id
    }

    fn job_state(&self, job: &str) -> (String, Option<String>) {
        let job = job.to_owned();
        self.lab.read(move |conn| {
            conn.query_row(
                "SELECT state, error_code FROM jobs WHERE id = ?1",
                [&job],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
        })
    }
}

#[test]
fn a_worker_stopped_at_any_step_resumes_and_never_serves_a_partial_snapshot() {
    for at in [
        worker::FailPoint::AfterClaim,
        worker::FailPoint::AfterIndex,
        worker::FailPoint::DuringActivation,
    ] {
        let t = team();
        let (doc, first) = t.create(&t.editor_a, PATH, V1);
        let r1 = t.lab.publish(&first);
        let before = t.active();
        let revisions = t.lab.count("SELECT count(*) FROM revisions");
        let job = t.queue(&doc, V2, "kill-test-0001");

        let fail = Some(worker::Fail {
            at,
            exit_code: None,
        });
        let stopped = loop {
            match worker::step(&t.lab.store, fail) {
                Ok(worker::Step::Advanced { .. }) => continue,
                Ok(worker::Step::Idle) => panic!("{at:?}: never reached"),
                Err(error) => break error,
            }
        };
        assert!(
            matches!(stopped, worker::WorkerError::FailPoint(p) if p == at),
            "{at:?}: {stopped:?}"
        );
        // Readers still get the old head from the old snapshot, whole.
        assert_eq!(t.active(), before, "{at:?}");
        assert_eq!(t.head(&doc).0.as_deref(), Some(r1.as_str()), "{at:?}");
        assert_eq!(
            t.lab.count("SELECT count(*) FROM revisions"),
            revisions,
            "{at:?}: no revision from a stopped job"
        );
        let (state, _) = t.job_state(&job);
        let expected = match at {
            worker::FailPoint::AfterClaim => "indexing",
            _ => "validating",
        };
        assert_eq!(state, expected, "{at:?}: the job waits where it stopped");

        // The next run finishes it once, with one new revision.
        t.lab.run_worker();
        assert_eq!(t.job_state(&job), ("published".to_owned(), None), "{at:?}");
        let (snapshot, entries) = t.active();
        assert_ne!(snapshot, before.0);
        let head = t.head(&doc).0.expect("head");
        assert_ne!(head, r1);
        assert_eq!(entries, vec![(doc.clone(), head)], "{at:?}");
        assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), revisions + 1);
        assert_eq!(
            t.lab
                .count("SELECT count(*) FROM outbox WHERE delivered_at IS NULL"),
            0
        );
    }
}

#[test]
fn two_files_published_at_once_both_stay_in_the_snapshot() {
    let t = team();
    let (x, x1) = t.create(&t.editor_a, "ops/x.md", V1);
    let (y, y1) = t.create(&t.editor_a, "ops/y.md", V1);
    t.lab.publish(&x1);
    t.lab.publish(&y1);
    let job_x = t.queue(&x, V2, "both-x-0001");
    let job_y = t.queue(&y, V2, "both-y-0001");
    // X is indexed against the current snapshot, then Y overtakes it and
    // activates first (another worker order), then X activates.
    assert!(matches!(
        worker::step(&t.lab.store, None).expect("claim"),
        worker::Step::Advanced { ref job_id, .. } if *job_id == job_x
    ));
    worker::step(&t.lab.store, None).expect("index X");
    assert_eq!(t.job_state(&job_x).0, "validating");
    let later = job_x.clone();
    t.lab.write(move |tx| {
        tx.execute(
            "UPDATE jobs SET created_at = '9999-12-31T00:00:00.000Z' WHERE id = ?1",
            [&later],
        )
    });
    for _ in 0..3 {
        worker::step(&t.lab.store, None).expect("Y");
    }
    assert_eq!(t.job_state(&job_y).0, "published");
    assert_eq!(t.job_state(&job_x).0, "validating");
    t.lab.run_worker();
    assert_eq!(t.job_state(&job_x).0, "published");
    let (_, entries) = t.active();
    let heads = vec![
        (x.clone(), t.head(&x).0.expect("x")),
        (y.clone(), t.head(&y).0.expect("y")),
    ];
    let mut entries = entries;
    entries.sort();
    let mut heads = heads;
    heads.sort();
    assert_eq!(entries, heads, "neither update was lost");
}

#[test]
fn withdrawing_during_a_job_cancels_it_and_the_document_never_returns() {
    let t = team();
    let (doc, first) = t.create(&t.editor_a, PATH, V1);
    t.lab.publish(&first);
    let job = t.queue(&doc, V2, "withdraw-test-0001");
    worker::step(&t.lab.store, None).expect("claim");
    worker::step(&t.lab.store, None).expect("index");
    assert_eq!(t.job_state(&job).0, "validating");
    let revisions = t.lab.count("SELECT count(*) FROM revisions");

    let (admin, project, d) = (t.admin.clone(), t.p1.clone(), doc.clone());
    let etag = t.head(&doc).1;
    let (_, cleanup) = t
        .lab
        .write(move |tx| {
            publish::withdraw(
                tx,
                &admin,
                &project,
                &d,
                &IfMatch::Tags(vec![etag]),
                "lab: thu hồi khi đang publish",
                None,
            )
        })
        .expect("withdraw");
    assert_eq!(
        t.job_state(&job),
        (
            "cancelled".to_owned(),
            Some("document_withdrawn".to_owned())
        )
    );
    let cleanup = cleanup.expect("cleanup job");
    t.lab.run_worker();
    assert_eq!(t.job_state(&cleanup.id).0, "published");
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), revisions);
    assert!(t.active().1.is_empty(), "the snapshot no longer has it");
    // Nothing brings it back: no read, draft, publish or rollback.
    let opened = t
        .lab
        .read(|conn| service::get_source(conn, &t.reader_b, &t.p1, &doc));
    assert_eq!(opened.unwrap_err(), DocError::Auth(AuthError::NotFound));
    let (editor, project, d) = (t.editor_a.clone(), t.p1.clone(), doc.clone());
    let draft = t
        .lab
        .write(move |tx| service::create_draft(tx, &editor, &project, &d, Some(V2), None, None));
    assert!(draft.is_err(), "{draft:?}");
    let (admin, project, d) = (t.admin.clone(), t.p1.clone(), doc.clone());
    let etag = t.head(&doc).1;
    let rollback = t.lab.write(move |tx| {
        let first: String = tx.query_row(
            "SELECT id FROM revisions WHERE document_id = ?1",
            [&d],
            |row| row.get(0),
        )?;
        publish::request_rollback(
            tx,
            &admin,
            &project,
            &d,
            &first,
            &IfMatch::Tags(vec![etag]),
            Some("rollback-test-0001"),
            None,
        )
    });
    assert_eq!(
        rollback.unwrap_err(),
        DocError::Conflict("document_withdrawn")
    );
}

#[test]
fn a_publish_cancelled_at_any_step_leaves_the_head_and_the_draft() {
    for steps in 0..3 {
        let t = team();
        let (doc, first) = t.create(&t.editor_a, PATH, V1);
        t.lab.publish(&first);
        let (head, active) = (t.head(&doc), t.active());
        let id = t.queue(&doc, V2, "cancel-test-0001");
        for _ in 0..steps {
            worker::step(&t.lab.store, None).expect("step");
        }
        let cancel = |who: &Principal| {
            let (who, project, id) = (who.clone(), t.p1.clone(), id.clone());
            t.lab
                .write(move |tx| publish::cancel_job(tx, &who, &project, &id, None))
        };
        // Another editor neither sees the job nor stops it.
        for who in [&t.editor_e, &t.reader_b] {
            assert_eq!(
                cancel(who).unwrap_err(),
                DocError::Auth(AuthError::NotFound)
            );
        }
        let done = cancel(&t.editor_a).expect("cancelled");
        assert_eq!(done.state, "cancelled", "after {steps} steps");
        assert_eq!(t.lab.run_worker(), 0);
        assert_eq!((t.head(&doc), t.active()), (head, active));
        // The draft is open again, and publishing it works.
        let draft = done.draft_id.expect("draft");
        assert_eq!(t.draft_text(&t.editor_a, &draft), V2);
        t.lab.publish(&draft);
        let finished = t.lab.read(|conn| {
            conn.query_row(
                "SELECT max(id) FROM jobs WHERE state = 'published'",
                [],
                |r| r.get::<_, String>(0),
            )
        });
        let (admin, project) = (t.admin.clone(), t.p1.clone());
        let late = t
            .lab
            .write(move |tx| publish::cancel_job(tx, &admin, &project, &finished, None));
        assert_eq!(late.unwrap_err(), DocError::Conflict("job_finished"));
    }
}

#[test]
fn a_withdrawal_cannot_be_cancelled() {
    let t = team();
    let (doc, first) = t.create(&t.editor_a, PATH, V1);
    t.lab.publish(&first);
    let etag = t.head(&doc).1;
    let (admin, project) = (t.admin.clone(), t.p1.clone());
    let refused = t.lab.write(move |tx| {
        let (_, job) = publish::withdraw(
            tx,
            &admin,
            &project,
            &doc,
            &IfMatch::Tags(vec![etag]),
            "lab: thu hồi",
            None,
        )?
        .expect("withdrawn");
        publish::cancel_job(tx, &admin, &project, &job.expect("job").id, None)
    });
    assert_eq!(
        refused.unwrap_err(),
        DocError::Conflict("job_not_cancellable")
    );
}

#[test]
fn rollback_publishes_a_new_revision_with_the_old_bytes() {
    let t = team();
    let (doc, first) = t.create(&t.editor_a, PATH, V1);
    let r1 = t.lab.publish(&first);
    let r2 = t.publish_text(&doc, V2);
    let rollback = |revision: &str, etag: String, key: &str| {
        let (who, project, d, r, key) = (
            t.editor_a.clone(),
            t.p1.clone(),
            doc.clone(),
            revision.to_owned(),
            key.to_owned(),
        );
        t.lab.write(move |tx| {
            publish::request_rollback(
                tx,
                &who,
                &project,
                &d,
                &r,
                &IfMatch::Tags(vec![etag]),
                Some(&key),
                None,
            )
        })
    };
    let (_, etag) = t.head(&doc);
    assert_eq!(
        rollback(&r2, etag.clone(), "rollback-0001").unwrap_err(),
        DocError::Conflict("already_head")
    );
    assert!(matches!(
        rollback(&r1, "stale".into(), "rollback-0002").unwrap_err(),
        DocError::PreconditionFailed { .. }
    ));
    let job = rollback(&r1, etag, "rollback-0003").expect("accepted").job;
    t.lab.run_worker();
    assert_eq!(t.job_state(&job.id).0, "published");
    let r3 = t.head(&doc).0.expect("head");
    assert!(r3 != r1 && r3 != r2, "a new revision, history kept");
    let (parent, source, state): (String, String, String) = t.lab.read(|conn| {
        conn.query_row(
            "SELECT parent_revision_id, source, state FROM revisions WHERE id = ?1",
            [&r3],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
    });
    assert_eq!(
        (parent.as_str(), source.as_str(), state.as_str()),
        (r2.as_str(), "rollback", "published")
    );
    let bytes = t
        .lab
        .read(|conn| service::get_source(conn, &t.reader_b, &t.p1, &doc))
        .expect("source")
        .bytes;
    assert_eq!(bytes, V1.as_bytes());
    // The old chunk set is reused: rolling back indexes nothing new.
    assert_eq!(
        t.lab
            .count("SELECT count(DISTINCT chunk_set_id) FROM snapshot_entries"),
        2
    );
    assert_eq!(t.lab.count("SELECT count(*) FROM chunk_sets"), 2);
}
