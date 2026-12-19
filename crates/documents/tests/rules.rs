//! L03-T04 / K03: approving rule relations through the admin fixture, and
//! publishing refused on a known conflict. Lab data only.

mod common;

use common::Lab;
use rag_auth::policy::Role;
use rag_auth::{AuthError, Principal};
use rag_documents::DocError;
use rag_documents::rules::{self, NewRuleVersion, Origin, RuleVersionView};
use rag_documents::service::{self, NewDocument};

struct Fx {
    lab: Lab,
    admin: Principal,
    editor: Principal,
    p1: String,
    p2: String,
}

/// One relation request, owned so it can move into a write.
#[derive(Clone)]
struct Rel {
    rule: String,
    scope: String,
    doc: String,
    from: String,
    to: Option<String>,
    supersedes: Option<String>,
    requires: Vec<String>,
    origin: Origin,
}

fn rel(doc: &str, from: &str) -> Rel {
    Rel {
        rule: "retention".into(),
        scope: "payments".into(),
        doc: doc.into(),
        from: from.into(),
        to: None,
        supersedes: None,
        requires: Vec::new(),
        origin: Origin::Approved,
    }
}

impl Fx {
    fn new() -> Self {
        let lab = Lab::new();
        let op = lab.operator();
        let admin = lab.user(&op, "admin1");
        let admin2 = lab.user(&op, "admin2");
        let editor = lab.user(&op, "editor-a");
        let p1 = lab.project(&op, "Payments", &admin);
        let p2 = lab.project(&op, "Payments", &admin2);
        lab.add(&admin, &p1, &editor, Role::Editor);
        lab.add(&admin2, &p2, &admin, Role::ProjectAdmin);
        Self {
            lab,
            admin,
            editor,
            p1,
            p2,
        }
    }

    /// Creates a document in `project`; publishes it unless `draft_only`.
    fn doc(&self, project: &str, path: &str, text: &str, draft_only: bool) -> (String, String) {
        let (who, project, path, text) = (
            self.admin.clone(),
            project.to_owned(),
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
        (doc.id, draft.id)
    }

    fn approve_as(
        &self,
        who: &Principal,
        project: &str,
        r: &Rel,
    ) -> Result<RuleVersionView, DocError> {
        let (who, project, r) = (who.clone(), project.to_owned(), r.clone());
        self.lab.write(move |tx| {
            let requires: Vec<&str> = r.requires.iter().map(String::as_str).collect();
            rules::approve(
                tx,
                &who,
                &project,
                &NewRuleVersion {
                    rule_id: &r.rule,
                    scope: &r.scope,
                    document_id: &r.doc,
                    effective_from: &r.from,
                    effective_to: r.to.as_deref(),
                    supersedes: r.supersedes.as_deref(),
                    requires: &requires,
                    origin: r.origin,
                },
                None,
            )
        })
    }

    fn approve(&self, r: &Rel) -> Result<RuleVersionView, DocError> {
        self.approve_as(&self.admin, &self.p1, r)
    }
}

const JAN_2026: &str = "2026-01-01T00:00:00Z";
const JAN_2027: &str = "2027-01-01T00:00:00Z";

#[test]
fn only_admins_approve_and_relations_are_checked() {
    let f = Fx::new();
    let (a, _) = f.doc(&f.p1, "policy/v1.md", "# A\n\n24 giờ.\n", false);
    let (b, _) = f.doc(&f.p1, "policy/v2.md", "# B\n\n48 giờ.\n", false);
    let chunks = f.lab.count("SELECT count(*) FROM chunks");

    assert_eq!(
        f.approve_as(&f.editor, &f.p1, &rel(&a, JAN_2026))
            .unwrap_err(),
        DocError::Auth(AuthError::Forbidden("role_required"))
    );
    for (bad, code) in [
        (
            Rel {
                from: "2027-01-01".into(),
                ..rel(&a, JAN_2026)
            },
            "invalid_effective_time",
        ),
        (
            Rel {
                to: Some(JAN_2026.into()),
                ..rel(&a, JAN_2026)
            },
            "invalid_effective_range",
        ),
        (
            Rel {
                rule: " ".into(),
                ..rel(&a, JAN_2026)
            },
            "invalid_rule_key",
        ),
    ] {
        assert_eq!(f.approve(&bad).unwrap_err(), DocError::Invalid(code));
    }
    let va = f.approve(&rel(&a, JAN_2026)).expect("A");
    assert_eq!(
        f.approve(&rel(&a, JAN_2026)).unwrap_err(),
        DocError::Conflict("rule_exists")
    );
    // Same key, overlapping, no supersedes link: a known conflict.
    assert_eq!(
        f.approve(&rel(&b, JAN_2027)).unwrap_err(),
        DocError::Conflict("rule_conflict")
    );
    // A replacement must share the key and be the only one.
    assert_eq!(
        f.approve(&Rel {
            scope: "cards".into(),
            supersedes: Some(va.id.clone()),
            ..rel(&b, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_ambiguous")
    );
    let vb = f
        .approve(&Rel {
            supersedes: Some(va.id.clone()),
            ..rel(&b, JAN_2027)
        })
        .expect("B supersedes A");
    assert_eq!(vb.supersedes_id.as_deref(), Some(va.id.as_str()));
    let (c, _) = f.doc(&f.p1, "policy/v3.md", "# C\n\n72 giờ.\n", false);
    assert_eq!(
        f.approve(&Rel {
            supersedes: Some(va.id.clone()),
            ..rel(&c, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_ambiguous"),
        "A is already superseded by B"
    );
    // A document carries one version per key, so no supersedes chain can
    // loop back to it.
    assert_eq!(
        f.approve(&Rel {
            scope: "payments".into(),
            rule: "retention".into(),
            supersedes: Some(vb.id.clone()),
            ..rel(&a, "2028-01-01T00:00:00Z")
        })
        .unwrap_err(),
        DocError::Conflict("rule_exists")
    );
    let (a2, _) = f.doc(&f.p1, "policy/v1-other.md", "# A2\n\nKhác.\n", false);
    let va2 = f
        .approve(&Rel {
            rule: "limits".into(),
            ..rel(&a2, JAN_2026)
        })
        .expect("limits on A2");
    let vb2 = f
        .approve(&Rel {
            rule: "limits".into(),
            supersedes: Some(va2.id.clone()),
            ..rel(&c, JAN_2027)
        })
        .expect("limits on C");
    assert_eq!(
        f.approve(&Rel {
            rule: "limits".into(),
            supersedes: Some(vb2.id.clone()),
            ..rel(&a2, "2028-01-01T00:00:00Z")
        })
        .unwrap_err(),
        DocError::Conflict("rule_exists")
    );

    // Targets of another project are unknown here.
    let (other, _) = f.doc(&f.p2, "policy/p2.md", "# P2\n\nKhác.\n", false);
    let v_other = f
        .approve_as(&f.admin, &f.p2, &rel(&other, JAN_2026))
        .expect("P2 rule");
    assert_eq!(
        f.approve(&Rel {
            rule: "fees".into(),
            supersedes: Some(v_other.id.clone()),
            ..rel(&c, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_target_not_found")
    );
    assert_eq!(
        f.approve(&Rel {
            rule: "fees".into(),
            requires: vec![other.clone()],
            ..rel(&c, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_target_not_found")
    );
    assert_eq!(
        f.approve_as(&f.admin, &f.p1, &rel(&other, JAN_2026))
            .unwrap_err(),
        DocError::Auth(AuthError::NotFound),
        "a P2 document through P1"
    );
    // An exception must be published, and not require its rule back.
    let (draft_only, _) = f.doc(&f.p1, "policy/exception-draft.md", "# D\n\nNháp.\n", true);
    assert_eq!(
        f.approve(&Rel {
            rule: "fees".into(),
            requires: vec![draft_only],
            ..rel(&c, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_dependency_unapproved")
    );
    let (d, _) = f.doc(
        &f.p1,
        "policy/exception.md",
        "# D\n\nHoàn tiền 7 ngày.\n",
        false,
    );
    f.approve(&Rel {
        rule: "fees".into(),
        requires: vec![d.clone()],
        ..rel(&c, JAN_2027)
    })
    .expect("C requires D");
    assert_eq!(
        f.approve(&Rel {
            rule: "refunds".into(),
            requires: vec![c.clone()],
            ..rel(&d, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_cycle")
    );
    assert_eq!(
        f.approve(&Rel {
            rule: "self".into(),
            requires: vec![d.clone()],
            ..rel(&d, JAN_2027)
        })
        .unwrap_err(),
        DocError::Conflict("rule_cycle")
    );
    // Migrated data with a conflict is recorded, not refused.
    let (m, _) = f.doc(&f.p1, "policy/migrated.md", "# M\n\n36 giờ.\n", false);
    let migrated = f
        .approve(&Rel {
            origin: Origin::Migrated,
            ..rel(&m, JAN_2027)
        })
        .expect("migrated");
    assert_eq!(migrated.origin, "migrated");

    // Relations do not touch the index: nothing is chunked again.
    let new_docs = f.lab.count(
        "SELECT count(*) FROM chunks c JOIN chunk_sets s ON s.id = c.chunk_set_id
         WHERE s.path IN ('policy/v3.md', 'policy/v1-other.md', 'policy/p2.md',
                          'policy/exception.md', 'policy/migrated.md')",
    );
    assert_eq!(
        f.lab.count("SELECT count(*) FROM chunks"),
        chunks + new_docs
    );
    assert!(
        f.lab
            .count("SELECT count(*) FROM audit WHERE action = 'rule.approve' AND result = 'ok'")
            >= 6
    );
}

#[test]
fn publishing_refuses_a_known_conflict() {
    let f = Fx::new();
    let (b, _) = f.doc(&f.p1, "policy/b.md", "# B\n\n48 giờ.\n", false);
    f.approve(&rel(&b, JAN_2027)).expect("B");
    let (c, draft) = f.doc(&f.p1, "policy/c.md", "# C\n\n72 giờ.\n", true);
    // A conflicting approved relation that reached the store without the
    // approval checks (e.g. a restored backup).
    let (admin, p1, c2) = (f.admin.user_id.clone(), f.p1.clone(), c.clone());
    f.lab.write(move |tx| {
        tx.execute(
            "INSERT INTO rule_versions (id, project_id, rule_id, scope, document_id, effective_from,
                                        origin, approved_by, approved_at)
             VALUES ('rv-c', ?1, 'retention', 'payments', ?2, '2027-06-01T00:00:00Z',
                     'approved', ?3, '2026-12-01T00:00:00Z')",
            rag_store::rusqlite::params![p1, c2, admin],
        )
    });
    let (editor, p1, d) = (f.admin.clone(), f.p1.clone(), draft.clone());
    let job = f
        .lab
        .write(move |tx| {
            let doc_etag: String = tx.query_row(
                "SELECT etag FROM documents WHERE id = (SELECT document_id FROM drafts WHERE id = ?1)",
                [&d],
                |row| row.get(0),
            )?;
            let doc_id: String = tx.query_row(
                "SELECT document_id FROM drafts WHERE id = ?1",
                [&d],
                |row| row.get(0),
            )?;
            rag_documents::publish::request_publish(
                tx,
                &editor,
                &p1,
                &rag_documents::publish::PublishRequest {
                    document_id: &doc_id,
                    draft_id: &d,
                    base_revision_id: None,
                    if_match: &rag_documents::IfMatch::Tags(vec![doc_etag]),
                    idempotency_key: Some("conflict-test-0001"),
                },
                None,
            )
        })
        .expect("accepted")
        .job;
    f.lab.run_worker();
    let (state, code): (String, Option<String>) = f.lab.read(|conn| {
        conn.query_row(
            "SELECT state, error_code FROM jobs WHERE id = ?1",
            [&job.id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    });
    assert_eq!(
        (state.as_str(), code.as_deref()),
        ("conflict", Some("rule_conflict"))
    );
    assert_eq!(
        f.lab.count(&format!(
            "SELECT count(*) FROM revisions WHERE document_id = '{c}'"
        )),
        0,
        "nothing published"
    );
    let draft_state: String = f.lab.read(|conn| {
        conn.query_row("SELECT state FROM drafts WHERE id = ?1", [&draft], |row| {
            row.get(0)
        })
    });
    assert_eq!(draft_state, "open", "the draft is kept for the author");
}
