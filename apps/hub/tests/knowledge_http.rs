//! L12 over REST on loopback HTTPS: profiles, their approval and what they
//! do to search at fixed instants; who may see and restore history; and
//! publishing that waits for an approval. Lab accounts and data only.

mod common;
#[path = "common/idp.rs"]
mod idp;
#[path = "common/mcp_lab.rs"]
mod mcp_lab;

use common::{Browser, Reply};
use mcp_lab::{Lab, PASSWORD, Setup, Team, create, ok, publish, team, wait_job};
use serde_json::{Value, json};

const OLD: &str = "2026-01-01T00:00:00Z";
const BEFORE: &str = "2026-12-31T23:59:59Z";
const AT: &str = "2027-01-01T00:00:00Z";
const LATER: &str = "2027-01-15T00:00:00Z";

fn doc_path(project: &str, doc: &str) -> String {
    format!("/api/v1/projects/{project}/documents/{doc}")
}

fn kept(hours: u32, code: &str) -> String {
    format!(
        "# Lưu kết quả\n\n## Thời hạn\nGiữ kết quả của cùng Idempotency-Key trong {hours} giờ ({code}).\n"
    )
}

/// The body of a proposal; `more` adds or replaces fields.
fn rule(code: &str, from: &str, more: Value) -> Value {
    let mut body = json!({
        "kind": "business",
        "code": code,
        "scope": "payments",
        "source": "Biên bản 12/2026",
        "effective_from": from,
    });
    for (key, value) in more.as_object().expect("object") {
        body[key] = value.clone();
    }
    body
}

fn profile(who: &Browser<'_>, project: &str, doc: &str) -> Value {
    let reply = who.request("GET", &format!("{}/profile", doc_path(project, doc)), None);
    ok(reply, 200)
}

fn tagged(who: &Browser<'_>, project: &str, doc: &str) -> String {
    format!(
        "\"{}\"",
        profile(who, project, doc)["etag"].as_str().expect("etag")
    )
}

fn propose(who: &Browser<'_>, project: &str, doc: &str, body: &Value) -> Reply {
    let tag = tagged(who, project, doc);
    who.request_with(
        "PUT",
        &format!("{}/profile", doc_path(project, doc)),
        &[("If-Match", &tag)],
        Some(&body.to_string()),
    )
}

fn decide(who: &Browser<'_>, project: &str, doc: &str, body: Value) -> Reply {
    let tag = tagged(who, project, doc);
    who.request_with(
        "POST",
        &format!("{}/profile/decision", doc_path(project, doc)),
        &[("If-Match", &tag)],
        Some(&body.to_string()),
    )
}

fn search(who: &Browser<'_>, project: &str, query: &str) -> Value {
    let body = json!({ "query": query, "k": 10 }).to_string();
    let path = format!("/api/v1/projects/{project}/search");
    ok(who.request("POST", &path, Some(&body)), 200)
}

fn docs(found: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for hit in found["hits"].as_array().expect("hits") {
        let doc = hit["doc_id"].as_str().expect("doc").to_owned();
        if !out.contains(&doc) {
            out.push(doc);
        }
    }
    out
}

fn row(who: &Browser<'_>, project: &str, doc: &str) -> Value {
    let reply = who.request(
        "GET",
        &format!("/api/v1/projects/{project}/documents"),
        None,
    );
    let listed = ok(reply, 200);
    let rows = listed["documents"].as_array().expect("rows");
    rows.iter()
        .find(|row| row["id"] == doc)
        .unwrap_or_else(|| panic!("{doc} is not listed: {listed}"))
        .clone()
}

fn withdraw(who: &Browser<'_>, project: &str, doc: &str) {
    let path = doc_path(project, doc);
    let meta = who.request("GET", &path, None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let reply = who.request_with(
        "POST",
        &format!("{path}/withdraw"),
        &[("If-Match", &etag)],
        Some(&json!({ "reason": "lab: thu hồi" }).to_string()),
    );
    if let Some(job) = ok(reply, 200)["job"]["id"].as_str() {
        wait_job(who, &format!("/api/v1/projects/{project}/jobs/{job}"));
    }
}

/// Adds an editor to P1 and signs them in.
fn editor<'a>(lab: &'a Lab, t: &Team<'a>, login: &str) -> Browser<'a> {
    let body = json!({
        "login": login, "display_name": login, "password": PASSWORD, "hub_operator": false
    });
    ok(
        t.op.request("POST", "/api/v1/users", Some(&body.to_string())),
        201,
    );
    let body = json!({ "login": login, "role": "editor" }).to_string();
    let path = format!("/api/v1/projects/{}/members", t.p1);
    ok(t.admin1.request("POST", &path, Some(&body)), 201);
    lab.signed_in(login)
}

/// The six situations of K03, declared by an editor and approved by the
/// admin on the screens' own routes, read at fixed instants.
#[test]
fn k03_profiles_decide_what_a_search_finds_at_every_instant() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    lab.state().set_test_clock(Some(BEFORE));
    let ed = editor(&lab, &t, "editor-a");
    let (admin, reader, p1) = (&t.admin1, &t.reader_b, t.p1.as_str());
    let settle = |doc: &str, body: Value| {
        ok(propose(&ed, p1, doc, &body), 200);
        ok(
            decide(admin, p1, doc, json!({ "decision": "approve" })),
            200,
        )
    };

    let a = create(&ed, p1, "policy/v1.md", &kept(24, "RET1"));
    let b = create(&ed, p1, "policy/v2.md", &kept(48, "RET1"));
    settle(&a, rule("RET-1", OLD, json!({})));
    settle(&b, rule("RET-1", AT, json!({ "supersedes": a })));
    // An exception B needs, and a rule with an end.
    let d = create(
        &ed,
        p1,
        "policy/ngoai-le.md",
        "# Ngoại lệ\n\nHoàn tiền giữ 7 ngày.\n",
    );
    let c = create(&ed, p1, "policy/req.md", &kept(48, "REQ6"));
    settle(&c, rule("REQ-6", OLD, json!({ "requires": [d] })));
    let e = create(&ed, p1, "policy/het-han.md", &kept(12, "END7"));
    settle(&e, rule("END-7", OLD, json!({ "effective_to": AT })));

    // One second before: A is in force and an editor already sees by what
    // and when it will be replaced.
    assert_eq!(docs(&search(reader, p1, "RET1")), [a.as_str()]);
    let (mine, next) = (profile(&ed, p1, &a), profile(&ed, p1, &b));
    assert_eq!(mine["standing"], "in_effect");
    assert_eq!(
        (&mine["replaced_by"]["path"], &mine["replaced_by"]["from"]),
        (&json!("policy/v2.md"), &json!(AT))
    );
    assert_eq!(next["standing"], "scheduled");
    assert_eq!(next["approved"]["supersedes"]["path"], "policy/v1.md");
    assert_eq!(
        profile(&ed, p1, &c)["approved"]["requires"][0]["path"],
        "policy/ngoai-le.md"
    );
    assert_eq!(row(reader, p1, &b)["profile"]["standing"], "scheduled");
    let ending = search(reader, p1, "END7");
    assert_eq!(docs(&ending), [e.as_str()]);
    let list = format!("/api/v1/projects/{p1}/documents");
    let tag = reader.request("GET", &list, None);
    let tag = tag.header("etag").expect("etag").to_owned();
    let again = |tag: &str| {
        let seen = reader.request_with("GET", &list, &[("If-None-Match", tag)], None);
        seen.status
    };
    assert_eq!(again(&tag), 304);

    // Midnight, and nobody published anything: B alone; what ended is not
    // found, its passage no longer opens, and a cached list is not kept.
    lab.state().set_test_clock(Some(AT));
    assert_eq!(docs(&search(reader, p1, "RET1")), [b.as_str()]);
    assert_eq!(docs(&search(reader, p1, "END7")).len(), 0);
    let gone = format!(
        "/api/v1/projects/{p1}/chunks/{}?snapshot={}",
        ending["hits"][0]["chunk_id"].as_str().expect("chunk"),
        ending["snapshot"].as_str().expect("snapshot")
    );
    let opened = reader.request("GET", &gone, None);
    assert_eq!(opened.status, 404, "{}", opened.body);
    assert_eq!(again(&tag), 200);
    for (doc, standing) in [(&a, "replaced"), (&b, "in_effect"), (&e, "expired")] {
        assert_eq!(profile(reader, p1, doc)["standing"], standing, "{doc}");
        assert_eq!(row(reader, p1, doc)["profile"]["standing"], standing);
    }

    // The exception goes: the rule is withheld, not shown without it.
    let mut both = docs(&search(reader, p1, "REQ6"));
    both.sort();
    let mut expected = vec![c.clone(), d.clone()];
    expected.sort();
    assert_eq!(both, expected);
    withdraw(admin, p1, &d);
    assert_eq!(docs(&search(reader, p1, "REQ6")).len(), 0);
    assert_eq!(profile(&ed, p1, &c)["standing"], "withheld");
    // B goes: A does not come back.
    withdraw(admin, p1, &b);
    assert_eq!(docs(&search(reader, p1, "RET1")).len(), 0);
    let after = profile(&ed, p1, &a);
    assert_eq!(after["standing"], "withheld");
    assert_eq!(after["replaced_by"], Value::Null, "{after}");

    // A draft that would replace a rule changes nothing until it is out.
    lab.state().set_test_clock(Some(LATER));
    let f = create(&ed, p1, "policy/nhap-a.md", &kept(24, "DRF2"));
    settle(&f, rule("DRF-2", OLD, json!({})));
    let body =
        json!({ "path": "policy/nhap-b.md", "content": kept(48, "DRF2"), "kind": "business" });
    let made = ok(ed.request("POST", &list, Some(&body.to_string())), 201);
    let id = |of: &str| made[of]["id"].as_str().expect("id").to_owned();
    let (g, draft) = (id("document"), id("draft"));
    assert_eq!(made["document"]["kind"], "business");
    settle(&g, rule("DRF-2", AT, json!({ "supersedes": f })));
    assert_eq!(docs(&search(reader, p1, "DRF2")), [f.as_str()]);
    assert_eq!(profile(&ed, p1, &g)["standing"], Value::Null);
    publish(&ed, p1, &g, &draft);
    assert_eq!(docs(&search(reader, p1, "DRF2")), [g.as_str()]);

    // Two at once on one code: refused with its own word, before and after.
    let h = create(&ed, p1, "policy/trung.md", &kept(72, "DRF2"));
    let clash = propose(&ed, p1, &h, &rule("DRF-2", LATER, json!({})));
    assert_eq!(
        (clash.status, clash.code().as_str()),
        (409, "rule_conflict")
    );
    for (more, code) in [
        (json!({ "effective_to": OLD }), "invalid_effective_range"),
        (
            json!({ "effective_from": "31/12/2026" }),
            "invalid_effective_time",
        ),
        (json!({ "kind": "chat" }), "invalid_kind"),
        (json!({ "code": "X Y" }), "invalid_code"),
    ] {
        let bad = propose(&ed, p1, &h, &rule("NEW-1", LATER, more));
        assert_eq!((bad.status, bad.code().as_str()), (400, code));
    }
}

/// Who gets which answer on the new routes, and what each is told.
#[test]
fn profiles_and_history_follow_the_rights_of_today() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    let ed = editor(&lab, &t, "editor-a");
    let (admin, reader, p1) = (&t.admin1, &t.reader_b, t.p1.as_str());
    let doc = create(&ed, p1, "business/luu.md", &kept(24, "RET1"));
    let (at, on) = (doc_path(p1, &doc), |tail: &str| {
        format!("{}/{tail}", doc_path(p1, &doc))
    });
    let body = rule("RET-1", OLD, json!({}));

    // Without If-Match, with an old one, as a reader, from another project.
    let bare = ed.request("PUT", &on("profile"), Some(&body.to_string()));
    assert_eq!(bare.status, 428, "{}", bare.body);
    let old = tagged(&ed, p1, &doc);
    ok(propose(&ed, p1, &doc, &body), 200);
    let late = admin.request_with(
        "PUT",
        &on("profile"),
        &[("If-Match", &old)],
        Some(&body.to_string()),
    );
    assert_eq!(late.status, 412, "{}", late.body);
    assert_eq!(propose(reader, p1, &doc, &body).status, 403);
    assert_eq!(
        decide(&ed, p1, &doc, json!({ "decision": "approve" })).status,
        403
    );
    for path in [on("profile"), on("revisions")] {
        assert_eq!(t.reader_c.request("GET", &path, None).status, 404, "{path}");
        assert_eq!(lab.get(&path, &[]).status, 401, "{path}");
        let device = lab.get(&path, &[("Authorization", "Bearer rgd_not-a-person")]);
        assert_eq!(device.status, 401, "{path}");
    }

    // A reader hears nothing of the proposal, in the list or the profile.
    assert_eq!(row(reader, p1, &doc)["profile"], Value::Null);
    let seen = profile(reader, p1, &doc);
    assert_eq!(
        (&seen["proposed"], &seen["can_propose"]),
        (&Value::Null, &json!(false))
    );
    assert_eq!(row(&ed, p1, &doc)["profile"]["pending"], true);
    assert!(row(&ed, p1, &doc).get("channels").is_none());
    assert_eq!(row(admin, p1, &doc)["channels"], json!([]));

    // Publishing waits, with a word for it.
    let made = ed.request(
        "POST",
        &on("drafts"),
        Some(&json!({ "content": kept(48, "RET1") }).to_string()),
    );
    let draft = ok(made, 201)["draft"].clone();
    let meta = ed.request("GET", &at, None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let head = ok(meta, 200)["document"]["head"]["revision_id"].clone();
    let asked = json!({ "draft_id": draft["id"], "base_revision_id": head }).to_string();
    let send = |key: &str| {
        let headers = [("If-Match", etag.as_str()), ("Idempotency-Key", key)];
        ed.request_with("POST", &on("publish"), &headers, Some(&asked))
    };
    let waits = send("knowledge-wait-1");
    assert_eq!(
        (waits.status, waits.code().as_str()),
        (409, "approval_pending")
    );
    let refused = decide(
        admin,
        p1,
        &doc,
        json!({ "decision": "reject", "reason": " " }),
    );
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (400, "reason_required")
    );
    ok(
        decide(admin, p1, &doc, json!({ "decision": "approve" })),
        200,
    );
    let done = send("knowledge-wait-2");
    assert_eq!(done.status, 202, "{}", done.body);
    wait_job(&ed, done.header("location").expect("location"));

    // Who turned 24 into 48: the names are on the list, the texts open one
    // by one, and a reader gets neither.
    let history = ok(ed.request("GET", &on("revisions"), None), 200);
    let rows = history["revisions"].as_array().expect("rows");
    assert_eq!((rows.len(), &rows[0]["number"]), (2, &json!(2)));
    assert_eq!(rows[0]["author_name"], "editor-a");
    let text = |who: &Browser<'_>, n: usize| {
        let id = rows[n]["revision_id"].as_str().expect("id");
        who.request("GET", &on(&format!("revisions/{id}/source")), None)
    };
    assert_eq!(text(&ed, 1).body, kept(24, "RET1"));
    assert_eq!(text(&ed, 0).body, kept(48, "RET1"));
    assert_eq!(reader.request("GET", &on("revisions"), None).status, 403);
    assert_ne!(
        text(reader, 1).status,
        200,
        "an old text is not for readers"
    );

    // Back to 24: a draft first, then revision 3 with today's channels.
    let first = rows[1]["revision_id"].clone();
    let restore = |body: Value| ed.request("POST", &on("drafts"), Some(&body.to_string()));
    let both = restore(json!({ "from_revision_id": first, "content": "x" }));
    assert_eq!(
        (both.status, both.code().as_str()),
        (400, "content_or_revision")
    );
    let mine = ok(restore(json!({ "content": "# Dở\n" })), 201)["draft"].clone();
    let kept_back = restore(json!({ "from_revision_id": first }));
    assert_eq!(
        (kept_back.status, kept_back.code().as_str()),
        (409, "draft_exists")
    );
    let back = restore(json!({ "from_revision_id": first, "discard_draft": mine["etag"] }));
    let back = ok(back, 201)["draft"].clone();
    assert_eq!(back["restored_from"], first);
    assert!(
        search(reader, p1, "RET1")["hits"][0]["excerpt"]
            .as_str()
            .expect("e")
            .contains("48 giờ")
    );
    publish(&ed, p1, &doc, back["id"].as_str().expect("id"));
    let found = search(reader, p1, "RET1");
    assert!(
        found["hits"][0]["excerpt"]
            .as_str()
            .expect("e")
            .contains("24 giờ")
    );
    let history = ok(ed.request("GET", &on("revisions"), None), 200);
    let newest = &history["revisions"][0];
    assert_eq!(
        (&newest["number"], &newest["source"]),
        (&json!(3), &json!("rollback"))
    );
    assert_eq!(newest["restored_from"], first);
    assert_eq!(found["hits"][0]["revision"], newest["revision_id"]);
    assert_ne!(newest["revision_id"], first);

    // Removed from the project: the next request on every route is refused.
    let me = ok(ed.request("GET", "/api/v1/me", None), 200);
    let id = me["user"]["id"].as_str().expect("id").to_owned();
    let path = format!("/api/v1/projects/{p1}/members/{id}");
    let removed = admin.request("DELETE", &path, None);
    assert!(removed.status < 300, "{}", removed.body);
    for path in [on("profile"), on("revisions"), at.clone()] {
        assert_eq!(ed.request("GET", &path, None).status, 404, "{path}");
    }
    assert_eq!(restore(json!({ "from_revision_id": first })).status, 404);
    // The Hub kept the refusals.
    assert!(!lab.denials("document.history").is_empty());
}
