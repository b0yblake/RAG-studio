use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use rag_core::data_root::DataRoot;

use crate::StoreError;

/// Exclusive lock on `<data root>\hub.lock`, held for the whole life of the
/// Hub process. The operating system releases it when the process exits,
/// including after a crash, so a restart never sees a stale lock.
#[derive(Debug)]
pub struct DataRootLock {
    _file: File,
    data_root: PathBuf,
}

impl DataRootLock {
    pub fn acquire(root: &DataRoot) -> Result<Self, StoreError> {
        std::fs::create_dir_all(root.path())?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.lock_file())?;
        match file.try_lock() {
            Ok(()) => Ok(Self {
                _file: file,
                data_root: root.path().to_path_buf(),
            }),
            Err(TryLockError::WouldBlock) => Err(StoreError::DataRootLocked),
            Err(TryLockError::Error(error)) => Err(StoreError::Io(error)),
        }
    }

    pub fn data_root(&self) -> &Path {
        &self.data_root
    }
}
