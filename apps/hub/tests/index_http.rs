//! L08-T01 over HTTP with a deterministic embedder (no model files). The
//! library of the plan: a document of 100 separate chunks, two projects and
//! three files of the same name in different folders. An unchanged library
//! makes no document vector over a restart, a sync and 20 queries from two
//! sessions; one changed chunk makes one vector and reuses 99; a change of
//! access makes none and stops the reads at once; only project admins see
//! or start index runs; what is read is counted in bytes and held to a
//! budget.

mod common;
#[path = "common/embed.rs"]
mod embed;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use common::{Browser, Reply};
use embed::*;
use rag_models::{Embedder, registry};
use serde_json::{Value, json};

const SECTIONS: usize = 100;

/// One chunk per section; `changed` gives section 42 another figure.
fn handbook(changed: bool) -> String {
    let mut text = String::from("# Sổ tay vận hành\n");
    for n in 1..=SECTIONS {
        let days = if changed && n == 42 { 999 } else { n + 10 };
        text.push_str(&format!(
            "\n## Quy định {n:03}\nPhòng ban số {n:03} lưu hồ sơ loại QD-{n:03} trong {days} ngày.\n"
        ));
    }
    text
}

struct Library {
    team: Team,
    handbook: String,
    reader: Browser<'static>,
    reader_id: String,
}

/// The library, indexed; `readerb` reads P1.
fn library(lab: &Lab) -> Library {
    let t = team(lab);
    let handbook = create(&t.editor, &t.p1, "guide/handbook.md", &handbook(false));
    for (folder, days) in [("billing", 3), ("shipping", 5), ("support", 7)] {
        let text = format!("# Đọc trước\n\nBộ phận {folder} phản hồi trong {days} ngày.\n");
        create(&t.editor, &t.p1, &format!("{folder}/readme.md"), &text);
    }
    create(
        &t.editor,
        &t.p2,
        "billing/readme.md",
        "# Đọc trước\n\nBộ phận billing phản hồi trong 3 ngày.\n",
    );
    let body = json!({ "login": "readerb", "display_name": "readerb", "password": PASSWORD });
    let reply =
        t.op.request("POST", "/api/v1/users", Some(&body.to_string()));
    assert_eq!(reply.status, 201, "{}", reply.body);
    let reader_id = reply.json()["user"]["id"].as_str().expect("id").to_owned();
    let member = json!({ "login": "readerb", "role": "reader" }).to_string();
    let path = format!("/api/v1/projects/{}/members", t.p1);
    assert_eq!(t.admin.request("POST", &path, Some(&member)).status, 201);
    let reader = lab.signed_in("readerb");
    settle(&t.op);
    Library {
        team: t,
        handbook,
        reader,
        reader_id,
    }
}

fn runs_path(project: &str) -> String {
    format!("/api/v1/projects/{project}/index-runs")
}

fn runs(who: &Browser<'_>, project: &str) -> Value {
    let reply = who.request("GET", &runs_path(project), None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

fn ask_sync(who: &Browser<'_>, project: &str, key: Option<&str>) -> Reply {
    let headers: Vec<(&str, &str)> = key
        .map(|key| ("Idempotency-Key", key))
        .into_iter()
        .collect();
    who.request_with("POST", &runs_path(project), &headers, None)
}

/// Syncs to the end; returns the run once the embedding worker is idle too.
fn sync(op: &Browser<'_>, admin: &Browser<'_>, project: &str) -> Value {
    let key = format!("sync-{}", uuid::Uuid::new_v4());
    let reply = ask_sync(admin, project, Some(&key));
    assert_eq!(reply.status, 202, "{}", reply.body);
    let location = reply.header("location").expect("location").to_owned();
    assert!(location.starts_with(&runs_path(project)), "{location}");
    let started = std::time::Instant::now();
    loop {
        let run = admin.request("GET", &location, None).json()["run"].clone();
        if run["state"] == "published" {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "stuck: {run}");
        std::thread::sleep(Duration::from_millis(20));
    }
    settle(op);
    admin.request("GET", &location, None).json()["run"].clone()
}

/// Inputs of document chunks sent to the model (queries left out).
fn passages(fake: &Fake) -> usize {
    let seen = fake.seen();
    seen.iter().filter(|s| s.starts_with("passage: ")).count()
}

/// The totals of one tool on one channel.
fn tool(runs: &Value, channel: &str, tool: &str) -> Value {
    runs["usage"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|row| row["channel"] == channel && row["tool"] == tool)
        .cloned()
        .unwrap_or(Value::Null)
}

const ALL_JOBS: &str = "SELECT count(*) FROM jobs WHERE ?1 = ?1";
const ALL_VECTORS: &str = "SELECT count(*) FROM embeddings WHERE ?1 = ?1";
const ALL_LINKS: &str = "SELECT count(*) FROM chunk_embeddings WHERE ?1 = ?1";

#[test]
fn an_unchanged_library_makes_no_vector_over_a_restart_a_sync_and_twenty_queries() {
    let m1 = fake_preview("fake-one", 8);
    let mut lab = Lab::new(&m1);
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let first = library(&lab);
    let (p1, p2) = (first.team.p1.clone(), first.team.p2.clone());
    assert_eq!(passages(&fake), SECTIONS + 3 + 1, "one input per chunk");
    let index = runs(&first.team.admin, &p1)["index"].clone();
    assert_eq!(index["documents"], 4);
    assert_eq!(index["chunks"], SECTIONS + 3);
    assert_eq!(index["vectors_pending"], 0);
    let published = runs(&first.team.admin, &p1)["runs"][3].clone();
    assert_eq!(published["path"], "guide/handbook.md");
    assert_eq!(
        published["chunks"],
        json!({ "total": 100, "new": 100, "reused": 0, "removed": 0 })
    );
    assert_eq!(published["vectors"]["created"], 100);
    // The same file in another project is new there: nothing crosses.
    let other = runs(&first.team.admin, &p2)["runs"][0].clone();
    assert_eq!(
        (&other["chunks"]["new"], &other["vectors"]["created"]),
        (&json!(1), &json!(1))
    );
    let vectors = lab.count(ALL_VECTORS, String::new());
    drop(first);

    // A restart, new sessions, a new model instance.
    lab.restart();
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let op = lab.signed_in("operator");
    let admin = lab.signed_in("admin1");
    for project in [&p1, &p2] {
        let run = sync(&op, &admin, project);
        let total = if *project == p1 { SECTIONS + 3 } else { 1 };
        assert_eq!(
            run["chunks"],
            json!({ "total": total, "new": 0, "reused": total, "removed": 0 })
        );
        assert_eq!(
            run["vectors"],
            json!({ "created": 0, "reused": total, "failures": 0, "error_code": null })
        );
    }
    assert_eq!(passages(&fake), 0, "nothing to embed again");

    // Machine 1 uses the Web, machine 2 a new AI session: ten queries each.
    let web = lab.signed_in("readerb");
    let token = pair(lab.addr, &web, &p1);
    let jobs = lab.count(ALL_JOBS, String::new());
    let snapshot = runs(&admin, &p1)["index"]["snapshot_id"].clone();
    let (mut web_bytes, mut device_bytes) = (0, 0);
    let path = format!("/api/v1/projects/{p1}/search");
    for n in 1..=10 {
        let query =
            json!({ "query": format!("phòng ban lưu hồ sơ QD-{:03} trong bao lâu", n * 7) });
        let reply = search(&web, &p1, query.clone());
        assert_eq!(reply.status, 200, "{}", reply.body);
        assert_eq!(reply.json()["snapshot"], snapshot);
        web_bytes += reply.body.len();
        let reply = device_call(lab.addr, "POST", &path, Some(&token), Some(&query));
        assert_eq!(reply.status, 200, "{}", reply.body);
        device_bytes += reply.body.len();
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(passages(&fake), 0, "queries make no document vector");
    assert_eq!(fake.seen().len(), 20, "each query is embedded once");
    assert_eq!(lab.count(ALL_JOBS, String::new()), jobs, "nor an index job");
    assert_eq!(lab.count(ALL_VECTORS, String::new()), vectors);

    // The two costs are told apart, by channel.
    let seen = runs(&admin, &p1);
    for (channel, bytes) in [("web", web_bytes), ("internal", device_bytes)] {
        assert_eq!(
            tool(&seen, channel, "search"),
            json!({ "channel": channel, "tool": "search", "calls": 10, "errors": 0,
                    "response_bytes": bytes, "query_embeddings": 10 })
        );
    }
    assert!(
        runs(&admin, &p2)["usage"]["tools"]
            .as_array()
            .expect("tools")
            .is_empty()
    );
}

#[test]
fn one_changed_chunk_of_a_hundred_makes_one_vector_and_access_changes_make_none() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let lib = library(&lab);
    let t = &lib.team;
    let before = passages(&fake);
    let chunks: BTreeSet<String> = fake.seen().into_iter().collect();

    revise(&t.editor, &t.p1, &lib.handbook, Some(&handbook(true)));
    settle(&t.op);
    let run = runs(&t.admin, &t.p1)["runs"][0].clone();
    assert_eq!(
        run["chunks"],
        json!({ "total": 100, "new": 1, "reused": 99, "removed": 1 })
    );
    assert_eq!(
        run["vectors"],
        json!({ "created": 1, "reused": 99, "failures": 0, "error_code": null })
    );
    let new: Vec<String> = fake.seen()[before..].to_vec();
    assert_eq!(new.len(), 1, "{new:?}");
    assert!(
        new[0].contains("QD-042") && new[0].contains("999"),
        "{new:?}"
    );
    assert!(!chunks.contains(&new[0]));

    // Access: a cloud channel opens, the reader pairs a device, then loses
    // the project. No vector is made; the next read is refused.
    let counts = (
        lab.count(ALL_VECTORS, String::new()),
        lab.count(ALL_LINKS, String::new()),
        lab.count(ALL_JOBS, String::new()),
    );
    let token = pair(lab.addr, &lib.reader, &t.p1);
    let query = json!({ "query": "hồ sơ QD-042 lưu trong bao lâu" });
    let hit = search(&lib.reader, &t.p1, query.clone()).json()["hits"][0].clone();
    assert!(
        hit["excerpt"]
            .as_str()
            .expect("excerpt")
            .contains("999 ngày"),
        "{hit}"
    );
    let snapshot = runs(&t.admin, &t.p1)["index"]["snapshot_id"].clone();
    let chunk = format!(
        "/api/v1/projects/{}/snapshots/{}/chunks/{}",
        t.p1,
        snapshot.as_str().expect("snapshot"),
        hit["chunk_id"].as_str().expect("chunk")
    );
    assert_eq!(lib.reader.request("GET", &chunk, None).status, 200);
    assert_eq!(
        device_call(lab.addr, "GET", &chunk, Some(&token), None).status,
        200
    );
    let channels = json!({ "channels": ["claude_cloud"] }).to_string();
    let path = format!("/api/v1/projects/{}/channels", t.p1);
    assert_eq!(t.admin.request("PUT", &path, Some(&channels)).status, 200);
    let member = format!("/api/v1/projects/{}/members/{}", t.p1, lib.reader_id);
    let removed = t.admin.request("DELETE", &member, None);
    assert!(removed.status < 300, "{}", removed.body);

    assert_eq!(search(&lib.reader, &t.p1, query.clone()).status, 404);
    assert_eq!(lib.reader.request("GET", &chunk, None).status, 404);
    let search_path = format!("/api/v1/projects/{}/search", t.p1);
    for reply in [
        device_call(lab.addr, "POST", &search_path, Some(&token), Some(&query)),
        device_call(lab.addr, "GET", &chunk, Some(&token), None),
    ] {
        assert!([401, 404].contains(&reply.status), "{}", reply.body);
    }
    settle(&t.op);
    assert_eq!(
        passages(&fake),
        before + 1,
        "no vector for a change of access"
    );
    assert_eq!(
        counts,
        (
            lab.count(ALL_VECTORS, String::new()),
            lab.count(ALL_LINKS, String::new()),
            lab.count(ALL_JOBS, String::new()),
        )
    );
    // Refused reads are audited, not counted as use of the project.
    let web = tool(&runs(&t.admin, &t.p1), "web", "search");
    assert_eq!((&web["calls"], &web["errors"]), (&json!(1), &json!(0)));
}

#[test]
fn only_project_admins_see_or_start_index_runs() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    lab.install(&Fake::new(&m1));
    let t = team(&lab);
    create(
        &t.editor,
        &t.p1,
        "billing/readme.md",
        "# Đọc trước\n\nNội dung.\n",
    );
    settle(&t.op);
    let run = runs(&t.admin, &t.p1)["runs"][0]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let jobs = lab.count(ALL_JOBS, String::new());
    let one = format!("{}/{run}", runs_path(&t.p1));

    // An editor sees the project but may not manage its index; the
    // operator is no member and learns nothing.
    for (who, status) in [(&t.editor, 403), (&t.op, 404)] {
        assert_eq!(who.request("GET", &runs_path(&t.p1), None).status, status);
        assert_eq!(who.request("GET", &one, None).status, status);
        assert_eq!(ask_sync(who, &t.p1, Some("sync-key-0001")).status, status);
    }
    // An AI's credential never reaches it, not even its admin's own.
    let token = pair(lab.addr, &t.admin, &t.p1);
    for (method, path) in [
        ("GET", runs_path(&t.p1)),
        ("GET", one.clone()),
        ("POST", runs_path(&t.p1)),
    ] {
        let reply = device_call(lab.addr, method, &path, Some(&token), None);
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (401, "session_required")
        );
    }
    assert_eq!(
        lab.count(ALL_JOBS, String::new()),
        jobs,
        "nobody started a job"
    );

    // The admin of another project's run id finds nothing here.
    assert_eq!(
        t.admin
            .request("GET", &format!("{}/{run}", runs_path(&t.p2)), None)
            .status,
        404
    );
    assert_eq!(t.admin.request("GET", &one, None).status, 200);

    // A key is required; the same key is the same job.
    assert_eq!(ask_sync(&t.admin, &t.p1, None).status, 400);
    let first = ask_sync(&t.admin, &t.p1, Some("sync-key-0001"));
    let retry = ask_sync(&t.admin, &t.p1, Some("sync-key-0001"));
    assert_eq!((first.status, retry.status), (202, 202));
    assert_eq!(first.json()["job"]["id"], retry.json()["job"]["id"]);
    assert_eq!(retry.json()["replayed"], true);
    assert_eq!(lab.count(ALL_JOBS, String::new()), jobs + 1);
}

#[test]
fn a_failing_model_is_counted_on_the_run_until_it_works_again() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let t = team(&lab);
    fake.fail(true);
    create(
        &t.editor,
        &t.p1,
        "billing/readme.md",
        "# Đọc trước\n\nNội dung.\n",
    );
    let started = std::time::Instant::now();
    let run = loop {
        let reply = runs(&t.admin, &t.p1);
        if reply["runs"][0]["vectors"]["failures"].as_u64() > Some(0) {
            assert_eq!(reply["index"]["vectors_pending"], 1);
            break reply["runs"][0].clone();
        }
        assert!(started.elapsed() < Duration::from_secs(20), "{reply}");
        std::thread::sleep(Duration::from_millis(50));
    };
    // The document is published and searchable by keyword meanwhile.
    assert_eq!(run["state"], "published");
    assert_eq!(run["vectors"]["error_code"], "inference_failed");
    fake.fail(false);
    settle(&t.op);
    let run = runs(&t.admin, &t.p1)["runs"][0].clone();
    assert_eq!(run["vectors"]["created"], 1);
}

#[test]
fn reads_are_held_to_a_budget_per_person_channel_and_project() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let t = team(&lab);
    for project in [&t.p1, &t.p2] {
        create(
            &t.editor,
            project,
            "billing/readme.md",
            "# Đọc trước\n\nPhản hồi trong 3 ngày.\n",
        );
    }
    settle(&t.op);
    let query = json!({ "query": "phản hồi trong mấy ngày" });
    let token = pair(lab.addr, &t.editor, &t.p1);
    let size = search(&t.editor, &t.p1, query.clone()).body.len() as u64;

    // Bytes: the reply that crosses the budget is served, the next is not,
    // and nothing is embedded for it.
    lab.state().set_read_budgets(1000, size + 1);
    assert_eq!(search(&t.editor, &t.p1, query.clone()).status, 200);
    let embedded = fake.seen().len();
    let refused = search(&t.editor, &t.p1, query.clone());
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (429, "rate_limited")
    );
    let wait: u64 = refused
        .header("retry-after")
        .expect("retry-after")
        .parse()
        .expect("seconds");
    assert!((1..=60).contains(&wait));
    assert_eq!(fake.seen().len(), embedded);
    let status = format!("/api/v1/projects/{}/status", t.p1);
    assert_eq!(t.editor.request("GET", &status, None).status, 429);

    // Another project, another channel and another person have their own.
    assert_eq!(search(&t.editor, &t.p2, query.clone()).status, 200);
    let path = format!("/api/v1/projects/{}/search", t.p1);
    assert_eq!(
        device_call(lab.addr, "POST", &path, Some(&token), Some(&query)).status,
        200
    );
    assert_eq!(search(&t.admin, &t.p1, query.clone()).status, 200);
    let web = tool(&runs(&t.admin, &t.p1), "web", "search");
    assert_eq!((&web["calls"], &web["errors"]), (&json!(3), &json!(1)));

    // Requests: a person's reads per minute, over every project.
    lab.state().set_read_budgets(1, 1 << 20);
    assert_eq!(search(&t.editor, &t.p2, query).status, 429);
}

#[test]
fn a_new_model_is_a_run_of_its_own_and_going_back_reuses_its_vectors() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    lab.install(&Fake::new(&m1));
    let t = team(&lab);
    create(&t.editor, &t.p1, "billing/readme.md", &handbook(false));
    settle(&t.op);

    let m2 = fake_preview("fake-two", 6);
    let use_model = |model: &rag_models::registry::Preview| {
        let preview = model.clone();
        lab.sql(move |tx| {
            let bad = |_| rag_store::rusqlite::Error::InvalidQuery;
            registry::record_import(tx, &preview, None).map_err(bad)?;
            registry::publish(tx, &preview.id, None).map_err(bad)?;
            Ok(())
        });
        let fake = Fake::new(model);
        lab.state()
            .models()
            .install(Arc::clone(&fake) as Arc<dyn Embedder>, None);
        settle(&t.op);
        fake
    };
    let fake = use_model(&m2);
    assert_eq!(passages(&fake), SECTIONS);
    let run = runs(&t.admin, &t.p1)["runs"][0].clone();
    assert_eq!(
        (&run["kind"], &run["state"]),
        (&json!("model"), &json!("published"))
    );
    assert_eq!(run["model_id"], m2.id.as_str());
    assert_eq!(
        run["chunks"],
        json!({ "total": 100, "new": 0, "reused": 100, "removed": 0 })
    );
    assert_eq!(
        run["vectors"],
        json!({ "created": 100, "reused": 0, "failures": 0, "error_code": null })
    );
    // P2 serves nothing: it has no run.
    assert!(
        runs(&t.admin, &t.p2)["runs"]
            .as_array()
            .expect("runs")
            .is_empty()
    );

    let fake = use_model(&m1);
    assert_eq!(passages(&fake), 0);
    let run = runs(&t.admin, &t.p1)["runs"][0].clone();
    assert_eq!(
        run["vectors"],
        json!({ "created": 0, "reused": 100, "failures": 0, "error_code": null })
    );
}

#[test]
fn the_hub_frees_replaced_chunks_and_vectors_by_itself() {
    let m1 = fake_preview("fake-one", 8);
    let mut lab = Lab::new(&m1);
    lab.install(&Fake::new(&m1));
    let t = team(&lab);
    let p1 = t.p1.clone();
    let doc = create(&t.editor, &p1, "guide/handbook.md", &handbook(false));
    revise(&t.editor, &p1, &doc, Some(&handbook(true)));
    settle(&t.op);
    drop(t);
    let chunks = "SELECT count(*) FROM chunks WHERE ?1 = ?1";
    assert_eq!(lab.count(chunks, String::new()), 200);
    assert_eq!(lab.count(ALL_VECTORS, String::new()), 101);

    // Two days later, at the next start.
    lab.sql(|tx| {
        tx.execute_batch(
            "UPDATE snapshots SET activated_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-2 days')",
        )
    });
    lab.restart();
    let started = std::time::Instant::now();
    while lab.count(ALL_VECTORS, String::new()) != 100 {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "never cleaned up"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(lab.count(chunks, String::new()), 100);
    assert_eq!(lab.count(ALL_LINKS, String::new()), 100);

    // What is served is whole: a sync has nothing to make.
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let (op, admin) = (lab.signed_in("operator"), lab.signed_in("admin1"));
    let run = sync(&op, &admin, &p1);
    assert_eq!(
        (&run["chunks"]["new"], &run["vectors"]["reused"]),
        (&json!(0), &json!(100))
    );
    assert_eq!(passages(&fake), 0);
    let hit = search(
        &admin,
        &p1,
        json!({ "query": "hồ sơ QD-042 lưu trong bao lâu" }),
    );
    assert!(hit.body.contains("999 ngày"), "{}", hit.body);
}
