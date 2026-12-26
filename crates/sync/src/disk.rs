//! Reading a file of a chosen folder without being led out of it.
//!
//! A name found while listing may be something else by the time it is
//! opened: a link put in its place, or a folder above it turned into a
//! junction. So the file is opened without following a link, every check
//! is made on that one handle (not a link, one name only, its real path is
//! where it was listed, its size), and the text is read from the same
//! handle.

use std::path::{Path, PathBuf};

use crate::rules::Reason;

/// Why a listed file gave no text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoText {
    /// It is not there any more.
    Gone,
    LeftOut(Reason),
}

/// The real path of a folder, as Windows names it (`\\?\C:\...`).
pub fn real_folder(dir: &Path) -> Result<PathBuf, String> {
    let full = std::fs::canonicalize(dir)
        .map_err(|error| format!("cannot open the folder {}: {error}", dir.display()))?;
    if !full.is_dir() {
        return Err(format!("{} is not a folder", dir.display()));
    }
    Ok(full)
}

/// A real path the way people write it, without the `\\?\` prefix.
pub fn shown(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        text.strip_prefix(r"\\?\").unwrap_or(&text).to_owned()
    }
}

/// `root` and a relative path with `/` separators.
pub fn join(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    path.extend(rel.split('/').filter(|part| !part.is_empty()));
    path
}

/// Reads the text of `rel` under `root` (a [`real_folder`]), at most
/// `limit` bytes.
pub fn read_text(root: &Path, rel: &str, limit: usize) -> Result<String, NoText> {
    let bytes = imp::read(root, &join(root, rel), limit)?;
    String::from_utf8(bytes).map_err(|_| NoText::LeftOut(Reason::NotText))
}

/// Whether an entry listed in a folder is a link of any kind, and whether
/// Windows hides it.
pub fn entry_flags(meta: &std::fs::Metadata) -> (bool, bool) {
    imp::flags(meta)
}

#[cfg(windows)]
mod imp {
    use std::fs::{File, Metadata, OpenOptions};
    use std::io::{ErrorKind, Read};
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SYSTEM, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
        GetFinalPathNameByHandleW,
    };

    use super::NoText;
    use crate::rules::Reason;

    pub fn flags(meta: &Metadata) -> (bool, bool) {
        let attributes = meta.file_attributes();
        (
            attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 || meta.file_type().is_symlink(),
            attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0,
        )
    }

    pub fn read(root: &Path, path: &Path, limit: usize) -> Result<Vec<u8>, NoText> {
        // An editor that is saving must not be disturbed: every share mode.
        let mut file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|error| match error.kind() {
                ErrorKind::NotFound | ErrorKind::NotADirectory => NoText::Gone,
                _ => NoText::LeftOut(Reason::Unreadable),
            })?;
        let info = information(&file).ok_or(NoText::LeftOut(Reason::Unreadable))?;
        let attributes = info.dwFileAttributes;
        if attributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0 {
            return Err(NoText::LeftOut(Reason::Link));
        }
        // The path Windows gives the open file: a junction above it shows.
        let real = final_path(&file).ok_or(NoText::LeftOut(Reason::Unreadable))?;
        if !path.starts_with(root) || !same_path(&real, &path.to_string_lossy()) {
            return Err(NoText::LeftOut(Reason::Link));
        }
        if info.nNumberOfLinks != 1 {
            return Err(NoText::LeftOut(Reason::HardLink));
        }
        if attributes & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
            return Err(NoText::LeftOut(Reason::Hidden));
        }
        let size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
        if size > limit as u64 {
            return Err(NoText::LeftOut(Reason::TooLarge));
        }
        // It may grow while it is read: never more than one byte too many.
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        (&mut file)
            .take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| NoText::LeftOut(Reason::Unreadable))?;
        if bytes.len() > limit {
            return Err(NoText::LeftOut(Reason::TooLarge));
        }
        Ok(bytes)
    }

    fn information(file: &File) -> Option<BY_HANDLE_FILE_INFORMATION> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the handle is open for the lifetime of `file`; `info` is
        // a plain structure the call fills in.
        let ok = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) };
        (ok != 0).then_some(info)
    }

    fn final_path(file: &File) -> Option<String> {
        let mut buffer = vec![0u16; 1024];
        loop {
            let size = u32::try_from(buffer.len()).ok()?;
            // SAFETY: the handle is open for the lifetime of `file`; the
            // buffer holds `size` UTF-16 units and outlives the call.
            let written = unsafe {
                GetFinalPathNameByHandleW(file.as_raw_handle(), buffer.as_mut_ptr(), size, 0)
            };
            let written = usize::try_from(written).ok()?;
            if written == 0 {
                return None;
            }
            if written < buffer.len() {
                return Some(String::from_utf16_lossy(&buffer[..written]));
            }
            buffer.resize(written + 1, 0);
        }
    }

    fn same_path(real: &str, listed: &str) -> bool {
        real == listed || real.to_lowercase() == listed.to_lowercase()
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::Path;

    use super::NoText;
    use crate::rules::Reason;

    pub fn flags(meta: &std::fs::Metadata) -> (bool, bool) {
        (meta.file_type().is_symlink(), false)
    }

    /// The checks above are written for Windows only.
    pub fn read(_root: &Path, _path: &Path, _limit: usize) -> Result<Vec<u8>, NoText> {
        Err(NoText::LeftOut(Reason::Unreadable))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn lab() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tmp");
        let root = dir.path().join("root");
        std::fs::create_dir_all(root.join("docs")).expect("mkdir");
        let root = real_folder(&root).expect("root");
        (dir, root)
    }

    #[test]
    fn a_plain_file_is_read_even_while_an_editor_holds_it() {
        let (_dir, root) = lab();
        let path = root.join("docs").join("Đối soát.md");
        std::fs::write(&path, "# Đối soát\r\n").expect("write");
        let _editor = std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .expect("open");
        assert_eq!(
            read_text(&root, "docs/Đối soát.md", 100).as_deref(),
            Ok("# Đối soát\r\n")
        );
        assert_eq!(
            read_text(&root, "docs/Đối soát.md", 5),
            Err(NoText::LeftOut(Reason::TooLarge))
        );
        assert_eq!(read_text(&root, "docs/none.md", 100), Err(NoText::Gone));
        assert_eq!(read_text(&root, "none/none.md", 100), Err(NoText::Gone));
        std::fs::write(root.join("docs/latin1.md"), [0x41, 0xE9]).expect("write");
        assert_eq!(
            read_text(&root, "docs/latin1.md", 100),
            Err(NoText::LeftOut(Reason::NotText))
        );
    }

    #[test]
    fn links_out_of_the_folder_are_never_read() {
        let (dir, root) = lab();
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(&outside).expect("mkdir");
        std::fs::write(outside.join("secret.md"), "MARKER-OUTSIDE").expect("write");

        // A second name of a file elsewhere on the disk.
        std::fs::hard_link(outside.join("secret.md"), root.join("docs/hard.md")).expect("hard");
        assert_eq!(
            read_text(&root, "docs/hard.md", 100),
            Err(NoText::LeftOut(Reason::HardLink))
        );

        // A junction needs no special right on Windows.
        let junction = root.join("docs").join("linked");
        let made = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(shown(&junction))
            .arg(&outside)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("mklink");
        assert!(made.success());
        assert!(junction.join("secret.md").is_file(), "the junction works");
        assert_eq!(
            read_text(&root, "docs/linked/secret.md", 100),
            Err(NoText::LeftOut(Reason::Link))
        );
        let (link, _) = entry_flags(&std::fs::symlink_metadata(&junction).expect("meta"));
        assert!(link);

        // A symbolic link needs a right this account may not have.
        let symlink = root.join("docs").join("sym.md");
        if std::os::windows::fs::symlink_file(outside.join("secret.md"), &symlink).is_ok() {
            assert_eq!(
                read_text(&root, "docs/sym.md", 100),
                Err(NoText::LeftOut(Reason::Link))
            );
        }
    }

    #[test]
    fn a_way_up_is_not_a_way_out() {
        let (dir, root) = lab();
        std::fs::write(dir.path().join("up.md"), "MARKER-UP").expect("write");
        assert!(read_text(&root, "../up.md", 100).is_err());
        assert!(read_text(&root, "docs/../../up.md", 100).is_err());
    }
}
