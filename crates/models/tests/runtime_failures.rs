//! Runtime failures, without a real model: a missing DLL, a DLL whose hash
//! is wrong and a file that is not a DLL. Own test binary, so no real
//! runtime is loaded in this process.

use std::collections::BTreeMap;
use std::path::Path;

use rag_models::manifest::{MODEL_FILES, MODEL_SCHEMA, RUNTIME_FILE, RUNTIME_SCHEMA, sha256_hex};
use rag_models::{LoadedModel, ModelManifest, RuntimeManifest, runtime};

fn fake_model(dir: &Path) -> ModelManifest {
    std::fs::create_dir_all(dir).expect("model dir");
    let mut files = BTreeMap::new();
    for name in MODEL_FILES {
        let bytes = format!("fake {name}");
        std::fs::write(dir.join(name), &bytes).expect("fake file");
        files.insert(name.to_owned(), sha256_hex(bytes.as_bytes()));
    }
    ModelManifest {
        schema: MODEL_SCHEMA.to_owned(),
        name: "fake".to_owned(),
        source: "test".to_owned(),
        revision: "0".to_owned(),
        license: "MIT".to_owned(),
        dimensions: 384,
        max_tokens: 512,
        pooling: "mean".to_owned(),
        normalize: true,
        query_prefix: "query: ".to_owned(),
        passage_prefix: "passage: ".to_owned(),
        files,
    }
}

fn runtime_manifest(hash: String) -> RuntimeManifest {
    RuntimeManifest {
        schema: RUNTIME_SCHEMA.to_owned(),
        name: "onnxruntime".to_owned(),
        version: "1.31.0".to_owned(),
        platform: "win-x64".to_owned(),
        license: "MIT".to_owned(),
        files: BTreeMap::from([(RUNTIME_FILE.to_owned(), hash)]),
    }
}

fn load_code(
    model_dir: &Path,
    model: &ModelManifest,
    runtime_dir: &Path,
    rt: &RuntimeManifest,
) -> &'static str {
    LoadedModel::load(model_dir, model, runtime_dir, rt)
        .expect_err("must not load")
        .code()
}

#[test]
fn a_missing_runtime_is_reported_as_runtime_missing() {
    let temp = tempfile::tempdir().expect("temp");
    let model = fake_model(&temp.path().join("model"));
    let runtime_dir = temp.path().join("runtime");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let rt = runtime_manifest(sha256_hex(b"anything"));
    assert_eq!(
        load_code(&temp.path().join("model"), &model, &runtime_dir, &rt),
        "runtime_missing"
    );
    assert_eq!(runtime::loaded(), None);
}

#[test]
fn a_runtime_with_another_hash_is_refused_before_loading() {
    let temp = tempfile::tempdir().expect("temp");
    let model = fake_model(&temp.path().join("model"));
    let runtime_dir = temp.path().join("runtime");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    std::fs::write(runtime_dir.join(RUNTIME_FILE), b"replaced").expect("dll");
    let rt = runtime_manifest(sha256_hex(b"original"));
    assert_eq!(
        load_code(&temp.path().join("model"), &model, &runtime_dir, &rt),
        "hash_mismatch"
    );
    assert_eq!(runtime::loaded(), None);
}

#[test]
fn a_file_that_is_not_a_runtime_is_reported_as_runtime_failed() {
    let temp = tempfile::tempdir().expect("temp");
    let model = fake_model(&temp.path().join("model"));
    let runtime_dir = temp.path().join("runtime");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let bytes = b"this is not a dynamic library";
    std::fs::write(runtime_dir.join(RUNTIME_FILE), bytes).expect("dll");
    let rt = runtime_manifest(sha256_hex(bytes));
    assert_eq!(
        load_code(&temp.path().join("model"), &model, &runtime_dir, &rt),
        "runtime_failed"
    );
    assert_eq!(runtime::loaded(), None);
}

#[test]
fn a_changed_model_file_is_refused_before_the_runtime() {
    let temp = tempfile::tempdir().expect("temp");
    let model_dir = temp.path().join("model");
    let model = fake_model(&model_dir);
    std::fs::write(model_dir.join("tokenizer_config.json"), b"changed").expect("tamper");
    let runtime_dir = temp.path().join("runtime");
    std::fs::create_dir_all(&runtime_dir).expect("runtime dir");
    let rt = runtime_manifest(sha256_hex(b"anything"));
    assert_eq!(
        load_code(&model_dir, &model, &runtime_dir, &rt),
        "hash_mismatch"
    );
    assert_eq!(runtime::loaded(), None);
}
