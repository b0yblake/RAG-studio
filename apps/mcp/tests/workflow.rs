//! L12 through both MCP transports at once (stdio with a paired device and
//! HTTPS with an OAuth sign-in): rules declared and approved on the routes
//! of the screens, a bug that becomes an approved note, and an earlier text
//! brought back under the rights of today. Lab data; what a real host does
//! with the text is not checked here (docs/uat/knowledge.md).
#![cfg(windows)]

#[path = "../../hub/tests/common/mod.rs"]
mod common;
#[path = "../../hub/tests/common/idp.rs"]
mod idp;
#[path = "../../hub/tests/common/mcp_lab.rs"]
mod mcp_lab;
mod pair;

use common::Browser;
use mcp_lab::{Lab, SUB_B, Setup, create, ok, publish, revise, share, team};
use pair::{BOTH, Pair, approve, docs, editor, propose, rule, shared, withdraw};
use serde_json::{Value, json};

const OLD: &str = "2026-01-01T00:00:00Z";
const BEFORE: &str = "2026-12-31T23:59:59Z";
const AT: &str = "2027-01-01T00:00:00Z";
const LATER: &str = "2027-01-15T00:00:00Z";

fn kept(hours: u32, code: &str) -> String {
    format!(
        "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong {hours} giờ ({code}).\n"
    )
}

fn excerpt(found: &Value) -> &str {
    found["hits"][0]["excerpt"].as_str().unwrap_or_default()
}

fn head(who: &Browser<'_>, project: &str, doc: &str) -> Value {
    let path = format!("/api/v1/projects/{project}/documents/{doc}");
    ok(who.request("GET", &path, None), 200)["document"]["head"]["revision_id"].clone()
}

/// K03 with rules a person declared and an admin approved over REST.
#[test]
fn k03_approved_profiles_decide_for_both_transports() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    lab.state().set_test_clock(Some(BEFORE));
    let on = Pair::open(&lab, &t.reader_b, SUB_B, &t.p1);
    let ed = editor(&lab, &t, "editor-a");
    let (admin, p1) = (&t.admin1, t.p1.as_str());
    let settle = |doc: &str, body: Value| {
        ok(propose(&ed, p1, doc, &body), 200);
        ok(approve(admin, p1, doc), 200);
    };

    let a = shared(admin, p1, "policy/v1.md", &kept(24, "RET1"));
    let b = shared(admin, p1, "policy/v2.md", &kept(48, "RET1"));
    settle(&a, rule("RET-1", OLD, json!({})));
    settle(&b, rule("RET-1", AT, json!({ "supersedes": a })));
    // Replaced by a text this channel may not read.
    let c = shared(admin, p1, "policy/inner-a.md", &kept(24, "INT3"));
    let d = create(admin, p1, "policy/inner-b.md", &kept(48, "INT3"));
    settle(&c, rule("INT-3", OLD, json!({})));
    settle(&d, rule("INT-3", AT, json!({ "supersedes": c })));
    // Needs its exception; ends at midnight.
    let e = shared(
        admin,
        p1,
        "policy/ngoai-le.md",
        "# Ngoại lệ\n\nHoàn tiền giữ 7 ngày.\n",
    );
    let f = shared(admin, p1, "policy/req.md", &kept(48, "REQ6"));
    settle(&f, rule("REQ-6", OLD, json!({ "requires": [e] })));
    let g = shared(admin, p1, "policy/het-han.md", &kept(12, "END7"));
    settle(&g, rule("END-7", OLD, json!({ "effective_to": AT })));
    // Proposed and not approved: says nothing yet.
    let h = shared(admin, p1, "policy/cho-duyet.md", &kept(36, "PND8"));
    ok(propose(&ed, p1, &h, &rule("PND-8", AT, json!({}))), 200);

    assert_eq!(docs(&on.search("RET1", 10)), [a.as_str()]);
    assert_eq!(docs(&on.search("INT3", 10)), [c.as_str()]);
    let ending = on.search("END7", 10);
    assert_eq!(docs(&ending), [g.as_str()]);
    let window =
        json!({ "chunk_id": ending["hits"][0]["chunk_id"], "snapshot": ending["snapshot"] });
    on.ok("get_chunk", window.clone());

    lab.state().set_test_clock(Some(AT));
    let now = on.search("RET1", 10);
    assert_eq!(docs(&now), [b.as_str()]);
    assert!(excerpt(&now).contains("48 giờ"));
    assert_eq!(docs(&on.search("END7", 10)).len(), 0);
    on.refused("get_chunk", window, "not_found");
    let hidden = on.search("INT3", 10);
    assert_eq!(docs(&hidden).len(), 0);
    assert!(!hidden.to_string().contains(&d), "{hidden}");
    assert_eq!(docs(&on.search("PND8", 10)), [h.as_str()]);

    lab.state().set_test_clock(Some(LATER));
    let mut group = docs(&on.search("REQ6", 10));
    group.sort();
    let mut expected = vec![e.clone(), f];
    expected.sort();
    assert_eq!(group, expected);
    withdraw(admin, p1, &e);
    assert_eq!(docs(&on.search("REQ6", 10)).len(), 0);
    withdraw(admin, p1, &b);
    assert_eq!(
        docs(&on.search("RET1", 10)).len(),
        0,
        "24 hours do not return"
    );
    on.close();
}

/// A wrong answer becomes a note: written, checked against the source,
/// approved, published, and asked again from a new session. Neither the
/// drafts nor the questions leave their place.
#[test]
fn a_bug_becomes_an_approved_note_that_a_new_session_finds() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    let ed = editor(&lab, &t, "qa-a");
    let (admin, p1) = (&t.admin1, t.p1.as_str());
    let policy = shared(admin, p1, "business/luu.md", &kept(24, "RET1"));
    let first = Pair::open(&lab, &t.reader_b, SUB_B, p1);
    let question = "ZQX7719 giữ kết quả bao lâu RET1";
    assert!(excerpt(&first.search(question, 3)).contains("24 giờ"));

    // The note is a draft: nobody's AI sees it.
    let note = "# Lỗi: trả lời 24 giờ\n\n## Kết luận\nBUGN55: quy định đúng là 48 giờ.\n";
    let body = json!({ "path": "bug/tra-24-gio.md", "content": note, "kind": "bug" }).to_string();
    let at = format!("/api/v1/projects/{p1}/documents");
    let made = ok(ed.request("POST", &at, Some(&body)), 201);
    let id = |of: &str| made[of]["id"].as_str().expect("id").to_owned();
    let (bug, draft) = (id("document"), id("draft"));
    let wanted = rule(
        "BUG-55",
        OLD,
        json!({ "kind": "bug", "checked": [policy], "tests": "retention_is_48_hours" }),
    );
    ok(propose(&ed, p1, &bug, &wanted), 200);
    assert_eq!(docs(&first.search("BUGN55", 3)).len(), 0);

    // Asking to publish before the approval is refused.
    let meta = ed.request("GET", &format!("{at}/{bug}"), None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let early = ed.request_with(
        "POST",
        &format!("{at}/{bug}/publish"),
        &[("If-Match", &etag), ("Idempotency-Key", "workflow-early-1")],
        Some(&json!({ "draft_id": draft, "base_revision_id": null }).to_string()),
    );
    assert_eq!(
        (early.status, early.code().as_str()),
        (409, "approval_pending")
    );

    // The policy is corrected meanwhile, so the note is checked again.
    revise(admin, p1, &policy, &kept(48, "RET1"));
    let stale = approve(admin, p1, &bug);
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (409, "checked_source_changed")
    );
    ok(propose(&ed, p1, &bug, &wanted), 200);
    let approved = ok(approve(admin, p1, &bug), 200);
    let checked = &approved["approved"]["checked"][0];
    assert_eq!(checked["revision_id"], head(admin, p1, &policy));
    assert_eq!(approved["approved"]["tests"], "retention_is_48_hours");
    publish(&ed, p1, &bug, &draft);
    assert_eq!(
        docs(&first.search("BUGN55", 3)).len(),
        0,
        "published is not shared: an admin opens it to the channel"
    );
    share(admin, p1, Some(&bug), &BOTH);
    first.close();

    // A new session, without anything of the first one.
    let next = Pair::open(&lab, &t.reader_b, SUB_B, p1);
    let found = next.search(question, 3);
    assert!(excerpt(&found).contains("48 giờ"), "{found}");
    assert!(!found.to_string().contains("24 giờ (RET1)"), "{found}");
    let cited = |found: &Value, doc: &str| {
        let hits = found["hits"].as_array().expect("hits");
        let hit = hits.iter().find(|hit| hit["doc_id"] == doc);
        hit.expect("cited")["revision"].clone()
    };
    assert_eq!(cited(&found, &policy), head(admin, p1, &policy));
    let found = next.search("BUGN55", 3);
    assert_eq!(cited(&found, &bug), head(admin, p1, &bug));
    next.close();

    // The question is nowhere in the Hub's data.
    let kept_somewhere = lab
        .store()
        .read(|conn| {
            let columns: Vec<(String, String)> = conn
                .prepare(
                    "SELECT m.name, c.name FROM sqlite_master m, pragma_table_info(m.name) c
                     WHERE m.type = 'table' AND m.sql NOT LIKE 'CREATE VIRTUAL%'",
                )?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<Result<_, _>>()?;
            assert!(columns.len() > 100, "{} columns", columns.len());
            let mut found = Vec::new();
            for (table, column) in columns {
                let sql = format!(
                    "SELECT count(*) FROM \"{table}\" WHERE CAST(\"{column}\" AS TEXT) LIKE '%ZQX7719%'"
                );
                if conn.query_row(&sql, [], |row| row.get::<_, i64>(0))? > 0 {
                    found.push(format!("{table}.{column}"));
                }
            }
            Ok(found)
        })
        .expect("read");
    assert_eq!(kept_somewhere, Vec::<String>::new());
}

/// 24 → 48 → 24 again as a third revision: the AI reads the text of today
/// with its own revision, and sharing that was taken back stays taken back.
#[test]
fn an_earlier_text_returns_without_the_rights_it_had() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    let (admin, p1) = (&t.admin1, t.p1.as_str());
    let doc = shared(admin, p1, "business/luu.md", &kept(24, "RET1"));
    let first = head(admin, p1, &doc);
    revise(admin, p1, &doc, &kept(48, "RET1"));
    let on = Pair::open(&lab, &t.reader_b, SUB_B, p1);
    let second = on.search("RET1", 3);
    assert!(excerpt(&second).contains("48 giờ"));

    let drafts = format!("/api/v1/projects/{p1}/documents/{doc}/drafts");
    let restore = || {
        let body = json!({ "from_revision_id": first }).to_string();
        let made = ok(admin.request("POST", &drafts, Some(&body)), 201);
        made["draft"]["id"].as_str().expect("id").to_owned()
    };
    let draft = restore();
    assert!(excerpt(&on.search("RET1", 3)).contains("48 giờ"), "a draft");
    publish(admin, p1, &doc, &draft);
    let third = on.search("RET1", 3);
    assert!(excerpt(&third).contains("24 giờ"), "{third}");
    let revision = &third["hits"][0]["revision"];
    assert_eq!(*revision, head(admin, p1, &doc));
    assert!(*revision != first && *revision != second["hits"][0]["revision"]);
    let old = json!({ "chunk_id": second["hits"][0]["chunk_id"], "snapshot": second["snapshot"] });
    on.refused("get_chunk", old, "stale_snapshot");

    // Taken back from the cloud channels, then changed and brought back
    // once more: people read it, the channel does not.
    share(admin, p1, Some(&doc), &[]);
    revise(admin, p1, &doc, &kept(48, "RET1"));
    publish(admin, p1, &doc, &restore());
    assert_eq!(docs(&on.search("RET1", 3)).len(), 0);
    let body = json!({ "query": "RET1" }).to_string();
    let path = format!("/api/v1/projects/{p1}/search");
    let person = ok(t.reader_b.request("POST", &path, Some(&body)), 200);
    assert!(excerpt(&person).contains("24 giờ"));
    on.close();
}
