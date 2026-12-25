//! Model errors with stable codes (shown to the operator, logged, returned
//! by the admin API). None of them carries document text.

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ModelError {
    #[error("manifest is not valid: {0}")]
    ManifestInvalid(String),
    #[error("license {0} is not on the approved list")]
    LicenseNotApproved(String),
    #[error("file missing: {0}")]
    FileMissing(String),
    #[error("SHA-256 of {file} does not match the manifest")]
    HashMismatch { file: String },
    #[error("ONNX Runtime not found: {0}")]
    RuntimeMissing(String),
    #[error("ONNX Runtime cannot be used: {0}")]
    RuntimeFailed(String),
    #[error("model cannot be loaded: {0}")]
    LoadFailed(String),
    #[error("model returned {got} dimensions, the manifest says {expected}")]
    DimensionMismatch { expected: usize, got: usize },
    #[error("model returned an invalid vector: {0}")]
    InvalidVector(&'static str),
    #[error("probe failed: {0}")]
    ProbeFailed(&'static str),
    #[error("inference failed: {0}")]
    Inference(String),
    #[error("model {0} not found")]
    NotFound(String),
    #[error("model {id} is {state}; {action} is not allowed")]
    WrongState {
        id: String,
        state: String,
        action: &'static str,
    },
    #[error("i/o: {0}")]
    Io(String),
    #[error("store: {0}")]
    Store(String),
}

impl ModelError {
    /// Stable machine code.
    pub fn code(&self) -> &'static str {
        match self {
            Self::ManifestInvalid(_) => "manifest_invalid",
            Self::LicenseNotApproved(_) => "license_not_approved",
            Self::FileMissing(_) => "file_missing",
            Self::HashMismatch { .. } => "hash_mismatch",
            Self::RuntimeMissing(_) => "runtime_missing",
            Self::RuntimeFailed(_) => "runtime_failed",
            Self::LoadFailed(_) => "model_load_failed",
            Self::DimensionMismatch { .. } => "dimension_mismatch",
            Self::InvalidVector(_) => "invalid_vector",
            Self::ProbeFailed(_) => "probe_failed",
            Self::Inference(_) => "inference_failed",
            Self::NotFound(_) => "model_not_found",
            Self::WrongState { .. } => "model_wrong_state",
            Self::Io(_) => "io",
            Self::Store(_) => "store",
        }
    }
}

impl From<rag_store::rusqlite::Error> for ModelError {
    fn from(error: rag_store::rusqlite::Error) -> Self {
        Self::Store(error.to_string())
    }
}

impl From<std::io::Error> for ModelError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}
