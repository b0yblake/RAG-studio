//! BM25F over the caller's scope only.
//!
//! FTS5's own `bm25()` uses statistics of the whole table, which includes
//! other projects and documents the caller may not read; the order of the
//! caller's hits could then depend on forbidden text. Here the collection
//! is exactly the chunks in scope: `N`, document frequencies and average
//! field lengths are counted over them, so adding or removing a forbidden
//! document cannot change anything the caller sees.
//!
//! Fields are weighted like the plan asks (headings and path, then codes,
//! over plain text): heading 5, body 1, codes 10. k1 = 1.2, b = 0.75, and
//! the non-negative IDF ln(1 + (N − n + 0.5) / (n + 0.5)). Ties are broken by
//! path, then chunk order, so results are stable.

/// Field weights: heading, body, codes.
pub const WEIGHTS: [f64; 3] = [5.0, 1.0, 10.0];
pub const K1: f64 = 1.2;
pub const B: f64 = 0.75;

/// Collection statistics over the scope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub chunks: f64,
    /// Average token count of each field.
    pub avg_len: [f64; 3],
}

/// What the question looks for: words in the heading and the body, codes
/// only in the code field.
#[derive(Debug, Clone)]
pub struct Terms {
    /// Each term with the fields it counts in.
    list: Vec<(String, [bool; 3])>,
    /// By first byte, the terms that start with it: most tokens of a chunk
    /// start none, and thousands of chunks are counted for one question.
    starts: [u64; 256],
}

impl Terms {
    /// Terms beyond the 64 that fit the table are left out; a query has at
    /// most 32 words and 32 codes.
    pub fn new(words: &[String], codes: &[String]) -> Self {
        let words = words.iter().map(|w| (w.clone(), [true, true, false]));
        let codes = codes.iter().map(|c| (c.clone(), [false, false, true]));
        let list: Vec<_> = words.chain(codes).take(64).collect();
        let mut starts = [0; 256];
        for (i, (term, _)) in list.iter().enumerate() {
            if let Some(first) = term.bytes().next() {
                starts[usize::from(first)] |= 1 << i;
            }
        }
        Self { list, starts }
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// Counts them in a chunk's heading, body and codes, as the index keeps
    /// them: tokens separated by spaces.
    pub fn count(&self, fields: [&str; 3]) -> Counts {
        let mut counts = Counts {
            tf: vec![[0; 3]; self.list.len()],
            len: [0; 3],
        };
        for (field, text) in fields.into_iter().enumerate() {
            for token in text.split_ascii_whitespace() {
                counts.len[field] += 1;
                let mut left = self.starts[usize::from(token.as_bytes()[0])];
                while left != 0 {
                    let i = left.trailing_zeros() as usize;
                    left &= left - 1;
                    if self.list[i].0 == token {
                        counts.tf[i][field] += 1;
                    }
                }
            }
        }
        counts
    }
}

/// One candidate chunk: how often it has each term, by field, and how many
/// tokens each field has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counts {
    tf: Vec<[u32; 3]>,
    len: [u32; 3],
}

impl Counts {
    /// Whether the chunk has term `i` in a field where it counts.
    pub fn has(&self, terms: &Terms, i: usize) -> bool {
        (0..3).any(|field| terms.list[i].1[field] && self.tf[i][field] > 0)
    }

    /// Whether the heading has one of the first `words` terms.
    pub fn heading_has(&self, words: usize) -> bool {
        self.tf.iter().take(words).any(|tf| tf[0] > 0)
    }
}

/// Rarity of a term found in `n` of `chunks` chunks; never negative.
pub fn idf(chunks: f64, n: f64) -> f64 {
    (1.0 + (chunks - n + 0.5) / (n + 0.5)).ln()
}

/// `df` holds each term's document frequency in scope.
pub fn score(stats: &Stats, chunk: &Counts, terms: &Terms, df: &[f64]) -> f64 {
    let mut total = 0.0;
    for (((_, mask), tf), n) in terms.list.iter().zip(&chunk.tf).zip(df) {
        let mut weighted = 0.0;
        for field in 0..3 {
            if !mask[field] || tf[field] == 0 {
                continue;
            }
            let len = f64::from(chunk.len[field]);
            let avg = stats.avg_len[field].max(1.0);
            weighted += WEIGHTS[field] * f64::from(tf[field]) / (1.0 - B + B * len / avg);
        }
        if weighted == 0.0 {
            continue;
        }
        total += idf(stats.chunks, *n) * weighted * (K1 + 1.0) / (weighted + K1);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Terms {
        Terms::new(
            &list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>(),
            &[],
        )
    }

    #[test]
    fn terms_are_counted_whole_in_the_fields_they_search() {
        let terms = Terms::new(&["doi".to_owned(), "do".to_owned()], &["k50".to_owned()]);
        let chunk = terms.count(["doi soat", "do doi k50 do", "k50 k5041"]);
        assert_eq!(chunk.tf, [[1, 1, 0], [0, 2, 0], [0, 1, 1]]);
        assert_eq!(chunk.len, [2, 4, 2]);
        assert!(chunk.heading_has(1));
        assert!(!terms.count(["soat", "doi", ""]).heading_has(2));
        // A code in the text is not the code of the chunk.
        assert!(chunk.has(&terms, 2));
        assert!(!terms.count(["k50", "k50", ""]).has(&terms, 2));
    }

    #[test]
    fn more_matches_and_rarer_terms_score_higher() {
        let stats = Stats {
            chunks: 10.0,
            avg_len: [3.0, 10.0, 1.0],
        };
        let terms = words(&["doi", "bo"]);
        let both = terms.count(["", "doi soat noi bo", ""]);
        let one = terms.count(["", "doi soat lien ngan hang", ""]);
        assert!(
            score(&stats, &both, &terms, &[2.0, 2.0]) > score(&stats, &one, &terms, &[2.0, 2.0])
        );
        // A heading match outweighs the same word in the text.
        let doi = words(&["doi"]);
        let in_heading = doi.count(["doi", "x y z", ""]);
        let in_body = doi.count(["x", "doi y z", ""]);
        assert!(score(&stats, &in_heading, &doi, &[2.0]) > score(&stats, &in_body, &doi, &[2.0]));
        // Codes only count in the code field.
        let code = Terms::new(&[], &["k5041".to_owned()]);
        assert_eq!(
            score(&stats, &code.count(["k5041", "k5041", ""]), &code, &[1.0]),
            0.0
        );
        assert!(score(&stats, &code.count(["", "", "k5041"]), &code, &[1.0]) > 0.0);
    }
}
