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

/// One candidate chunk: its tokens per field.
#[derive(Debug, Clone)]
pub struct Fields<'a> {
    pub tokens: [Vec<&'a str>; 3],
}

impl Fields<'_> {
    fn tf(&self, field: usize, term: &str) -> f64 {
        self.tokens[field].iter().filter(|t| **t == term).count() as f64
    }

    pub fn contains(&self, term: &str) -> bool {
        self.tokens.iter().any(|field| field.contains(&term))
    }
}

/// Rarity of a term found in `n` of `chunks` chunks; never negative.
pub fn idf(chunks: f64, n: f64) -> f64 {
    (1.0 + (chunks - n + 0.5) / (n + 0.5)).ln()
}

/// `terms` are (term, field mask): words search heading and body, codes
/// only the code field. `df` holds each term's document frequency in scope.
pub fn score(stats: &Stats, fields: &Fields<'_>, terms: &[(String, [bool; 3])], df: &[f64]) -> f64 {
    let mut total = 0.0;
    for ((term, mask), n) in terms.iter().zip(df) {
        let mut weighted = 0.0;
        for field in 0..3 {
            if !mask[field] {
                continue;
            }
            let tf = fields.tf(field, term);
            if tf == 0.0 {
                continue;
            }
            let len = fields.tokens[field].len() as f64;
            let avg = stats.avg_len[field].max(1.0);
            weighted += WEIGHTS[field] * tf / (1.0 - B + B * len / avg);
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

    fn fields<'a>(heading: &'a str, body: &'a str, codes: &'a str) -> Fields<'a> {
        Fields {
            tokens: [
                heading.split_whitespace().collect(),
                body.split_whitespace().collect(),
                codes.split_whitespace().collect(),
            ],
        }
    }

    #[test]
    fn more_matches_and_rarer_terms_score_higher() {
        let stats = Stats {
            chunks: 10.0,
            avg_len: [3.0, 10.0, 1.0],
        };
        let words = [true, true, false];
        let terms = vec![("doi".to_owned(), words), ("bo".to_owned(), words)];
        let both = fields("", "doi soat noi bo", "");
        let one = fields("", "doi soat lien ngan hang", "");
        assert!(
            score(&stats, &both, &terms, &[2.0, 2.0]) > score(&stats, &one, &terms, &[2.0, 2.0])
        );
        // A heading match outweighs the same word in the text.
        let in_heading = fields("doi", "x y z", "");
        let in_body = fields("x", "doi y z", "");
        let doi = vec![("doi".to_owned(), words)];
        assert!(score(&stats, &in_heading, &doi, &[2.0]) > score(&stats, &in_body, &doi, &[2.0]));
        // Codes only count in the code field.
        let code = vec![("k5041".to_owned(), [false, false, true])];
        assert_eq!(
            score(&stats, &fields("k5041", "k5041", ""), &code, &[1.0]),
            0.0
        );
        assert!(score(&stats, &fields("", "", "k5041"), &code, &[1.0]) > 0.0);
    }
}
