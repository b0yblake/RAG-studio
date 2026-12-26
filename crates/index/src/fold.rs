//! Search keys: accent-free words and literal technical codes.
//!
//! Folding makes `doi soat noi bo` find `đối soát nội bộ` whatever the
//! Unicode form (NFC or NFD) of either side: decompose, drop combining
//! marks, map `đ`/`Đ` to `d` (it has no decomposition, so removing
//! diacritics alone misses it) and lower-case. Quotes always come from the
//! original text; folded words only serve to find it.
//!
//! Codes such as `PAY-409`, `PAY.409` or `Idempotency-Key` are kept exactly
//! as written, as one token each, so `PAY-409` never matches `PAY-4090` or
//! `PAY.409` on the code column.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Longest code kept as a literal key; longer runs are ordinary words.
pub const MAX_CODE_CHARS: usize = 64;

/// Accent-free, lower-case form of `text` (same length in characters is
/// not guaranteed).
pub fn fold(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .map(|c| match c {
            'đ' | 'Đ' => 'd',
            other => other,
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// `text` with accents composed (NFC): one spelling for text that reads the
/// same, whatever the keyboard or file it came from.
pub fn composed(text: &str) -> String {
    text.nfc().collect()
}

/// Folded words: maximal runs of letters and digits.
pub fn words(text: &str) -> Vec<String> {
    fold(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

fn code_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || is_separator(c)
}

fn is_separator(c: char) -> bool {
    matches!(c, '-' | '_' | '.' | ':' | '/')
}

/// Literal codes in `text`, in order, as written: ASCII runs of letters,
/// digits and `- _ . : /` that either join alphanumerics with a separator
/// (`PAY-409`, `Idempotency-Key`, `22:00`) or mix letters and digits
/// (`ALPHA731`). Leading and trailing separators are not part of a code.
pub fn codes(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut run = String::new();
    let mut flush = |run: &mut String| {
        let code = run.trim_matches(is_separator);
        if is_code(code) {
            found.push(code.to_owned());
        }
        run.clear();
    };
    for c in text.chars() {
        if code_char(c) {
            run.push(c);
        } else {
            flush(&mut run);
            // A run glued to a non-ASCII letter (e.g. `PAYđ`) is a word, not a code.
            if c.is_alphanumeric() {
                run.push('\u{0}');
            }
        }
    }
    flush(&mut run);
    found
}

fn is_code(code: &str) -> bool {
    let chars = code.chars().count();
    if !(2..=MAX_CODE_CHARS).contains(&chars) || code.contains('\u{0}') {
        return false;
    }
    let has_letter = code.chars().any(|c| c.is_ascii_alphabetic());
    let has_digit = code.chars().any(|c| c.is_ascii_digit());
    let joined = code.as_bytes().windows(3).any(|w| {
        w[0].is_ascii_alphanumeric()
            && is_separator(char::from(w[1]))
            && w[2].is_ascii_alphanumeric()
    });
    joined || (has_letter && has_digit)
}

/// Whether a code token ([`code_token`]) names one item, like `PAY-409`:
/// letters and digits both. Times (`22:00`), amounts (`300.000`) and
/// joined words (`Idempotency-Key`) are codes to search for, but another
/// one of them does not make a text be about something else.
pub fn names_item(token: &str) -> bool {
    let bytes: Vec<u8> = token
        .get(1..)
        .unwrap_or_default()
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    bytes.iter().any(u8::is_ascii_alphabetic) && bytes.iter().any(u8::is_ascii_digit)
}

/// The single FTS token that stands for a code: `k` and the hex of its
/// exact bytes, so the tokenizer can neither split nor fold it.
pub fn code_token(code: &str) -> String {
    use std::fmt::Write;
    let mut token = String::with_capacity(1 + code.len() * 2);
    token.push('k');
    for byte in code.bytes() {
        let _ = write!(token, "{byte:02x}");
    }
    token
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folding_ignores_accents_d_bar_case_and_unicode_form() {
        let nfc = "Đối soát nội bộ";
        let nfd: String = nfc.nfd().collect();
        assert_ne!(nfc, nfd);
        assert_eq!(fold(nfc), "doi soat noi bo");
        assert_eq!(fold(&nfd), "doi soat noi bo");
        assert_eq!(words("ĐỐI SOÁT, nội-bộ!"), ["doi", "soat", "noi", "bo"]);
        assert_eq!(words("đường dẫn"), words("duong dan"));
    }

    #[test]
    fn codes_keep_punctuation_suffixes_and_case() {
        assert_eq!(
            codes("Lỗi PAY-409, khác PAY-4090 và PAY.409; xem Idempotency-Key."),
            ["PAY-409", "PAY-4090", "PAY.409", "Idempotency-Key"]
        );
        assert_eq!(codes("ALPHA731 lúc 22:00"), ["ALPHA731", "22:00"]);
        // Plain words and numbers are not codes; neither is a run glued to
        // a Vietnamese letter.
        assert!(codes("Đối soát 24 giờ, thêm số 409").is_empty());
        assert!(codes("x PAYđ-409").is_empty());
        let tokens: Vec<String> = ["PAY-409", "PAY-4090", "PAY.409", "pay-409"]
            .iter()
            .map(|c| code_token(c))
            .collect();
        for (i, a) in tokens.iter().enumerate() {
            for b in &tokens[i + 1..] {
                assert_ne!(a, b);
            }
            assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
        }
    }

    #[test]
    fn only_letters_with_digits_name_an_item() {
        for code in ["PAY-409", "VC-17B", "ALPHA731"] {
            assert!(names_item(&code_token(code)), "{code}");
        }
        for code in ["22:00", "300.000", "25/12/2026", "Idempotency-Key"] {
            assert!(!names_item(&code_token(code)), "{code}");
        }
        assert!(!names_item(""));
    }
}
