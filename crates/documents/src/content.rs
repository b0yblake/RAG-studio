//! What may be stored as a document (L03-T01): Markdown or plain text in
//! UTF-8, at most 512 KiB, under a safe logical path, without executable
//! HTML or private key material.
//!
//! The text itself is stored exactly as given (no trimming, no newline or
//! Unicode rewriting) so citations can always be checked against it. Only
//! the logical path is normalised (NFC).

use rag_core::paths;

use crate::{DocError, sha256_hex};

pub use rag_core::paths::{MAX_DOCUMENT_BYTES, MAX_PATH_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaType {
    Markdown,
    Text,
}

impl MediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Markdown => "text/markdown",
            Self::Text => "text/plain",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "text/markdown" => Some(Self::Markdown),
            "text/plain" => Some(Self::Text),
            _ => None,
        }
    }

    fn from_file_name(name: &str) -> Option<Self> {
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "md" | "markdown" => Some(Self::Markdown),
            "txt" => Some(Self::Text),
            _ => None,
        }
    }
}

/// What a caller may name. Source code (L11) enters only through the sync
/// endpoint, from a folder its Editor chose; the Web creates Markdown and
/// plain text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accept {
    Documents,
    DocumentsAndCode,
}

/// Checks a logical path such as `business/payment.md`
/// ([`paths::logical_path`]) and returns it in NFC with the media type its
/// extension implies. Code is stored as plain text; its language is the
/// extension, never a second field that could disagree with the path.
pub fn normalize_path(
    raw: &str,
    declared: Option<&str>,
    accept: Accept,
) -> Result<(String, MediaType), DocError> {
    let path = paths::logical_path(raw).map_err(DocError::Invalid)?;
    let name = path.rsplit('/').next().unwrap_or_default();
    let media = MediaType::from_file_name(name)
        .or_else(|| {
            (accept == Accept::DocumentsAndCode && paths::is_code(name)).then_some(MediaType::Text)
        })
        .ok_or(DocError::UnsupportedMediaType("unsupported_file_type"))?;
    if let Some(declared) = declared {
        match MediaType::parse(declared) {
            Some(declared) if declared == media => {}
            Some(_) => return Err(DocError::UnsupportedMediaType("media_type_mismatch")),
            None => return Err(DocError::UnsupportedMediaType("unsupported_media_type")),
        }
    }
    Ok((path, media))
}

/// Checks content before it is stored at `path`. Returns the SHA-256
/// (lowercase hex) of its UTF-8 bytes; `expected_sha256`, when the client
/// sent one, must match it.
///
/// Source code is spared the HTML check: JSX is written with the very tags
/// it looks for. Code is never rendered, only shown and quoted as text.
pub fn check_content(
    path: &str,
    text: &str,
    expected_sha256: Option<&str>,
) -> Result<String, DocError> {
    if text.len() > MAX_DOCUMENT_BYTES {
        return Err(DocError::TooLarge);
    }
    // The position is not reported: it could echo content back.
    if text
        .char_indices()
        .any(|(at, c)| forbidden_char(c) || (c == '\u{FEFF}' && at > 0))
    {
        return Err(DocError::Invalid("invalid_characters"));
    }
    if has_private_key(text) {
        return Err(DocError::Unsafe("private_key_detected"));
    }
    if !paths::is_code(path) && has_executable_html(text) {
        return Err(DocError::Unsafe("executable_html"));
    }
    let hash = sha256_hex(text.as_bytes());
    if let Some(expected) = expected_sha256
        && !expected.eq_ignore_ascii_case(&hash)
    {
        return Err(DocError::Invalid("sha256_mismatch"));
    }
    Ok(hash)
}

/// Control characters other than tab and line breaks, a byte-order mark
/// past the start, and bidirectional overrides that can make text read
/// differently from how it is stored.
fn forbidden_char(c: char) -> bool {
    (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
        || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// PEM, OpenSSH, PGP and PuTTY private keys, even fake ones: a document
/// store is not a place for key material.
fn has_private_key(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim();
        (line.starts_with("-----BEGIN ")
            && (line.contains("PRIVATE KEY") || line.contains("PRIVATE KEY BLOCK")))
            || line.starts_with("PuTTY-User-Key-File-")
    })
}

/// Tags that run code, load other documents or change how the page is
/// interpreted.
const ACTIVE_TAGS: &[&str] = &[
    "script", "iframe", "frame", "frameset", "object", "embed", "applet", "form", "base", "meta",
    "link", "style", "svg", "math", "html", "body", "head", "template",
];

/// Executable HTML inside Markdown or text: active tags, event handler
/// attributes and script URLs. Plain tags such as `<br>` or `<details>`
/// stay allowed. The check is deliberately strict: a code sample that
/// shows `<script>` has to be written as `&lt;script>`.
fn has_executable_html(text: &str) -> bool {
    let lower = text.to_lowercase();
    // Script URLs, also with whitespace or control characters spliced in.
    let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
    if ["javascript:", "vbscript:", "data:text/html", "<!doctype"]
        .iter()
        .any(|pattern| compact.contains(pattern))
    {
        return true;
    }
    let bytes = lower.as_bytes();
    let mut at = 0;
    while let Some(offset) = lower[at..].find('<') {
        let start = at + offset + 1;
        at = start;
        let rest = &lower[start..];
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if name.is_empty() || !name.as_bytes()[0].is_ascii_alphabetic() {
            continue;
        }
        if ACTIVE_TAGS.contains(&name.as_str()) {
            return true;
        }
        // Attributes up to the end of the tag.
        let end = lower[start..].find('>').map_or(bytes.len(), |e| start + e);
        if has_event_handler(&lower[start..end]) {
            return true;
        }
    }
    false
}

/// `on<letters>=` after whitespace or `/` inside a tag.
fn has_event_handler(tag: &str) -> bool {
    let chars: Vec<char> = tag.chars().collect();
    let mut i = 1;
    while i + 2 < chars.len() {
        if (chars[i - 1].is_whitespace() || chars[i - 1] == '/')
            && chars[i] == 'o'
            && chars[i + 1] == 'n'
        {
            let mut j = i + 2;
            let letters_start = j;
            while j < chars.len() && chars[j].is_ascii_alphabetic() {
                j += 1;
            }
            if j > letters_start {
                while j < chars.len() && chars[j].is_whitespace() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == '=' {
                    return true;
                }
            }
        }
        i += 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use unicode_normalization::UnicodeNormalization;

    use super::*;

    /// As the Web may name a document.
    fn normalize_path(raw: &str, declared: Option<&str>) -> Result<(String, MediaType), DocError> {
        super::normalize_path(raw, declared, Accept::Documents)
    }

    fn check_content(text: &str, sha256: Option<&str>) -> Result<String, DocError> {
        super::check_content("a.md", text, sha256)
    }

    #[test]
    fn code_enters_through_sync_only_and_is_plain_text() {
        for path in ["code/app/src/a.ts", "code/app/B.tsx", "x.mjs"] {
            assert_eq!(
                normalize_path(path, None),
                Err(DocError::UnsupportedMediaType("unsupported_file_type"))
            );
            assert_eq!(
                super::normalize_path(path, None, Accept::DocumentsAndCode).map(|(_, m)| m),
                Ok(MediaType::Text)
            );
        }
        for path in ["a.html", "a.json", "a.env", "a.svg"] {
            assert!(super::normalize_path(path, None, Accept::DocumentsAndCode).is_err());
        }
        let jsx = "export const F = () => <form onSubmit={go}><style>{css}</style></form>;\n";
        assert!(super::check_content("src/F.tsx", jsx, None).is_ok());
        assert_eq!(
            super::check_content("src/F.md", jsx, None),
            Err(DocError::Unsafe("executable_html"))
        );
        // Everything else still applies to code.
        assert_eq!(
            super::check_content(
                "src/k.ts",
                "const k = `\n-----BEGIN PRIVATE KEY-----`",
                None
            ),
            Err(DocError::Unsafe("private_key_detected"))
        );
    }

    #[test]
    fn logical_paths_stay_inside_the_project() {
        let ok = |raw: &str| normalize_path(raw, None).map(|(path, _)| path);
        assert_eq!(
            ok("business/payment.md").as_deref(),
            Ok("business/payment.md")
        );
        assert_eq!(
            ok("Quy định/đối soát.md").as_deref(),
            Ok("Quy định/đối soát.md")
        );
        // NFD input is stored as NFC.
        let nfd: String = "đối soát.md".nfd().collect();
        assert_eq!(ok(&nfd).as_deref(), Ok("đối soát.md"));
        for bad in [
            "../secret.md",
            "a/../../b.md",
            "/etc/passwd.md",
            "C:/data/x.md",
            "a\\b.md",
            "./a.md",
            "a//b.md",
            "a/.hidden/b.md",
            "con.md",
            "folder/NUL.txt",
            "a/b/c/d/e/f/g/h/i.md",
            " lead.md",
            "trail.md ",
            "x\u{0}.md",
            "",
        ] {
            assert!(
                matches!(ok(bad), Err(DocError::Invalid(_))),
                "{bad:?} must be refused"
            );
        }
    }

    #[test]
    fn only_markdown_and_text_with_a_matching_media_type() {
        assert_eq!(
            normalize_path("a.md", Some("text/markdown")).map(|(_, m)| m),
            Ok(MediaType::Markdown)
        );
        assert_eq!(
            normalize_path("a.TXT", None).map(|(_, m)| m),
            Ok(MediaType::Text)
        );
        assert_eq!(
            normalize_path("a.md", Some("text/plain")),
            Err(DocError::UnsupportedMediaType("media_type_mismatch"))
        );
        assert_eq!(
            normalize_path("a.md", Some("text/html")),
            Err(DocError::UnsupportedMediaType("unsupported_media_type"))
        );
        for name in ["a.html", "a.pdf", "a.exe", "a", "a.md.exe"] {
            assert!(
                matches!(
                    normalize_path(name, None),
                    Err(DocError::UnsupportedMediaType(_))
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn content_is_checked_but_never_rewritten() {
        let text = "# Thanh toán\r\n\r\nDòng 3\r\nThời hạn 24 giờ <br> <details>x</details>\r\n";
        assert_eq!(check_content(text, None), Ok(sha256_hex(text.as_bytes())));
        let hash = sha256_hex(text.as_bytes());
        assert!(check_content(text, Some(&hash.to_uppercase())).is_ok());
        assert_eq!(
            check_content(text, Some(&"0".repeat(64))),
            Err(DocError::Invalid("sha256_mismatch"))
        );
        assert_eq!(
            check_content(&"a".repeat(MAX_DOCUMENT_BYTES + 1), None),
            Err(DocError::TooLarge)
        );
        assert!(check_content(&"a".repeat(MAX_DOCUMENT_BYTES), None).is_ok());
        assert!(check_content("\u{FEFF}# BOM only at the start", None).is_ok());
        for bad in [
            "nul\u{0}",
            "bell\u{7}",
            "esc\u{1b}[31m",
            "bidi\u{202E}txt",
            "\u{2066}x",
            "x\u{FEFF}y",
        ] {
            assert_eq!(
                check_content(bad, None),
                Err(DocError::Invalid("invalid_characters"))
            );
        }
    }

    #[test]
    fn executable_html_is_refused() {
        for bad in [
            "<script>alert(1)</script>",
            "x <SCRIPT src=x>",
            "<iframe src=//x>",
            "<img src=x onerror=alert(1)>",
            "<a href=\"#\" onclick = \"x()\">a</a>",
            "<svg><circle/></svg>",
            "[link](javascript:alert(1))",
            "[link](java\tscript:alert(1))",
            "<a href='data:text/html;base64,xx'>",
            "<!DOCTYPE html><p>",
            "</style>",
            "<meta http-equiv=refresh content=0>",
        ] {
            assert_eq!(
                check_content(bad, None),
                Err(DocError::Unsafe("executable_html")),
                "{bad}"
            );
        }
        for fine in [
            "a < b and b > c",
            "<br> <b>bold</b> <details><summary>x</summary></details>",
            "Người dùng online=5, on=1",
            "Mã PAY-409 <kbd>Ctrl</kbd>",
        ] {
            assert!(check_content(fine, None).is_ok(), "{fine}");
        }
    }

    #[test]
    fn private_keys_are_refused_even_when_fake() {
        for key in [
            "-----BEGIN PRIVATE KEY-----\nMIIBFAKE\n-----END PRIVATE KEY-----",
            "x\n  -----BEGIN RSA PRIVATE KEY-----\nAAAA",
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "-----BEGIN PGP PRIVATE KEY BLOCK-----",
            "-----BEGIN ENCRYPTED PRIVATE KEY-----",
            "PuTTY-User-Key-File-3: ssh-ed25519",
        ] {
            assert_eq!(
                check_content(key, None),
                Err(DocError::Unsafe("private_key_detected")),
                "{key}"
            );
        }
        assert!(check_content("-----BEGIN PUBLIC KEY-----\nAAAA", None).is_ok());
    }
}
