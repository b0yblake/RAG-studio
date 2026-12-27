//! Data root validation.
//!
//! Only the Hub opens the database, and only on a local fixed drive of the
//! Hub machine (PLAN 3.2). UNC shares, mapped network drives, removable
//! media, device paths and synchronised folders such as OneDrive are
//! refused before any file is created.

use std::path::{Component, Path, PathBuf, Prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveKind {
    Fixed,
    Remote,
    Removable,
    Optical,
    RamDisk,
    Missing,
    Unknown,
}

/// Reports the kind of the drive that holds `drive_root` (for example `C:\`).
pub trait DriveProbe {
    fn drive_kind(&self, drive_root: &Path) -> DriveKind;
}

/// Asks Windows through `GetDriveTypeW`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemDriveProbe;

impl DriveProbe for SystemDriveProbe {
    #[cfg(windows)]
    fn drive_kind(&self, drive_root: &Path) -> DriveKind {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;

        let wide: Vec<u16> = drive_root
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call.
        let kind = unsafe { GetDriveTypeW(wide.as_ptr()) };
        // Values documented for GetDriveTypeW.
        match kind {
            1 => DriveKind::Missing,
            2 => DriveKind::Removable,
            3 => DriveKind::Fixed,
            4 => DriveKind::Remote,
            5 => DriveKind::Optical,
            6 => DriveKind::RamDisk,
            _ => DriveKind::Unknown,
        }
    }

    #[cfg(not(windows))]
    fn drive_kind(&self, _drive_root: &Path) -> DriveKind {
        DriveKind::Unknown
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DataRootError {
    #[error(
        "data root must be an absolute path on a local drive, such as C:\\ProgramData\\RAGStudio\\Hub"
    )]
    NotAbsolute,
    #[error("data root must not contain '..'")]
    ParentComponent,
    #[error("data root on a network share (UNC path) is not allowed")]
    NetworkShare,
    #[error("data root uses a device path, which is not allowed")]
    DevicePath,
    #[error("data root must be on a local fixed drive; this drive is {0:?}")]
    NotLocalFixed(DriveKind),
    #[error("data root must not be inside a synchronised folder such as OneDrive")]
    SyncedFolder,
    #[error("cannot resolve data root: {0}")]
    Resolve(String),
}

/// A validated data root. Layout:
///
/// ```text
/// <root>\hub.lock          exclusive lock held by the one Hub process
/// <root>\db\hub.sqlite3    SQLite database (WAL)
/// <root>\logs\             service logs
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataRoot {
    path: PathBuf,
}

impl DataRoot {
    pub fn validate(
        path: &Path,
        probe: &dyn DriveProbe,
        synced_roots: &[PathBuf],
    ) -> Result<Self, DataRootError> {
        check_path(path, probe, synced_roots)?;
        // A junction or symlink could point somewhere else: check the real
        // location of the deepest part of the path that already exists.
        if let Some(existing) = path.ancestors().find(|p| p.exists()) {
            let real = std::fs::canonicalize(existing)
                .map_err(|e| DataRootError::Resolve(e.kind().to_string()))?;
            check_path(&real, probe, synced_roots)?;
        }
        Ok(Self {
            path: path.to_path_buf(),
        })
    }

    /// Validates against the real drive table and the OneDrive folders of
    /// the current account.
    pub fn validate_system(path: &Path) -> Result<Self, DataRootError> {
        Self::validate(path, &SystemDriveProbe, &synced_roots_from_env())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn lock_file(&self) -> PathBuf {
        self.path.join("hub.lock")
    }

    pub fn db_dir(&self) -> PathBuf {
        self.path.join("db")
    }

    pub fn db_file(&self) -> PathBuf {
        self.db_dir().join("hub.sqlite3")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.path.join("logs")
    }

    /// Verified embedding models and their ONNX Runtime, one folder per
    /// model id. Created on first import, not by `prepare`.
    pub fn models_dir(&self) -> PathBuf {
        self.path.join("models")
    }
}

/// Bytes this account may still write on the drive that holds `path`.
#[cfg(windows)]
pub fn free_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut free = 0u64;
    // SAFETY: `wide` is a NUL-terminated UTF-16 string and `free` a valid
    // u64; both outlive the call, and the other two outputs may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(free)
}

#[cfg(not(windows))]
pub fn free_bytes(_path: &Path) -> std::io::Result<u64> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// OneDrive folders of the current account, from the environment.
pub fn synced_roots_from_env() -> Vec<PathBuf> {
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .iter()
        .filter_map(std::env::var_os)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .collect()
}

fn check_path(
    path: &Path,
    probe: &dyn DriveProbe,
    synced_roots: &[PathBuf],
) -> Result<(), DataRootError> {
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(DataRootError::ParentComponent);
    }

    let mut components = path.components();
    let drive_root = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                PathBuf::from(format!("{}:\\", char::from(letter).to_ascii_uppercase()))
            }
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => return Err(DataRootError::NetworkShare),
            Prefix::DeviceNS(_) | Prefix::Verbatim(_) => return Err(DataRootError::DevicePath),
        },
        _ => return Err(DataRootError::NotAbsolute),
    };
    // "C:data" is relative to the current directory of drive C.
    if !matches!(components.next(), Some(Component::RootDir)) {
        return Err(DataRootError::NotAbsolute);
    }

    match probe.drive_kind(&drive_root) {
        DriveKind::Fixed => {}
        other => return Err(DataRootError::NotLocalFixed(other)),
    }

    if synced_roots.iter().any(|root| is_within(path, root)) {
        return Err(DataRootError::SyncedFolder);
    }
    Ok(())
}

/// Case-insensitive, component-wise "path is root or below root".
fn is_within(path: &Path, root: &Path) -> bool {
    let root = normalized_parts(root);
    if root.is_empty() {
        return false;
    }
    let path = normalized_parts(path);
    path.len() >= root.len() && path[..root.len()] == root[..]
}

fn normalized_parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Prefix(prefix) => Some(match prefix.kind() {
                Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                    format!("{}:", char::from(letter).to_ascii_lowercase())
                }
                _ => prefix.as_os_str().to_string_lossy().to_lowercase(),
            }),
            Component::Normal(part) => Some(part.to_string_lossy().to_lowercase()),
            Component::RootDir | Component::CurDir | Component::ParentDir => None,
        })
        .collect()
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    struct FakeProbe(DriveKind);

    impl DriveProbe for FakeProbe {
        fn drive_kind(&self, _drive_root: &Path) -> DriveKind {
            self.0
        }
    }

    fn check(path: &str, kind: DriveKind, synced: &[&str]) -> Result<DataRoot, DataRootError> {
        let synced: Vec<PathBuf> = synced.iter().map(PathBuf::from).collect();
        DataRoot::validate(Path::new(path), &FakeProbe(kind), &synced)
    }

    #[test]
    fn local_fixed_drive_is_accepted() {
        let root = check(
            r"C:\ProgramData\RAGStudio\Hub-test-does-not-exist",
            DriveKind::Fixed,
            &[],
        )
        .expect("local path");
        assert!(root.db_file().ends_with(r"db\hub.sqlite3"));
        assert!(root.lock_file().ends_with("hub.lock"));
    }

    #[test]
    fn relative_and_drive_relative_paths_are_rejected() {
        for path in ["data", r".\data", "C:data"] {
            assert_eq!(
                check(path, DriveKind::Fixed, &[]),
                Err(DataRootError::NotAbsolute),
                "{path}"
            );
        }
    }

    #[test]
    fn unc_paths_are_rejected() {
        for path in [
            r"\\server\share\hub",
            r"\\?\UNC\server\share\hub",
            r"\\192.168.1.5\c$\hub",
        ] {
            assert_eq!(
                check(path, DriveKind::Fixed, &[]),
                Err(DataRootError::NetworkShare),
                "{path}"
            );
        }
    }

    #[test]
    fn device_paths_are_rejected() {
        for path in [r"\\.\C:\hub", r"\\?\Volume{0000}\hub"] {
            assert_eq!(
                check(path, DriveKind::Fixed, &[]),
                Err(DataRootError::DevicePath),
                "{path}"
            );
        }
    }

    #[test]
    fn mapped_network_and_removable_drives_are_rejected() {
        for kind in [
            DriveKind::Remote,
            DriveKind::Removable,
            DriveKind::Optical,
            DriveKind::RamDisk,
            DriveKind::Missing,
            DriveKind::Unknown,
        ] {
            assert_eq!(
                check(r"Z:\hub", kind, &[]),
                Err(DataRootError::NotLocalFixed(kind)),
                "{kind:?}"
            );
        }
    }

    #[test]
    fn parent_components_are_rejected() {
        assert_eq!(
            check(r"C:\ProgramData\..\Users\hub", DriveKind::Fixed, &[]),
            Err(DataRootError::ParentComponent)
        );
    }

    #[test]
    fn onedrive_folder_and_children_are_rejected_case_insensitively() {
        let synced = [r"C:\Users\lab\OneDrive"];
        for path in [
            r"C:\Users\lab\OneDrive",
            r"c:\users\LAB\onedrive\Hub",
            r"\\?\C:\Users\lab\OneDrive\x\y",
        ] {
            assert_eq!(
                check(path, DriveKind::Fixed, &synced),
                Err(DataRootError::SyncedFolder),
                "{path}"
            );
        }
        // A sibling whose name only starts with the same text is fine.
        assert!(
            check(
                r"C:\Users\lab\OneDriveBackup\hub",
                DriveKind::Fixed,
                &synced
            )
            .is_ok()
        );
    }

    #[test]
    fn real_temp_directory_on_this_machine_is_accepted() {
        let dir = std::env::temp_dir().join("rag-core-data-root-check");
        let root = DataRoot::validate(&dir, &SystemDriveProbe, &[]).expect("temp dir is local");
        assert_eq!(root.path(), dir.as_path());
    }

    #[test]
    fn system_probe_reports_fixed_for_the_temp_drive() {
        let temp = std::env::temp_dir();
        let Some(Component::Prefix(prefix)) = temp.components().next() else {
            panic!("temp dir has no drive prefix");
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            panic!("temp dir is not on a drive letter");
        };
        let drive = PathBuf::from(format!("{}:\\", char::from(letter)));
        assert_eq!(SystemDriveProbe.drive_kind(&drive), DriveKind::Fixed);
    }
}
