//! Rerankers: a cross-encoder reads a question with one passage and scores
//! how well the passage answers it (L07-T04, ADR 0010). Like an embedding
//! model it comes from local files whose SHA-256 is checked, on a runtime
//! that was checked, and nothing here can download anything.
//!
//! Passages are scored **one at a time**. The weights are quantized on the
//! fly, so in a batch the score of a passage would move with the passages
//! next to it (by up to 0.3 when measured); alone it depends on nothing but
//! the question and the passage. A caller can also stop between passages.

use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;
use std::time::Instant;

use fastembed::{
    OnnxSource, RerankInitOptionsUserDefined, TextRerank, TokenizerFiles, UserDefinedRerankingModel,
};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use crate::ModelError;
use crate::manifest::{RuntimeManifest, check_license, check_name, is_hex64, sha256_hex};
use crate::manifest::{TOKENIZER_FILES, verify_files};
use crate::runtime;

pub const RERANKER_SCHEMA: &str = "rag-studio/reranker@1";
/// Version tag of how question and passage are put to the model.
pub const RERANK_PIPELINE: &str = "rag-rerank-v1";

/// `docs/models/*.reranker.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RerankManifest {
    pub schema: String,
    /// Short name: 1–64 of `a-z 0-9 . _ -`.
    pub name: String,
    /// Where the ONNX files come from, and the model they were made from.
    pub source: String,
    pub base_model: String,
    pub revision: String,
    pub license: String,
    /// Tokens of question and passage together; the passage is cut first.
    pub max_tokens: usize,
    /// The best passage must reach this score, or the question has no
    /// evidence. Calibrated for this model on the dev set.
    pub min_best: f32,
    /// Every other passage must reach this score to be kept.
    pub min_each: f32,
    /// The ONNX graph among `files`; its external data sits next to it.
    pub graph: String,
    /// Pairs with the score the authors of the model publish for them.
    pub reference: Vec<Reference>,
    /// How far a score may be from the published one. The authors publish
    /// half-precision scores; quantized weights move them further.
    pub reference_tolerance: f32,
    /// File path under the model folder → lowercase hex SHA-256.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    pub query: String,
    pub passage: String,
    pub score: f32,
}

/// A relative path of plain names: no `..`, no drive, no backslash, so a
/// manifest cannot name a file outside the model folder.
fn is_plain_path(path: &str) -> bool {
    path.len() <= 128
        && path.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with('.')
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
}

impl RerankManifest {
    pub fn parse(json: &str) -> Result<Self, ModelError> {
        let manifest: Self =
            serde_json::from_str(json).map_err(|e| ModelError::ManifestInvalid(e.to_string()))?;
        manifest.check()?;
        Ok(manifest)
    }

    pub fn check(&self) -> Result<(), ModelError> {
        let invalid = |what: &str| Err(ModelError::ManifestInvalid(what.to_owned()));
        if self.schema != RERANKER_SCHEMA {
            return invalid("schema");
        }
        check_name(&self.name)?;
        check_license(&self.license)?;
        if !(16..=8192).contains(&self.max_tokens) {
            return invalid("max_tokens");
        }
        if !self.min_best.is_finite() || !self.min_each.is_finite() || self.min_each > self.min_best
        {
            return invalid("min_best and min_each: finite, min_each at most min_best");
        }
        if !(1..=16).contains(&self.reference.len())
            || self.reference.iter().any(|r| !r.score.is_finite())
        {
            return invalid("reference: 1 to 16 pairs with a finite score");
        }
        if !(self.reference_tolerance > 0.0 && self.reference_tolerance <= 1.0) {
            return invalid("reference_tolerance: more than 0, at most 1");
        }
        for name in TOKENIZER_FILES.iter().copied().chain([&*self.graph]) {
            if !self.files.contains_key(name) {
                return invalid(&format!("files: {name} missing"));
            }
        }
        for (name, hash) in &self.files {
            // Next to the graph only its own external data is expected.
            let expected =
                TOKENIZER_FILES.contains(&name.as_str()) || name.starts_with(&*self.graph);
            if !expected || !is_plain_path(name) {
                return invalid(&format!("files: {name} not expected"));
            }
            if !is_hex64(hash) {
                return invalid(&format!("files: {name} needs a lowercase hex SHA-256"));
            }
        }
        Ok(())
    }

    /// Changes whenever the same question and passages could get another
    /// score, or the same scores another answer.
    pub fn fingerprint(&self) -> String {
        let mut text = format!("{RERANK_PIPELINE}\n");
        for (name, hash) in &self.files {
            text.push_str(&format!("{name}={hash}\n"));
        }
        text.push_str(&format!(
            "graph={}\nmax_tokens={}\nmin_best={:?}\nmin_each={:?}\n",
            self.graph, self.max_tokens, self.min_best, self.min_each
        ));
        sha256_hex(text.as_bytes())
    }

    /// Reranker id derived from the fingerprint (`r…`; embedding models
    /// are `m…`, so the two never share a folder).
    pub fn id(&self) -> String {
        format!("r{}", &self.fingerprint()[..31])
    }
}

/// What the Hub uses to score passages. Implemented by [`LoadedReranker`];
/// tests of the queue and of the ranking implement it too.
pub trait Scorer: Send + Sync {
    fn model_id(&self) -> &str;
    /// The best passage must reach it, or the question has no evidence.
    fn min_best(&self) -> f32;
    /// Every other passage must reach it to be kept.
    fn min_each(&self) -> f32;
    /// The raw score of one passage: higher answers the question better,
    /// 0 is the model's own middle (probability 0.5).
    fn score(&self, question: &str, passage: &str) -> Result<f32, ModelError>;
}

/// Outcome of the probe run at every load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RerankProbe {
    pub pairs: usize,
    /// Largest distance from a published score.
    pub worst_difference: f32,
}

pub struct LoadedReranker {
    id: String,
    manifest: RerankManifest,
    probe: RerankProbe,
    inner: Mutex<TextRerank>,
}

impl std::fmt::Debug for LoadedReranker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedReranker")
            .field("id", &self.id)
            .field("name", &self.manifest.name)
            .finish_non_exhaustive()
    }
}

/// Threads of one inference: every logical core. With fewer, two of them
/// often shared a physical core and each passage took twice as long.
fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZero::get)
}

impl LoadedReranker {
    /// Checks every file, loads the model and compares its scores with the
    /// published ones: a wrong conversion, tokenizer or runtime fails here.
    pub fn load(
        dir: &Path,
        manifest: &RerankManifest,
        runtime_dir: &Path,
        runtime_manifest: &RuntimeManifest,
    ) -> Result<Self, ModelError> {
        manifest.check()?;
        verify_files(dir, &manifest.files)?;
        runtime::load(runtime_dir, runtime_manifest)?;
        let read = |name: &str| std::fs::read(dir.join(name)).map_err(ModelError::from);
        let model = UserDefinedRerankingModel::new(
            OnnxSource::File(dir.join(&manifest.graph)),
            TokenizerFiles {
                tokenizer_file: read("tokenizer.json")?,
                config_file: read("config.json")?,
                special_tokens_map_file: read("special_tokens_map.json")?,
                tokenizer_config_file: read("tokenizer_config.json")?,
            },
        );
        let options = RerankInitOptionsUserDefined::new()
            .with_max_length(manifest.max_tokens)
            .with_intra_threads(threads())
            .with_session_config(runtime::NO_SPINNING.0, runtime::NO_SPINNING.1);
        let inner = catch_unwind(AssertUnwindSafe(|| {
            TextRerank::try_new_from_user_defined(model, options)
        }))
        .map_err(|_| ModelError::LoadFailed("the runtime panicked".to_owned()))?
        .map_err(|e| ModelError::LoadFailed(e.to_string()))?;
        let mut loaded = Self {
            id: manifest.id(),
            manifest: manifest.clone(),
            probe: RerankProbe {
                pairs: manifest.reference.len(),
                worst_difference: 0.0,
            },
            inner: Mutex::new(inner),
        };
        for pair in &manifest.reference {
            let got = loaded.score(&pair.query, &pair.passage)?;
            let difference = (got - pair.score).abs();
            if difference > manifest.reference_tolerance {
                return Err(ModelError::ProbeFailed("reference_scores"));
            }
            loaded.probe.worst_difference = loaded.probe.worst_difference.max(difference);
        }
        Ok(loaded)
    }

    pub fn manifest(&self) -> &RerankManifest {
        &self.manifest
    }

    pub fn probe(&self) -> RerankProbe {
        self.probe
    }

    /// Milliseconds to score `count` passages as long as the longest chunk
    /// of the Hub: what the slowest question costs on this machine.
    pub fn time_long_passages(&self, count: usize) -> Result<u64, ModelError> {
        const SENTENCE: &str =
            "Quy định này áp dụng cho mọi chi nhánh, do trưởng bộ phận theo dõi và rà soát. ";
        let passage: String = SENTENCE.chars().cycle().take(900).collect();
        let started = Instant::now();
        for i in 0..count {
            self.score(
                "Đơn hàng nào được miễn phí giao?",
                &format!("{i} {passage}"),
            )?;
        }
        Ok(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
    }
}

impl Scorer for LoadedReranker {
    fn model_id(&self) -> &str {
        &self.id
    }

    fn min_best(&self) -> f32 {
        self.manifest.min_best
    }

    fn min_each(&self) -> f32 {
        self.manifest.min_each
    }

    fn score(&self, question: &str, passage: &str) -> Result<f32, ModelError> {
        let nfc = |text: &str| -> String { text.nfc().collect() };
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| ModelError::Inference("model state poisoned".to_owned()))?;
        let ranked = catch_unwind(AssertUnwindSafe(|| {
            inner.rerank(nfc(question), &[nfc(passage)], false, None)
        }))
        .map_err(|_| ModelError::Inference("the runtime panicked".to_owned()))?
        .map_err(|e| ModelError::Inference(e.to_string()))?;
        match ranked.as_slice() {
            [one] if one.score.is_finite() => Ok(one.score),
            [_] => Err(ModelError::Inference("score is not finite".to_owned())),
            other => Err(ModelError::Inference(format!(
                "{} scores for one passage",
                other.len()
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> RerankManifest {
        RerankManifest {
            schema: RERANKER_SCHEMA.to_owned(),
            name: "test-reranker".to_owned(),
            source: "test".to_owned(),
            base_model: "test".to_owned(),
            revision: "r".to_owned(),
            license: "Apache-2.0".to_owned(),
            max_tokens: 512,
            min_best: -2.5,
            min_each: -7.0,
            graph: "onnx/model_int8.onnx".to_owned(),
            reference: vec![Reference {
                query: "q".to_owned(),
                passage: "p".to_owned(),
                score: 1.0,
            }],
            reference_tolerance: 1.0,
            files: TOKENIZER_FILES
                .iter()
                .copied()
                .chain(["onnx/model_int8.onnx"])
                .map(|f| (f.to_owned(), "0".repeat(64)))
                .collect(),
        }
    }

    type Change = fn(&mut RerankManifest);

    #[test]
    fn the_fingerprint_follows_files_limits_and_thresholds() {
        let m = manifest();
        m.check().expect("valid");
        assert!(m.id().starts_with('r') && m.id().len() == 32);
        let changes: [Change; 5] = [
            |m| m.min_best = 0.0,
            |m| m.min_each = -6.0,
            |m| m.max_tokens = 256,
            |m| {
                m.files.insert("tokenizer.json".to_owned(), "1".repeat(64));
            },
            |m| {
                m.files
                    .insert("onnx/model_int8.onnx_data".to_owned(), "1".repeat(64));
            },
        ];
        for change in changes {
            let mut other = manifest();
            change(&mut other);
            other.check().expect("still valid");
            assert_ne!(other.fingerprint(), m.fingerprint());
        }
        let mut other = manifest();
        other.revision = "another".to_owned();
        assert_eq!(other.fingerprint(), m.fingerprint());
    }

    #[test]
    fn bad_manifests_are_refused() {
        let cases: [(Change, &str); 11] = [
            (|m| m.schema = "rag-studio/model@1".to_owned(), "schema"),
            (|m| m.name = "../x".to_owned(), "name"),
            (|m| m.license = "CC-BY-NC-4.0".to_owned(), "license"),
            (|m| m.min_best = f32::NAN, "min_best"),
            (|m| m.min_each = 1.0, "min_each"),
            (|m| m.reference.clear(), "reference"),
            // A tolerance that lets any model through is no check.
            (|m| m.reference_tolerance = 50.0, "reference_tolerance"),
            (|m| m.graph = "onnx/other.onnx".to_owned(), "other.onnx"),
            (
                |m| {
                    m.files.insert("../evil.dll".to_owned(), "0".repeat(64));
                },
                "../evil.dll",
            ),
            (
                |m| {
                    let hash = m.files.remove("onnx/model_int8.onnx").expect("graph");
                    m.graph = "../model.onnx".to_owned();
                    m.files.insert(m.graph.clone(), hash);
                },
                "../model.onnx",
            ),
            (
                |m| {
                    m.files.insert("config.json".to_owned(), "ABC".to_owned());
                },
                "config.json",
            ),
        ];
        for (change, what) in cases {
            let mut m = manifest();
            change(&mut m);
            let error = m.check().expect_err(what);
            assert!(
                ["manifest_invalid", "license_not_approved"].contains(&error.code()),
                "{what}: {error}"
            );
            assert!(error.to_string().contains(what), "{what}: {error}");
        }
    }

    #[test]
    fn the_manifest_in_docs_is_valid() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/models/bge-reranker-v2-m3-int8.reranker.json");
        let m = RerankManifest::parse(&std::fs::read_to_string(path).expect("manifest"))
            .expect("valid");
        assert_eq!((m.min_best, m.min_each), (-2.5, -7.0));
    }
}
