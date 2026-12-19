//! L03-T04 / K03 at the service level: the six required cases with a fixed
//! UTC clock, on illustrative P1 data. Cloud channels are simulated here
//! (their credentials arrive in L05); REST repeats the internal side.

#[path = "../../documents/tests/common/mod.rs"]
mod common;

use common::Lab;
use rag_auth::Principal;
use rag_auth::policy::Role;
use rag_documents::IfMatch;
use rag_documents::publish;
use rag_documents::rules::{self, NewRuleVersion, Origin};
use rag_documents::service::{self, NewDocument};
use rag_search::Channel;
use rag_search::service::{SearchRequest, SearchResponse, search};

const BASE: &str = "https://hub.lab.test:8443";
const V1: &str =
    "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong 24 giờ.\n";
const V2: &str =
    "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong 48 giờ.\n";
const V3: &str =
    "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong 72 giờ.\n";
const EXCEPTION: &str =
    "# Ngoại lệ\n\n## Hoàn tiền\nGiao dịch hoàn tiền giữ kết quả trong 7 ngày.\n";
const QUERY: &str = "Idempotency-Key giữ kết quả bao lâu";

const BEFORE: &str = "2026-12-31T23:59:59Z";
const AT: &str = "2027-01-01T00:00:00Z";
const LATER: &str = "2027-03-01T00:00:00Z";

struct P1 {
    lab: Lab,
    admin: Principal,
    reader: Principal,
    p1: String,
}

impl P1 {
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let reader = lab.user(&op, "reader-b");
        let p1 = lab.project(&op, "Payments", &admin);
        lab.add(&admin, &p1, &reader, Role::Reader);
        Self {
            lab,
            admin,
            reader,
            p1,
        }
    }

    /// Creates a document; publishes it unless `draft_only`.
    fn doc(&self, path: &str, text: &str, draft_only: bool) -> String {
        let (who, project, path, text) = (
            self.admin.clone(),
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
        if !draft_only {
            self.lab.publish(&draft.id);
        }
        doc.id
    }

    fn rule(
        &self,
        doc: &str,
        from: &str,
        supersedes: Option<&str>,
        requires: &[&str],
        origin: Origin,
    ) -> String {
        let (who, project, doc, from) = (
            self.admin.clone(),
            self.p1.clone(),
            doc.to_owned(),
            from.to_owned(),
        );
        let supersedes = supersedes.map(str::to_owned);
        let requires: Vec<String> = requires.iter().map(|d| (*d).to_owned()).collect();
        self.lab
            .write(move |tx| {
                let requires: Vec<&str> = requires.iter().map(String::as_str).collect();
                rules::approve(
                    tx,
                    &who,
                    &project,
                    &NewRuleVersion {
                        rule_id: "retention",
                        scope: "payments",
                        document_id: &doc,
                        effective_from: &from,
                        effective_to: None,
                        supersedes: supersedes.as_deref(),
                        requires: &requires,
                        origin,
                    },
                    None,
                )
            })
            .expect("approve")
            .id
    }

    fn find(&self, who: &Principal, channel: Channel, now: &str, k: usize) -> SearchResponse {
        self.lab
            .read(|conn| {
                search(
                    conn,
                    who,
                    &self.p1,
                    channel,
                    &SearchRequest {
                        query: QUERY,
                        k: Some(k),
                        ..SearchRequest::default()
                    },
                    BASE,
                    now,
                )
            })
            .expect("search")
    }

    fn docs(&self, now: &str) -> Vec<String> {
        docs(&self.find(&self.reader, Channel::Internal, now, 10))
    }

    fn set_channels(&self, doc: &str, channels: &str) {
        let (doc, channels) = (doc.to_owned(), channels.to_owned());
        self.lab.write(move |tx| {
            tx.execute(
                "UPDATE documents SET classification = 'cloud_allowed', allowed_channels = ?2
                 WHERE id = ?1",
                [&doc, &channels],
            )?;
            // The project opens both cloud channels; each document still
            // decides which of them may read it.
            tx.execute(
                "UPDATE projects SET cloud_channels = '[\"chatgpt\",\"claude_cloud\"]'",
                [],
            )
        });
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
                    "lab: thu hồi",
                    None,
                )
            })
            .expect("withdraw");
        self.lab.run_worker();
    }
}

fn docs(response: &SearchResponse) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for hit in &response.hits {
        if !out.contains(&hit.doc_id) {
            out.push(hit.doc_id.clone());
        }
    }
    out
}

/// A replaces nothing; B (another file) replaces A from 01/01/2027.
fn a_and_b(world: &P1, b_draft_only: bool, b_from: &str) -> (String, String) {
    let a = world.doc("policy/retention-v1.md", V1, false);
    let b = world.doc("policy/retention-v2.md", V2, b_draft_only);
    let va = world.rule(&a, "2026-01-01T00:00:00Z", None, &[], Origin::Approved);
    world.rule(&b, b_from, Some(&va), &[], Origin::Approved);
    (a, b)
}

#[test]
fn case1_the_replacement_takes_over_at_midnight_utc_without_a_new_publish() {
    let w = P1::new();
    let (a, b) = a_and_b(&w, false, AT);
    let revisions = w.lab.count("SELECT count(*) FROM revisions");
    assert_eq!(
        w.docs(BEFORE),
        std::slice::from_ref(&a),
        "23:59:59 → A (24 giờ)"
    );
    let before = w.find(&w.reader, Channel::Internal, BEFORE, 3);
    assert!(before.hits[0].excerpt.contains("24 giờ"));
    assert_eq!(
        w.docs(AT),
        std::slice::from_ref(&b),
        "00:00:00 → B (48 giờ)"
    );
    let at = w.find(&w.reader, Channel::Internal, AT, 3);
    assert!(at.hits[0].excerpt.contains("48 giờ"));
    assert_eq!(at.status, "ok");
    assert_eq!(w.docs(LATER), [b]);
    assert_eq!(
        w.lab.count("SELECT count(*) FROM revisions"),
        revisions,
        "nothing was published at the boundary"
    );
}

#[test]
fn case2_a_draft_or_future_replacement_leaves_the_current_rule() {
    // B is only a draft.
    let w = P1::new();
    let (a, _) = a_and_b(&w, true, AT);
    assert_eq!(w.docs(LATER), [a]);
    // B is published but starts later.
    let w = P1::new();
    let (a, b) = a_and_b(&w, false, "2027-06-01T00:00:00Z");
    assert_eq!(w.docs(LATER), [a], "B not yet in effect: A, and not B");
    assert_eq!(w.docs("2027-06-01T00:00:00Z"), [b]);
}

#[test]
fn case3_a_replacement_forbidden_on_a_channel_neither_revives_a_nor_shows() {
    let w = P1::new();
    let (a, b) = a_and_b(&w, false, AT);
    // A was shared with Claude cloud; B stays internal_only.
    w.set_channels(&a, "[\"claude_cloud\"]");
    let internal = w.find(&w.reader, Channel::Internal, LATER, 10);
    assert_eq!(docs(&internal), std::slice::from_ref(&b));
    for channel in [Channel::ClaudeCloud, Channel::Chatgpt] {
        let cloud = w.find(&w.reader, channel, LATER, 10);
        assert_eq!((cloud.status, cloud.hits.len()), ("no_match", 0));
        let shown = format!("{cloud:?}");
        assert!(!shown.contains(&b) && !shown.contains(&a) && !shown.contains("48 giờ"));
    }
    // Before B starts, A is still the rule on Claude cloud.
    assert_eq!(
        docs(&w.find(&w.reader, Channel::ClaudeCloud, BEFORE, 10)),
        [a]
    );
}

#[test]
fn case4_withdrawing_the_replacement_does_not_fall_back_to_a() {
    let w = P1::new();
    let (a, b) = a_and_b(&w, false, AT);
    assert_eq!(w.docs(LATER), std::slice::from_ref(&b));
    w.withdraw(&b);
    let after = w.find(&w.reader, Channel::Internal, LATER, 10);
    assert_eq!((after.status, after.hits.len()), ("no_match", 0));
    let admin = w.find(&w.admin, Channel::Internal, LATER, 10);
    assert!(!docs(&admin).contains(&a), "not even for the admin");
    assert_eq!(w.docs(BEFORE), [a], "history before B is unchanged");
}

#[test]
fn case5_migrated_conflicts_are_reported_with_both_sources() {
    let w = P1::new();
    let b = w.doc("policy/retention-v2.md", V2, false);
    let c = w.doc("policy/retention-v3.md", V3, false);
    w.rule(&b, AT, None, &[], Origin::Approved);
    w.rule(&c, AT, None, &[], Origin::Migrated);
    let found = w.find(&w.reader, Channel::Internal, LATER, 3);
    assert_eq!(found.status, "conflict");
    let mut got = docs(&found);
    got.sort();
    let mut want = vec![b.clone(), c.clone()];
    want.sort();
    assert_eq!(got, want);
    // With room for one source only, neither is given as the answer.
    let narrow = w.find(&w.reader, Channel::Internal, LATER, 1);
    assert_eq!(
        (narrow.status, narrow.truncated, narrow.hits.len()),
        ("insufficient_evidence", true, 0)
    );
    // If the reader cannot see C, there is no visible conflict: B alone.
    w.lab.write({
        let c = c.clone();
        move |tx| tx.execute("UPDATE documents SET restricted = 1 WHERE id = ?1", [&c])
    });
    let found = w.find(&w.reader, Channel::Internal, LATER, 3);
    assert_eq!((found.status, docs(&found)), ("ok", vec![b]));
}

#[test]
fn case6_a_rule_and_its_required_exception_come_together_or_not_at_all() {
    let w = P1::new();
    let d = w.doc("policy/retention-exceptions.md", EXCEPTION, false);
    let b = w.doc("policy/retention-v2.md", V2, false);
    w.rule(&b, AT, None, &[&d], Origin::Approved);

    let found = w.find(&w.reader, Channel::Internal, LATER, 3);
    assert_eq!(found.status, "ok");
    let lead = found.hits.iter().position(|h| h.doc_id == b).expect("B");
    let exception = found.hits.iter().position(|h| h.doc_id == d).expect("D");
    assert!(lead < exception);
    assert_eq!(found.hits[exception].relation, Some("required_by"));
    assert_eq!(
        found.hits[exception].related_doc_id.as_deref(),
        Some(b.as_str())
    );
    assert!(found.hits[exception].excerpt.contains("7 ngày"));
    // No room for the exception: the rule is not given alone.
    let narrow = w.find(&w.reader, Channel::Internal, LATER, 1);
    assert_eq!(
        (narrow.status, narrow.truncated, narrow.hits.len()),
        ("insufficient_evidence", true, 0)
    );
    assert!(narrow.warnings.contains(&"group_truncated"));

    // The reader loses access to D: B disappears with it, D is not hinted.
    w.lab.write({
        let d = d.clone();
        move |tx| tx.execute("UPDATE documents SET restricted = 1 WHERE id = ?1", [&d])
    });
    let reader = w.find(&w.reader, Channel::Internal, LATER, 10);
    // As if neither existed: no hint that something was held back.
    assert_eq!(
        (reader.status, reader.truncated, reader.warnings.len()),
        ("no_match", false, 0)
    );
    assert!(!docs(&reader).contains(&b) && !docs(&reader).contains(&d));
    assert!(!format!("{reader:?}").contains(&d));
    let admin = w.find(&w.admin, Channel::Internal, LATER, 10);
    assert!(docs(&admin).contains(&b) && docs(&admin).contains(&d));

    // D withdrawn between two searches: the next one shows neither.
    w.withdraw(&d);
    let admin = w.find(&w.admin, Channel::Internal, LATER, 10);
    assert!(!docs(&admin).contains(&b) && !docs(&admin).contains(&d));
}
