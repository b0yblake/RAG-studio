//! L12-T01: the profile of a document. Who may propose and who may approve,
//! codes and intervals that are refused, publishing that waits for approval,
//! relations a person may not see, and sources that changed since they were
//! checked. Lab data only.

mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::profiles::{self, Decision, Kind, NewProfile, Report};
use rag_documents::publish::{self, PublishRequest};
use rag_documents::service::{self, NewDocument};
use rag_documents::{DocError, IfMatch};

const JAN_2026: &str = "2026-01-01T00:00:00Z";
const JAN_2027: &str = "2027-01-01T00:00:00Z";
const JAN_2028: &str = "2028-01-01T00:00:00Z";

struct Fx {
    lab: Lab,
    op: Principal,
    admin: Principal,
    editor: Principal,
    other: Principal,
    reader: Principal,
    p1: String,
}

/// A proposal, owned so it can move into a write.
#[derive(Clone)]
struct Ask {
    kind: Kind,
    code: String,
    scope: String,
    owner: Option<String>,
    source: String,
    tests: String,
    from: String,
    to: Option<String>,
    supersedes: Option<String>,
    requires: Vec<String>,
    checked: Vec<String>,
}

fn ask(code: &str, from: &str) -> Ask {
    Ask {
        kind: Kind::Business,
        code: code.into(),
        scope: "toàn dự án".into(),
        owner: None,
        source: "Biên bản họp 12/2026".into(),
        tests: String::new(),
        from: from.into(),
        to: None,
        supersedes: None,
        requires: Vec::new(),
        checked: Vec::new(),
    }
}

impl Fx {
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let editor = lab.user(&op, "editor-a");
        let other = lab.user(&op, "editor-e");
        let reader = lab.user(&op, "reader-b");
        let p1 = lab.project(&op, "Payments", &admin);
        lab.add(&admin, &p1, &editor, Role::Editor);
        lab.add(&admin, &p1, &other, Role::Editor);
        lab.add(&admin, &p1, &reader, Role::Reader);
        Self {
            lab,
            op,
            admin,
            editor,
            other,
            reader,
            p1,
        }
    }

    /// A document of the editor's (or, when restricted, of the admin's);
    /// returns its id and its first draft's.
    fn doc(&self, path: &str, restricted: bool, published: bool) -> (String, String) {
        let who = if restricted {
            &self.admin
        } else {
            &self.editor
        };
        let (who, project, path) = (who.clone(), self.p1.clone(), path.to_owned());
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
                        content: &format!("# {path}\n\nNội dung.\n"),
                        sha256: None,
                        restricted,
                    },
                    None,
                )
            })
            .expect("create");
        if published {
            self.lab.publish(&draft.id);
        }
        (doc.id, draft.id)
    }

    fn report(&self, who: &Principal, doc: &str) -> Result<Report, DocError> {
        self.lab
            .read(|conn| profiles::report(conn, who, &self.p1, doc))
    }

    fn etag(&self, who: &Principal, doc: &str) -> String {
        self.report(who, doc).expect("report").etag
    }

    fn propose_at(
        &self,
        who: &Principal,
        doc: &str,
        etag: &str,
        ask: &Ask,
    ) -> Result<Report, DocError> {
        let (who, project, doc, ask) = (who.clone(), self.p1.clone(), doc.to_owned(), ask.clone());
        let tag = IfMatch::Tags(vec![etag.to_owned()]);
        self.lab.write(move |tx| {
            profiles::propose(
                tx,
                &who,
                &project,
                &doc,
                &tag,
                &NewProfile {
                    kind: ask.kind,
                    code: &ask.code,
                    scope: &ask.scope,
                    owner_id: ask.owner.as_deref(),
                    source: &ask.source,
                    tests: &ask.tests,
                    effective_from: &ask.from,
                    effective_to: ask.to.as_deref(),
                    supersedes: ask.supersedes.as_deref(),
                    requires: &ask.requires,
                    checked: &ask.checked,
                },
                None,
            )
        })
    }

    fn propose(&self, who: &Principal, doc: &str, ask: &Ask) -> Result<Report, DocError> {
        let etag = self.report(who, doc).map(|r| r.etag).unwrap_or_default();
        self.propose_at(who, doc, &etag, ask)
    }

    fn decide(
        &self,
        who: &Principal,
        doc: &str,
        decision: Decision<'static>,
    ) -> Result<Report, DocError> {
        let etag = self.etag(who, doc);
        let (who, project, doc) = (who.clone(), self.p1.clone(), doc.to_owned());
        self.lab.write(move |tx| {
            let tag = IfMatch::Tags(vec![etag]);
            profiles::decide(tx, &who, &project, &doc, &tag, decision, None)
        })
    }

    /// Proposed by the editor and approved by the admin.
    fn settle(&self, doc: &str, ask: &Ask) -> Report {
        self.propose(&self.editor, doc, ask).expect("proposed");
        self.decide(&self.admin, doc, Decision::Approve)
            .expect("approved")
    }

    fn request_publish(&self, doc: &str, draft: &str) -> Result<(), DocError> {
        let (who, project, doc, draft) = (
            self.editor.clone(),
            self.p1.clone(),
            doc.to_owned(),
            draft.to_owned(),
        );
        self.lab.write(move |tx| {
            let (etag, base): (String, Option<String>) = tx.query_row(
                "SELECT etag, head_revision_id FROM documents WHERE id = ?1",
                [&doc],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let asked = publish::request_publish(
                tx,
                &who,
                &project,
                &PublishRequest {
                    document_id: &doc,
                    draft_id: &draft,
                    base_revision_id: base.as_deref(),
                    if_match: &IfMatch::Tags(vec![etag]),
                    idempotency_key: Some(&format!("profile-{}", uuid::Uuid::new_v4())),
                },
                None,
            )?;
            Ok(asked.map(|_| ()))
        })
    }
}

fn conflict<T: std::fmt::Debug>(result: Result<T, DocError>) -> &'static str {
    match result {
        Err(DocError::Conflict(code)) => code,
        other => panic!("not a conflict: {other:?}"),
    }
}

fn invalid<T: std::fmt::Debug>(result: Result<T, DocError>) -> &'static str {
    match result {
        Err(DocError::Invalid(code)) => code,
        other => panic!("not invalid: {other:?}"),
    }
}

#[test]
fn a_writer_proposes_an_admin_approves_and_everyone_sees_their_part() {
    let f = Fx::new();
    let (doc, _) = f.doc("business/luu.md", false, true);

    // Readers and other people propose nothing; an editor approves nothing.
    assert_eq!(
        f.propose(&f.reader, &doc, &ask("PAY-RET", JAN_2026))
            .unwrap_err(),
        DocError::Auth(AuthError::Forbidden("role_required"))
    );
    let said = f
        .propose(&f.editor, &doc, &ask("PAY-RET", JAN_2026))
        .expect("proposed");
    assert!(said.approved.is_none() && !said.can_decide && said.can_propose);
    let waiting = said.proposed.expect("waiting");
    assert_eq!(
        (waiting.code.as_str(), waiting.owner.name.as_str()),
        ("PAY-RET", "editor-a")
    );
    assert_eq!(f.lab.count("SELECT count(*) FROM rule_versions"), 0);
    for decision in [Decision::Approve, Decision::Reject { reason: "x" }] {
        assert_eq!(
            f.decide(&f.editor, &doc, decision).unwrap_err(),
            DocError::Auth(AuthError::Forbidden("role_required"))
        );
    }

    // A reader is not told that something waits, not even by the tag.
    let before = f.etag(&f.reader, &doc);
    let seen = f.report(&f.reader, &doc).expect("reader");
    assert!(seen.proposed.is_none() && seen.history.is_empty());
    assert_ne!(before, f.etag(&f.editor, &doc));

    let done = f
        .decide(&f.admin, &doc, Decision::Approve)
        .expect("approved");
    let approved = done.approved.expect("approved");
    assert_eq!(approved.decided_by.as_deref(), Some("admin1"));
    assert_eq!(done.kind.as_deref(), Some("business"));
    assert!(done.proposed.is_none() && done.can_decide);
    assert_eq!(
        f.lab.count(
            "SELECT count(*) FROM rule_versions
             WHERE rule_id = 'PAY-RET' AND scope = 'toàn dự án' AND origin = 'approved'"
        ),
        1
    );
    let seen = f.report(&f.reader, &doc).expect("reader");
    assert_eq!(seen.approved.expect("shown").code, "PAY-RET");
    assert_eq!(
        f.report(&f.op, &doc).unwrap_err(),
        AuthError::NotFound.into()
    );

    // A change waits in turn; the approved one stays in force until then.
    let mut later = ask("PAY-RET", JAN_2026);
    later.to = Some(JAN_2028.into());
    f.propose(&f.other, &doc, &later).expect("proposed");
    assert_eq!(
        f.lab
            .count("SELECT count(*) FROM rule_versions WHERE effective_to IS NULL"),
        1
    );
    let refused = f
        .decide(
            &f.admin,
            &doc,
            Decision::Reject {
                reason: "Chưa chốt",
            },
        )
        .expect("rejected");
    assert_eq!(refused.history[0].state, "rejected");
    assert_eq!(refused.history[0].reason.as_deref(), Some("Chưa chốt"));
    assert_eq!(refused.approved.expect("kept").effective_to, None);
    let changed = f.settle(&doc, &later);
    assert_eq!(
        changed.approved.expect("new").effective_to.as_deref(),
        Some(JAN_2028)
    );
    assert_eq!(changed.history.len(), 2, "rejected, then replaced");
    assert_eq!(f.lab.count("SELECT count(*) FROM rule_versions"), 1);
    assert_eq!(
        f.lab.count(
            "SELECT count(*) FROM audit WHERE action IN ('profile.propose', 'profile.approve',
             'profile.reject') AND result = 'ok'"
        ),
        6
    );
}

#[test]
fn codes_intervals_and_missing_facts_are_refused() {
    let f = Fx::new();
    let (doc, _) = f.doc("business/a.md", false, true);
    let base = ask("PAY-RET", JAN_2026);
    for (bad, code) in [
        (
            Ask {
                code: "PAY RET".into(),
                ..base.clone()
            },
            "invalid_code",
        ),
        (
            Ask {
                scope: "  ".into(),
                ..base.clone()
            },
            "invalid_scope",
        ),
        (
            Ask {
                source: " \n ".into(),
                ..base.clone()
            },
            "source_required",
        ),
        (
            Ask {
                source: "a\u{7}b".into(),
                ..base.clone()
            },
            "invalid_text",
        ),
        (
            Ask {
                from: "2027-02-30T00:00:00Z".into(),
                ..base.clone()
            },
            "invalid_effective_time",
        ),
        (
            Ask {
                from: "2027-01-01".into(),
                ..base.clone()
            },
            "invalid_effective_time",
        ),
        (
            Ask {
                to: Some(JAN_2026.into()),
                ..base.clone()
            },
            "invalid_effective_range",
        ),
        (
            Ask {
                checked: vec![doc.clone()],
                ..base.clone()
            },
            "checked_itself",
        ),
        (
            Ask {
                owner: Some("nobody".into()),
                ..base.clone()
            },
            "owner_not_member",
        ),
        (
            Ask {
                kind: Kind::Bug,
                tests: "t".into(),
                ..base.clone()
            },
            "checked_required",
        ),
    ] {
        // As the admin, so that naming another owner is allowed at all.
        assert_eq!(invalid(f.propose(&f.admin, &doc, &bad)), code);
    }
    let (other, _) = f.doc("business/b.md", false, true);
    let bug = Ask {
        kind: Kind::Bug,
        checked: vec![other.clone()],
        ..base.clone()
    };
    assert_eq!(invalid(f.propose(&f.editor, &doc, &bug)), "tests_required");
    assert_eq!(f.lab.count("SELECT count(*) FROM profiles"), 0);

    // The same code twice in one time is refused at the proposal, and again
    // at the approval when both were proposed before either was approved.
    let (third, _) = f.doc("business/c.md", false, true);
    f.propose(&f.editor, &doc, &base).expect("first");
    f.propose(&f.editor, &other, &base)
        .expect("not approved yet");
    f.decide(&f.admin, &doc, Decision::Approve)
        .expect("approved");
    assert_eq!(
        conflict(f.decide(&f.admin, &other, Decision::Approve)),
        "rule_conflict"
    );
    assert_eq!(
        conflict(f.propose(&f.editor, &third, &base)),
        "rule_conflict"
    );
    // Another spelling of a code or scope in use is a mistake, not a new rule.
    for bad in [
        Ask {
            code: "pay-ret".into(),
            ..base.clone()
        },
        Ask {
            scope: "Toàn dự án".into(),
            ..base.clone()
        },
    ] {
        assert_eq!(
            conflict(f.propose(&f.editor, &third, &bad)),
            "rule_key_spelling"
        );
    }
    // The same scope typed with separate accents is the same scope.
    let apart = Ask {
        scope: "toa\u{300}n  dư\u{323} a\u{301}n".into(),
        ..base.clone()
    };
    assert_eq!(
        conflict(f.propose(&f.editor, &third, &apart)),
        "rule_conflict"
    );
    // Apart in time, both stand.
    let mut early = base.clone();
    early.to = Some(JAN_2027.into());
    f.settle(&doc, &early);
    f.settle(&third, &ask("PAY-RET", JAN_2027));
}

#[test]
fn nothing_is_published_before_its_profile_is_approved() {
    let f = Fx::new();
    // Without a kind: as before.
    let (plain, draft) = f.doc("notes/thuong.md", false, false);
    f.request_publish(&plain, &draft).expect("published");
    f.lab.run_worker();

    // Started from a template: no profile, no publication.
    let (typed, draft) = f.doc("business/mau.md", false, false);
    let id = typed.clone();
    f.lab
        .write(move |tx| profiles::declare_kind(tx, &id, Kind::Business));
    assert_eq!(
        conflict(f.request_publish(&typed, &draft)),
        "approval_required"
    );
    f.propose(&f.editor, &typed, &ask("PAY-MAU", JAN_2027))
        .expect("proposed");
    assert_eq!(
        conflict(f.request_publish(&typed, &draft)),
        "approval_pending"
    );
    f.decide(&f.admin, &typed, Decision::Reject { reason: "Sai mã" })
        .expect("rejected");
    assert_eq!(
        conflict(f.request_publish(&typed, &draft)),
        "approval_required"
    );
    f.settle(&typed, &ask("PAY-MAU", JAN_2027));

    // A proposal made after the request and before the activation stops it;
    // the draft is open again.
    f.request_publish(&typed, &draft).expect("accepted");
    f.propose(&f.other, &typed, &ask("PAY-MAU2", JAN_2027))
        .expect("proposed");
    f.lab.run_worker();
    assert_eq!(
        f.lab.count(
            "SELECT count(*) FROM jobs WHERE state = 'conflict' AND error_code = 'approval_pending'"
        ),
        1
    );
    f.decide(&f.editor, &typed, Decision::Cancel)
        .expect("taken back");
    f.request_publish(&typed, &draft).expect("accepted");
    f.lab.run_worker();
    assert_eq!(
        f.lab
            .count("SELECT count(*) FROM documents WHERE head_revision_id IS NOT NULL"),
        2
    );

    // A document that was published without a kind waits too while somebody
    // proposes one, and is free again when it is taken back.
    let other_draft = f.lab.write({
        let (who, project, plain) = (f.editor.clone(), f.p1.clone(), plain.clone());
        move |tx| service::create_draft(tx, &who, &project, &plain, Some("# Mới\n"), None, None)
    });
    let other_draft = other_draft.expect("draft").id;
    f.propose(&f.editor, &plain, &ask("NOTE-1", JAN_2027))
        .expect("proposed");
    assert_eq!(
        conflict(f.request_publish(&plain, &other_draft)),
        "approval_pending"
    );
    f.decide(&f.other, &plain, Decision::Cancel)
        .expect("taken back");
    f.request_publish(&plain, &other_draft).expect("accepted");
}

#[test]
fn a_replacement_keeps_its_key_and_what_a_person_cannot_see_is_kept_not_shown() {
    let f = Fx::new();
    let (a, _) = f.doc("policy/v1.md", false, true);
    let (b, _) = f.doc("policy/v2.md", false, true);
    let (secret, _) = f.doc("policy/ngoai-le-kin.md", true, true);
    let (open, _) = f.doc("policy/ngoai-le.md", false, true);

    // A document without a profile, or with another code, cannot be replaced.
    let mut second = ask("RET", JAN_2027);
    second.supersedes = Some(a.clone());
    assert_eq!(
        conflict(f.propose(&f.editor, &b, &second)),
        "replaced_has_other_code"
    );
    f.settle(&a, &ask("RET", JAN_2026));
    // An editor cannot name what they cannot see.
    second.requires = vec![secret.clone()];
    assert_eq!(
        conflict(f.propose(&f.editor, &b, &second)),
        "rule_target_not_found"
    );

    // The admin adds the restricted exception.
    f.propose(&f.admin, &b, &second).expect("proposed");
    let done = f.decide(&f.admin, &b, Decision::Approve).expect("approved");
    assert_eq!(done.approved.expect("b").requires.len(), 1);

    // The editor sees the replacement and its date from A, and B without a
    // word about the exception.
    let seen = f.report(&f.editor, &a).expect("a");
    let by = seen.replaced_by.expect("replaced by");
    assert_eq!(
        (by.document.document_id.as_str(), by.from.as_str()),
        (b.as_str(), JAN_2027)
    );
    let seen = f.report(&f.editor, &b).expect("b");
    let said = seen.approved.expect("b");
    assert_eq!(said.supersedes.expect("a").path, "policy/v1.md");
    assert!(said.requires.is_empty());
    assert!(!format!("{:?}", f.report(&f.editor, &b)).contains(&secret));

    // Their change keeps it: an exception is never lost by not being seen.
    second.requires = vec![open.clone()];
    f.settle(&b, &second);
    let all = f.report(&f.admin, &b).expect("b").approved.expect("b");
    let mut paths: Vec<_> = all.requires.iter().map(|d| d.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["policy/ngoai-le-kin.md", "policy/ngoai-le.md"]);
    let shown = f.report(&f.editor, &open).expect("open");
    assert_eq!(shown.required_by[0].document_id, b);

    // A is replaced, so its key stays; a circle is refused.
    assert_eq!(
        conflict(f.propose(&f.editor, &a, &ask("RET-2", JAN_2026))),
        "rule_ambiguous"
    );
    let mut circle = ask("RET", JAN_2026);
    circle.supersedes = Some(b.clone());
    assert_eq!(conflict(f.propose(&f.editor, &a, &circle)), "rule_cycle");
    // Changing A's interval in place keeps B its replacement.
    let mut ended = ask("RET", JAN_2026);
    ended.to = Some(JAN_2027.into());
    f.settle(&a, &ended);
    assert_eq!(
        f.lab
            .count("SELECT count(*) FROM rule_versions WHERE supersedes_id IS NOT NULL"),
        1
    );
}

#[test]
fn a_source_that_changed_since_it_was_checked_stops_the_approval() {
    let f = Fx::new();
    let (rule, _) = f.doc("business/luu.md", false, true);
    let (bug, _) = f.doc("bug/tra-24-gio.md", false, false);
    let (draft_only, _) = f.doc("business/nhap.md", false, false);
    let mut note = Ask {
        kind: Kind::Bug,
        tests: "retention_is_48_hours".into(),
        checked: vec![rule.clone()],
        ..ask("BUG-12", JAN_2026)
    };
    note.checked = vec![draft_only.clone()];
    assert_eq!(
        conflict(f.propose(&f.editor, &bug, &note)),
        "checked_not_published"
    );
    note.checked = vec![rule.clone(), rule.clone()];
    let said = f.propose(&f.editor, &bug, &note).expect("proposed");
    let checked = said.proposed.expect("waiting").checked;
    assert_eq!(checked.len(), 1);
    assert!(checked[0].current);

    // The rule moves on: the note was checked against a text nobody serves.
    let next = f.lab.write({
        let (who, project, rule) = (f.editor.clone(), f.p1.clone(), rule.clone());
        move |tx| service::create_draft(tx, &who, &project, &rule, Some("# 48 giờ\n"), None, None)
    });
    f.lab.publish(&next.expect("draft").id);
    let seen = f.report(&f.admin, &bug).expect("report");
    assert!(!seen.proposed.expect("waiting").checked[0].current);
    assert_eq!(
        conflict(f.decide(&f.admin, &bug, Decision::Approve)),
        "checked_source_changed"
    );
    // Checked again, it passes.
    f.settle(&bug, &note);
}

#[test]
fn owners_and_two_people_at_once() {
    let f = Fx::new();
    let (doc, _) = f.doc("business/a.md", false, true);
    let base = ask("PAY-RET", JAN_2026);
    // Only an admin hands it to somebody else.
    let theirs = Ask {
        owner: Some(f.other.user_id.clone()),
        ..base.clone()
    };
    assert_eq!(
        f.propose(&f.editor, &doc, &theirs).unwrap_err(),
        DocError::Auth(AuthError::Forbidden("owner_needs_admin"))
    );
    f.propose(&f.admin, &doc, &theirs).expect("admin");
    // The owner already named may stay.
    f.propose(&f.editor, &doc, &theirs).expect("kept");
    assert_eq!(
        f.lab
            .count("SELECT count(*) FROM profiles WHERE state = 'cancelled'"),
        1
    );

    // Two people on the same report: the second is told, not overwritten.
    let tag = f.etag(&f.editor, &doc);
    f.propose_at(&f.editor, &doc, &tag, &base).expect("first");
    assert!(matches!(
        f.propose_at(&f.other, &doc, &tag, &base),
        Err(DocError::PreconditionFailed { .. })
    ));
    let missing = f.lab.write({
        let (who, project, doc) = (f.admin.clone(), f.p1.clone(), doc.clone());
        move |tx| {
            let none = IfMatch::Missing;
            profiles::decide(tx, &who, &project, &doc, &none, Decision::Approve, None)
        }
    });
    assert_eq!(missing.unwrap_err(), DocError::PreconditionRequired);

    // An owner who left the project cannot be approved, and shows as gone.
    f.propose(&f.admin, &doc, &theirs).expect("admin");
    f.lab.remove(&f.admin, &f.p1, &f.other);
    assert_eq!(
        conflict(f.decide(&f.admin, &doc, Decision::Approve)),
        "owner_not_member"
    );
    f.settle(&doc, &base);
    f.lab.disable(&f.op, &f.editor);
    let shown = f
        .report(&f.admin, &doc)
        .expect("report")
        .approved
        .expect("shown");
    assert!(!shown.owner.active);
}
