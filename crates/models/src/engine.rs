//! The embedding engine: a verified model on a verified runtime.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::Mutex;

use fastembed::{
    InitOptionsUserDefined, Pooling, TextEmbedding, TokenizerFiles, UserDefinedEmbeddingModel,
};
use unicode_normalization::UnicodeNormalization;

use crate::ModelError;
use crate::manifest::{ModelManifest, RuntimeManifest, verify_files};
use crate::runtime::{self, RuntimeInfo};
use crate::vector::{checked_unit, dot};

/// One embedded input.
#[derive(Debug, Clone, PartialEq)]
pub struct Embedded {
    /// Unit length, `dimensions` values.
    pub vector: Vec<f32>,
    /// Tokens of the whole input (before any cut).
    pub tokens: usize,
    /// True when the input was longer than the model's token limit and its
    /// end was not embedded.
    pub truncated: bool,
}

/// What the Hub uses to make vectors. Implemented by [`LoadedModel`];
/// tests of the job and ranking logic implement it too.
pub trait Embedder: Send + Sync {
    fn model_id(&self) -> &str;
    fn fingerprint(&self) -> &str;
    fn dimensions(&self) -> usize;
    /// Exact model input for document text: passage prefix and NFC text.
    fn passage_input(&self, text: &str) -> String;
    /// Exact model input for a query: query prefix and NFC text.
    fn query_input(&self, text: &str) -> String;
    /// Embeds inputs made by [`Self::passage_input`] or [`Self::query_input`].
    fn embed_inputs(&self, inputs: &[String]) -> Result<Vec<Embedded>, ModelError>;

    fn embed_query(&self, text: &str) -> Result<Vec<f32>, ModelError> {
        let mut out = self.embed_inputs(&[self.query_input(text)])?;
        out.pop()
            .map(|e| e.vector)
            .ok_or(ModelError::Inference("no output".to_owned()))
    }
}

/// Outcome of the probe run at every load.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeReport {
    pub dimensions: usize,
    /// Cosine of the probe query with the passage that answers it.
    pub related: f32,
    /// Cosine of the probe query with an unrelated passage.
    pub unrelated: f32,
}

const PROBE_QUERY: &str = "hoàn tiền thẻ mất bao lâu";
const PROBE_RELATED: &str = "Hoàn tiền về thẻ trong 7 ngày làm việc kể từ khi duyệt.";
const PROBE_UNRELATED: &str = "Phòng máy chủ mở cửa lúc 8 giờ sáng các ngày trong tuần.";

pub struct LoadedModel {
    id: String,
    fingerprint: String,
    manifest: ModelManifest,
    runtime: RuntimeInfo,
    probe: ProbeReport,
    inner: Mutex<TextEmbedding>,
}

impl std::fmt::Debug for LoadedModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoadedModel")
            .field("id", &self.id)
            .field("name", &self.manifest.name)
            .finish_non_exhaustive()
    }
}

fn read(dir: &Path, name: &str) -> Result<Vec<u8>, ModelError> {
    std::fs::read(dir.join(name)).map_err(ModelError::from)
}

fn nfc(text: &str) -> String {
    text.nfc().collect()
}

impl LoadedModel {
    /// Checks every file against the manifests, loads the runtime and the
    /// model, then runs the probe. Nothing is downloaded.
    pub fn load(
        model_dir: &Path,
        manifest: &ModelManifest,
        runtime_dir: &Path,
        runtime_manifest: &RuntimeManifest,
    ) -> Result<Self, ModelError> {
        manifest.check()?;
        verify_files(model_dir, &manifest.files)?;
        let runtime = runtime::load(runtime_dir, runtime_manifest)?;
        let tokenizer_files = TokenizerFiles {
            tokenizer_file: read(model_dir, "tokenizer.json")?,
            config_file: read(model_dir, "config.json")?,
            special_tokens_map_file: read(model_dir, "special_tokens_map.json")?,
            tokenizer_config_file: read(model_dir, "tokenizer_config.json")?,
        };
        let pooling = if manifest.pooling == "cls" {
            Pooling::Cls
        } else {
            Pooling::Mean
        };
        let model = UserDefinedEmbeddingModel::new(read(model_dir, "model.onnx")?, tokenizer_files)
            .with_pooling(pooling);
        let options = InitOptionsUserDefined::new()
            .with_max_length(manifest.max_tokens)
            .with_session_config(runtime::NO_SPINNING.0, runtime::NO_SPINNING.1);
        let inner = catch_unwind(AssertUnwindSafe(|| {
            TextEmbedding::try_new_from_user_defined(model, options)
        }))
        .map_err(|_| ModelError::LoadFailed("the runtime panicked".to_owned()))?
        .map_err(|e| ModelError::LoadFailed(e.to_string()))?;
        let mut loaded = Self {
            id: manifest.id(),
            fingerprint: manifest.fingerprint(),
            manifest: manifest.clone(),
            runtime,
            probe: ProbeReport {
                dimensions: 0,
                related: 0.0,
                unrelated: 0.0,
            },
            inner: Mutex::new(inner),
        };
        loaded.probe = loaded.run_probe()?;
        Ok(loaded)
    }

    /// Dimensions, finite unit vectors, distinct outputs and the order of a
    /// related and an unrelated passage for one query.
    fn run_probe(&self) -> Result<ProbeReport, ModelError> {
        let inputs = [
            self.query_input(PROBE_QUERY),
            self.passage_input(PROBE_RELATED),
            self.passage_input(PROBE_UNRELATED),
        ];
        let out = self.embed_inputs(&inputs)?;
        let (q, related, unrelated) = (&out[0].vector, &out[1].vector, &out[2].vector);
        if dot(related, unrelated) > 0.9999 {
            return Err(ModelError::ProbeFailed("outputs_identical"));
        }
        let report = ProbeReport {
            dimensions: q.len(),
            related: dot(q, related),
            unrelated: dot(q, unrelated),
        };
        if report.related <= report.unrelated {
            return Err(ModelError::ProbeFailed("query_order"));
        }
        Ok(report)
    }

    pub fn manifest(&self) -> &ModelManifest {
        &self.manifest
    }

    pub fn runtime(&self) -> &RuntimeInfo {
        &self.runtime
    }

    pub fn probe(&self) -> &ProbeReport {
        &self.probe
    }
}

impl Embedder for LoadedModel {
    fn model_id(&self) -> &str {
        &self.id
    }

    fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    fn dimensions(&self) -> usize {
        self.manifest.dimensions
    }

    fn passage_input(&self, text: &str) -> String {
        format!("{}{}", self.manifest.passage_prefix, nfc(text))
    }

    fn query_input(&self, text: &str) -> String {
        format!("{}{}", self.manifest.query_prefix, nfc(text))
    }

    fn embed_inputs(&self, inputs: &[String]) -> Result<Vec<Embedded>, ModelError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| ModelError::Inference("model state poisoned".to_owned()))?;
        // Count the whole input (no truncation, no padding): the model sees
        // at most `max_tokens`, and a longer input is reported as truncated.
        let mut full = tokenizers::EncodeOptions::default();
        full.truncation = tokenizers::Override::Off;
        full.padding = tokenizers::Override::Off;
        let mut counts = Vec::with_capacity(inputs.len());
        for input in inputs {
            let encoding = inner
                .tokenizer
                .encode(input.as_str(), &full)
                .wait()
                .map_err(|e| ModelError::Inference(e.to_string()))?;
            let tokens = encoding.first().map_or(0, tokenizers::Encoding::len);
            counts.push((tokens, tokens > self.manifest.max_tokens));
        }
        let raw = catch_unwind(AssertUnwindSafe(|| inner.embed(inputs, Some(16))))
            .map_err(|_| ModelError::Inference("the runtime panicked".to_owned()))?
            .map_err(|e| ModelError::Inference(e.to_string()))?;
        if raw.len() != inputs.len() {
            return Err(ModelError::Inference(format!(
                "{} outputs for {} inputs",
                raw.len(),
                inputs.len()
            )));
        }
        raw.into_iter()
            .zip(counts)
            .map(|(vector, (tokens, truncated))| {
                Ok(Embedded {
                    vector: checked_unit(vector, self.manifest.dimensions)?,
                    tokens,
                    truncated,
                })
            })
            .collect()
    }
}
