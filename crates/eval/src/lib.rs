//! K01 retrieval grader (L03-T05; `docs/quality/eval-spec.md` §5–6).
//!
//! [`manifest`] reads the evaluation manifest and checks every reference
//! in it. [`grade`] gives each probe `PASS` or `FAIL` with reason codes
//! from the serialized tool responses of one turn: status, evidence groups
//! with the exact revision and lines, forbidden sources and strings, rank
//! and display rules, and the data budget. It never reads the wording of an
//! answer, and only synthetic data goes through it. [`metrics`] adds the
//! K05 figures (L07-T04) over the same replies.

pub mod grade;
pub mod manifest;
pub mod metrics;

pub use grade::{Call, Mapping, Verdict, grade};
pub use manifest::Manifest;
