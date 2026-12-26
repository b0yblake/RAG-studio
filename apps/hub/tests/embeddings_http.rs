//! L07-T02 and L07-T03 over HTTP with a deterministic embedder (no model
//! files): which document changes make new vectors, reuse across restarts,
//! projects kept apart, models never mixed, a batch whose model stopped
//! being active stores nothing; hybrid search with its keyword fallback
//! while the model is out (LAN08), the same chunk ids for a Web session and
//! a device credential, and query embeddings counted apart; and reranking
//! (L07-T04) with a deterministic scorer: its order, a scorer that is
//! missing, late or out, and access lost while it runs.

mod common;
#[path = "common/embed.rs"]
mod embed;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use embed::*;
use rag_hub::turns::SearchLimits;
use rag_models::manifest::TOKENIZER_FILES;
use rag_models::manifest::sha256_hex;
use rag_models::registry;
use rag_models::rerank::{RERANKER_SCHEMA, Reference, RerankProbe};
use rag_models::rerank_registry::{self, RerankPreview};
use rag_models::{Embedder, ModelError, RerankManifest, Scorer};
use serde_json::{Value, json};

const POLICY: &str = "# Hoàn tiền\n\n## Thẻ\nHoàn tiền về thẻ trong 7 ngày làm việc kể từ khi duyệt.\n\n## Ví điện tử\nHoàn tiền về ví trong 24 giờ.\n\n# Giao hàng\n\n## Nội thành\nGiao trong ngày nếu đặt trước 11 giờ.\n";
const POLICY_RENAMED: &str = "# Hoàn tiền cho khách lẻ\n\n## Thẻ\nHoàn tiền về thẻ trong 7 ngày làm việc kể từ khi duyệt.\n\n## Ví điện tử\nHoàn tiền về ví trong 24 giờ.\n\n# Giao hàng\n\n## Nội thành\nGiao trong ngày nếu đặt trước 11 giờ.\n";
const ERRORS: &str = "# Mã lỗi\n\n## PAY-409\nGửi lại lệnh thanh toán sau 5 phút.\n";
const OTHER: &str = "# Kho\n\n## Nhập kho\nKiểm đếm hàng trước khi ký nhận.\n";

const LINKS_P: &str = "SELECT count(*) FROM chunk_embeddings WHERE project_id = ?1";
const VECTORS_P: &str = "SELECT count(*) FROM embeddings WHERE project_id = ?1";

#[test]
fn only_changed_inputs_get_new_vectors_even_after_a_restart() {
    let m1 = fake_preview("fake-one", 8);
    let mut lab = Lab::new(&m1);
    let fake = Fake::new(&m1);
    lab.install(&fake);
    let t = team(&lab);

    let policy = create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    let errors = create(&t.editor, &t.p1, "codes/errors.md", ERRORS);
    create(&t.editor, &t.p2, "ops/warehouse.md", OTHER);
    let first = settle(&t.op);
    let first_inputs = fake.seen();
    assert!(!first_inputs.is_empty());
    assert_eq!(
        first["embedding"]["document_embeddings"],
        first_inputs.len()
    );
    let p2_vectors = lab.count(VECTORS_P, t.p2.clone());
    assert!(p2_vectors > 0);
    assert_eq!(
        lab.count(LINKS_P, t.p1.clone()) + lab.count(LINKS_P, t.p2.clone()),
        lab.count("SELECT count(*) FROM chunks WHERE ?1 = ?1", String::new()),
        "every chunk has a vector"
    );

    // A new revision with the same text, and a change of channels (ACL
    // labels), make no new vector.
    revise(&t.editor, &t.p1, &errors, None);
    let channels = json!({ "channels": ["claude_cloud"] }).to_string();
    let reply = t.admin.request(
        "PUT",
        &format!("/api/v1/projects/{}/channels", t.p1),
        Some(&channels),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    let reply = t.admin.request(
        "PUT",
        &format!("/api/v1/projects/{}/documents/{policy}/channels", t.p1),
        Some(&channels),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    lab.state().models().wake();
    settle(&t.op);
    assert_eq!(fake.seen().len(), first_inputs.len(), "no new embedding");

    // Renaming a parent section changes the input of the chunks under it
    // only: the other section's chunks keep their vectors, P2 is untouched.
    revise(&t.editor, &t.p1, &policy, Some(POLICY_RENAMED));
    let after = settle(&t.op);
    let new_inputs: Vec<String> = fake.seen()[first_inputs.len()..].to_vec();
    assert!(
        !new_inputs.is_empty(),
        "the renamed section is embedded again"
    );
    for input in &new_inputs {
        assert!(
            input.contains("Hoàn tiền cho khách lẻ"),
            "only the renamed section: {input}"
        );
        assert!(
            !input.contains("Giao trong ngày"),
            "the other section is reused: {input}"
        );
        assert!(!input.contains("Kiểm đếm"), "P2 is untouched: {input}");
    }
    assert!(after["embedding"]["reused"].as_u64().expect("reused") > 0);
    assert_eq!(lab.count(VECTORS_P, t.p2.clone()), p2_vectors);

    // A restart with the same configuration embeds nothing.
    let total = fake.seen().len();
    lab.restart();
    let fake_again = Fake::new(&m1);
    lab.install(&fake_again);
    let op = lab.signed_in("operator");
    lab.state().models().wake();
    let body = settle(&op);
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        fake_again.seen().is_empty(),
        "restart embedded {:?}",
        fake_again.seen()
    );
    assert_eq!(body["embedding"]["batches"], 0);
    assert_eq!(fake.seen().len(), total);
}

#[test]
fn models_never_mix_and_a_batch_of_a_retired_model_stores_nothing() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    let fake1 = Fake::new(&m1);
    lab.install(&fake1);
    let t = team(&lab);
    create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    settle(&t.op);
    let m1_links = lab.count(
        "SELECT count(*) FROM chunk_embeddings WHERE model_id = ?1",
        m1.id.clone(),
    );
    assert!(m1_links > 0);

    // A second model: every chunk gets its own vector under it; nothing of
    // the first model is reused or overwritten.
    let m2 = fake_preview("fake-two", 6);
    let preview = m2.clone();
    lab.sql(move |tx| {
        registry::record_import(tx, &preview, None)
            .map_err(|_| rag_store::rusqlite::Error::InvalidQuery)?;
        registry::publish(tx, &preview.id, None)
            .map_err(|_| rag_store::rusqlite::Error::InvalidQuery)?;
        Ok(())
    });
    let fake2 = Fake::new(&m2);
    lab.state()
        .models()
        .install(Arc::clone(&fake2) as Arc<dyn Embedder>, None);
    settle(&t.op);
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM chunk_embeddings WHERE model_id = ?1",
            m2.id.clone()
        ),
        m1_links
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM chunk_embeddings WHERE model_id = ?1",
            m1.id.clone()
        ),
        m1_links
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM embeddings WHERE model_id = ?1 AND dims <> 6",
            m2.id.clone()
        ),
        0
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM embeddings WHERE model_id = ?1 AND dims <> 8",
            m1.id.clone()
        ),
        0
    );
    assert_eq!(
        fake2.seen().len(),
        fake1.seen().len(),
        "the second model embeds every input itself"
    );

    // The model is retired while a batch is being embedded: the batch is
    // dropped and nothing is stored for it.
    let (entered, release) = fake2.hold();
    let doc = create(&t.editor, &t.p1, "codes/errors.md", ERRORS);
    entered
        .recv_timeout(Duration::from_secs(20))
        .expect("batch started");
    let id = m2.id.clone();
    lab.sql(move |tx| {
        tx.execute(
            "UPDATE embedding_models SET state = 'retired' WHERE id = ?1",
            [id],
        )?;
        Ok(())
    });
    release.send(()).expect("release");
    let started = Instant::now();
    while lab
        .state()
        .models()
        .stats()
        .dropped
        .load(std::sync::atomic::Ordering::Relaxed)
        == 0
    {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "batch never dropped"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let pay = lab.count(
        "SELECT count(*) FROM chunk_embeddings ce JOIN chunks c ON c.pk = ce.chunk_pk WHERE c.source_text LIKE '%' || ?1 || '%'",
        "PAY-409".to_owned(),
    );
    assert_eq!(pay, 0, "nothing stored for {doc}");
}

// ------------------------------------------------------------- hybrid ----

fn counter(
    lab: &Lab,
    pick: fn(&rag_hub::models::EmbedStats) -> &std::sync::atomic::AtomicU64,
) -> u64 {
    pick(lab.state().models().stats()).load(Ordering::Relaxed)
}

#[test]
fn hybrid_falls_back_to_keywords_while_the_model_is_out_and_web_and_device_get_the_same_ids() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    // The published model cannot be loaded (its files are absent).
    lab.wait_failed();
    let t = team(&lab);
    let policy = create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    let reply = search(&t.editor, &t.p1, json!({ "query": "hoàn tiền thẻ" }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["mode_used"], "keyword");
    assert_eq!(body["warnings"], json!(["model_unavailable"]));
    assert!(!chunk_ids(&body).is_empty());
    let hybrid = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "mode": "hybrid" }),
    );
    assert_eq!(
        (hybrid.status, hybrid.code()),
        (503, "hybrid_unavailable".to_owned())
    );
    let st = status(&t.editor, &t.p1);
    assert_eq!(st["modes"], json!(["keyword"]));
    assert_eq!(st["warnings"], json!(["model_unavailable"]));
    assert_eq!(st["embedding"], Value::Null);

    // The model is back: every chunk gets its vector, searches run hybrid.
    let fake = Fake::new(&m1);
    lab.install(&fake);
    // Hashed vectors are unrelated to meaning: let every chunk through.
    lab.state().models().set_min_similarity(-1.0);
    let settled = settle(&t.op);
    let documents = settled["embedding"]["document_embeddings"].clone();
    let st = status(&t.editor, &t.p1);
    assert_eq!(st["modes"], json!(["keyword", "hybrid"]));
    assert_eq!(st["embedding"], json!(m1.id));
    assert_eq!(st["warnings"], json!([]));
    let web = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "k": 5 }),
    )
    .json();
    assert_eq!(web["mode_used"], "hybrid");
    assert_eq!(web["warnings"], json!([]));

    // Claude Code reaches the Hub through the bridge with a device
    // credential: same person, project, mode and snapshot, same chunk ids.
    let token = pair(lab.addr, &t.editor, &t.p1);
    let device = device_call(
        lab.addr,
        "POST",
        &format!("/api/v1/projects/{}/search", t.p1),
        Some(&token),
        Some(&json!({ "query": "hoàn tiền thẻ", "k": 5 })),
    );
    assert_eq!(device.status, 200, "{}", device.body);
    let device = device.json();
    assert_eq!(device["mode_used"], "hybrid");
    assert_eq!(device["snapshot"], web["snapshot"]);
    assert_eq!(chunk_ids(&device), chunk_ids(&web));
    let device_status = device_call(
        lab.addr,
        "GET",
        &format!("/api/v1/projects/{}/status", t.p1),
        Some(&token),
        None,
    )
    .json();
    assert_eq!(device_status["modes"], json!(["keyword", "hybrid"]));

    // Two queries were embedded, counted apart from document embeddings;
    // a keyword search embeds nothing.
    assert_eq!(counter(&lab, |s| &s.query_embeddings), 2);
    let keyword = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "mode": "keyword" }),
    );
    assert_eq!(keyword.json()["mode_used"], "keyword");
    let models = t.op.request("GET", "/api/v1/admin/models", None).json();
    assert_eq!(models["embedding"]["query_embeddings"], 2);
    assert_eq!(models["embedding"]["document_embeddings"], documents);
    let queries: Vec<String> = fake
        .seen()
        .into_iter()
        .filter(|input| input.starts_with("query: "))
        .collect();
    assert_eq!(queries, ["query: hoàn tiền thẻ", "query: hoàn tiền thẻ"]);

    // LAN08: the model breaks while a new document is being embedded. The
    // new text is found at once by keywords, with a warning; an explicit
    // hybrid search is refused; nothing half-done is stored.
    fake.fail(true);
    create(&t.editor, &t.p1, "codes/errors.md", ERRORS);
    let reply = search(&t.editor, &t.p1, json!({ "query": "PAY-409" }));
    assert_eq!(reply.status, 200, "{}", reply.body);
    let body = reply.json();
    assert_eq!(body["mode_used"], "keyword");
    assert_eq!(body["warnings"], json!(["query_embedding_failed"]));
    assert_eq!(body["hits"][0]["path"], "codes/errors.md");
    assert_eq!(counter(&lab, |s| &s.query_failures), 1);
    let hybrid = search(
        &t.editor,
        &t.p1,
        json!({ "query": "PAY-409", "mode": "hybrid" }),
    );
    assert_eq!(
        (hybrid.status, hybrid.code()),
        (503, "hybrid_unavailable".to_owned())
    );
    let st = status(&t.editor, &t.p1);
    assert_eq!(st["modes"], json!(["keyword"]));
    assert_eq!(st["warnings"], json!(["embedding_pending"]));
    let stored = lab.count(
        "SELECT count(*) FROM chunk_embeddings ce JOIN chunks c ON c.pk = ce.chunk_pk WHERE instr(c.source_text, ?1) > 0",
        "PAY-409".to_owned(),
    );
    assert_eq!(stored, 0);

    // A new revision while vectors are being made: the new text is served
    // by keywords, never the old revision's vector mixed in.
    fake.fail(false);
    let (entered, release) = fake.hold();
    lab.state().models().wake();
    entered
        .recv_timeout(Duration::from_secs(20))
        .expect("batch started");
    let reply = search(&t.editor, &t.p1, json!({ "query": "PAY-409" })).json();
    assert_eq!(reply["mode_used"], "keyword");
    assert_eq!(reply["warnings"], json!(["embedding_pending"]));
    release.send(()).expect("release");
    settle(&t.op);
    let back = search(&t.editor, &t.p1, json!({ "query": "PAY-409" })).json();
    assert_eq!(back["mode_used"], "hybrid");
    assert_eq!(back["hits"][0]["path"], "codes/errors.md");
    // A new revision: whatever mode runs, every hit of that document is
    // of its new head, never a chunk of the old revision.
    revise(&t.editor, &t.p1, &policy, Some(POLICY_RENAMED));
    let head = t
        .editor
        .request(
            "GET",
            &format!("/api/v1/projects/{}/documents/{policy}", t.p1),
            None,
        )
        .json()["document"]["head"]["revision_id"]
        .clone();
    let renamed = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền khách lẻ", "k": 10 }),
    )
    .json();
    let hits = renamed["hits"].as_array().expect("hits");
    assert!(hits.iter().any(|hit| {
        hit["section_path"]
            .as_str()
            .expect("section")
            .contains("khách lẻ")
    }));
    for hit in hits.iter().filter(|hit| hit["path"] == "policy/refunds.md") {
        assert_eq!(hit["revision"], head, "{hit}");
    }
}

// ----------------------------------------------------------- reranking ----

/// A reranker row whose files are not on disk: the Hub's own load fails.
fn fake_reranker(name: &str) -> RerankPreview {
    let graph = "onnx/model.onnx";
    let model = RerankManifest {
        schema: RERANKER_SCHEMA.to_owned(),
        name: name.to_owned(),
        source: "test".to_owned(),
        base_model: "test".to_owned(),
        revision: "0".to_owned(),
        license: "Apache-2.0".to_owned(),
        max_tokens: 512,
        min_best: 0.0,
        min_each: -5.0,
        graph: graph.to_owned(),
        reference: vec![Reference {
            query: "q".to_owned(),
            passage: "p".to_owned(),
            score: 1.0,
        }],
        reference_tolerance: 0.1,
        files: TOKENIZER_FILES
            .iter()
            .copied()
            .chain([graph])
            .map(|file| (file.to_owned(), sha256_hex(name.as_bytes())))
            .collect(),
    };
    RerankPreview {
        id: model.id(),
        fingerprint: model.fingerprint(),
        model,
        runtime: fake_preview("runtime", 8).runtime,
        probe: RerankProbe {
            pairs: 1,
            worst_difference: 0.0,
        },
    }
}

/// Scores a passage 1 when it contains `favourite`, else -1. Optionally
/// holds inside the first passage until the test lets it go.
struct FakeScorer {
    id: String,
    favourite: &'static str,
    questions: Mutex<Vec<String>>,
    hold: Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>,
    fail: AtomicBool,
}

impl FakeScorer {
    /// The next passage signals `entered` and waits for `release`.
    fn hold(&self) -> (mpsc::Receiver<()>, mpsc::Sender<()>) {
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *self.hold.lock().expect("hold") = Some((entered_tx, release_rx));
        (entered_rx, release_tx)
    }
}

impl Scorer for FakeScorer {
    fn model_id(&self) -> &str {
        &self.id
    }
    fn min_best(&self) -> f32 {
        0.0
    }
    fn min_each(&self) -> f32 {
        -5.0
    }
    fn score(&self, question: &str, passage: &str) -> Result<f32, ModelError> {
        let held = self.hold.lock().expect("hold").take();
        if let Some((entered, release)) = held {
            let _ = entered.send(());
            let _ = release.recv_timeout(Duration::from_secs(20));
        }
        if self.fail.load(Ordering::SeqCst) {
            return Err(ModelError::Inference("fake reranker is out".to_owned()));
        }
        self.questions
            .lock()
            .expect("questions")
            .push(question.to_owned());
        Ok(if passage.contains(self.favourite) {
            1.0
        } else {
            -1.0
        })
    }
}

/// A Hub with vectors for every chunk and a published reranker whose files
/// are absent, as after a restart with a broken install.
fn rerank_lab(row: &RerankPreview) -> (Lab, Team) {
    let m1 = fake_preview("fake-one", 8);
    let mut lab = Lab::new(&m1);
    let recorded = row.clone();
    registry::change(&lab.store(), move |tx| {
        rerank_registry::record_import(tx, &recorded, None)?;
        rerank_registry::publish(tx, &recorded.id, None)?;
        Ok(())
    })
    .expect("reranker");
    lab.restart();
    lab.install(&Fake::new(&m1));
    lab.state().models().set_min_similarity(-1.0);
    let t = team(&lab);
    create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    settle(&t.op);
    (lab, t)
}

fn install_scorer(lab: &Lab, id: &str) -> Arc<FakeScorer> {
    let scorer = Arc::new(FakeScorer {
        id: id.to_owned(),
        favourite: "Nội thành",
        questions: Mutex::new(Vec::new()),
        hold: Mutex::new(None),
        fail: AtomicBool::new(false),
    });
    lab.state()
        .models()
        .rerankers()
        .install(Arc::clone(&scorer) as Arc<dyn Scorer>, None);
    scorer
}

#[test]
fn a_reranker_orders_hybrid_answers_and_never_makes_a_search_fail() {
    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let question = json!({ "query": "hoàn tiền thẻ" });
    let ask = |warnings: Value| {
        let reply = search(&t.editor, &t.p1, question.clone());
        assert_eq!(reply.status, 200, "{}", reply.body);
        let body = reply.json();
        assert_eq!(body["mode_used"], "hybrid");
        assert_eq!(body["warnings"], warnings);
        body
    };
    let reranking = || {
        let body = t.op.request("GET", "/api/v1/admin/models", None).json();
        (body["reranking"].clone(), body["rerankers"].clone())
    };

    // Published but unusable: the operator sees why, searches go on.
    let (now, rows) = reranking();
    assert_eq!(
        (&now["state"], &now["error_code"], &now["reranker_id"]),
        (&json!("failed"), &json!("file_missing"), &json!(row.id))
    );
    assert_eq!(rows[0]["state"], "active");
    let fused = ask(json!(["reranker_unavailable"]));
    let fused_ids = chunk_ids(&fused);
    assert!(fused_ids.len() > 1);

    // In use: its favourite comes first.
    let scorer = install_scorer(&lab, &row.id);
    let best = ask(json!([]));
    assert_eq!(best["hits"][0]["heading"], "Nội thành");
    // The scores stay in the Hub.
    assert!(!best.to_string().contains("score"), "{best}");
    let asked = scorer.questions.lock().expect("questions").clone();
    assert!(asked.iter().all(|q| q == "hoàn tiền thẻ") && !asked.is_empty());
    // A keyword search does not use it.
    let keyword = search(
        &t.editor,
        &t.p1,
        json!({ "query": "hoàn tiền thẻ", "mode": "keyword" }),
    );
    assert_eq!(keyword.json()["mode_used"], "keyword");
    assert_eq!(
        scorer.questions.lock().expect("questions").len(),
        asked.len()
    );

    // Too slow: the fused order, at the deadline and not later.
    let rerankers = lab.state().models().rerankers();
    rerankers.set_budget(Duration::from_millis(300));
    let (entered, release) = scorer.hold();
    let started = Instant::now();
    let late = ask(json!(["rerank_timeout"]));
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(chunk_ids(&late), fused_ids);
    entered.try_recv().expect("the scorer was asked");
    release.send(()).expect("release");
    rerankers.set_budget(Duration::from_secs(20));
    // Broken: the same.
    scorer.fail.store(true, Ordering::SeqCst);
    assert_eq!(chunk_ids(&ask(json!(["rerank_failed"]))), fused_ids);
    scorer.fail.store(false, Ordering::SeqCst);
    assert_eq!(ask(json!([]))["hits"][0]["heading"], "Nội thành");
    let (now, _) = reranking();
    assert_eq!(
        (
            &now["state"],
            &now["questions"],
            &now["timeouts"],
            &now["busy"],
            &now["failures"]
        ),
        (&json!("ready"), &json!(2), &json!(1), &json!(0), &json!(1))
    );

    // Only operators change it; one that does not load is not published.
    let path = |id: &str, action: &str| format!("/api/v1/admin/rerankers/{id}/{action}");
    for action in ["publish", "retire"] {
        let refused = t.editor.request("POST", &path(&row.id, action), None);
        assert_eq!(
            (refused.status, refused.code()),
            (403, "operator_required".to_owned())
        );
    }
    let other = fake_reranker("another");
    let recorded = other.clone();
    registry::change(&lab.store(), move |tx| {
        rerank_registry::record_import(tx, &recorded, None)
    })
    .expect("another");
    let refused = t.op.request("POST", &path(&other.id, "publish"), None);
    assert_eq!(
        (refused.status, refused.code()),
        (422, "file_missing".to_owned())
    );
    let unknown = t.op.request("POST", &path("rnothere", "retire"), None);
    assert_eq!(
        (unknown.status, unknown.code()),
        (404, "model_not_found".to_owned())
    );
    assert_eq!(ask(json!([]))["hits"][0]["heading"], "Nội thành");

    // Retired: the fused order again, nothing to warn about.
    let retired = t.op.request("POST", &path(&row.id, "retire"), None);
    assert_eq!(retired.status, 200, "{}", retired.body);
    let retired = retired.json();
    assert_eq!(retired["reranker"]["state"], "retired");
    assert_eq!(retired["reranking"]["state"], "off");
    assert_eq!(chunk_ids(&ask(json!([]))), fused_ids);
    let audited = |action: &str| {
        lab.count(
            "SELECT count(*) FROM audit WHERE action = ?1",
            action.to_owned(),
        )
    };
    assert_eq!(
        (audited("reranker.publish"), audited("reranker.retire")),
        (2, 2)
    );
}

#[test]
fn access_lost_while_the_reranker_runs_stops_the_answer() {
    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let scorer = install_scorer(&lab, &row.id);
    lab.state()
        .models()
        .rerankers()
        .set_budget(Duration::from_secs(20));
    let path = format!("/api/v1/projects/{}/search", t.p1);
    let question = json!({ "query": "hoàn tiền thẻ" });

    // A device whose binding is revoked while its question is scored.
    let token = pair(lab.addr, &t.editor, &t.p1);
    let device = || device_call(lab.addr, "POST", &path, Some(&token), Some(&question));
    assert_eq!(device().status, 200);
    let (entered, release) = scorer.hold();
    let reply = std::thread::scope(|scope| {
        let asked = scope.spawn(device);
        entered
            .recv_timeout(Duration::from_secs(20))
            .expect("scoring");
        let bindings = t.editor.request("GET", "/api/v1/bindings", None).json();
        let id = bindings["bindings"][0]["id"].as_str().expect("binding");
        let revoked =
            t.editor
                .request("POST", &format!("/api/v1/bindings/{id}/revoke"), Some("{}"));
        assert_eq!(revoked.status, 200, "{}", revoked.body);
        release.send(()).expect("release");
        asked.join().expect("search")
    });
    assert_eq!(
        (reply.status, reply.code()),
        (401, "credential_revoked".to_owned())
    );
    assert!(!reply.body.contains("Hoàn tiền"), "{}", reply.body);
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM audit WHERE action = 'search' AND reason = ?1",
            "credential_revoked".to_owned(),
        ),
        1
    );

    // A session signed out in another tab.
    let (entered, release) = scorer.hold();
    let reply = std::thread::scope(|scope| {
        let asked = scope.spawn(|| t.editor.request("POST", &path, Some(&question.to_string())));
        entered
            .recv_timeout(Duration::from_secs(20))
            .expect("scoring");
        let out = t.editor.request("POST", "/api/v1/auth/logout", None);
        assert!(out.status < 300, "{}", out.body);
        release.send(()).expect("release");
        asked.join().expect("search")
    });
    assert_eq!(reply.status, 401, "{}", reply.body);
    assert!(!reply.body.contains("Hoàn tiền"), "{}", reply.body);
}

// -------------------------------------------------------- measurements ----

fn measurements(who: &common::Browser<'_>, project: &str) -> Value {
    let path = format!("/api/v1/projects/{project}/measurements");
    let reply = who.request("GET", &path, None);
    assert_eq!(reply.status, 200, "{}", reply.body);
    reply.json()
}

fn row<'a>(rows: &'a Value, channel: &str, tool: &str, mode: &str) -> &'a Value {
    rows["answers"]
        .as_array()
        .expect("answers")
        .iter()
        .find(|r| {
            r["channel"] == channel && r["tool"] == tool && r["mode"].as_str().unwrap_or("") == mode
        })
        .unwrap_or_else(|| panic!("no {channel} {tool} {mode}: {rows}"))
}

fn step(row: &Value, name: &str) -> f64 {
    row["steps"]
        .as_array()
        .expect("steps")
        .iter()
        .find(|s| s["step"] == name)
        .and_then(|s| s["max_ms"].as_f64())
        .unwrap_or_else(|| panic!("no step {name}: {row}"))
}

#[test]
fn measurements_tell_cold_warm_fallback_error_and_timeout_apart() {
    let row_of = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row_of);
    let models = lab.state().models();
    let ask = |body: Value| search(&t.editor, &t.p1, body);
    let question = json!({ "query": "hoàn tiền thẻ" });

    // Warm: reranked; then a scorer that is too slow.
    let scorer = install_scorer(&lab, &row_of.id);
    let warm = ask(question.clone());
    let timing = warm.header("server-timing").expect("timing").to_owned();
    let hub_ms: f64 = timing
        .strip_prefix("hub;dur=")
        .expect("dur")
        .parse()
        .expect("ms");
    models.rerankers().set_budget(Duration::from_millis(300));
    let (_entered, release) = scorer.hold();
    let late = ask(question.clone());
    release.send(()).expect("release");
    models.rerankers().set_budget(Duration::from_secs(20));
    // Cold: the model is still loading. A search that asked for vectors is
    // a fallback; one that asked for keywords is not; an explicit hybrid
    // search is an error.
    let model = models.embedder().expect("model");
    models.loading(model.model_id());
    let cold = ask(question.clone());
    let keyword = ask(json!({ "query": "hoàn tiền thẻ", "mode": "keyword" }));
    let refused = ask(json!({ "query": "hoàn tiền thẻ", "mode": "hybrid" }));
    assert_eq!(refused.status, 503);
    assert!(refused.header("server-timing").is_some());
    models.install(model, None);
    // A passage opened after the search is a read of its own.
    let hit = warm.json()["hits"][0].clone();
    let snapshot = warm.json()["snapshot"]
        .as_str()
        .expect("snapshot")
        .to_owned();
    let chunk = format!(
        "/api/v1/projects/{}/snapshots/{snapshot}/chunks/{}",
        t.p1,
        hit["chunk_id"].as_str().expect("chunk")
    );
    let opened = t.editor.request("GET", &chunk, None);
    assert_eq!(opened.status, 200);

    let seen = measurements(&t.admin, &t.p1);
    let hits = |reply: &common::Reply| reply.json()["hits"].as_array().expect("hits").len();
    let hybrid = row(&seen, "web", "search", "hybrid");
    assert_eq!(hybrid["calls"], 2);
    assert_eq!(
        hybrid["notes"],
        json!({ "rerank_timeout": 1, "reranked": 1 })
    );
    assert_eq!(hybrid["statuses"], json!({ "ok": 2 }));
    assert_eq!(hybrid["query_embeddings"], 2);
    assert_eq!(hybrid["passages"], hits(&warm) + hits(&late));
    assert_eq!(hybrid["response_bytes"], warm.body.len() + late.body.len());
    // The late question was being scored, not waiting, when time ran out,
    // and the steps say where the time went.
    assert!(step(hybrid, "rerank") >= 200.0, "{hybrid}");
    assert!(step(hybrid, "rerank_queue") < 200.0, "{hybrid}");
    assert!(step(hybrid, "total") >= step(hybrid, "rerank"));
    assert!(hub_ms <= step(hybrid, "total") + 0.1);
    let fallback = row(&seen, "web", "search", "fallback");
    assert_eq!(
        (&fallback["calls"], &fallback["notes"]),
        (&json!(1), &json!({ "model_loading": 1 }))
    );
    assert_eq!(fallback["response_bytes"], cold.body.len());
    assert_eq!(fallback["query_embeddings"], 0);
    let asked = row(&seen, "web", "search", "keyword");
    assert_eq!((&asked["calls"], &asked["notes"]), (&json!(1), &json!({})));
    assert_eq!(asked["response_bytes"], keyword.body.len());
    let open = row(&seen, "web", "get_chunk", "open");
    assert_eq!((&open["calls"], &open["passages"]), (&json!(1), &json!(1)));
    assert_eq!(open["response_bytes"], opened.body.len());
    assert_eq!(
        seen["failures"],
        json!([{ "channel": "web", "tool": "search", "code": "hybrid_unavailable", "calls": 1 }])
    );
    assert_eq!(
        seen["models"],
        json!({ "embedding": "ready", "reranker": "ready" })
    );

    // The bridge's reads are a row of their own.
    let token = pair(lab.addr, &t.editor, &t.p1);
    let path = format!("/api/v1/projects/{}/search", t.p1);
    let device = device_call(lab.addr, "POST", &path, Some(&token), Some(&question));
    assert_eq!(device.status, 200);
    let seen = measurements(&t.admin, &t.p1);
    assert_eq!(row(&seen, "internal", "search", "hybrid")["calls"], 1);
    assert_eq!(row(&seen, "web", "search", "hybrid")["calls"], 2);

    // Figures only: no question, text, name or identifier.
    let text = seen.to_string();
    for private in [
        "hoàn tiền",
        "refunds",
        "editor",
        &t.p1,
        &snapshot,
        warm.header("x-request-id").expect("id"),
    ] {
        assert!(!text.contains(private), "{private} in {text}");
    }
}

#[test]
fn only_project_admins_see_where_the_time_went() {
    let m1 = fake_preview("fake-one", 8);
    let lab = Lab::new(&m1);
    lab.install(&Fake::new(&m1));
    let t = team(&lab);
    create(&t.editor, &t.p1, "policy/refunds.md", POLICY);
    settle(&t.op);
    assert_eq!(
        search(&t.editor, &t.p1, json!({ "query": "hoàn tiền" })).status,
        200
    );
    let path = |project: &str| format!("/api/v1/projects/{project}/measurements");
    for (who, status) in [(&t.editor, 403), (&t.op, 404)] {
        let refused = who.request("GET", &path(&t.p1), None);
        assert_eq!(refused.status, status);
        assert!(!refused.body.contains("answers"), "{}", refused.body);
    }
    let token = pair(lab.addr, &t.admin, &t.p1);
    let refused = device_call(lab.addr, "GET", &path(&t.p1), Some(&token), None);
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (401, "session_required")
    );
    assert_eq!(
        lab.count(
            "SELECT count(*) FROM audit WHERE action = ?1 AND result = 'denied'",
            "measurements.view".to_owned()
        ),
        2
    );
    // Another project's figures are its own: a search here is not there.
    let here = measurements(&t.admin, &t.p1);
    assert_eq!(row(&here, "web", "search", "hybrid")["calls"], 1);
    let there = measurements(&t.admin, &t.p2);
    assert_eq!(
        (&there["answers"], &there["failures"]),
        (&json!([]), &json!([]))
    );
    // A stranger's refused search is audited, not measured.
    assert_eq!(
        search(&t.op, &t.p1, json!({ "query": "hoàn tiền" })).status,
        404
    );
    assert_eq!(measurements(&t.admin, &t.p1)["failures"], json!([]));
}

// ------------------------------------------------ turns and limits (L13) ----

fn wait_open(lab: &Lab, searches: usize) {
    let started = Instant::now();
    while lab.state().open_searches() != searches {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{} searches open, not {searches}",
            lab.state().open_searches()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn one_person_with_many_questions_waits_behind_their_own_and_holds_up_nobody() {
    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let scorer = install_scorer(&lab, &row.id);
    lab.state()
        .models()
        .rerankers()
        .set_budget(Duration::from_secs(20));
    let ask = |who: &common::Browser<'_>, mode: &str| {
        search(
            who,
            &t.p1,
            json!({ "query": "hoàn tiền thẻ", "mode": mode }),
        )
    };
    let (ask, editor) = (&ask, &t.editor);
    let (entered, release) = scorer.hold();
    std::thread::scope(|scope| {
        // Two run (both at the reranker), six wait for them.
        let mut asked = Vec::new();
        for n in 1..=8 {
            let mode = if n <= 2 { "hybrid" } else { "keyword" };
            asked.push(scope.spawn(move || ask(editor, mode)));
            wait_open(&lab, n);
        }
        entered
            .recv_timeout(Duration::from_secs(20))
            .expect("scoring");
        let ninth = ask(editor, "keyword");
        assert_eq!(
            (ninth.status, ninth.code(), ninth.header("retry-after")),
            (429, "rate_limited".to_owned(), Some("1"))
        );
        // Someone else is answered while all of them wait.
        let other = ask(&t.admin, "keyword");
        assert_eq!(other.status, 200, "{}", other.body);
        assert_eq!(lab.state().open_searches(), 8);
        release.send(()).expect("release");
        for reply in asked {
            let reply = reply.join().expect("search");
            assert_eq!(reply.status, 200, "{}", reply.body);
        }
    });
    wait_open(&lab, 0);
}

#[test]
fn a_question_that_waited_too_long_is_told_to_come_back() {
    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let scorer = install_scorer(&lab, &row.id);
    lab.state()
        .models()
        .rerankers()
        .set_budget(Duration::from_secs(20));
    let ask = |mode: &str| {
        search(
            &t.editor,
            &t.p1,
            json!({ "query": "hoàn tiền thẻ", "mode": mode }),
        )
    };
    let (_entered, release) = scorer.hold();
    std::thread::scope(|scope| {
        let running: Vec<_> = (1..=2)
            .map(|n| {
                let asked = scope.spawn(|| ask("hybrid"));
                wait_open(&lab, n);
                asked
            })
            .collect();
        let started = Instant::now();
        let third = ask("keyword");
        assert_eq!(
            (third.status, third.code(), third.header("retry-after")),
            (503, "search_busy".to_owned(), Some("1"))
        );
        assert!(started.elapsed() >= Duration::from_secs(2));
        assert!(started.elapsed() < Duration::from_secs(8));
        release.send(()).expect("release");
        for reply in running {
            assert_eq!(reply.join().expect("search").status, 200);
        }
    });
    let seen = measurements(&t.admin, &t.p1);
    assert_eq!(
        seen["failures"],
        json!([{ "channel": "web", "tool": "search", "code": "search_busy", "calls": 1 }])
    );
}

#[test]
fn a_search_over_its_time_is_stopped_and_one_whose_client_left_ends() {
    use std::io::Write;

    let row = fake_reranker("fake-reranker");
    let (lab, t) = rerank_lab(&row);
    let scorer = install_scorer(&lab, &row.id);
    lab.state()
        .models()
        .rerankers()
        .set_budget(Duration::from_secs(15));
    let question = json!({ "query": "hoàn tiền thẻ" });
    let scored = || scorer.questions.lock().expect("questions").len();

    // Too long: an error of its own, not an empty answer and not a 503,
    // which clients send again by themselves.
    lab.state().set_search_limits(SearchLimits {
        work: Duration::from_millis(400),
        ..SearchLimits::default()
    });
    let (entered, release) = scorer.hold();
    let late = search(&t.editor, &t.p1, question.clone());
    assert_eq!(
        (late.status, late.code()),
        (504, "search_timeout".to_owned())
    );
    entered.try_recv().expect("the scorer was asked");
    release.send(()).expect("release");
    // Only the passage in progress is scored; then the place is free.
    wait_open(&lab, 0);
    assert_eq!(scored(), 1);
    lab.state().set_search_limits(SearchLimits::default());
    assert_eq!(
        measurements(&t.admin, &t.p1)["failures"],
        json!([{ "channel": "web", "tool": "search", "code": "search_timeout", "calls": 1 }])
    );

    // The client closes its connection while its question is scored.
    let (entered, release) = scorer.hold();
    let body = question.to_string();
    let request = format!(
        "POST /api/v1/projects/{}/search HTTP/1.1\r\nHost: {}\r\nOrigin: {}\r\nCookie: {}={}\r\nX-CSRF-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        t.p1,
        t.editor.host,
        t.editor.origin,
        t.editor.session_cookie,
        t.editor.session.as_deref().expect("session"),
        t.editor.csrf.as_deref().expect("csrf"),
        body.len()
    );
    let mut client = std::net::TcpStream::connect(lab.addr).expect("connect");
    client.write_all(request.as_bytes()).expect("send");
    entered
        .recv_timeout(Duration::from_secs(20))
        .expect("scoring");
    assert_eq!(lab.state().open_searches(), 1);
    drop(client);
    std::thread::sleep(Duration::from_millis(500));
    release.send(()).expect("release");
    wait_open(&lab, 0);
    assert_eq!(scored(), 2, "nothing more is scored for nobody");
    assert_eq!(search(&t.editor, &t.p1, question).status, 200);
}
