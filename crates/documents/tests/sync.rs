//! L08-T01: syncing a project's index and cleaning up after it. A sync of
//! an unchanged project builds nothing and keeps the snapshot, a missing or
//! broken chunk set is built again, a draft is never published by it, only
//! project admins may ask; the clean-up frees what nothing reads and leaves
//! the rest. Temporary store, lab accounts only.

mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::publish::{self, Accepted};
use rag_documents::service::{self, NewDocument};
use rag_documents::{DocError, IfMatch, sync, worker};
use rag_index::cleanup::{self, Cleaned};
use rag_index::runs::{self, ChunkCounts, RunView};

const REFUNDS: &str = "# Hoàn tiền\n\n## Thẻ\nHoàn tiền về thẻ trong 7 ngày.\n\n## Ví\nHoàn tiền về ví trong 24 giờ.\n";
const REFUNDS_V2: &str = "# Hoàn tiền\n\n## Thẻ\nHoàn tiền về thẻ trong 5 ngày.\n\n## Ví\nHoàn tiền về ví trong 24 giờ.\n";
const SHIPPING: &str = "# Giao hàng\n\nGiao trong ngày nếu đặt trước 11 giờ.\n";

struct Team {
    lab: Lab,
    op: Principal,
    admin: Principal,
    editor: Principal,
    reader: Principal,
    p1: String,
}

fn team() -> Team {
    let lab = Lab::new();
    let op = lab.operator();
    let admin = lab.user(&op, "admin1");
    let editor = lab.user(&op, "editor-a");
    let reader = lab.user(&op, "reader-b");
    let p1 = lab.project(&op, "Payments", &admin);
    lab.add(&admin, &p1, &editor, Role::Editor);
    lab.add(&admin, &p1, &reader, Role::Reader);
    Team {
        lab,
        op,
        admin,
        editor,
        reader,
        p1,
    }
}

impl Team {
    /// Creates a document; returns it with its unpublished draft.
    fn create(&self, path: &str, text: &str) -> (String, String) {
        let (who, project) = (self.editor.clone(), self.p1.clone());
        let (path, text) = (path.to_owned(), text.to_owned());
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

    fn published(&self, path: &str, text: &str) -> (String, String) {
        let (doc, draft) = self.create(path, text);
        let revision = self.lab.publish(&draft);
        (doc, revision)
    }

    /// A draft of `doc` holding `text`.
    fn draft(&self, doc: &str, text: &str) -> String {
        let (who, project) = (self.editor.clone(), self.p1.clone());
        let (doc, text) = (doc.to_owned(), text.to_owned());
        self.lab
            .write(move |tx| {
                let draft = service::create_draft(tx, &who, &project, &doc, None, None, None)?
                    .expect("draft");
                service::save_draft(
                    tx,
                    &who,
                    &project,
                    &draft.id,
                    &IfMatch::Tags(vec![draft.etag.clone()]),
                    &text,
                    None,
                    None,
                )
            })
            .expect("save")
            .id
    }

    fn ask(&self, who: &Principal, key: Option<&str>) -> Result<Accepted, DocError> {
        let (who, project, key) = (who.clone(), self.p1.clone(), key.map(str::to_owned));
        self.lab
            .write(move |tx| sync::request_sync(tx, &who, &project, key.as_deref(), Some("req")))
    }

    /// Runs a sync to its end; returns its run.
    fn sync(&self) -> RunView {
        let key = format!("sync-{}", uuid::Uuid::new_v4());
        let job = self.ask(&self.admin, Some(&key)).expect("accepted").job;
        assert_eq!(
            (job.kind.as_str(), job.state.as_str()),
            ("sync", "queued"),
            "{job:?}"
        );
        self.lab.run_worker();
        self.run(&job.id)
    }

    fn run(&self, id: &str) -> RunView {
        self.lab
            .read(|conn| runs::get(conn, &self.p1, id))
            .expect("run")
    }

    fn latest(&self) -> RunView {
        self.lab
            .read(|conn| runs::list(conn, &self.p1, 1))
            .remove(0)
    }

    fn snapshot(&self) -> String {
        self.lab.read(|conn| {
            conn.query_row(
                "SELECT active_snapshot_id FROM projects WHERE id = ?1",
                [&self.p1],
                |row| row.get(0),
            )
        })
    }

    fn sql(&self, sql: &'static str) {
        self.lab.write(move |tx| tx.execute_batch(sql));
    }

    fn clean(&self, keep_hours: u32) -> Cleaned {
        let mut all = Cleaned::default();
        loop {
            let done = self.lab.write(move |tx| cleanup::step(tx, keep_hours));
            if done.is_empty() {
                break;
            }
            all.add(done);
        }
        // The keyword index must match the chunks that are left.
        self.lab.write(|tx| {
            tx.execute_batch("INSERT INTO chunks_fts(chunks_fts) VALUES ('integrity-check')")
        });
        for orphans in [
            "SELECT count(*) FROM chunks_fts WHERE rowid NOT IN (SELECT pk FROM chunks)",
            "SELECT count(*) FROM chunks WHERE pk NOT IN (SELECT rowid FROM chunks_fts)",
            "SELECT count(*) FROM snapshot_entries WHERE chunk_set_id NOT IN (SELECT id FROM chunk_sets)",
        ] {
            assert_eq!(self.lab.count(orphans), 0, "{orphans}");
        }
        all
    }

    /// Publishes `revision` again and runs the job.
    fn rollback(&self, doc: &str, revision: &str) {
        let (who, project) = (self.admin.clone(), self.p1.clone());
        let (doc, revision) = (doc.to_owned(), revision.to_owned());
        self.lab
            .write(move |tx| {
                let etag: String =
                    tx.query_row("SELECT etag FROM documents WHERE id = ?1", [&doc], |row| {
                        row.get(0)
                    })?;
                publish::request_rollback(
                    tx,
                    &who,
                    &project,
                    &doc,
                    &revision,
                    &IfMatch::Tags(vec![etag]),
                    Some("rollback-key-1"),
                    None,
                )
            })
            .expect("rollback");
        self.lab.run_worker();
    }

    fn withdraw(&self, doc: &str) {
        let (who, project, doc) = (self.admin.clone(), self.p1.clone(), doc.to_owned());
        self.lab
            .write(move |tx| {
                let etag: String =
                    tx.query_row("SELECT etag FROM documents WHERE id = ?1", [&doc], |row| {
                        row.get(0)
                    })?;
                publish::withdraw(
                    tx,
                    &who,
                    &project,
                    &doc,
                    &IfMatch::Tags(vec![etag]),
                    "hết hiệu lực",
                    None,
                )
            })
            .expect("withdraw");
    }
}

fn counts(total: i64, new: i64, reused: i64, removed: i64) -> ChunkCounts {
    ChunkCounts {
        total,
        new,
        reused,
        removed,
    }
}

#[test]
fn every_run_records_what_it_indexed_reused_and_removed() {
    let t = team();
    let (refunds, first) = t.published("policy/refunds.md", REFUNDS);
    let run = t.latest();
    assert_eq!(
        (run.kind.as_str(), run.state.as_str()),
        ("publish", "published")
    );
    assert_eq!(run.path.as_deref(), Some("policy/refunds.md"));
    assert_eq!(run.chunks, counts(2, 2, 0, 0));
    assert_eq!(run.snapshot_id, Some(t.snapshot()));

    // The same text under another path is another input; one changed
    // section is one new chunk, and one that is no longer served.
    t.published("policy/shipping.md", SHIPPING);
    assert_eq!(t.latest().chunks, counts(1, 1, 0, 0));
    t.lab.publish(&t.draft(&refunds, REFUNDS_V2));
    assert_eq!(t.latest().chunks, counts(2, 1, 1, 1));

    // Back to the first revision: its chunk set is still there.
    t.rollback(&refunds, &first);
    let run = t.latest();
    assert_eq!(
        (run.kind.as_str(), run.state.as_str()),
        ("rollback", "published")
    );
    assert_eq!(run.chunks, counts(2, 0, 2, 1));

    t.withdraw(&refunds);
    t.lab.run_worker();
    let run = t.latest();
    assert_eq!(run.kind, "withdraw");
    assert_eq!(run.chunks, counts(0, 0, 0, 2));
}

#[test]
fn syncing_an_unchanged_project_builds_nothing_and_keeps_the_snapshot() {
    let t = team();
    // Before anything is published there is nothing to serve.
    let empty = t.sync();
    assert_eq!(
        (empty.state.as_str(), empty.snapshot_id),
        ("published", None)
    );
    assert_eq!(empty.chunks, counts(0, 0, 0, 0));

    let (refunds, _) = t.published("policy/refunds.md", REFUNDS);
    t.published("policy/shipping.md", SHIPPING);
    // A draft waits: a sync must not publish it.
    t.draft(&refunds, REFUNDS_V2);
    let before = t.snapshot();
    let sets = "SELECT count(*) FROM chunk_sets";
    let (snapshots, chunk_sets, revisions) = (
        t.lab.count("SELECT count(*) FROM snapshots"),
        t.lab.count(sets),
        t.lab.count("SELECT count(*) FROM revisions"),
    );
    for _ in 0..3 {
        let run = t.sync();
        assert_eq!(run.state, "published");
        assert_eq!(run.chunks, counts(3, 0, 3, 0));
        assert_eq!(run.snapshot_id.as_deref(), Some(before.as_str()));
        assert_eq!((run.document_id, run.path), (None, None));
    }
    assert_eq!(t.snapshot(), before);
    assert_eq!(t.lab.count("SELECT count(*) FROM snapshots"), snapshots);
    assert_eq!(t.lab.count(sets), chunk_sets);
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), revisions);
}

#[test]
fn a_sync_rebuilds_missing_and_broken_chunks_and_only_those() {
    let t = team();
    t.published("policy/refunds.md", REFUNDS);
    t.published("policy/shipping.md", SHIPPING);
    let before = t.snapshot();

    // One document was indexed by an older chunker, another lost a chunk.
    t.sql(
        "INSERT INTO chunk_sets (id, project_id, blob_hash, path, chunker, chunk_count, created_at)
             SELECT 'old-set', project_id, blob_hash, path, 'md-lines-v0', 1, created_at
             FROM chunk_sets WHERE path = 'policy/shipping.md';
         UPDATE snapshot_entries SET chunk_set_id = 'old-set' WHERE chunk_set_id =
             (SELECT id FROM chunk_sets WHERE path = 'policy/shipping.md' AND chunker <> 'md-lines-v0');
         UPDATE jobs SET chunk_set_id = NULL;
         DELETE FROM chunk_sets WHERE path = 'policy/shipping.md' AND chunker <> 'md-lines-v0';
         DELETE FROM chunks WHERE pk = (SELECT max(c.pk) FROM chunks c JOIN chunk_sets s
             ON s.id = c.chunk_set_id WHERE s.path = 'policy/refunds.md');",
    );
    let run = t.sync();
    assert_eq!(run.state, "published");
    assert_eq!(run.chunks.total, 3, "both documents are whole again");
    assert_ne!(
        t.snapshot(),
        before,
        "the replaced chunk set needs a new snapshot"
    );
    assert_eq!(
        t.lab.count(
            "SELECT count(*) FROM snapshot_entries e JOIN projects p ON p.active_snapshot_id = e.snapshot_id
             JOIN chunk_sets s ON s.id = e.chunk_set_id WHERE s.chunker = 'md-lines-v0'"
        ),
        0
    );
    let again = t.sync();
    assert_eq!(again.chunks, counts(3, 0, 3, 0), "nothing is left to do");
}

#[test]
fn only_project_admins_sync_one_at_a_time_and_a_retry_is_the_same_job() {
    let t = team();
    t.published("policy/refunds.md", REFUNDS);
    let runs = t.lab.count("SELECT count(*) FROM index_runs");
    for who in [&t.editor, &t.reader] {
        assert!(matches!(
            t.ask(who, Some("sync-key-0001")),
            Err(DocError::Auth(AuthError::Forbidden(_)))
        ));
    }
    // The Hub operator is not a member: the project does not exist for
    // them.
    assert!(matches!(
        t.ask(&t.op, Some("sync-key-0001")),
        Err(DocError::Auth(AuthError::NotFound))
    ));
    assert!(t.ask(&t.admin, None).is_err(), "a key is required");
    assert_eq!(t.lab.count("SELECT count(*) FROM index_runs"), runs);

    let first = t.ask(&t.admin, Some("sync-key-0001")).expect("accepted");
    let retry = t.ask(&t.admin, Some("sync-key-0001")).expect("same job");
    assert_eq!(
        (first.job.id.as_str(), retry.replayed),
        (retry.job.id.as_str(), true)
    );
    assert!(matches!(
        t.ask(&t.admin, Some("sync-key-0002")),
        Err(DocError::Conflict("sync_in_progress"))
    ));
    t.lab.run_worker();
    let retry = t.ask(&t.admin, Some("sync-key-0001")).expect("same job");
    assert_eq!(
        (retry.job.id, retry.job.state.as_str()),
        (first.job.id, "published")
    );
    assert!(t.ask(&t.admin, Some("sync-key-0002")).is_ok());

    // Reading runs asks for the same permission.
    for (who, seen) in [(&t.admin, true), (&t.editor, false), (&t.reader, false)] {
        let view = t.lab.read(|conn| sync::overview(conn, who, &t.p1, 10));
        assert_eq!(view.is_ok(), seen, "{}", who.login);
    }
}

#[test]
fn a_sync_cancelled_between_two_steps_stops_and_changes_nothing_served() {
    let t = team();
    // More documents than one step rebuilds, all of them broken.
    for n in 0..25 {
        t.published(
            &format!("policy/{n}.md"),
            &format!("# Mục {n}\n\nNội dung {n}.\n"),
        );
    }
    let before = t.snapshot();
    t.lab
        .write(|tx| {
            tx.execute("DELETE FROM chunks", [])?;
            Ok(Ok::<_, DocError>(()))
        })
        .expect("break");
    let job = t
        .ask(&t.admin, Some("sync-key-0001"))
        .expect("accepted")
        .job;
    for _ in 0..2 {
        worker::step(&t.lab.store, None).expect("step");
    }
    let (state, chunks) = (t.run(&job.id).state, "SELECT count(*) FROM chunks");
    let built = t.lab.count(chunks);
    assert_eq!(state, "indexing");
    assert!(built > 0 && built < 25, "one step only: {built}");

    let cancel = |who: &Principal| {
        let (who, project, id) = (who.clone(), t.p1.clone(), job.id.clone());
        t.lab
            .write(move |tx| publish::cancel_job(tx, &who, &project, &id, Some("req")))
    };
    // The job is not theirs: it does not exist for them.
    for who in [&t.editor, &t.reader, &t.op] {
        assert!(matches!(
            cancel(who),
            Err(DocError::Auth(AuthError::NotFound))
        ));
    }
    let done = cancel(&t.admin).expect("cancelled");
    assert_eq!(
        (done.state.as_str(), done.error_code.as_deref()),
        ("cancelled", Some("cancelled_on_request"))
    );
    assert_eq!(cancel(&t.admin).expect("again"), done, "twice is once");
    assert_eq!(t.lab.run_worker(), 0, "nothing goes on");
    assert_eq!(t.lab.count(chunks), built);
    assert_eq!(t.snapshot(), before);
    assert_eq!(
        t.lab
            .count("SELECT count(*) FROM audit WHERE action = 'job.cancel' AND result = 'ok'"),
        1
    );
    // The next sync does the rest.
    let run = t.sync();
    assert_eq!((run.state.as_str(), run.chunks.total), ("published", 25));
}

#[test]
fn a_document_published_or_withdrawn_during_a_sync_ends_up_right() {
    let t = team();
    let (refunds, _) = t.published("policy/refunds.md", REFUNDS);
    let (shipping, _) = t.published("policy/shipping.md", SHIPPING);
    let job = t
        .ask(&t.admin, Some("sync-key-0001"))
        .expect("accepted")
        .job;
    // The sync gets as far as indexing, then one document goes away and
    // another changes.
    let step = worker::step(&t.lab.store, None).expect("step");
    assert!(matches!(step, worker::Step::Advanced { .. }));
    t.withdraw(&shipping);
    let draft = t.draft(&refunds, REFUNDS_V2);
    t.lab.publish(&draft);
    t.lab.run_worker();
    assert_eq!(t.run(&job.id).state, "published");
    let served: Vec<String> = t.lab.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT c.source_text FROM projects p JOIN snapshot_entries e
             ON e.snapshot_id = p.active_snapshot_id JOIN chunks c ON c.chunk_set_id = e.chunk_set_id
             ORDER BY c.ordinal",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        rows.collect()
    });
    assert_eq!(
        served,
        [
            "Hoàn tiền về thẻ trong 5 ngày.",
            "Hoàn tiền về ví trong 24 giờ."
        ]
    );
}

#[test]
fn the_clean_up_frees_what_nothing_reads_and_nothing_else() {
    let t = team();
    let (refunds, first) = t.published("policy/refunds.md", REFUNDS);
    let (shipping, _) = t.published("policy/shipping.md", SHIPPING);
    t.lab.publish(&t.draft(&refunds, REFUNDS_V2));
    let active = t.snapshot();
    let chunks = "SELECT count(*) FROM chunks";
    assert_eq!(t.lab.count(chunks), 5);

    // Replaced a moment ago: a chunk of the old snapshot must still answer
    // "stale", so nothing goes yet.
    assert_eq!(t.clean(24), Cleaned::default());
    assert_eq!(t.lab.count(chunks), 5);

    // Past the keeping time, but a job is running: still nothing.
    let pending = t.ask(&t.admin, Some("sync-key-0001")).expect("accepted");
    assert_eq!(t.clean(0), Cleaned::default());
    t.lab.run_worker();
    assert_eq!(t.run(&pending.job.id).state, "published");

    let done = t.clean(0);
    assert_eq!(done.chunk_sets, 1, "only the replaced text: {done:?}");
    assert_eq!(t.lab.count(chunks), 3);
    assert_eq!(t.snapshot(), active);
    assert_eq!(
        t.sync().chunks,
        counts(3, 0, 3, 0),
        "what is served is whole"
    );

    // A withdrawn document leaves at once, whatever the keeping time.
    t.withdraw(&shipping);
    t.lab.run_worker();
    let done = t.clean(24);
    assert_eq!(done.chunk_sets, 1, "{done:?}");
    assert_eq!(t.lab.count(chunks), 2);

    // History is not index: every revision is still there, and going back
    // to the first one indexes its text again.
    assert_eq!(t.lab.count("SELECT count(*) FROM revisions"), 3);
    t.rollback(&refunds, &first);
    assert_eq!(t.latest().chunks, counts(2, 1, 1, 1));
}
