//! ONNX Runtime, loaded from a verified DLL.
//!
//! `ort` keeps one runtime per process. This module loads it only after the
//! DLL's SHA-256 matched its manifest, and refuses a second, different DLL
//! in the same process instead of silently reusing the first one. Nothing
//! may create a session before [`load`] succeeded: `ort` would otherwise
//! look for `onnxruntime.dll` on its own (and panic when it is missing).

use std::path::Path;
use std::sync::Mutex;

use crate::ModelError;
use crate::manifest::{RUNTIME_FILE, RuntimeManifest, verify_files};

/// Session setting for every model: threads without work sleep. Spinning,
/// the default, takes cores from the other model and the rest of the Hub
/// and made nothing faster.
pub(crate) const NO_SPINNING: (&str, &str) = ("session.intra_op.allow_spinning", "0");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeInfo {
    pub version: String,
    pub sha256: String,
}

/// The runtime this process loaded, if any.
static LOADED: Mutex<Option<RuntimeInfo>> = Mutex::new(None);

/// The runtime loaded in this process.
pub fn loaded() -> Option<RuntimeInfo> {
    LOADED.lock().ok().and_then(|guard| guard.clone())
}

/// Verifies the runtime files in `dir` and loads the DLL into this process.
pub fn load(dir: &Path, manifest: &RuntimeManifest) -> Result<RuntimeInfo, ModelError> {
    manifest.check()?;
    verify_files(dir, &manifest.files)?;
    let info = RuntimeInfo {
        version: manifest.version.clone(),
        sha256: manifest.files[RUNTIME_FILE].clone(),
    };
    let mut loaded = LOADED
        .lock()
        .map_err(|_| ModelError::RuntimeFailed("runtime state poisoned".to_owned()))?;
    if let Some(current) = loaded.as_ref() {
        return if current.sha256 == info.sha256 {
            Ok(current.clone())
        } else {
            Err(ModelError::RuntimeFailed(format!(
                "ONNX Runtime {} is already loaded in this process; restart to use {}",
                current.version, info.version
            )))
        };
    }
    let path = dir.join(RUNTIME_FILE);
    let attempt = std::panic::catch_unwind(|| ort::init_from(&path).map(|_| ()));
    match attempt {
        Ok(Ok(())) => {
            *loaded = Some(info.clone());
            Ok(info)
        }
        Ok(Err(error)) => Err(ModelError::RuntimeFailed(error.to_string())),
        Err(_) => Err(ModelError::RuntimeFailed(
            "loading the runtime panicked".to_owned(),
        )),
    }
}
