//! From the raw query to FTS terms. The raw string never reaches FTS
//! syntax: it is reduced to folded words and literal codes, and each term
//! is quoted as one token, so `"`, `*`, `NEAR(`, `OR`, `-` or `:` typed by a
//! person are only text.

use rag_index::fold::{code_token, codes, words};

use crate::{MAX_QUERY_CHARS, SearchError};

/// Most distinct terms kept from one query.
pub const MAX_TERMS: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// Folded words, distinct, in query order.
    pub words: Vec<String>,
    /// Code tokens (`k` + hex), distinct, in query order.
    pub codes: Vec<String>,
}

impl Query {
    pub fn parse(raw: &str) -> Result<Self, SearchError> {
        let raw = raw.trim();
        if raw.is_empty() {
            return Err(SearchError::Invalid("query_required"));
        }
        if raw.chars().count() > MAX_QUERY_CHARS {
            return Err(SearchError::Invalid("query_too_long"));
        }
        let mut query = Self {
            words: Vec::new(),
            codes: Vec::new(),
        };
        for word in words(raw) {
            if !query.words.contains(&word) && query.words.len() < MAX_TERMS {
                query.words.push(word);
            }
        }
        for code in codes(raw) {
            let token = code_token(&code);
            if !query.codes.contains(&token) && query.codes.len() < MAX_TERMS {
                query.codes.push(token);
            }
        }
        if query.words.is_empty() && query.codes.is_empty() {
            return Err(SearchError::Invalid("query_has_no_terms"));
        }
        Ok(query)
    }

    /// FTS5 expression: any word in the heading or body columns, any code
    /// in the code column. Terms are alphanumeric, so quoting is exact.
    pub fn fts_expression(&self) -> String {
        let mut parts: Vec<String> = self
            .words
            .iter()
            .map(|word| format!("{{heading body}} : \"{word}\""))
            .collect();
        parts.extend(self.codes.iter().map(|code| format!("codes : \"{code}\"")));
        parts.join(" OR ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_syntax_is_only_text() {
        let q = Query::parse("\"đối soát\" OR NEAR(x y) * -PAY-409 col:value").expect("query");
        assert_eq!(
            q.words,
            [
                "doi", "soat", "or", "near", "x", "y", "pay", "409", "col", "value"
            ]
        );
        assert_eq!(q.codes, [code_token("PAY-409"), code_token("col:value")]);
        let expr = q.fts_expression();
        assert!(
            expr.split(" OR ")
                .all(|part| part.matches('"').count() == 2)
        );
        assert!(!expr.contains('*') && !expr.contains('('));
    }

    #[test]
    fn empty_or_long_queries_are_refused() {
        assert_eq!(
            Query::parse("  "),
            Err(SearchError::Invalid("query_required"))
        );
        assert_eq!(
            Query::parse("!!! ..."),
            Err(SearchError::Invalid("query_has_no_terms"))
        );
        assert_eq!(
            Query::parse(&"a".repeat(MAX_QUERY_CHARS + 1)),
            Err(SearchError::Invalid("query_too_long"))
        );
        assert!(Query::parse(&"đ".repeat(MAX_QUERY_CHARS)).is_ok());
    }
}
