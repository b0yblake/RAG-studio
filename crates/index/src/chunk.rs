//! Structure-aware chunking with exact locators (K02).
//!
//! A Markdown document is split at ATX headings (`#` … `######`, outside
//! fenced code), then into blocks separated by blank lines; consecutive
//! blocks of one section are packed into chunks of at most
//! [`MAX_CHUNK_BYTES`]. Plain text has no headings. Heading lines are not
//! part of any chunk's `source_text`: they are reported separately as the
//! verified `heading` / `section_path`, and only added to `index_text` and
//! the heading search column, so a quote never mixes a title into a
//! sentence.
//!
//! Source code (L11-T03) is cut the same way, with the symbols
//! [`rag_parser`] finds in place of headings: a method's chunks hold that
//! method and nothing of its neighbours, under `Class > method`. Unlike a
//! heading, the declaration itself is part of the quoted text.
//!
//! Lines count from 1 and are the same for CRLF and LF files. Byte ranges
//! are half-open, over the LF form (`\r\n` and lone `\r` become `\n`) and
//! over the original bytes.

use rag_parser::Language;
use sha2::{Digest, Sha256};

use crate::fold::{code_token, codes, words};

/// Chunker identity: part of every chunk set key and input hash. Change it
/// whenever the output for the same input can change.
pub const CHUNKER: &str = "md-lines-v1";

/// The same for source code, by itself so that a change to one kind never
/// has the other indexed again.
pub const CODE_CHUNKER: &str = "code-symbols-v1";

/// The chunker for the document at `path`.
pub fn chunker(path: &str) -> &'static str {
    match Language::of(path) {
        Some(_) => CODE_CHUNKER,
        None => CHUNKER,
    }
}

/// Upper bound of one chunk's `source_text` in UTF-8 bytes.
pub const MAX_CHUNK_BYTES: usize = 1200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    pub ordinal: usize,
    pub line_start: usize,
    pub line_end: usize,
    /// Half-open byte range in the LF form of the document.
    pub byte_start: usize,
    pub byte_end: usize,
    /// Half-open byte range in the original bytes.
    pub orig_start: usize,
    pub orig_end: usize,
    /// Nearest heading above the chunk, verbatim (empty when none).
    pub heading: String,
    /// Headings from the top down to `heading`, joined by ` > `.
    pub section_path: String,
    /// Verbatim text (LF form); what a citation quotes.
    pub source_text: String,
    /// Path, section path and text: what search and embedding read.
    pub index_text: String,
    pub source_hash: String,
    /// Hash of the chunker and `index_text`: changes when the text or its
    /// context (path, parent headings) changes, and only then.
    pub input_hash: String,
    /// Folded words of the path and section path.
    pub fts_heading: Vec<String>,
    /// Folded words of `source_text`.
    pub fts_body: Vec<String>,
    /// Code tokens of `source_text` and the section path.
    pub fts_codes: Vec<String>,
}

/// One line of the document: content range without its line break.
#[derive(Debug, Clone, Copy)]
struct Line {
    lf_start: usize,
    lf_end: usize,
    orig_start: usize,
}

/// The LF form of `text` and its lines.
fn lines(text: &str) -> (String, Vec<Line>) {
    let bytes = text.as_bytes();
    let mut lf = String::with_capacity(text.len());
    let mut out = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i <= bytes.len() {
        let at_end = i == bytes.len();
        let brk = if at_end {
            0
        } else if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            2
        } else if bytes[i] == b'\n' || bytes[i] == b'\r' {
            1
        } else {
            0
        };
        if brk > 0 || at_end {
            if at_end && start == bytes.len() && !out.is_empty() {
                break;
            }
            let lf_start = lf.len();
            lf.push_str(&text[start..i]);
            out.push(Line {
                lf_start,
                lf_end: lf.len(),
                orig_start: start,
            });
            if at_end {
                break;
            }
            lf.push('\n');
            i += brk;
            start = i;
        } else {
            i += 1;
        }
    }
    (lf, out)
}

fn heading_of(line: &str) -> Option<(usize, String)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let level = trimmed.bytes().take_while(|b| *b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &trimmed[level..];
    if !(rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t')) {
        return None;
    }
    let text = rest.trim().trim_end_matches('#').trim_end();
    Some((level, text.to_owned()))
}

fn fence_of(line: &str) -> Option<(char, usize)> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let first = trimmed.chars().next()?;
    if first != '`' && first != '~' {
        return None;
    }
    let count = trimmed.chars().take_while(|c| *c == first).count();
    (count >= 3).then_some((first, count))
}

/// A run of non-blank lines (or a whole fenced block) under one heading.
struct Block {
    first: usize,
    last: usize,
    section: usize,
}

#[derive(Default)]
struct Section {
    heading: String,
    path: String,
    /// Other ways to write the name of a symbol, for the search columns.
    names: String,
}

fn blocks(lf: &str, all: &[Line], markdown: bool) -> (Vec<Block>, Vec<Section>) {
    let mut sections = vec![Section::default()];
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut out: Vec<Block> = Vec::new();
    let mut open: Option<Block> = None;
    let mut fence: Option<(char, usize)> = None;
    for (index, line) in all.iter().enumerate() {
        let content = &lf[line.lf_start..line.lf_end];
        if let Some((mark, count)) = fence {
            // Inside a fence: everything belongs to the open block.
            if let Some((closing, n)) = fence_of(content)
                && closing == mark
                && n >= count
                && content.trim().chars().all(|c| c == mark)
            {
                fence = None;
            }
            if let Some(block) = open.as_mut() {
                block.last = index;
            }
            continue;
        }
        if markdown && let Some((level, text)) = heading_of(content) {
            out.extend(open.take());
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            stack.push((level, text.clone()));
            sections.push(Section {
                heading: text,
                path: stack
                    .iter()
                    .map(|(_, t)| t.as_str())
                    .collect::<Vec<_>>()
                    .join(" > "),
                names: String::new(),
            });
            continue;
        }
        if content.trim().is_empty() {
            out.extend(open.take());
            continue;
        }
        if markdown {
            fence = fence_of(content);
        }
        let section = sections.len() - 1;
        match open.as_mut() {
            Some(block) => block.last = index,
            None => {
                open = Some(Block {
                    first: index,
                    last: index,
                    section,
                })
            }
        }
    }
    out.extend(open);
    (out, sections)
}

/// Blocks and sections of source code: one section per symbol, and the
/// first one for what is outside all of them. A line belongs to the
/// innermost symbol on it, or to what is around them when it holds parts of
/// several (minified code), so that no text goes under another's name.
fn code_blocks(lf: &str, all: &[Line], language: Language) -> (Vec<Block>, Vec<Section>) {
    let symbols = rag_parser::outline(language, lf).unwrap_or_default();
    let mut sections = vec![Section::default()];
    let mut owner = vec![(0, false); all.len()];
    for symbol in &symbols {
        let around = symbol.parent.map_or(0, |at| at + 1);
        let index = sections.len();
        for line in owner.iter_mut().take(symbol.last + 1).skip(symbol.first) {
            *line = match *line {
                (section, true) => (section, true),
                (section, false) if section == around => (index, false),
                _ => (around, true),
            };
        }
        let within = |separator: &str| {
            let parent = &sections[around].path;
            if parent.is_empty() {
                symbol.name.clone()
            } else {
                format!(
                    "{}{separator}{}",
                    parent.replace(" > ", separator),
                    symbol.name
                )
            }
        };
        let (path, dotted) = (within(" > "), within("."));
        sections.push(Section {
            names: format!("{dotted} {}", split_name(&symbol.name)),
            heading: symbol.name.clone(),
            path,
        });
    }

    let mut out: Vec<Block> = Vec::new();
    let mut open: Option<Block> = None;
    for (index, line) in all.iter().enumerate() {
        let content = lf[line.lf_start..line.lf_end].trim();
        if content.is_empty() {
            out.extend(open.take());
            continue;
        }
        let section = owner[index].0;
        if let Some(block) = open.as_mut().filter(|block| block.section == section) {
            block.last = index;
            continue;
        }
        out.extend(open.take());
        // The brackets that end a class say nothing on their own.
        if content.chars().any(|c| !"{}()[];,".contains(c)) {
            open = Some(Block {
                first: index,
                last: index,
                section,
            });
        }
    }
    out.extend(open);
    (out, sections)
}

/// `closeDailyBatch` as the words it is made of; empty for a single word.
fn split_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    let mut before = None;
    for c in name.chars() {
        if c.is_uppercase() && before.is_some_and(|b: char| b.is_lowercase() || b.is_numeric()) {
            out.push(' ');
        }
        out.push(c);
        before = Some(c);
    }
    if out.contains(' ') {
        out
    } else {
        String::new()
    }
}

/// Splits `text` into chunks. `path` is the logical path inside the
/// project; it is part of the search context of every chunk, and says
/// whether the text is source code. `markdown` only matters when it is not.
pub fn chunk_document(text: &str, path: &str, markdown: bool) -> Vec<Chunk> {
    let (lf, all) = lines(text);
    let (blocks, sections) = match Language::of(path) {
        Some(language) => code_blocks(&lf, &all, language),
        None => blocks(&lf, &all, markdown),
    };
    let chunker = chunker(path);

    // Pieces: (first line, last line, lf byte range) no larger than the
    // limit; a longer single line is cut at character boundaries.
    let mut pieces: Vec<(usize, usize, usize, usize, usize)> = Vec::new(); // (section, l0, l1, b0, b1)
    for block in &blocks {
        let mut first = block.first;
        let mut start = all[first].lf_start;
        for index in block.first..=block.last {
            let line = all[index];
            if line.lf_end - start > MAX_CHUNK_BYTES && index > first {
                pieces.push((
                    block.section,
                    first,
                    index - 1,
                    start,
                    all[index - 1].lf_end,
                ));
                first = index;
                start = line.lf_start;
            }
            while line.lf_end - start > MAX_CHUNK_BYTES {
                let mut cut = start + MAX_CHUNK_BYTES;
                while !lf.is_char_boundary(cut) {
                    cut -= 1;
                }
                pieces.push((block.section, index, index, start, cut));
                start = cut;
                first = index;
            }
        }
        if all[block.last].lf_end > start {
            pieces.push((
                block.section,
                first,
                block.last,
                start,
                all[block.last].lf_end,
            ));
        }
    }

    // Pack consecutive pieces of the same section up to the limit.
    let mut packed: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for piece in pieces {
        if let Some(last) = packed.last_mut()
            && last.0 == piece.0
            && piece.4 - last.3 <= MAX_CHUNK_BYTES
        {
            last.2 = piece.2;
            last.4 = piece.4;
            continue;
        }
        packed.push(piece);
    }

    let file_words = path.replace(['/', '.', '-', '_'], " ");
    packed
        .into_iter()
        .enumerate()
        .map(|(ordinal, (section, l0, l1, b0, b1))| {
            let section = &sections[section];
            let source_text = lf[b0..b1].to_owned();
            let index_text = format!("{path}\n{}\n\n{source_text}", section.path);
            let orig_start = orig_offset(&all, l0, b0);
            let orig_end = orig_offset(&all, l1, b1);
            let mut fts_codes: Vec<String> = codes(&source_text)
                .into_iter()
                .chain(codes(&section.path))
                .chain(codes(&section.names))
                .map(|code| code_token(&code))
                .collect();
            fts_codes.dedup();
            Chunk {
                ordinal,
                line_start: l0 + 1,
                line_end: l1 + 1,
                byte_start: b0,
                byte_end: b1,
                orig_start,
                orig_end,
                heading: section.heading.clone(),
                section_path: section.path.clone(),
                source_hash: sha256_hex(source_text.as_bytes()),
                input_hash: sha256_hex(format!("{chunker}\n{index_text}").as_bytes()),
                fts_heading: words(&format!("{file_words} {} {}", section.path, section.names)),
                fts_body: words(&source_text),
                fts_codes,
                source_text,
                index_text,
            }
        })
        .collect()
}

/// Original byte offset of LF offset `lf_at`, which lies on line `line`.
fn orig_offset(all: &[Line], line: usize, lf_at: usize) -> usize {
    let line = all[line];
    line.orig_start + (lf_at - line.lf_start)
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The LF form of `text` (what chunk byte ranges refer to).
pub fn lf_form(text: &str) -> String {
    lines(text).0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LF: &str = "# Đối soát\n\n## Nội bộ\nALPHA731 được xử lý sau 24 giờ.\nThêm dòng.\n\n## Liên ngân hàng\nBắt đầu lúc 22 giờ.\n";

    #[test]
    fn line_four_is_the_same_for_lf_and_crlf() {
        let crlf = LF.replace('\n', "\r\n");
        let a = chunk_document(LF, "business/payment.md", true);
        let b = chunk_document(&crlf, "business/payment.md", true);
        assert_eq!(a.len(), 2);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!((x.line_start, x.line_end), (y.line_start, y.line_end));
            assert_eq!(x.source_text, y.source_text);
            assert_eq!(x.input_hash, y.input_hash, "same input, same hash");
        }
        let first = &a[0];
        assert_eq!((first.line_start, first.line_end), (4, 5));
        assert!(first.source_text.starts_with("ALPHA731"));
        assert_eq!(first.section_path, "Đối soát > Nội bộ");
        assert_eq!(first.heading, "Nội bộ");
        // Original byte ranges point at the same text in each file.
        assert_eq!(&LF[first.orig_start..first.orig_end], first.source_text);
        let quoted = &crlf[b[0].orig_start..b[0].orig_end];
        assert_eq!(quoted.replace("\r\n", "\n"), b[0].source_text);
        assert_eq!(
            &lf_form(&crlf)[b[0].byte_start..b[0].byte_end],
            b[0].source_text
        );
        // Headings are context, never part of the quote.
        assert!(!a.iter().any(|c| c.source_text.contains('#')));
        assert_eq!(a[1].section_path, "Đối soát > Liên ngân hàng");
        assert_eq!(a[1].line_start, 8);
    }

    #[test]
    fn a_parent_heading_change_only_changes_its_own_chunks() {
        let renamed = LF.replace("## Nội bộ", "## Nội bộ ngân hàng");
        let a = chunk_document(LF, "p.md", true);
        let b = chunk_document(&renamed, "p.md", true);
        assert_eq!(a[0].source_hash, b[0].source_hash, "text unchanged");
        assert_ne!(a[0].input_hash, b[0].input_hash, "context changed");
        assert_eq!(a[1].input_hash, b[1].input_hash, "other section untouched");
    }

    #[test]
    fn fenced_code_and_long_text_keep_exact_ranges() {
        let doc = format!(
            "# T\n```\n# not a heading\n\nstill code\n```\n{}\n",
            "x".repeat(MAX_CHUNK_BYTES * 2 + 10)
        );
        let chunks = chunk_document(&doc, "t.md", true);
        let lf = lf_form(&doc);
        assert!(chunks[0].source_text.contains("# not a heading"));
        for chunk in &chunks {
            assert!(chunk.source_text.len() <= MAX_CHUNK_BYTES);
            assert_eq!(&lf[chunk.byte_start..chunk.byte_end], chunk.source_text);
        }
        let long: Vec<_> = chunks.iter().filter(|c| c.line_start == 7).collect();
        assert_eq!(long.len(), 3);
        assert_eq!(
            long.iter().map(|c| c.source_text.len()).sum::<usize>(),
            MAX_CHUNK_BYTES * 2 + 10
        );
    }

    #[test]
    fn plain_text_has_no_headings_and_multibyte_cuts_stay_valid() {
        let doc = "# not a heading in txt\nđ".to_owned() + &"đ".repeat(MAX_CHUNK_BYTES);
        let chunks = chunk_document(&doc, "notes/a.txt", false);
        assert!(chunks[0].source_text.starts_with("# not a heading"));
        assert!(chunks.iter().all(|c| c.section_path.is_empty()));
        let lf = lf_form(&doc);
        for chunk in &chunks {
            assert_eq!(&lf[chunk.byte_start..chunk.byte_end], chunk.source_text);
        }
    }

    /// `section first-last` of every chunk.
    fn listed(chunks: &[Chunk]) -> Vec<String> {
        chunks
            .iter()
            .map(|c| format!("{} {}-{}", c.section_path, c.line_start, c.line_end))
            .collect()
    }

    const CODE: &str = "\
import { db } from './db';

/** Pays at the end of the day. */
export class PaymentService {
  private open = 0;

  /** Closes the day. */
  close(day: string) {
    return db.close(day);
  }

  cancel(id: string) {
    this.close(id);
  }
}

export const closeDay = () => new PaymentService().close('x');
";

    #[test]
    fn code_is_cut_by_symbol_with_its_own_lines() {
        let chunks = chunk_document(CODE, "src/pay.ts", false);
        assert_eq!(
            listed(&chunks),
            [
                " 1-1",
                "PaymentService 3-5",
                "PaymentService > close 7-10",
                "PaymentService > cancel 12-14",
                "closeDay 17-17",
            ]
        );
        let close = &chunks[2];
        assert_eq!(close.heading, "close");
        assert!(
            close
                .source_text
                .starts_with("  /** Closes the day. */\n  close(")
        );
        assert_eq!(&CODE[close.orig_start..close.orig_end], close.source_text);
        assert!(!close.source_text.contains("cancel"));
        assert!(
            close
                .index_text
                .starts_with("src/pay.ts\nPaymentService > close\n\n")
        );
        // Found by the names people write.
        assert!(
            close
                .fts_codes
                .contains(&code_token("PaymentService.close"))
        );
        assert!(
            chunks[4]
                .fts_heading
                .ends_with(&words("closeDay close Day"))
        );
        // The same lines from a CRLF checkout.
        let crlf = chunk_document(&CODE.replace('\n', "\r\n"), "src/pay.ts", false);
        assert_eq!(listed(&crlf), listed(&chunks));
        assert_eq!(crlf[2].input_hash, close.input_hash);
    }

    #[test]
    fn two_methods_of_one_name_keep_their_file_class_and_lines() {
        let other = "\n\nclass RefundService {\n  close(day) {\n    return day;\n  }\n}\n";
        let a = chunk_document(CODE, "src/pay.ts", false);
        let b = chunk_document(other, "src/refund.js", false);
        let close = |chunks: &[Chunk]| {
            let found: Vec<Chunk> = chunks
                .iter()
                .filter(|c| c.heading == "close")
                .cloned()
                .collect();
            assert_eq!(found.len(), 1);
            found[0].clone()
        };
        let (a, b) = (close(&a), close(&b));
        assert_eq!(a.section_path, "PaymentService > close");
        assert_eq!((a.line_start, a.line_end), (7, 10));
        assert_eq!(b.section_path, "RefundService > close");
        assert_eq!((b.line_start, b.line_end), (4, 6));
        assert_ne!(a.input_hash, b.input_hash);
    }

    #[test]
    fn a_long_function_is_cut_between_its_blocks_and_stays_named() {
        let step = format!("  step({});\n", "'x', ".repeat(60));
        let long = format!("function run() {{\n{}}}\n", format!("{step}\n").repeat(12));
        let chunks = chunk_document(&long, "run.ts", false);
        assert!(chunks.len() > 2);
        for chunk in &chunks {
            assert_eq!(chunk.section_path, "run");
            assert!(chunk.source_text.len() <= MAX_CHUNK_BYTES);
            assert!(!chunk.source_text.starts_with('\n'));
        }
    }

    #[test]
    fn a_line_shared_by_several_symbols_is_given_to_none_of_them() {
        let packed =
            "function a(){return 1}function b(){return 2}function c(){return 3}\nfunction d(){}\n";
        assert_eq!(
            listed(&chunk_document(packed, "x.js", false)),
            [" 1-1", "d 2-2"]
        );
        let class = "class A {\n  a() {} b() {}\n  c() {}\n}\n";
        assert_eq!(
            listed(&chunk_document(class, "x.js", false)),
            ["A 1-2", "A > c 3-3"]
        );
    }

    #[test]
    fn code_that_has_no_outline_is_cut_like_text() {
        let hostile = "a<b,".repeat(100_000);
        let chunks = chunk_document(&hostile, "x.ts", false);
        assert_eq!(
            chunks.iter().map(|c| c.source_text.len()).sum::<usize>(),
            hostile.len()
        );
        assert!(chunks.iter().all(|c| c.section_path.is_empty()));
    }

    /// Everything indexed before L11 keeps its keys: nothing is embedded
    /// again because source code can now be indexed too.
    #[test]
    fn documents_keep_the_keys_they_had() {
        for path in ["business/payment.md", "notes.txt"] {
            assert_eq!(chunker(path), "md-lines-v1");
            let chunk = &chunk_document(LF, path, path.ends_with(".md"))[0];
            let input = format!("md-lines-v1\n{}", chunk.index_text);
            assert_eq!(chunk.input_hash, sha256_hex(input.as_bytes()));
            assert_eq!(
                chunk.fts_heading,
                words(&format!(
                    "{} {}",
                    path.replace(['/', '.'], " "),
                    chunk.section_path
                ))
            );
        }
        assert_eq!(chunker("src/a.TSX"), CODE_CHUNKER);
    }
}
