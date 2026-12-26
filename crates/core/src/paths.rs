//! Logical document paths, checked the same way by the Hub, which stores
//! them, and by the uploader on a client machine (L11), which must know
//! before sending anything whether the Hub can name a file.

use unicode_normalization::UnicodeNormalization;

pub const MAX_PATH_BYTES: usize = 240;
pub const MAX_SEGMENT_CHARS: usize = 100;
pub const MAX_PATH_DEPTH: usize = 8;

/// Pilot limit per document (PLAN L03-T01).
pub const MAX_DOCUMENT_BYTES: usize = 512 * 1024;

pub const INVALID_PATH: &str = "invalid_path";
pub const PATH_OUTSIDE_PROJECT: &str = "path_outside_project";

/// Source code the Hub can cut by symbol (L11-T03): TypeScript and
/// JavaScript, with and without JSX.
pub const CODE_EXTENSIONS: &[&str] = &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];

/// Device names Windows reserves in every folder, with or without an
/// extension.
const RESERVED_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Checks a logical path such as `business/payment.md` and returns it in
/// NFC. Refuses anything that could name a place outside the project's own
/// space: absolute paths, drive letters, `..`, backslashes, device names.
pub fn logical_path(raw: &str) -> Result<String, &'static str> {
    let path: String = raw.nfc().collect();
    if path.is_empty() || path.len() > MAX_PATH_BYTES {
        return Err(INVALID_PATH);
    }
    if path.starts_with('/') || path.ends_with('/') || path.contains('\\') || path.contains(':') {
        return Err(PATH_OUTSIDE_PROJECT);
    }
    let segments: Vec<&str> = path.split('/').collect();
    if segments.len() > MAX_PATH_DEPTH {
        return Err(INVALID_PATH);
    }
    for segment in segments {
        if segment == "." || segment == ".." {
            return Err(PATH_OUTSIDE_PROJECT);
        }
        let chars = segment.chars().count();
        if chars == 0
            || chars > MAX_SEGMENT_CHARS
            || segment.starts_with([' ', '.'])
            || segment.ends_with([' ', '.'])
            || !segment.chars().all(allowed_char)
        {
            return Err(INVALID_PATH);
        }
        let stem = segment.split('.').next().unwrap_or_default();
        if RESERVED_NAMES.contains(&stem.to_ascii_lowercase().as_str()) {
            return Err(INVALID_PATH);
        }
    }
    Ok(path)
}

fn allowed_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c, '-' | '_' | '.' | ' ' | '(' | ')')
        // Combining marks that have no precomposed form after NFC.
        || unicode_normalization::char::is_combining_mark(c)
}

/// The lower-case extension of the last segment, if it has one.
pub fn extension(path: &str) -> Option<String> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let (_, extension) = name.rsplit_once('.')?;
    Some(extension.to_ascii_lowercase())
}

/// Whether the path names source code the Hub cuts by symbol.
pub fn is_code(path: &str) -> bool {
    extension(path).is_some_and(|ext| CODE_EXTENSIONS.contains(&ext.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logical_path_never_leaves_the_project() {
        for (raw, expected) in [
            ("business/payment.md", Ok("business/payment.md")),
            ("Quy định/đối soát.md", Ok("Quy định/đối soát.md")),
            ("../secret.md", Err(PATH_OUTSIDE_PROJECT)),
            ("a/../../b.md", Err(PATH_OUTSIDE_PROJECT)),
            ("/etc/passwd.md", Err(PATH_OUTSIDE_PROJECT)),
            ("C:/data/x.md", Err(PATH_OUTSIDE_PROJECT)),
            ("a\\b.md", Err(PATH_OUTSIDE_PROJECT)),
            ("a//b.md", Err(INVALID_PATH)),
            ("a/.hidden/b.md", Err(INVALID_PATH)),
            ("folder/NUL.txt", Err(INVALID_PATH)),
            ("a/b/c/d/e/f/g/h/i.md", Err(INVALID_PATH)),
            ("", Err(INVALID_PATH)),
        ] {
            assert_eq!(logical_path(raw).as_deref().map_err(|e| *e), expected);
        }
        let nfd: String = "đối soát.md".nfd().collect();
        assert_eq!(logical_path(&nfd).as_deref(), Ok("đối soát.md"));
    }

    #[test]
    fn code_is_told_by_the_extension_alone() {
        for path in ["src/a.ts", "a.TSX", "x/y.mjs", "a.d.ts"] {
            assert!(is_code(path), "{path}");
        }
        for path in ["a.md", "ts", "src.ts/readme", "a.tsx.md", "a.json"] {
            assert!(!is_code(path), "{path}");
        }
    }
}
