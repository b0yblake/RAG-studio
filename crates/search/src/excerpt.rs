//! What of a chunk goes into a hit (L08-T02): whole lines around the best
//! one, verbatim, at most [`MAX_EXCERPT_CHARS`]; and whether the chunk
//! holds more, so that a client knows when opening it can add anything.

use rag_index::fold::{code_token, codes, fold, words};
use unicode_normalization::char::is_combining_mark;

use crate::MAX_EXCERPT_CHARS;
use crate::query::Query;

/// Longest heading shown with a hit; a longer one is cut at its end.
pub const MAX_HEADING_CHARS: usize = 120;
/// Longest section path shown; a longer one loses its outermost headings.
pub const MAX_SECTION_CHARS: usize = 240;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// A substring of the chunk's text.
    pub text: String,
    /// Its lines in the document, from 1.
    pub line_start: usize,
    pub line_end: usize,
    /// The chunk has text outside the excerpt.
    pub partial: bool,
}

/// The excerpt of `source_text`, whose first line is line `line_start` of
/// the document. It starts from the line that matches the query best and
/// takes whole neighbouring lines, the next one before the previous one
/// (a condition or an exception usually follows its rule), while they fit.
/// A single line over the limit is cut around the first match.
pub fn excerpt(source_text: &str, line_start: usize, query: &Query) -> Excerpt {
    let lines: Vec<&str> = source_text.split('\n').collect();
    let blank = |i: usize| lines[i].trim().is_empty();
    let best = best_line(&lines, query);
    let line = lines[best].trim();
    if line.chars().count() > MAX_EXCERPT_CHARS {
        return Excerpt {
            text: window(line, query).to_owned(),
            line_start: line_start + best,
            line_end: line_start + best,
            partial: true,
        };
    }

    let (mut first, mut last) = (best, best);
    let mut used = lines[best].chars().count();
    let mut fits = |i: usize| {
        let cost = lines[i].chars().count() + 1;
        let ok = used + cost <= MAX_EXCERPT_CHARS;
        if ok {
            used += cost;
        }
        ok
    };
    let (mut down, mut up) = (true, true);
    while down || up {
        down = down && last + 1 < lines.len() && fits(last + 1);
        last += usize::from(down);
        up = up && first > 0 && fits(first - 1);
        first -= usize::from(up);
    }
    while last > best && blank(last) {
        last -= 1;
    }
    while first < best && blank(first) {
        first += 1;
    }
    Excerpt {
        text: lines[first..=last].join("\n").trim().to_owned(),
        line_start: line_start + first,
        line_end: line_start + last,
        partial: (0..first).chain(last + 1..lines.len()).any(|i| !blank(i)),
    }
}

/// The first non-blank line with the most distinct query words; a code
/// counts double.
fn best_line(lines: &[&str], query: &Query) -> usize {
    let mut best: Option<(usize, usize)> = None; // (matches, line)
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let line_words = words(line);
        let line_codes: Vec<String> = codes(line).iter().map(|c| code_token(c)).collect();
        let hits = query
            .words
            .iter()
            .filter(|w| line_words.contains(w))
            .count()
            + 2 * query
                .codes
                .iter()
                .filter(|c| line_codes.contains(c))
                .count();
        if best.is_none_or(|(most, _)| hits > most) {
            best = Some((hits, index));
        }
    }
    best.map_or(0, |(_, index)| index)
}

/// At most [`MAX_EXCERPT_CHARS`] characters of `line`, starting a little
/// before the first word that matches the query. A letter is never parted
/// from its combining marks.
fn window<'a>(line: &'a str, query: &Query) -> &'a str {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    if chars.len() <= MAX_EXCERPT_CHARS {
        return line;
    }
    let mut first = 0;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1.is_alphanumeric() {
            let start = i;
            while i < chars.len() && (chars[i].1.is_alphanumeric() || is_combining_mark(chars[i].1))
            {
                i += 1;
            }
            let byte_end = chars.get(i).map_or(line.len(), |c| c.0);
            if query.words.contains(&fold(&line[chars[start].0..byte_end])) {
                first = start;
                break;
            }
        } else {
            i += 1;
        }
    }
    let begin = first
        .saturating_sub(80)
        .min(chars.len() - MAX_EXCERPT_CHARS);
    let begin = letter_start(&chars, begin, 1);
    let end = letter_start(&chars, begin + MAX_EXCERPT_CHARS, -1);
    let byte_end = chars.get(end).map_or(line.len(), |c| c.0);
    &line[chars[begin].0..byte_end]
}

/// The nearest index from `at`, going by `step`, that does not lie between
/// a letter and its combining marks or inside a joined emoji.
fn letter_start(chars: &[(usize, char)], mut at: usize, step: isize) -> usize {
    const JOINER: char = '\u{200D}';
    let inside = |at: usize| {
        at > 0
            && at < chars.len()
            && (is_combining_mark(chars[at].1)
                || chars[at].1 == JOINER
                || chars[at - 1].1 == JOINER)
    };
    while inside(at) {
        at = at.saturating_add_signed(step);
    }
    at.min(chars.len())
}

/// The heading as shown with a hit: whole, unless it is longer than
/// [`MAX_HEADING_CHARS`].
pub fn short_heading(heading: &str) -> String {
    let chars: Vec<(usize, char)> = heading.char_indices().collect();
    if chars.len() <= MAX_HEADING_CHARS {
        return heading.to_owned();
    }
    let end = letter_start(&chars, MAX_HEADING_CHARS - 1, -1);
    format!("{}…", heading[..chars[end].0].trim_end())
}

/// The section path as shown with a hit: whole, unless it is longer than
/// [`MAX_SECTION_CHARS`]; then its end, which is nearest to the text.
pub fn short_section(path: &str) -> String {
    let chars: Vec<(usize, char)> = path.char_indices().collect();
    if chars.len() <= MAX_SECTION_CHARS {
        return path.to_owned();
    }
    let begin = letter_start(&chars, chars.len() - (MAX_SECTION_CHARS - 1), 1);
    let begin = chars.get(begin).map_or(path.len(), |c| c.0);
    format!("…{}", path[begin..].trim_start())
}

#[cfg(test)]
mod tests {
    use unicode_normalization::UnicodeNormalization;

    use super::*;

    fn q(text: &str) -> Query {
        Query::parse(text).expect("query")
    }

    fn chars(text: &str) -> usize {
        text.chars().count()
    }

    #[test]
    fn a_short_chunk_is_quoted_whole_and_says_so() {
        let text = "Hoàn tiền trong 24 giờ.\n\nTrừ đơn hàng quốc tế: 7 ngày.";
        let got = excerpt(text, 10, &q("hoàn tiền"));
        assert_eq!(got.text, text);
        assert_eq!((got.line_start, got.line_end, got.partial), (10, 12, false));
        // Blank lines around the text are neither quoted nor "more".
        let got = excerpt("\n  Một dòng.  \n\n", 4, &q("dòng"));
        assert_eq!(got.text, "Một dòng.");
        assert_eq!((got.line_start, got.line_end, got.partial), (5, 5, false));
    }

    #[test]
    fn a_long_chunk_is_quoted_by_whole_lines_around_the_best_one() {
        let lines: Vec<String> = (1..=12)
            .map(|n| format!("Dòng {n:02} {}", "nội dung ".repeat(10)))
            .collect();
        let text = lines.join("\n");
        let got = excerpt(&text, 100, &q("dòng 06"));
        assert!(chars(&got.text) <= MAX_EXCERPT_CHARS);
        assert!(got.partial);
        // Line 6 is index 5; its next lines come before its previous ones.
        let (first, last) = (got.line_start - 100, got.line_end - 100);
        assert_eq!(got.text, lines[first..=last].join("\n").trim());
        assert!(first <= 5 && last >= 7, "{first}..{last}");
        assert!(last - 5 >= 5 - first);
        // One more line would not have fitted on either side.
        assert!(chars(&got.text) + 1 + chars(&lines[last + 1]) > MAX_EXCERPT_CHARS - 1);
        assert!(chars(&got.text) + 1 + chars(&lines[first - 1]) > MAX_EXCERPT_CHARS - 1);
    }

    #[test]
    fn one_line_over_the_limit_is_cut_and_never_inside_a_letter() {
        // Decomposed Vietnamese: most letters are followed by marks. The
        // two paddings move both ends of the cut over every position.
        for (before, after) in (0..5).flat_map(|b| (0..5).map(move |a| (b, a))) {
            let line: String = format!(
                "{}{} HOÀN {}{}",
                "ộ ề ữ ".repeat(80),
                "x".repeat(before),
                "y".repeat(after),
                "ậ ế ợ ".repeat(200)
            )
            .nfd()
            .collect();
            let got = excerpt(&line, 7, &q("hoàn"));
            assert!(got.partial);
            assert_eq!((got.line_start, got.line_end), (7, 7));
            assert!(line.contains(&got.text));
            assert!(chars(&got.text) <= MAX_EXCERPT_CHARS);
            assert!(chars(&got.text) > MAX_EXCERPT_CHARS - 8);
            assert!(!is_combining_mark(got.text.chars().next().expect("first")));
            let rest = &line[line.find(&got.text).expect("part") + got.text.len()..];
            assert!(!rest.chars().next().is_some_and(is_combining_mark));
            assert!(
                got.text.nfc().collect::<String>().contains("HOÀN"),
                "{}",
                got.text
            );
        }
    }

    #[test]
    fn long_headings_are_shortened_at_the_far_end() {
        assert_eq!(short_heading("Hoàn tiền"), "Hoàn tiền");
        assert_eq!(short_section("A > B"), "A > B");
        let long: String = "ộ".repeat(300).nfd().collect();
        for (short, max) in [
            (short_heading(&long), MAX_HEADING_CHARS),
            (short_section(&long), MAX_SECTION_CHARS),
        ] {
            assert!(chars(&short) <= max && chars(&short) > max - 4, "{short}");
        }
        let path = format!("{} > Thẻ > Ngoại lệ", "Chương rất dài ".repeat(40));
        let short = short_section(&path);
        assert!(short.starts_with('…') && short.ends_with("Thẻ > Ngoại lệ"));
    }
}
