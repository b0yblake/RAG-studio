//! Model and runtime manifests: what the operator declares about the files
//! they bring, checked against the files themselves. Unknown fields are
//! refused so a typo cannot turn a check off.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::ModelError;

pub const MODEL_SCHEMA: &str = "rag-studio/model@1";
pub const RUNTIME_SCHEMA: &str = "rag-studio/runtime@1";
/// Licenses the Hub accepts without a new decision (ADR).
pub const APPROVED_LICENSES: [&str; 3] = ["MIT", "Apache-2.0", "BSD-3-Clause"];
/// Files a model must have: the network and its Hugging Face tokenizer.
pub const MODEL_FILES: [&str; 5] = [
    "model.onnx",
    "tokenizer.json",
    "tokenizer_config.json",
    "special_tokens_map.json",
    "config.json",
];
/// The Hugging Face tokenizer files, the same for every kind of model.
pub const TOKENIZER_FILES: [&str; 4] = [
    "tokenizer.json",
    "tokenizer_config.json",
    "special_tokens_map.json",
    "config.json",
];
pub const RUNTIME_FILE: &str = "onnxruntime.dll";
/// Version tag of the embedding pipeline in every fingerprint.
pub const PIPELINE: &str = "rag-embed-v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelManifest {
    pub schema: String,
    /// Short name: 1–64 of `a-z 0-9 . _ -`.
    pub name: String,
    /// Where the files came from (informational).
    pub source: String,
    pub revision: String,
    pub license: String,
    pub dimensions: usize,
    /// Token limit of one input, prefix included.
    pub max_tokens: usize,
    /// `mean` or `cls`.
    pub pooling: String,
    /// Must be true: stored vectors are unit length and compared by dot product.
    pub normalize: bool,
    pub query_prefix: String,
    pub passage_prefix: String,
    /// File name → lowercase hex SHA-256.
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeManifest {
    pub schema: String,
    pub name: String,
    pub version: String,
    pub platform: String,
    pub license: String,
    pub files: BTreeMap<String, String>,
}

pub(crate) fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn check_files(files: &BTreeMap<String, String>, required: &[&str]) -> Result<(), ModelError> {
    for name in required {
        if !files.contains_key(*name) {
            return Err(ModelError::ManifestInvalid(format!(
                "files: {name} missing"
            )));
        }
    }
    for (name, hash) in files {
        if !required.contains(&name.as_str()) {
            return Err(ModelError::ManifestInvalid(format!(
                "files: {name} not expected"
            )));
        }
        if !is_hex64(hash) {
            return Err(ModelError::ManifestInvalid(format!(
                "files: {name} needs a lowercase hex SHA-256"
            )));
        }
    }
    Ok(())
}

pub(crate) fn check_license(license: &str) -> Result<(), ModelError> {
    if APPROVED_LICENSES.contains(&license) {
        Ok(())
    } else {
        Err(ModelError::LicenseNotApproved(license.to_owned()))
    }
}

/// A short name: 1–64 of `a-z 0-9 . _ -`.
pub(crate) fn check_name(name: &str) -> Result<(), ModelError> {
    if !(1..=64).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    {
        return Err(ModelError::ManifestInvalid("name".to_owned()));
    }
    Ok(())
}

impl ModelManifest {
    pub fn parse(json: &str) -> Result<Self, ModelError> {
        let manifest: Self =
            serde_json::from_str(json).map_err(|e| ModelError::ManifestInvalid(e.to_string()))?;
        manifest.check()?;
        Ok(manifest)
    }

    pub fn check(&self) -> Result<(), ModelError> {
        let invalid = |what: &str| Err(ModelError::ManifestInvalid(what.to_owned()));
        if self.schema != MODEL_SCHEMA {
            return invalid("schema");
        }
        check_name(&self.name)?;
        check_license(&self.license)?;
        if !(1..=8192).contains(&self.dimensions) {
            return invalid("dimensions");
        }
        if !(16..=8192).contains(&self.max_tokens) {
            return invalid("max_tokens");
        }
        if !["mean", "cls"].contains(&self.pooling.as_str()) {
            return invalid("pooling");
        }
        if !self.normalize {
            return invalid("normalize must be true");
        }
        if self.query_prefix.len() > 64 || self.passage_prefix.len() > 64 {
            return invalid("prefix too long");
        }
        check_files(&self.files, &MODEL_FILES)
    }

    /// Identity of every vector this model makes: changes whenever the same
    /// text could get a different vector.
    pub fn fingerprint(&self) -> String {
        let mut text = format!("{PIPELINE}\n");
        for (name, hash) in &self.files {
            text.push_str(&format!("{name}={hash}\n"));
        }
        text.push_str(&format!(
            "pooling={}\nnormalize={}\ndimensions={}\nmax_tokens={}\nquery_prefix={:?}\npassage_prefix={:?}\n",
            self.pooling,
            self.normalize,
            self.dimensions,
            self.max_tokens,
            self.query_prefix,
            self.passage_prefix
        ));
        sha256_hex(text.as_bytes())
    }

    /// Model id derived from the fingerprint.
    pub fn id(&self) -> String {
        format!("m{}", &self.fingerprint()[..31])
    }
}

impl RuntimeManifest {
    pub fn parse(json: &str) -> Result<Self, ModelError> {
        let manifest: Self =
            serde_json::from_str(json).map_err(|e| ModelError::ManifestInvalid(e.to_string()))?;
        manifest.check()?;
        Ok(manifest)
    }

    pub fn check(&self) -> Result<(), ModelError> {
        if self.schema != RUNTIME_SCHEMA {
            return Err(ModelError::ManifestInvalid("runtime schema".to_owned()));
        }
        if self.name != "onnxruntime" || self.version.is_empty() || self.platform.is_empty() {
            return Err(ModelError::ManifestInvalid(
                "runtime name, version or platform".to_owned(),
            ));
        }
        check_license(&self.license)?;
        check_files(&self.files, &[RUNTIME_FILE])
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// SHA-256 of a file, streamed.
pub fn sha256_file(path: &Path) -> Result<String, ModelError> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

/// Checks that `dir` holds every listed file with the listed SHA-256.
pub fn verify_files(dir: &Path, files: &BTreeMap<String, String>) -> Result<(), ModelError> {
    for (name, expected) in files {
        let path = dir.join(name);
        if !path.is_file() {
            return Err(if name == RUNTIME_FILE {
                ModelError::RuntimeMissing(name.clone())
            } else {
                ModelError::FileMissing(name.clone())
            });
        }
        if sha256_file(&path)? != *expected {
            return Err(ModelError::HashMismatch { file: name.clone() });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn manifest() -> ModelManifest {
        ModelManifest {
            schema: MODEL_SCHEMA.to_owned(),
            name: "multilingual-e5-small".to_owned(),
            source: "https://huggingface.co/intfloat/multilingual-e5-small".to_owned(),
            revision: "r".to_owned(),
            license: "MIT".to_owned(),
            dimensions: 384,
            max_tokens: 512,
            pooling: "mean".to_owned(),
            normalize: true,
            query_prefix: "query: ".to_owned(),
            passage_prefix: "passage: ".to_owned(),
            files: MODEL_FILES
                .iter()
                .map(|f| ((*f).to_owned(), "0".repeat(64)))
                .collect(),
        }
    }

    #[test]
    fn a_valid_manifest_passes_and_its_fingerprint_follows_every_setting() {
        let m = manifest();
        m.check().expect("valid");
        let base = m.fingerprint();
        assert_eq!(base, manifest().fingerprint(), "stable");
        assert!(m.id().starts_with('m') && m.id().len() == 32);
        let changes: [fn(&mut ModelManifest); 6] = [
            |m| m.query_prefix = "query:".to_owned(),
            |m| m.passage_prefix = String::new(),
            |m| m.pooling = "cls".to_owned(),
            |m| m.dimensions = 768,
            |m| m.max_tokens = 256,
            |m| {
                m.files.insert("tokenizer.json".to_owned(), "1".repeat(64));
            },
        ];
        for change in changes {
            let mut other = manifest();
            change(&mut other);
            assert_ne!(other.fingerprint(), base);
        }
        // The source text and revision label do not change vectors.
        let mut other = manifest();
        other.revision = "another".to_owned();
        assert_eq!(other.fingerprint(), base);
    }

    #[test]
    fn bad_manifests_are_refused_with_a_reason() {
        type Breaks = fn(&mut ModelManifest);
        let cases: [(Breaks, &str); 6] = [
            (
                |m| m.license = "CC-BY-NC-4.0".to_owned(),
                "license_not_approved",
            ),
            (|m| m.normalize = false, "manifest_invalid"),
            (|m| m.pooling = "max".to_owned(), "manifest_invalid"),
            (
                |m| {
                    m.files.remove("tokenizer.json");
                },
                "manifest_invalid",
            ),
            (
                |m| {
                    m.files.insert("model.onnx".to_owned(), "ABC".to_owned());
                },
                "manifest_invalid",
            ),
            (|m| m.name = "../x".to_owned(), "manifest_invalid"),
        ];
        for (change, code) in cases {
            let mut m = manifest();
            change(&mut m);
            assert_eq!(m.check().expect_err("refused").code(), code);
        }
        let json =
            serde_json::to_string(&manifest())
                .expect("json")
                .replacen('{', "{\"extra\":1,", 1);
        assert_eq!(
            ModelManifest::parse(&json)
                .expect_err("unknown field")
                .code(),
            "manifest_invalid"
        );
    }

    #[test]
    fn files_are_checked_by_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("model.onnx"), b"abc").expect("write");
        let mut files = BTreeMap::new();
        files.insert("model.onnx".to_owned(), sha256_hex(b"abc"));
        verify_files(dir.path(), &files).expect("matches");
        std::fs::write(dir.path().join("model.onnx"), b"abd").expect("write");
        assert_eq!(
            verify_files(dir.path(), &files),
            Err(ModelError::HashMismatch {
                file: "model.onnx".to_owned()
            })
        );
        files.insert("tokenizer.json".to_owned(), sha256_hex(b""));
        std::fs::write(dir.path().join("model.onnx"), b"abc").expect("write");
        assert_eq!(
            verify_files(dir.path(), &files),
            Err(ModelError::FileMissing("tokenizer.json".to_owned()))
        );
        let mut runtime = BTreeMap::new();
        runtime.insert(RUNTIME_FILE.to_owned(), sha256_hex(b""));
        assert_eq!(
            verify_files(dir.path(), &runtime),
            Err(ModelError::RuntimeMissing(RUNTIME_FILE.to_owned()))
        );
    }
}
