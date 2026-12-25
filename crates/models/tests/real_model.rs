//! The real model (L07-T01 acceptance): `multilingual-e5-small` on ONNX
//! Runtime 1.31.0, from local files only. Ignored by default; run with
//!
//! ```text
//! $env:RAG_TEST_MODEL_DIR = '<folder with model.onnx and the tokenizer files>'
//! $env:RAG_TEST_RUNTIME_DIR = '<folder with onnxruntime.dll>'
//! cargo test -p rag-models --test real_model -- --ignored
//! ```
//!
//! The manifests are the ones in `docs/models/`. One test function, because
//! the runtime is global to the process and the steps depend on its state.

use std::path::{Path, PathBuf};

use rag_core::data_root::DataRoot;
use rag_models::registry::{self, Source};
use rag_models::vector::dot;
use rag_models::{Embedder, LoadedModel, ModelManifest, RuntimeManifest, runtime};
use rag_store::{DataRootLock, Store};

fn env_dir(name: &str) -> PathBuf {
    let value = std::env::var_os(name)
        .unwrap_or_else(|| panic!("{name} must name the folder of the real model files"));
    PathBuf::from(value)
}

fn docs_manifest(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/models")
        .join(name);
    std::fs::read_to_string(path).expect("manifest in docs/models")
}

fn source() -> Source {
    Source {
        model_dir: env_dir("RAG_TEST_MODEL_DIR"),
        model: ModelManifest::parse(&docs_manifest("multilingual-e5-small.model.json"))
            .expect("model manifest"),
        runtime_dir: env_dir("RAG_TEST_RUNTIME_DIR"),
        runtime: RuntimeManifest::parse(&docs_manifest("onnxruntime-1.31.0-win-x64.runtime.json"))
            .expect("runtime manifest"),
    }
}

fn norm(v: &[f32]) -> f32 {
    dot(v, v).sqrt()
}

fn open(root: &DataRoot) -> (DataRootLock, Store) {
    let lock = DataRootLock::acquire(root).expect("lock");
    let store = Store::open(root, &lock).expect("store");
    (lock, store)
}

#[test]
#[ignore = "needs RAG_TEST_MODEL_DIR and RAG_TEST_RUNTIME_DIR (real model files)"]
fn the_real_model_is_verified_published_and_loaded_again_after_a_restart() {
    let src = source();

    // A wrong hash is caught before the runtime is touched.
    let mut wrong = src.model.clone();
    wrong.files.insert("config.json".to_owned(), "0".repeat(64));
    let error = LoadedModel::load(&src.model_dir, &wrong, &src.runtime_dir, &src.runtime)
        .expect_err("wrong hash");
    assert_eq!(error.code(), "hash_mismatch");
    assert_eq!(runtime::loaded(), None);

    // Preview: every file checked, runtime loaded, probe passed.
    let (preview, model) = registry::preview(&src).expect("preview");
    eprintln!("probe {:?} id {}", preview.probe, preview.id);
    assert_eq!(preview.probe.dimensions, 384);
    assert!(
        preview.probe.related > preview.probe.unrelated,
        "{:?}",
        preview.probe
    );
    assert_eq!(
        runtime::loaded().map(|r| r.version),
        Some("1.31.0".to_owned())
    );
    assert_eq!(model.dimensions(), 384);

    // Vectors: unit length, deterministic, query and passage prefixes differ.
    let text = "Mã lỗi PAY-409: gửi lại lệnh thanh toán sau 5 phút.";
    let passages = model
        .embed_inputs(&[model.passage_input(text), model.passage_input(text)])
        .expect("embed");
    assert_eq!(passages[0], passages[1]);
    assert!((norm(&passages[0].vector) - 1.0).abs() < 1e-4);
    assert!(passages[0].tokens > 5 && !passages[0].truncated);
    let query = model.embed_query(text).expect("query");
    assert_ne!(query, passages[0].vector);
    let long = "thanh toán ".repeat(600);
    let cut = model
        .embed_inputs(&[model.passage_input(&long)])
        .expect("long");
    assert!(
        cut[0].truncated && cut[0].tokens > 512,
        "{} tokens",
        cut[0].tokens
    );
    let before_restart = passages[0].vector.clone();
    drop(model);

    // The manifest claims 512 dimensions: the probe sees 384.
    let mut wide = src.model.clone();
    wide.dimensions = 512;
    let error = LoadedModel::load(&src.model_dir, &wide, &src.runtime_dir, &src.runtime)
        .expect_err("dimension");
    assert_eq!(error.code(), "dimension_mismatch");

    // A second, different runtime in the same process is refused.
    let temp = tempfile::tempdir().expect("temp");
    let other_runtime = temp.path().join("other-runtime");
    std::fs::create_dir_all(&other_runtime).expect("dir");
    std::fs::write(other_runtime.join("onnxruntime.dll"), b"another runtime").expect("dll");
    let mut other = src.runtime.clone();
    other.files.insert(
        "onnxruntime.dll".to_owned(),
        rag_models::manifest::sha256_hex(b"another runtime"),
    );
    let error = runtime::load(&other_runtime, &other).expect_err("second runtime");
    assert_eq!(error.code(), "runtime_failed");

    // Install, record and publish in a data root, then "restart": close the
    // store, open it again and load the active model from the data root.
    let root = DataRoot::validate_system(&temp.path().join("hub")).expect("data root");
    let models_dir = root.models_dir();
    let (lock, store) = open(&root);
    registry::install(&models_dir, &src).expect("install");
    let recorded = {
        let preview = preview.clone();
        registry::change(&store, move |tx| {
            registry::record_import(tx, &preview, None)
        })
        .expect("record")
    };
    assert_eq!(recorded.state, "verified");
    assert_eq!(
        registry::read(&store, registry::active).expect("active"),
        None
    );
    let id = recorded.id.clone();
    let published =
        registry::change(&store, move |tx| registry::publish(tx, &id, None)).expect("publish");
    assert_eq!(published.state, "active");
    drop(store);
    drop(lock);

    let (lock, store) = open(&root);
    let active = registry::read(&store, registry::active)
        .expect("read")
        .expect("an active model after restart");
    assert_eq!(active.id, preview.id);
    let reloaded = registry::load_installed(&models_dir, &active).expect("load installed");
    assert_eq!(reloaded.probe(), &preview.probe);
    let after_restart = reloaded
        .embed_inputs(&[reloaded.passage_input(text)])
        .expect("embed")
        .remove(0)
        .vector;
    assert_eq!(after_restart, before_restart);
    drop(reloaded);

    // Importing again changes nothing.
    let again = {
        let preview = preview.clone();
        registry::change(&store, move |tx| {
            registry::record_import(tx, &preview, None)
        })
        .expect("record again")
    };
    assert_eq!(again.state, "active");

    // A file changed in the data root is caught at the next load.
    let (installed_model, _) = registry::installed_dirs(&models_dir, &active.id);
    std::fs::write(installed_model.join("tokenizer_config.json"), b"{}").expect("tamper");
    let error = registry::load_installed(&models_dir, &active).expect_err("tampered");
    assert_eq!(error.code(), "hash_mismatch");

    // Retiring leaves no active model (search falls back to keywords).
    let id = active.id.clone();
    let retired = registry::change(&store, move |tx| registry::retire(tx, &id)).expect("retire");
    assert_eq!(retired.state, "retired");
    assert_eq!(
        registry::read(&store, registry::active).expect("active"),
        None
    );
    drop(store);
    drop(lock);
}
