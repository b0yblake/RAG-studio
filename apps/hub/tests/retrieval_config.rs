//! L13-T03: the retrieval configuration is locked before the holdout set is
//! opened. `tests/eval/retrieval-config.json` holds everything that decides
//! which passages a question gets, and this test compares it with the code,
//! the approved model manifests and the dev set. A change of any of them
//! fails here until it is measured again and the file says so.

use std::path::{Path, PathBuf};

use rag_documents::sha256_hex;
use rag_hub::models::DEFAULT_MIN_SIMILARITY;
use rag_hub::rerank::BUDGET;
use rag_index::{CHUNKER, CODE_CHUNKER, MAX_CHUNK_BYTES};
use rag_search::rank::{B, K1, WEIGHTS};
use rag_search::service::{
    BRANCH_CANDIDATES, MIN_COVERAGE, MIN_RARITY_CHUNKS, RERANK_CANDIDATES, RERANK_ENOUGH, RRF_K,
};
use rag_search::{DEFAULT_K, MAX_EXCERPT_CHARS, MAX_K};
use serde_json::{Value, json};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> Vec<u8> {
    std::fs::read(repo().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn parsed(path: &str) -> Value {
    serde_json::from_slice(&read(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn what_decides_the_passages_is_what_was_measured() {
    let model = "docs/models/multilingual-e5-small.model.json";
    let reranker = "docs/models/bge-reranker-v2-m3-int8.reranker.json";
    let runtime = "docs/models/onnxruntime-1.31.0-win-x64.runtime.json";
    let dev = "docs/quality/dev-manifest.json";
    let [heading, text, codes] = WEIGHTS;

    let mut locked = parsed("tests/eval/retrieval-config.json");
    let fields = locked.as_object_mut().expect("object");
    assert!(fields.remove("about").is_some());
    // Whether to rerank at all is measured, not compiled in: eval.ps1
    // -Compare holds the measurement against the file.
    let rerank = locked["reranker"]["enabled"].clone();
    assert!(rerank.is_boolean());

    let current = json!({
        "schema": "rag-studio/retrieval-config@1",
        "chunking": {
            "markdown": CHUNKER,
            "code": CODE_CHUNKER,
            "max_chunk_bytes": MAX_CHUNK_BYTES,
        },
        "keyword": {
            "bm25_weights": { "heading": heading, "text": text, "codes": codes },
            "bm25_k1": K1,
            "bm25_b": B,
            "min_coverage": MIN_COVERAGE,
            "min_rarity_chunks": MIN_RARITY_CHUNKS,
        },
        "vector": {
            "model": parsed(model)["name"],
            "manifest_sha256": sha256_hex(&read(model)),
            // As it is written, not as the nearest f64 of an f32.
            "min_similarity": DEFAULT_MIN_SIMILARITY.to_string().parse::<f64>().expect("number"),
        },
        "fusion": {
            "candidates_per_branch": BRANCH_CANDIDATES,
            "rrf_k": RRF_K,
        },
        "reranker": {
            "enabled": rerank,
            "model": parsed(reranker)["name"],
            "manifest_sha256": sha256_hex(&read(reranker)),
            "candidates": RERANK_CANDIDATES,
            "enough": RERANK_ENOUGH,
            "budget_ms": BUDGET.as_millis() as u64,
        },
        "runtime": {
            "name": parsed(runtime)["name"],
            "version": parsed(runtime)["version"],
            "manifest_sha256": sha256_hex(&read(runtime)),
        },
        "reply": {
            "default_k": DEFAULT_K,
            "max_k": MAX_K,
            "max_excerpt_chars": MAX_EXCERPT_CHARS,
        },
        "dev_set": {
            "manifest": dev,
            "sha256": sha256_hex(&read(dev)),
        },
    });
    assert_eq!(
        locked, current,
        "measure again (eval.ps1 -Compare -RequireK05, bench.ps1), then change the file"
    );
}
