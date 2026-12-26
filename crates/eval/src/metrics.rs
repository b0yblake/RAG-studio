//! K05 measures over the replies actually sent (`PLAN.md` K05, eval-spec
//! §5 "Tổng hợp theo K05"): Hit@3, Recall@3 by group, Complete@3 on the
//! excerpts of the three hits returned with the default k, Hit@5 and MRR@5
//! from a separate search with k = 5 stated explicitly. Probes without
//! evidence are counted apart (correct refusals, wrong acceptances, errors)
//! and stay out of the Hit and Complete denominators. A group counts as
//! covered by the same rule the grader uses: right document, revision and
//! lines, and every required literal and code in the quoted text.
//!
//! Fractions are kept as numerator and denominator; nothing here is
//! reported as a percentage only.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::grade::{evidence, hits, satisfies};
use crate::manifest::{Case, Manifest, Probe};
use crate::{Mapping, Verdict};

/// What one probe scored. `rank5` is the rank (from 1) of the first of the
/// five hits that covers any group.
#[derive(Debug, Clone, Serialize)]
pub struct ProbeScore {
    pub probe: String,
    pub category: String,
    pub expect_status: String,
    /// `mode_used` of the k = 3 reply (`None` when the reply was an error).
    pub mode_used: Option<String>,
    pub status: Option<String>,
    pub hits: usize,
    pub groups: usize,
    pub groups_at3: usize,
    pub complete_at3: bool,
    pub rank5: Option<usize>,
    pub pass: bool,
    pub reasons: Vec<String>,
}

impl ProbeScore {
    pub fn answerable(&self) -> bool {
        self.expect_status == "ok"
    }
}

/// Groups of `probe` covered by the hits of `reply` (the first `k` hits).
fn covered(mapping: &Mapping, probe: &Probe, reply: Option<&Value>, k: usize) -> Vec<bool> {
    let items: Vec<_> = hits(reply)
        .iter()
        .take(k)
        .filter_map(|hit| evidence(hit, "excerpt"))
        .collect();
    probe
        .groups
        .iter()
        .map(|group| {
            items
                .iter()
                .any(|item| satisfies(mapping, group, item, true))
        })
        .collect()
}

/// The rank of the first hit of `reply` that covers any group.
fn first_rank(mapping: &Mapping, probe: &Probe, reply: Option<&Value>) -> Option<usize> {
    hits(reply)
        .iter()
        .position(|hit| {
            evidence(hit, "excerpt").is_some_and(|item| {
                probe
                    .groups
                    .iter()
                    .any(|group| satisfies(mapping, group, &item, true))
            })
        })
        .map(|index| index + 1)
}

/// Scores one probe from its k = 3 reply (the one graded) and its k = 5
/// reply, both exactly as serialized.
pub fn score(
    case: &Case,
    probe: &Probe,
    mapping: &Mapping,
    verdict: &Verdict,
    reply_k3: &str,
    reply_k5: &str,
) -> ProbeScore {
    let k3: Option<Value> = serde_json::from_str(reply_k3).ok();
    let k5: Option<Value> = serde_json::from_str(reply_k5).ok();
    let field = |v: &Option<Value>, name: &str| {
        v.as_ref()
            .and_then(|v| v.get(name))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let groups = covered(mapping, probe, k3.as_ref(), 3);
    ProbeScore {
        probe: probe.probe.clone(),
        category: case.category.clone(),
        expect_status: probe.expect_status.clone(),
        mode_used: field(&k3, "mode_used"),
        status: field(&k3, "status"),
        hits: hits(k3.as_ref()).len(),
        groups: probe.groups.len(),
        groups_at3: groups.iter().filter(|g| **g).count(),
        complete_at3: !groups.is_empty() && groups.iter().all(|g| *g),
        rank5: first_rank(mapping, probe, k5.as_ref()).filter(|rank| *rank <= 5),
        pass: verdict.pass,
        reasons: verdict.reasons.clone(),
    }
}

/// A fraction, never reduced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Frac {
    pub num: usize,
    pub den: usize,
}

impl Frac {
    fn add(&mut self, hit: bool) {
        self.den += 1;
        if hit {
            self.num += 1;
        }
    }
}

impl std::fmt::Display for Frac {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}

/// K05 figures of a set of probes.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Summary {
    pub probes: usize,
    /// Probes with evidence: at least one group in the 3 hits sent.
    pub hit_at3: Frac,
    /// Groups covered over groups required, summed over probes with evidence.
    pub groups_at3: Frac,
    /// Mean over probes with evidence of the share of groups covered.
    pub recall_at3: f64,
    /// Every group covered in the excerpts of the 3 hits sent.
    pub complete_at3: Frac,
    pub hit_at5: Frac,
    /// Mean reciprocal rank of the first covering hit among 5.
    pub mrr_at5: f64,
    /// Probes without evidence answered `no_match` with no hit.
    pub refused: Frac,
    /// Probes without evidence that got hits anyway.
    pub accepted_wrongly: usize,
    /// Probes whose reply was an error or another status.
    pub errors: usize,
    /// Probes the K01 grader passed.
    pub passed: Frac,
    /// How many replies ran in each mode (`error` for no reply).
    pub modes: BTreeMap<String, usize>,
}

pub fn summarize<'a>(scores: impl IntoIterator<Item = &'a ProbeScore>) -> Summary {
    let mut s = Summary::default();
    let mut recall = 0.0;
    let mut rr = 0.0;
    for p in scores {
        s.probes += 1;
        s.passed.add(p.pass);
        *s.modes
            .entry(p.mode_used.clone().unwrap_or_else(|| "error".to_owned()))
            .or_default() += 1;
        if p.status.is_none() {
            s.errors += 1;
        }
        if p.answerable() {
            s.hit_at3.add(p.groups_at3 > 0);
            s.groups_at3.num += p.groups_at3;
            s.groups_at3.den += p.groups;
            if p.groups > 0 {
                recall += p.groups_at3 as f64 / p.groups as f64;
            }
            s.complete_at3.add(p.complete_at3);
            s.hit_at5.add(p.rank5.is_some());
            rr += p.rank5.map_or(0.0, |rank| 1.0 / rank as f64);
        } else if p.status.is_some() {
            let refused = p.status.as_deref() == Some("no_match") && p.hits == 0;
            s.refused.add(refused);
            if p.hits > 0 {
                s.accepted_wrongly += 1;
            }
        } else {
            s.refused.den += 1;
        }
    }
    if s.hit_at3.den > 0 {
        s.recall_at3 = recall / s.hit_at3.den as f64;
        s.mrr_at5 = rr / s.hit_at5.den as f64;
    }
    s
}

/// [`summarize`] for all probes and for each category.
pub fn by_category(scores: &[ProbeScore]) -> BTreeMap<String, Summary> {
    let mut out = BTreeMap::new();
    out.insert("all".to_owned(), summarize(scores));
    let mut categories: Vec<&str> = scores.iter().map(|p| p.category.as_str()).collect();
    categories.sort_unstable();
    categories.dedup();
    for category in categories {
        out.insert(
            category.to_owned(),
            summarize(scores.iter().filter(|p| p.category == category)),
        );
    }
    out
}

/// Least MRR@5 a reranker must add to stay on (PLAN L13-T03).
pub const RERANK_MIN_GAIN: f64 = 0.02;

/// One condition for keeping the reranker on, with both figures.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Condition {
    pub name: &'static str,
    pub rrf: f64,
    pub reranked: f64,
    pub met: bool,
}

/// PLAN L13-T03 over two runs of the same probes on the same snapshot, one
/// in RRF order and one reranked: MRR@5 up by [`RERANK_MIN_GAIN`], and
/// nothing lost. The time it takes is judged apart. Runs of other probes,
/// or with errors, meet no condition.
pub fn keep_reranker(rrf: &Summary, reranked: &Summary) -> Vec<Condition> {
    let comparable = rrf.probes > 0
        && rrf.probes == reranked.probes
        && rrf.errors == 0
        && reranked.errors == 0
        && (rrf.hit_at5.den, rrf.refused.den) == (reranked.hit_at5.den, reranked.refused.den);
    let condition = |name, rrf: f64, reranked: f64, met: bool| Condition {
        name,
        rrf,
        reranked,
        met: met && comparable,
    };
    let count = |f: &Frac| f.num as f64;
    let no_less = |name, rrf: &Frac, reranked: &Frac| {
        condition(name, count(rrf), count(reranked), reranked.num >= rrf.num)
    };
    vec![
        condition(
            "mrr_at5",
            rrf.mrr_at5,
            reranked.mrr_at5,
            // Sums of simple fractions: allow for the last bits.
            reranked.mrr_at5 - rrf.mrr_at5 >= RERANK_MIN_GAIN - 1e-9,
        ),
        no_less("hit_at5", &rrf.hit_at5, &reranked.hit_at5),
        no_less("complete_at3", &rrf.complete_at3, &reranked.complete_at3),
        no_less("refused", &rrf.refused, &reranked.refused),
        condition(
            "accepted_wrongly",
            rrf.accepted_wrongly as f64,
            reranked.accepted_wrongly as f64,
            reranked.accepted_wrongly <= rrf.accepted_wrongly,
        ),
    ]
}

/// The probes of `manifest` in order, with their case.
pub fn probes(manifest: &Manifest) -> Vec<(&Case, &Probe)> {
    manifest.probes().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(category: &str, expect: &str) -> ProbeScore {
        ProbeScore {
            probe: "P".to_owned(),
            category: category.to_owned(),
            expect_status: expect.to_owned(),
            mode_used: Some("hybrid".to_owned()),
            status: Some("ok".to_owned()),
            hits: 3,
            groups: 2,
            groups_at3: 2,
            complete_at3: true,
            rank5: Some(1),
            pass: true,
            reasons: Vec::new(),
        }
    }

    #[test]
    fn a_reranker_stays_only_when_it_gains_enough_and_loses_nothing() {
        let rrf = Summary {
            probes: 45,
            hit_at5: Frac { num: 26, den: 36 },
            complete_at3: Frac { num: 25, den: 36 },
            mrr_at5: 0.70,
            refused: Frac { num: 9, den: 9 },
            ..Summary::default()
        };
        let mut better = rrf.clone();
        better.mrr_at5 = 0.72;
        let missed = |reranked: &Summary| -> Vec<&str> {
            keep_reranker(&rrf, reranked)
                .iter()
                .filter(|c| !c.met)
                .map(|c| c.name)
                .collect()
        };
        assert!(missed(&better).is_empty(), "0.02 is enough");
        let change = |f: fn(&mut Summary)| {
            let mut other = better.clone();
            f(&mut other);
            missed(&other)
        };
        assert_eq!(change(|s| s.mrr_at5 = 0.7199), ["mrr_at5"]);
        assert_eq!(change(|s| s.hit_at5.num = 25), ["hit_at5"]);
        assert_eq!(change(|s| s.complete_at3.num = 24), ["complete_at3"]);
        assert_eq!(change(|s| s.refused.num = 8), ["refused"]);
        assert_eq!(change(|s| s.accepted_wrongly = 1), ["accepted_wrongly"]);
        // Another set of probes, or errors, compare nothing.
        assert_eq!(change(|s| s.probes = 44).len(), 5);
        assert_eq!(change(|s| s.errors = 1).len(), 5);
    }

    /// Worked by hand: three probes with evidence (ranks 1, 2, none; groups
    /// 2/2, 1/2, 0/2), one refusal, one wrong acceptance, one error.
    #[test]
    fn figures_match_a_hand_count() {
        let mut half = probe("multi_condition", "ok");
        half.groups_at3 = 1;
        half.complete_at3 = false;
        half.rank5 = Some(2);
        half.pass = false;
        let mut miss = probe("code", "ok");
        miss.groups_at3 = 0;
        miss.complete_at3 = false;
        miss.rank5 = None;
        miss.pass = false;
        let mut refused = probe("no_evidence", "no_match");
        refused.status = Some("no_match".to_owned());
        refused.hits = 0;
        refused.groups = 0;
        let mut accepted = probe("no_evidence", "no_match");
        accepted.groups = 0;
        accepted.pass = false;
        let mut error = probe("no_evidence", "no_match");
        error.status = None;
        error.mode_used = None;
        error.hits = 0;
        error.groups = 0;
        error.pass = false;
        let all = [probe("code", "ok"), half, miss, refused, accepted, error];

        let s = summarize(&all);
        assert_eq!(s.probes, 6);
        assert_eq!(s.hit_at3, Frac { num: 2, den: 3 });
        assert_eq!(s.groups_at3, Frac { num: 3, den: 6 });
        assert!((s.recall_at3 - 0.5).abs() < 1e-9, "(1 + 0.5 + 0) / 3");
        assert_eq!(s.complete_at3, Frac { num: 1, den: 3 });
        assert_eq!(s.hit_at5, Frac { num: 2, den: 3 });
        assert!((s.mrr_at5 - 0.5).abs() < 1e-9, "(1 + 1/2 + 0) / 3");
        // The error is a failed refusal, never a correct one.
        assert_eq!(s.refused, Frac { num: 1, den: 3 });
        assert_eq!(s.accepted_wrongly, 1);
        assert_eq!(s.errors, 1);
        assert_eq!(s.passed, Frac { num: 2, den: 6 });
        assert_eq!(s.modes.get("hybrid"), Some(&5));
        assert_eq!(s.modes.get("error"), Some(&1));
    }

    /// A keyword fallback stays a keyword reply in the counts.
    #[test]
    fn modes_count_what_really_ran() {
        let mut fallback = probe("code", "ok");
        fallback.mode_used = Some("keyword".to_owned());
        let s = summarize(&[probe("code", "ok"), fallback]);
        assert_eq!(s.modes.get("hybrid"), Some(&1));
        assert_eq!(s.modes.get("keyword"), Some(&1));
    }

    #[test]
    fn groups_are_summed_apart_and_together() {
        let all = [
            probe("code", "ok"),
            probe("vi_en", "ok"),
            probe("vi_en", "ok"),
        ];
        let by = by_category(&all);
        assert_eq!(by["all"].hit_at3, Frac { num: 3, den: 3 });
        assert_eq!(by["code"].hit_at3, Frac { num: 1, den: 1 });
        assert_eq!(by["vi_en"].hit_at3, Frac { num: 2, den: 2 });
        assert_eq!(by.len(), 3);
    }

    #[test]
    fn no_probe_with_evidence_gives_zero_not_nan() {
        let mut refused = probe("no_evidence", "no_match");
        refused.status = Some("no_match".to_owned());
        refused.hits = 0;
        let s = summarize(&[refused]);
        assert_eq!(s.hit_at3, Frac { num: 0, den: 0 });
        assert_eq!(s.mrr_at5, 0.0);
        assert_eq!(s.refused, Frac { num: 1, den: 1 });
    }
}
