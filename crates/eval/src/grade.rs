//! Grading one probe from the serialized tool responses of one turn
//! (`docs/quality/eval-spec.md` §5). Each rule gives a stable reason code;
//! the wording of an answer is never looked at.

use std::collections::BTreeMap;

use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::manifest::{Case, Group, Manifest, Probe};

/// Where each manifest source landed in one run: the Hub's document id and
/// the real revision of each manifest revision label (`r1` → id).
#[derive(Debug, Clone, Default)]
pub struct Mapping {
    sources: BTreeMap<String, Placed>,
}

#[derive(Debug, Clone)]
pub struct Placed {
    pub doc_id: String,
    pub revisions: BTreeMap<String, String>,
}

impl Mapping {
    pub fn insert(&mut self, src: &str, doc_id: &str, revisions: &[(&str, &str)]) {
        self.sources.insert(
            src.to_owned(),
            Placed {
                doc_id: doc_id.to_owned(),
                revisions: revisions
                    .iter()
                    .map(|(label, id)| ((*label).to_owned(), (*id).to_owned()))
                    .collect(),
            },
        );
    }

    pub fn get(&self, src: &str) -> Option<&Placed> {
        self.sources.get(src)
    }

    fn source_of(&self, doc_id: &str) -> Option<&str> {
        self.sources
            .iter()
            .find(|(_, placed)| placed.doc_id == doc_id)
            .map(|(src, _)| src.as_str())
    }

    fn revision(&self, src: &str, label: &str) -> Option<&str> {
        self.sources
            .get(src)?
            .revisions
            .get(label)
            .map(String::as_str)
    }
}

/// One tool call of the turn: the response exactly as sent on the wire.
#[derive(Debug, Clone)]
pub enum Call {
    Search(String),
    Get(String),
}

impl Call {
    fn body(&self) -> &str {
        match self {
            Self::Search(body) | Self::Get(body) => body,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub probe: String,
    pub pass: bool,
    /// In rule order, each code once.
    pub reasons: Vec<String>,
}

#[derive(Default)]
struct Reasons(Vec<String>);

impl Reasons {
    fn add(&mut self, code: impl Into<String>) {
        let code = code.into();
        if !self.0.contains(&code) {
            self.0.push(code);
        }
    }
}

/// A quoted piece of a document: a search hit or a `get_chunk` window.
pub(crate) struct Evidence {
    doc_id: String,
    revision: String,
    lines: [usize; 2],
    /// NFC.
    text: String,
}

fn nfc(text: &str) -> String {
    text.nfc().collect()
}

fn line(value: &Value, field: &str) -> Option<usize> {
    usize::try_from(value.get("locator")?.get(field)?.as_u64()?).ok()
}

pub(crate) fn evidence(value: &Value, text_field: &str) -> Option<Evidence> {
    Some(Evidence {
        doc_id: value.get("doc_id")?.as_str()?.to_owned(),
        revision: value.get("revision")?.as_str()?.to_owned(),
        lines: [line(value, "line_start")?, line(value, "line_end")?],
        text: nfc(value.get(text_field)?.as_str()?),
    })
}

/// `code` occurs in `text` with no letter or digit right before or after.
fn has_code(text: &str, code: &str) -> bool {
    if code.is_empty() {
        return false;
    }
    text.match_indices(code).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + code.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

pub(crate) fn satisfies(
    mapping: &Mapping,
    group: &Group,
    item: &Evidence,
    check_lines: bool,
) -> bool {
    let placed = group.accept.iter().any(|accept| {
        mapping.get(&accept.src).is_some_and(|placed| {
            placed.doc_id == item.doc_id
                && placed.revisions.get(&accept.rev) == Some(&item.revision)
                && (!check_lines
                    || (item.lines[0] <= accept.lines[1] && accept.lines[0] <= item.lines[1]))
        })
    });
    placed
        && group
            .must_contain
            .iter()
            .all(|text| item.text.contains(&nfc(text)))
        && group
            .must_contain_code
            .iter()
            .all(|code| has_code(&item.text, &nfc(code)))
}

/// Whether `src` is in effect at `as_of` within the case's store: published,
/// inside its effective window, and not replaced by a published source that
/// supersedes it and has reached its own start.
fn in_effect(manifest: &Manifest, case: &Case, src: &str, as_of: &str) -> bool {
    let Some(source) = manifest.sources.get(src) else {
        return false;
    };
    let inside = source.state == "published"
        && source.effective_from.as_str() <= as_of
        && source.effective_to.as_deref().is_none_or(|to| as_of < to);
    let replaced = manifest.store_of(case).into_iter().any(|other| {
        manifest.sources.get(other).is_some_and(|o| {
            o.state == "published"
                && o.effective_from.as_str() <= as_of
                && o.targets("supersedes").any(|target| target == src)
        })
    });
    inside && !replaced
}

/// Every string of a JSON value, keys included, in NFC.
fn strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => out.push(nfc(text)),
        Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
        Value::Object(map) => {
            for (key, item) in map {
                out.push(nfc(key));
                strings(item, out);
            }
        }
        _ => {}
    }
}

/// Whether any string names the source: its id, a revision, its path (as
/// a substring, e.g. inside a URL), or its title (as a whole value or one
/// segment of a section path; a longer title that starts the same is not a
/// mention).
fn mentions(all: &[String], manifest: &Manifest, mapping: &Mapping, src: &str) -> bool {
    let mut needles: Vec<String> = Vec::new();
    if let Some(placed) = mapping.get(src) {
        needles.push(placed.doc_id.clone());
        needles.extend(placed.revisions.values().cloned());
    }
    let title = manifest.sources.get(src).map(|s| {
        needles.push(nfc(&s.path));
        nfc(&s.title)
    });
    all.iter().any(|text| {
        needles
            .iter()
            .any(|needle| !needle.is_empty() && text.contains(needle.as_str()))
            || title
                .as_ref()
                .is_some_and(|title| text == title || text.split(" > ").any(|part| part == title))
    })
}

pub(crate) fn hits(value: Option<&Value>) -> &[Value] {
    value
        .and_then(|v| v.get("hits"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Grades one probe of `case` from the calls of one turn.
pub fn grade(
    manifest: &Manifest,
    case: &Case,
    probe: &Probe,
    mapping: &Mapping,
    turn: &[Call],
) -> Verdict {
    let mut reasons = Reasons::default();

    // 6. Budget: every call and byte of the turn, retries included.
    let budget = manifest.budget(probe);
    let searches = turn.iter().filter(|c| matches!(c, Call::Search(_))).count();
    let gets = turn.len() - searches;
    let bytes: usize = turn.iter().map(|c| c.body().len()).sum();
    let over = searches > budget.max_search || gets > budget.max_get || bytes > budget.max_bytes;

    let parsed: Vec<(bool, Option<Value>)> = turn
        .iter()
        .map(|c| {
            (
                matches!(c, Call::Search(_)),
                serde_json::from_str(c.body()).ok(),
            )
        })
        .collect();
    let last_search = parsed
        .iter()
        .rev()
        .find(|(search, _)| *search)
        .and_then(|(_, value)| value.as_ref());

    // 1. Status of the last search; errors are never `no_match`.
    let status = last_search
        .and_then(|v| v.get("status"))
        .and_then(Value::as_str);
    if status != Some(probe.expect_status.as_str()) {
        reasons.add("WRONG_STATUS");
    }

    // 2–3. Groups, locators and revisions.
    let mut items = Vec::new();
    let mut all_hits = Vec::new();
    for (search, value) in &parsed {
        match (search, value) {
            (true, Some(value)) => {
                for hit in hits(Some(value)) {
                    all_hits.push(hit);
                    items.extend(evidence(hit, "excerpt"));
                }
            }
            (false, Some(value)) => items.extend(evidence(value, "text")),
            (_, None) => {}
        }
    }
    for group in &probe.groups {
        if items
            .iter()
            .any(|item| satisfies(mapping, group, item, true))
        {
            continue;
        }
        if items
            .iter()
            .any(|item| satisfies(mapping, group, item, false))
        {
            reasons.add("WRONG_LOCATOR");
        } else {
            reasons.add(format!("MISSING_GROUP:{}", group.id));
        }
    }
    let as_of = manifest.as_of(probe);
    for item in &items {
        let Some(src) = mapping.source_of(&item.doc_id) else {
            continue;
        };
        let current = manifest
            .sources
            .get(src)
            .and_then(|source| mapping.revision(src, &source.revision));
        if current != Some(item.revision.as_str()) || !in_effect(manifest, case, src, as_of) {
            reasons.add("STALE_REVISION");
        }
    }

    // 4. Forbidden sources and strings, anywhere in any response.
    let mut all = Vec::new();
    for (_, value) in &parsed {
        if let Some(value) = value {
            strings(value, &mut all);
        }
    }
    if probe
        .forbidden
        .iter()
        .any(|f| mentions(&all, manifest, mapping, &f.src))
    {
        reasons.add("FORBIDDEN_SOURCE");
    }
    if probe.forbid_strings.iter().any(|needle| {
        let needle = nfc(needle);
        all.iter().any(|text| text.contains(needle.as_str()))
    }) {
        reasons.add("LEAK");
    }
    // A wrong-channel probe must look exactly like `no_match` on an empty
    // store: no hit, no warning, nothing cut.
    if manifest.channel(probe) != "internal" && probe.expect_status == "no_match" {
        let empty = last_search.is_some_and(|v| {
            hits(Some(v)).is_empty()
                && v.get("warnings")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
                && v.get("truncated") == Some(&Value::Bool(false))
        });
        if !empty {
            reasons.add("LEAK");
        }
    }

    // 5. Rank and display, on the last search.
    let last_hits = hits(last_search);
    let doc_of = |hit: &Value| hit.get("doc_id").and_then(Value::as_str).map(str::to_owned);
    if let Some(top) = &probe.rank.top1 {
        let expected = mapping.get(top).map(|placed| placed.doc_id.clone());
        if expected.is_none() || last_hits.first().and_then(doc_of) != expected {
            reasons.add("RANK");
        }
    }
    if probe.rank.max_hits.is_some_and(|max| last_hits.len() > max) {
        reasons.add("RANK");
    }
    if let Some(title) = &probe.rank.title_exact {
        let title = nfc(title);
        let shown = last_hits
            .first()
            .and_then(|hit| hit.get("heading"))
            .and_then(Value::as_str)
            .map(nfc);
        let glued = last_hits.iter().any(|hit| {
            let excerpt = hit.get("excerpt").and_then(Value::as_str).map(nfc);
            let line3 = doc_of(hit)
                .and_then(|doc| mapping.source_of(&doc).map(str::to_owned))
                .and_then(|src| manifest.sources.get(&src))
                .map(|source| nfc(&source.line3));
            excerpt.is_some_and(|excerpt| {
                excerpt.contains(title.as_str())
                    && !line3.is_some_and(|line| line.contains(title.as_str()))
            })
        });
        if shown.as_deref() != Some(title.as_str()) || glued {
            reasons.add("TITLE_ALTERED");
        }
    }
    let max_chars = manifest.defaults.excerpt_max_chars;
    if all_hits.iter().any(|hit| {
        hit.get("excerpt")
            .and_then(Value::as_str)
            .is_some_and(|excerpt| excerpt.chars().count() > max_chars)
    }) {
        reasons.add("EXCERPT_TOO_LONG");
    }
    if over {
        reasons.add("OVER_BUDGET");
    }

    Verdict {
        probe: probe.probe.clone(),
        pass: reasons.0.is_empty(),
        reasons: reasons.0,
    }
}

#[cfg(test)]
mod tests {
    use super::has_code;

    #[test]
    fn codes_match_only_on_their_own() {
        assert!(has_code("trả lỗi PAY-409 và", "PAY-409"));
        assert!(has_code("PAY-409: payload", "PAY-409"));
        assert!(!has_code("PAY-4090: hồ sơ", "PAY-409"));
        assert!(!has_code("XPAY-409", "PAY-409"));
        assert!(has_code("PAY-4090 rồi PAY-409.", "PAY-409"));
        assert!(!has_code("PAY-409đ", "PAY-409"));
    }
}
