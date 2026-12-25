//! The real reranker (L07-T04): `bge-reranker-v2-m3`, int8, on ONNX Runtime
//! 1.31.0, from local files only. Ignored by default; run with
//!
//! ```text
//! $env:RAG_TEST_RERANKER_DIR = '<folder with onnx/model_int8.onnx and the tokenizer files>'
//! $env:RAG_TEST_RUNTIME_DIR = '<folder with onnxruntime.dll>'
//! cargo test -p rag-models --test real_reranker -- --ignored
//! ```

use std::path::{Path, PathBuf};

use rag_core::data_root::DataRoot;
use rag_models::rerank_registry::{self, RerankSource};
use rag_models::{LoadedReranker, RerankManifest, RuntimeManifest, Scorer, registry, runtime};
use rag_store::{DataRootLock, Store};

fn env_dir(name: &str) -> PathBuf {
    let value = std::env::var_os(name)
        .unwrap_or_else(|| panic!("{name} must name the folder of the real files"));
    PathBuf::from(value)
}

fn docs_manifest(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/models")
        .join(name);
    std::fs::read_to_string(path).expect("manifest in docs/models")
}

fn open(root: &DataRoot) -> (DataRootLock, Store) {
    let lock = DataRootLock::acquire(root).expect("lock");
    let store = Store::open(root, &lock).expect("store");
    (lock, store)
}

#[test]
#[ignore = "needs RAG_TEST_RERANKER_DIR and RAG_TEST_RUNTIME_DIR (real model files)"]
fn the_real_reranker_is_verified_published_and_loaded_again_after_a_restart() {
    let source = RerankSource {
        model_dir: env_dir("RAG_TEST_RERANKER_DIR"),
        model: RerankManifest::parse(&docs_manifest("bge-reranker-v2-m3-int8.reranker.json"))
            .expect("reranker manifest"),
        runtime_dir: env_dir("RAG_TEST_RUNTIME_DIR"),
        runtime: RuntimeManifest::parse(&docs_manifest("onnxruntime-1.31.0-win-x64.runtime.json"))
            .expect("runtime manifest"),
    };
    let load = |model: &RerankManifest| {
        LoadedReranker::load(
            &source.model_dir,
            model,
            &source.runtime_dir,
            &source.runtime,
        )
    };

    // A wrong hash is caught before the runtime is touched; scores that are
    // not the published ones are caught by the probe.
    let mut wrong = source.model.clone();
    wrong.files.insert("config.json".to_owned(), "0".repeat(64));
    assert_eq!(load(&wrong).expect_err("hash").code(), "hash_mismatch");
    assert_eq!(runtime::loaded(), None);
    let mut other = source.model.clone();
    other.reference[2].score = -5.0;
    assert_eq!(load(&other).expect_err("scores").code(), "probe_failed");

    let (preview, model) = rerank_registry::preview(&source).expect("preview");
    eprintln!("probe {:?} id {}", preview.probe, preview.id);
    assert_eq!(preview.probe.pairs, 3);
    assert!(preview.probe.worst_difference <= source.model.reference_tolerance);

    // Across languages, the passage that answers wins; the same pair always
    // gets the same score, whatever was scored in between.
    let question = "How long does a card refund take?";
    let answer = "Hoàn tiền\n\nHoàn tiền về thẻ trong 7 ngày làm việc kể từ khi duyệt.";
    let first = model.score(question, answer).expect("score");
    let unrelated = model
        .score(question, "Phòng máy chủ\n\nMở cửa lúc 8 giờ sáng.")
        .expect("score");
    eprintln!("answer {first} unrelated {unrelated}");
    assert!(first > model.min_best() && unrelated < model.min_best());
    assert!(
        (model.score(question, answer).expect("score") - first).abs() < 1e-6,
        "a score depends on the pair alone"
    );
    eprintln!(
        "10 long passages: {} ms",
        model.time_long_passages(10).expect("timing")
    );
    drop(model);

    // Install (a nested folder), record, publish; reopen and load again.
    let temp = tempfile::tempdir().expect("temp");
    let root = DataRoot::validate_system(&temp.path().join("hub")).expect("data root");
    let (lock, store) = open(&root);
    rerank_registry::install(&root.models_dir(), &source).expect("install");
    let id = preview.id.clone();
    let row = registry::change(&store, move |tx| {
        rerank_registry::record_import(tx, &preview, None)?;
        rerank_registry::publish(tx, &preview.id, None)
    })
    .expect("publish");
    assert_eq!((row.id.as_str(), row.state.as_str()), (&*id, "active"));
    drop(store);
    drop(lock);

    let (_lock, store) = open(&root);
    let active = registry::read(&store, rerank_registry::active)
        .expect("read")
        .expect("an active reranker after restart");
    let reloaded = rerank_registry::load_installed(&root.models_dir(), &active).expect("load");
    assert_eq!(reloaded.score(question, answer).expect("score"), first);
    drop(reloaded);
    let (folder, _) = registry::installed_dirs(&root.models_dir(), &active.id);
    std::fs::write(folder.join("tokenizer_config.json"), b"{}").expect("tamper");
    assert_eq!(
        rerank_registry::load_installed(&root.models_dir(), &active)
            .expect_err("tampered")
            .code(),
        "hash_mismatch"
    );
}
