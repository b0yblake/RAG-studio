//! L07-T04 evaluation run: a manifest's sources are published into a
//! temporary store through the real pipeline, embedded with the real model
//! (files outside the repository), and every probe is searched twice, with
//! the default k = 3 (graded by the K01 grader) and with k = 5 stated
//! explicitly (Hit@5, MRR@5). The search is the very function the Hub's
//! `POST P/search` calls, with the query embedded the same way. Synthetic
//! data only. Ignored by default; `scripts/eval.ps1` runs it:
//!
//! ```text
//! RAG_EVAL_MANIFEST       manifest path (default docs/quality/dev-manifest.json)
//! RAG_EVAL_MODE           keyword | vector | hybrid
//! RAG_EVAL_OUT            report path (JSON)
//! RAG_EVAL_MIN_SIMILARITY vector floor (default: the Hub's)
//! RAG_EVAL_MIN_COVERAGE   keyword floor (default: the Hub's)
//! RAG_EVAL_WITHOUT        one thing left out of the temporary store, to see
//!                         what it brings: `relations` (no approved
//!                         exception is opened with its rule) or `headings`
//!                         (file paths and section names are neither
//!                         indexed, embedded nor reranked)
//! RAG_EVAL_MIN_BEST       score the best candidate must reach (default: the
//!                         reranker's manifest)
//! RAG_EVAL_MIN_EACH       score every other hit must reach (the same)
//! RAG_EVAL_COMPARE        1: ask every probe a second time, on the same
//!                         snapshot and with the same query vector, in RRF
//!                         order; report both and whether the reranker is
//!                         worth keeping (L13-T03; hybrid with a reranker)
//! RAG_EVAL_TRACE          calibration trace path (JSON, vector and hybrid):
//!                         every chunk of the store with its similarity to
//!                         every probe, before any floor, for the input the
//!                         Hub embeds and for inputs without path or heading
//! RAG_TEST_MODEL_DIR      folder of model.onnx and the tokenizer files
//! RAG_TEST_RUNTIME_DIR    folder of onnxruntime.dll
//! RAG_TEST_RERANKER_DIR   folder of the reranker (hybrid; absent: the run
//!                         reports `"reranker": null` and keeps the RRF order)
//! ```
//!
//! `hybrid` and `vector` are asked explicitly: when vectors cannot serve a
//! probe, its reply is the `hybrid_unavailable` error, never a keyword
//! answer counted as hybrid. Every reply records the mode it ran in. The
//! reranker is asked exactly as by the Hub, except that no question is cut
//! short: the time each one took is reported against the Hub's budget.

#[path = "../../../crates/documents/tests/common/mod.rs"]
mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use common::Lab;
use rag_auth::Principal;
use rag_auth::policy::Role;
use rag_documents::rules::{self, NewRuleVersion, Origin};
use rag_documents::service::{self, NewDocument};
use rag_eval::grade::{Call, Mapping, grade};
use rag_eval::manifest::{Case, Manifest};
use rag_eval::metrics::{self, ProbeScore};
use rag_models::jobs::{self, Step};
use rag_models::registry::{self, Source};
use rag_models::{
    Embedder, LoadedModel, LoadedReranker, ModelManifest, RerankManifest, RuntimeManifest, Scorer,
};
use rag_search::service::{
    BRANCH_CANDIDATES, MIN_COVERAGE, QueryVector, RERANK_CANDIDATES, RRF_K, Rerank, Reranking,
    SearchRequest, Vectors, search,
};
use rag_search::wire::SearchReply;
use rag_search::{Caller, Channel};
use serde_json::{Value, json};

const BASE: &str = "https://hub.eval.test:8443";

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

fn env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn channel(name: &str) -> Channel {
    match name {
        "claude_cloud" => Channel::ClaudeCloud,
        "chatgpt" => Channel::Chatgpt,
        _ => Channel::Internal,
    }
}

/// Where the sources of one store landed.
struct Placed {
    project: String,
    mapping: Mapping,
}

struct Loader<'a> {
    lab: &'a Lab,
    operator: Principal,
    admin: Principal,
    reader: Principal,
    /// Approve the `requires` relations of the manifest.
    relations: bool,
}

impl Loader<'_> {
    fn create(&self, project: &str, path: &str, text: &str) -> (String, String) {
        let (admin, project, path, text) = (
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
                    &admin,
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
        let revision = self.lab.publish(&draft.id);
        (doc.id, revision)
    }

    #[allow(clippy::too_many_arguments)]
    fn approve(
        &self,
        project: &str,
        rule_id: &str,
        doc: &str,
        from: &str,
        to: Option<&str>,
        supersedes: Option<&str>,
        requires: Vec<String>,
    ) -> String {
        let (admin, project, rule_id, doc, from) = (
            self.admin.clone(),
            project.to_owned(),
            rule_id.to_owned(),
            doc.to_owned(),
            from.to_owned(),
        );
        let (to, supersedes) = (to.map(str::to_owned), supersedes.map(str::to_owned));
        self.lab
            .write(move |tx| {
                let requires: Vec<&str> = requires.iter().map(String::as_str).collect();
                rules::approve(
                    tx,
                    &admin,
                    &project,
                    &NewRuleVersion {
                        rule_id: &rule_id,
                        scope: "eval",
                        document_id: &doc,
                        effective_from: &from,
                        effective_to: to.as_deref(),
                        supersedes: supersedes.as_deref(),
                        requires: &requires,
                        origin: Origin::Approved,
                    },
                    None,
                )
            })
            .expect("approve")
            .id
    }

    /// Publishes `store` into a new project, then approves the declared
    /// relations: a superseded source first, then the one replacing it,
    /// then every other source that requires an exception.
    fn load(&self, manifest: &Manifest, name: &str, store: &[&str]) -> Placed {
        let project = self.lab.project(&self.operator, name, &self.admin);
        self.lab
            .add(&self.admin, &project, &self.reader, Role::Reader);
        let mut docs: BTreeMap<&str, String> = BTreeMap::new();
        let mut mapping = Mapping::default();
        for src in store {
            let source = &manifest.sources[*src];
            let (doc, revision) = self.create(&project, &source.path, &source.document_text());
            mapping.insert(src, &doc, &[(&source.revision, &revision)]);
            docs.insert(src, doc);
        }
        let requires = |src: &str| -> Vec<String> {
            manifest.sources[src]
                .targets("requires")
                .filter(|_| self.relations)
                .filter_map(|target| docs.get(target).cloned())
                .collect()
        };
        let mut versions: BTreeMap<&str, String> = BTreeMap::new();
        for src in store {
            let source = &manifest.sources[*src];
            for target in source.targets("supersedes") {
                if !docs.contains_key(target) {
                    continue;
                }
                let rule_id = format!("rule-{target}");
                if !versions.contains_key(target) {
                    let t = &manifest.sources[target];
                    let id = self.approve(
                        &project,
                        &rule_id,
                        &docs[target],
                        &t.effective_from,
                        t.effective_to.as_deref(),
                        None,
                        requires(target),
                    );
                    versions.insert(target, id);
                }
                let replaced = versions[target].clone();
                let id = self.approve(
                    &project,
                    &rule_id,
                    &docs[*src],
                    &source.effective_from,
                    source.effective_to.as_deref(),
                    Some(&replaced),
                    requires(src),
                );
                versions.insert(src, id);
            }
        }
        for src in store {
            let source = &manifest.sources[*src];
            if versions.contains_key(*src) || source.targets("requires").next().is_none() {
                continue;
            }
            let id = self.approve(
                &project,
                &format!("rule-{src}"),
                &docs[*src],
                &source.effective_from,
                source.effective_to.as_deref(),
                None,
                requires(src),
            );
            versions.insert(src, id);
        }
        Placed { project, mapping }
    }
}

/// A folder of real files named by `name`.
fn dir(name: &str) -> PathBuf {
    PathBuf::from(env(name).unwrap_or_else(|| panic!("{name} must name the real files")))
}

fn docs_model(name: &str) -> String {
    std::fs::read_to_string(repo("docs/models").join(name)).expect(name)
}

fn runtime_manifest() -> RuntimeManifest {
    RuntimeManifest::parse(&docs_model("onnxruntime-1.31.0-win-x64.runtime.json")).expect("runtime")
}

fn real_model() -> (Source, LoadedModel) {
    let source = Source {
        model_dir: dir("RAG_TEST_MODEL_DIR"),
        model: ModelManifest::parse(&docs_model("multilingual-e5-small.model.json"))
            .expect("model"),
        runtime_dir: dir("RAG_TEST_RUNTIME_DIR"),
        runtime: runtime_manifest(),
    };
    let (_, loaded) = registry::preview(&source).expect("the real model loads");
    (source, loaded)
}

/// A question and the passages it was scored against.
type Asked = (String, Vec<String>);

/// The reranker of the Hub. Each question is scored once: k = 3 and k = 5
/// ask about the same passages.
struct Scoring {
    model: LoadedReranker,
    known: RefCell<BTreeMap<Asked, Vec<f32>>>,
    ms: RefCell<Vec<f64>>,
}

impl Scoring {
    fn load() -> Self {
        let manifest = RerankManifest::parse(&docs_model("bge-reranker-v2-m3-int8.reranker.json"))
            .expect("reranker");
        let model = LoadedReranker::load(
            &dir("RAG_TEST_RERANKER_DIR"),
            &manifest,
            &dir("RAG_TEST_RUNTIME_DIR"),
            &runtime_manifest(),
        )
        .expect("the reranker loads and gives the published scores");
        Self {
            model,
            known: RefCell::default(),
            ms: RefCell::default(),
        }
    }

    fn scores(&self, question: &str, passages: Vec<String>) -> Result<Vec<f32>, &'static str> {
        let key = (question.to_owned(), passages);
        if let Some(known) = self.known.borrow().get(&key) {
            return Ok(known.clone());
        }
        let started = Instant::now();
        let scores = key
            .1
            .iter()
            .map(|passage| self.model.score(question, passage))
            .collect::<Result<Vec<f32>, _>>()
            .map_err(|_| "rerank_failed")?;
        self.ms.borrow_mut().push(ms(started));
        self.known.borrow_mut().insert(key, scores.clone());
        Ok(scores)
    }

    /// The best score of the last answer to `question`.
    fn best(&self, question: &str) -> Option<f32> {
        self.known
            .borrow()
            .iter()
            .find(|((asked, _), _)| asked == question)
            .and_then(|(_, scores)| scores.iter().copied().max_by(f32::total_cmp))
    }
}

fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let rank = ((p / 100.0) * (sorted.len() as f64)).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "evaluation run: scripts/eval.ps1 (needs the real model for vector and hybrid)"]
fn evaluation_run() {
    let manifest_path = env("RAG_EVAL_MANIFEST")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo("docs/quality/dev-manifest.json"));
    let bytes = std::fs::read(&manifest_path).expect("manifest");
    let manifest_sha = rag_models::manifest::sha256_hex(&bytes);
    let manifest = Manifest::parse(std::str::from_utf8(&bytes).expect("utf-8")).expect("manifest");
    let mode = env("RAG_EVAL_MODE").unwrap_or_else(|| "hybrid".to_owned());
    assert!(
        ["keyword", "vector", "hybrid"].contains(&mode.as_str()),
        "RAG_EVAL_MODE {mode}"
    );
    let scoring = (mode == "hybrid" && env("RAG_TEST_RERANKER_DIR").is_some()).then(Scoring::load);
    let threshold = |name: &str, of: fn(&LoadedReranker) -> f32| {
        env(name).map_or_else(
            || scoring.as_ref().map_or(0.0, |s| of(&s.model)),
            |v| v.parse().expect("a score"),
        )
    };
    let min_best = threshold("RAG_EVAL_MIN_BEST", LoadedReranker::min_best);
    let min_each = threshold("RAG_EVAL_MIN_EACH", LoadedReranker::min_each);
    let min_similarity: f32 = env("RAG_EVAL_MIN_SIMILARITY")
        .map(|v| v.parse().expect("RAG_EVAL_MIN_SIMILARITY"))
        .unwrap_or(rag_hub::models::DEFAULT_MIN_SIMILARITY);
    let min_coverage: f64 = env("RAG_EVAL_MIN_COVERAGE")
        .map(|v| v.parse().expect("RAG_EVAL_MIN_COVERAGE"))
        .unwrap_or(MIN_COVERAGE);
    let out = env("RAG_EVAL_OUT").map(PathBuf::from);
    let trace = env("RAG_EVAL_TRACE").map(PathBuf::from);
    let compare = env("RAG_EVAL_COMPARE").is_some();
    assert!(
        !compare || scoring.is_some(),
        "RAG_EVAL_COMPARE needs mode hybrid and a reranker"
    );
    let mut traced: Vec<Value> = Vec::new();
    let mut trace_store: BTreeMap<String, Vec<Traced>> = BTreeMap::new();

    // Store and accounts: the manifest's reader reads; an admin publishes.
    let lab = Lab::new();
    let operator = lab.operator();
    let admin = lab.user(&operator, "eval-admin");
    let reader = lab.user(&operator, &manifest.defaults.principal);
    let without = env("RAG_EVAL_WITHOUT").unwrap_or_default();
    assert!(
        ["", "relations", "headings"].contains(&without.as_str()),
        "RAG_EVAL_WITHOUT is relations or headings"
    );
    let loader = Loader {
        relations: without != "relations",
        lab: &lab,
        operator,
        admin,
        reader: reader.clone(),
    };
    let started = Instant::now();
    let mut placed: Vec<Placed> = Vec::new();
    let mut case_store: Vec<usize> = Vec::new();
    if manifest.shared_store {
        let all: Vec<&str> = manifest.sources.keys().map(String::as_str).collect();
        placed.push(loader.load(&manifest, &manifest.defaults.project, &all));
        case_store = vec![0; manifest.cases.len()];
    } else {
        for case in &manifest.cases {
            case_store.push(placed.len());
            placed.push(loader.load(
                &manifest,
                &format!("eval {}", case.id),
                &manifest.store_of(case),
            ));
        }
    }
    if without == "headings" {
        lab.write(|tx| {
            tx.execute_batch(
                "UPDATE chunks_fts SET heading = '';
                 UPDATE chunks SET heading = '', section_path = '', len_heading = 0,
                                   index_text = source_text;",
            )
        });
    }
    let load_ms = ms(started);
    let (documents, chunks): (i64, i64) = lab.read(|conn| {
        conn.query_row(
            "SELECT (SELECT count(*) FROM documents), (SELECT count(*) FROM chunks c
                 JOIN snapshot_entries e ON e.chunk_set_id = c.chunk_set_id
                 JOIN projects p ON p.active_snapshot_id = e.snapshot_id)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
    });

    // The model: published like the Hub does, then every chunk embedded.
    let mut model_info = Value::Null;
    let mut embedding = json!({ "document_embeddings": 0, "truncated": 0, "ms": 0.0 });
    let model: Option<LoadedModel> = if mode == "keyword" {
        None
    } else {
        let (source, loaded) = real_model();
        let preview = registry::Preview {
            id: loaded.model_id().to_owned(),
            fingerprint: loaded.fingerprint().to_owned(),
            model: source.model.clone(),
            runtime: source.runtime.clone(),
            probe: loaded.probe().clone(),
        };
        registry::change(&lab.store, move |tx| {
            registry::record_import(tx, &preview, None)?;
            registry::publish(tx, &preview.id, None)?;
            Ok(())
        })
        .expect("model row");
        let started = Instant::now();
        let (mut embedded, mut truncated) = (0usize, 0usize);
        loop {
            match jobs::step(&lab.store, &loaded, 64).expect("embedding step") {
                Step::Idle => break,
                Step::Done(report) => {
                    embedded += report.embedded;
                    truncated += report.truncated;
                }
                Step::Dropped => panic!("the model changed during the run"),
            }
        }
        embedding =
            json!({ "document_embeddings": embedded, "truncated": truncated, "ms": ms(started) });
        let m = loaded.manifest();
        model_info = json!({
            "id": loaded.model_id(),
            "fingerprint": loaded.fingerprint(),
            "name": m.name,
            "revision": m.revision,
            "dimensions": m.dimensions,
            "max_tokens": m.max_tokens,
            "pooling": m.pooling,
            "query_prefix": m.query_prefix,
            "passage_prefix": m.passage_prefix,
            "runtime": source.runtime.version,
            "probe": { "related": loaded.probe().related, "unrelated": loaded.probe().unrelated },
        });
        Some(loaded)
    };

    // Every probe, k = 3 then k = 5.
    let (mut query_ms, mut search_ms, mut reply_bytes) = (Vec::new(), Vec::new(), Vec::new());
    let mut scores: Vec<ProbeScore> = Vec::new();
    let mut rows = Vec::new();
    let mut decided: Vec<Value> = Vec::new();
    let (mut rrf_scores, mut rrf_bytes) = (Vec::<ProbeScore>::new(), Vec::new());
    let case_index: BTreeMap<&str, usize> = manifest
        .cases
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    for (case, probe) in manifest.probes() {
        let at = &placed[case_store[case_index[case.id.as_str()]]];
        let vector: Option<Vec<f32>> = model.as_ref().map(|m| {
            let started = Instant::now();
            let v = m.embed_query(&case.request).expect("query embedding");
            query_ms.push(ms(started));
            v
        });
        if let (Some(_), Some(values), Some(model)) = (&trace, &vector, &model) {
            let chunks = trace_store
                .entry(at.project.clone())
                .or_insert_with(|| trace_chunks(&lab, &at.project, model));
            traced.push(json!({
                "probe": probe.probe,
                "category": case.category,
                "request": case.request,
                "groups": probe.groups.len(),
                "chunks": similarities(chunks, values),
            }));
        }
        let model_id = model.as_ref().map(|m| m.model_id().to_owned());
        let reranked = std::cell::Cell::new(false);
        let reply = |k: usize, by_rank: bool, search_ms: &mut Vec<f64>| -> String {
            let vectors = match (&vector, &model_id) {
                (Some(values), Some(model_id)) => Vectors::Ready(QueryVector {
                    model_id,
                    values,
                    min_similarity,
                }),
                _ => Vectors::Off,
            };
            let started = Instant::now();
            let scores = |question: &str, passages: Vec<String>| match &scoring {
                Some(scoring) => scoring.scores(question, passages),
                None => Err("rerank_failed"),
            };
            let reranking = match &scoring {
                Some(_) if !by_rank => Reranking::Ready(Rerank {
                    scores: &scores,
                    min_best,
                    min_each,
                }),
                _ => Reranking::Off,
            };
            let found = lab.read(|conn| {
                search(
                    conn,
                    &reader,
                    &at.project,
                    channel(manifest.channel(probe)),
                    &SearchRequest {
                        query: &case.request,
                        k: Some(k),
                        mode: Some(&mode),
                        kind: None,
                        vectors,
                        eval_modes: true,
                        min_coverage: Some(min_coverage),
                        vector_cache: None,
                        reranking,
                        timer: None,
                    },
                    BASE,
                    manifest.as_of(probe),
                )
            });
            search_ms.push(ms(started));
            match found {
                Ok(found) => {
                    reranked.set(found.reranked);
                    serde_json::to_string(&SearchReply::from(found)).expect("json")
                }
                Err(error) => json!({ "error": error.to_string() }).to_string(),
            }
        };
        let graded = |k3: &str, k5: &str| {
            let calls = [Call::Search(k3.to_owned())];
            let verdict = grade(&manifest, case, probe, &at.mapping, &calls);
            metrics::score(case, probe, &at.mapping, &verdict, k3, k5)
        };
        if compare {
            let mut apart = Vec::new();
            let k3 = reply(manifest.defaults.k, true, &mut apart);
            let k5 = reply(5, true, &mut apart);
            rrf_bytes.push(k3.len() as f64);
            rrf_scores.push(graded(&k3, &k5));
        }
        let k3 = reply(manifest.defaults.k, false, &mut search_ms);
        let k5 = reply(5, false, &mut search_ms);
        reply_bytes.push(k3.len() as f64);
        let score = graded(&k3, &k5);
        rows.push(row_line(case, &score));
        if let Some(scoring) = &scoring {
            decided.push(json!({
                "probe": probe.probe,
                "reranked": reranked.get(),
                "best": scoring.best(&case.request),
            }));
        }
        scores.push(score);
    }

    let budget_ms = rag_hub::rerank::BUDGET.as_secs_f64() * 1000.0;
    let rerank_report = scoring.as_ref().map_or(Value::Null, |s| {
        let ms = s.ms.borrow();
        let manifest = s.model.manifest();
        json!({
            "id": s.model.model_id(),
            "name": manifest.name,
            "revision": manifest.revision,
            "candidates": RERANK_CANDIDATES,
            "min_best": min_best,
            "min_each": min_each,
            "questions_scored": ms.len(),
            "ms_p50": percentile(&ms, 50.0),
            "ms_p95": percentile(&ms, 95.0),
            "ms_max": percentile(&ms, 100.0),
            "budget_ms": budget_ms,
            "over_budget": ms.iter().filter(|ms| **ms > budget_ms).count(),
            "probes": decided,
        })
    });
    let summary = metrics::by_category(&scores);
    let compared = if compare {
        let rrf = metrics::by_category(&rrf_scores);
        let conditions = metrics::keep_reranker(&rrf["all"], &summary["all"]);
        let changed: Vec<Value> = rrf_scores
            .iter()
            .zip(&scores)
            .filter(|(a, b)| (a.rank5, a.groups_at3, a.pass) != (b.rank5, b.groups_at3, b.pass))
            .map(|(a, b)| {
                json!({
                    "probe": a.probe,
                    "category": a.category,
                    "rrf": { "rank5": a.rank5, "groups_at3": a.groups_at3, "pass": a.pass },
                    "reranked": { "rank5": b.rank5, "groups_at3": b.groups_at3, "pass": b.pass },
                })
            })
            .collect();
        json!({
            "keep": conditions.iter().all(|c| c.met),
            "conditions": conditions,
            "rrf": rrf,
            "rrf_reply_bytes_k3_mean": rrf_bytes.iter().sum::<f64>() / rrf_bytes.len().max(1) as f64,
            "rrf_reply_bytes_k3_max": rrf_bytes.iter().copied().fold(0.0, f64::max),
            "changed": changed,
        })
    } else {
        Value::Null
    };
    let chunker = lab
        .read(|conn| {
            rag_search::evidence::status(
                conn,
                &Caller {
                    principal: &reader,
                    project_id: &placed[0].project,
                    channel: Channel::Internal,
                    base_url: BASE,
                    now: &manifest.defaults.as_of,
                },
            )
        })
        .map(|status| status.chunker)
        .unwrap_or("unknown");
    let report = json!({
        "manifest_id": manifest.manifest_id,
        "manifest_sha256": manifest_sha,
        "split": manifest.split,
        "mode": mode,
        "without": without,
        "k": [manifest.defaults.k, 5],
        "branch_candidates": BRANCH_CANDIDATES,
        "rrf_k": RRF_K,
        "min_similarity": if mode == "keyword" { Value::Null } else { json!(min_similarity) },
        "min_coverage": if mode == "vector" { Value::Null } else { json!(min_coverage) },
        "chunker": chunker,
        "model": model_info,
        "store": { "documents": documents, "chunks": chunks, "load_ms": load_ms },
        "embedding": embedding,
        "queries": {
            "query_embeddings": query_ms.len(),
            "query_ms_p50": percentile(&query_ms, 50.0),
            "query_ms_p95": percentile(&query_ms, 95.0),
            "search_ms_p50": percentile(&search_ms, 50.0),
            "search_ms_p95": percentile(&search_ms, 95.0),
            "reply_bytes_k3_mean": reply_bytes.iter().sum::<f64>() / reply_bytes.len().max(1) as f64,
            "reply_bytes_k3_max": reply_bytes.iter().copied().fold(0.0, f64::max),
        },
        "reranker": rerank_report,
        "compared": compared,
        "summary": summary,
        "probes": scores,
    });
    println!("{}", rows.join("\n"));
    for (name, s) in &summary {
        println!(
            "{name:<16} Hit@3 {} · Complete@3 {} · Hit@5 {} · MRR@5 {:.3} · refused {} · wrong {} · errors {} · pass {} · modes {:?}",
            s.hit_at3,
            s.complete_at3,
            s.hit_at5,
            s.mrr_at5,
            s.refused,
            s.accepted_wrongly,
            s.errors,
            s.passed,
            s.modes
        );
    }
    if let Some(trace) = trace {
        std::fs::write(&trace, serde_json::to_string(&traced).expect("json")).expect("trace");
    }
    if let Some(out) = out {
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).expect("report folder");
        }
        std::fs::write(&out, serde_json::to_string_pretty(&report).expect("json")).expect("report");
    }
}

/// What a chunk could be embedded from. `stored` is what the Hub embeds
/// (path, section path, text); the others drop one part at a time.
const INPUTS: [&str; 3] = ["stored", "no_path", "text_only"];

/// A chunk of the active snapshot with its tokens and one vector per input.
struct Traced {
    about: Value,
    vectors: Vec<Vec<f32>>,
}

fn trace_chunks(lab: &Lab, project: &str, model: &LoadedModel) -> Vec<Traced> {
    let rows: Vec<(Value, [String; 3])> = lab.read(|conn| {
        let mut stmt = conn.prepare(
            "SELECT d.path, c.ordinal, f.heading, f.body, f.codes,
                    c.index_text, c.section_path, c.source_text
             FROM projects p
             JOIN snapshot_entries s ON s.snapshot_id = p.active_snapshot_id
             JOIN documents d ON d.id = s.document_id
             JOIN chunks c ON c.chunk_set_id = s.chunk_set_id
             JOIN chunks_fts f ON f.rowid = c.pk
             WHERE p.id = ?1 ORDER BY d.path, c.ordinal",
        )?;
        let rows = stmt.query_map([project], |row| {
            let (section, text): (String, String) = (row.get(6)?, row.get(7)?);
            Ok((
                json!({
                    "path": row.get::<_, String>(0)?,
                    "ordinal": row.get::<_, i64>(1)?,
                    "heading": row.get::<_, String>(2)?,
                    "body": row.get::<_, String>(3)?,
                    "codes": row.get::<_, String>(4)?,
                }),
                [row.get(5)?, format!("{section}\n\n{text}"), text],
            ))
        })?;
        rows.collect()
    });
    rows.into_iter()
        .map(|(about, texts)| {
            let inputs: Vec<String> = texts.iter().map(|t| model.passage_input(t)).collect();
            let vectors = model.embed_inputs(&inputs).expect("trace embedding");
            Traced {
                about,
                vectors: vectors.into_iter().map(|e| e.vector).collect(),
            }
        })
        .collect()
}

fn similarities(chunks: &[Traced], query: &[f32]) -> Vec<Value> {
    chunks
        .iter()
        .map(|chunk| {
            let mut row = chunk.about.clone();
            for (name, vector) in INPUTS.iter().zip(&chunk.vectors) {
                let dot: f64 = query
                    .iter()
                    .zip(vector)
                    .map(|(q, x)| f64::from(*q) * f64::from(*x))
                    .sum();
                row[*name] = json!(dot);
            }
            row
        })
        .collect()
}

fn row_line(case: &Case, s: &ProbeScore) -> String {
    format!(
        "{:<6} {:<16} mode={:<8} status={:<22} groups={}/{} rank5={:<4} {} {}",
        s.probe,
        case.category,
        s.mode_used.as_deref().unwrap_or("error"),
        s.status.as_deref().unwrap_or("error"),
        s.groups_at3,
        s.groups,
        s.rank5.map_or("-".to_owned(), |r| r.to_string()),
        if s.pass { "PASS" } else { "FAIL" },
        s.reasons.join(",")
    )
}
