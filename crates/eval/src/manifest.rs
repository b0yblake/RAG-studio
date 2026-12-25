//! The evaluation manifest (`rag-studio/eval-manifest@1`,
//! `docs/quality/eval-spec.md` §3). Unknown fields are refused so a typo in
//! a label cannot silently turn a check off.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

pub const SCHEMA: &str = "rag-studio/eval-manifest@1";
const STATUSES: [&str; 4] = ["ok", "no_match", "conflict", "insufficient_evidence"];
const CHANNELS: [&str; 3] = ["internal", "claude_cloud", "chatgpt"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: String,
    pub manifest_id: String,
    pub created: String,
    pub created_in: String,
    pub split: String,
    pub data: String,
    #[serde(default)]
    pub notes: Vec<String>,
    pub cloud_approval: String,
    /// Every case runs over one store holding all `sources`, as one project
    /// would (the 60-case set, eval-spec §8); `cases[].store` is then empty.
    /// Absent or false: each case has its own store (the 12 seed cases).
    #[serde(default)]
    pub shared_store: bool,
    pub defaults: Defaults,
    pub sources: BTreeMap<String, Source>,
    pub cases: Vec<Case>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    pub project: String,
    pub principal: String,
    pub role: String,
    pub channel: String,
    pub as_of: String,
    pub k: usize,
    pub excerpt_max_chars: usize,
    pub file_layout: String,
    pub budget_single: Budget,
    pub budget_multi: Budget,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub max_search: usize,
    pub max_get: usize,
    pub max_bytes: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub path: String,
    pub title: String,
    pub line3: String,
    pub revision: String,
    pub state: String,
    pub effective_from: String,
    pub effective_to: Option<String>,
    pub allowed_channels: Vec<String>,
    pub relations: Vec<Relation>,
}

impl Source {
    /// The fixture file: `# <title>`, a blank line, the content on line 3.
    pub fn document_text(&self) -> String {
        format!("# {}\n\n{}\n", self.title, self.line3)
    }

    /// Declared relations of one type (`requires`, `supersedes`).
    pub fn targets<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.relations
            .iter()
            .filter(move |r| r.approved && r.kind == kind)
            .map(|r| r.target.as_str())
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relation {
    #[serde(rename = "type")]
    pub kind: String,
    pub target: String,
    pub approved: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub category: String,
    pub family: String,
    pub time_sensitive: bool,
    pub request: String,
    pub store: Vec<String>,
    pub probes: Vec<Probe>,
    pub answer_rules: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Probe {
    pub probe: String,
    #[serde(default)]
    pub as_of: Option<String>,
    #[serde(default)]
    pub channel: Option<String>,
    #[serde(default)]
    pub principal: Option<String>,
    pub expect_status: String,
    pub budget: String,
    pub groups: Vec<Group>,
    pub forbidden: Vec<Forbidden>,
    pub forbid_strings: Vec<String>,
    pub rank: Rank,
    pub stop: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub id: String,
    pub fact: String,
    pub accept: Vec<Accept>,
    pub must_contain: Vec<String>,
    pub must_contain_code: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Accept {
    pub src: String,
    pub rev: String,
    /// First and last line, both included.
    pub lines: [usize; 2],
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forbidden {
    pub src: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rank {
    #[serde(default)]
    pub top1: Option<String>,
    #[serde(default)]
    pub title_exact: Option<String>,
    #[serde(default)]
    pub max_hits: Option<usize>,
}

impl Manifest {
    /// Parses and checks every reference of the manifest.
    pub fn parse(json: &str) -> Result<Self, String> {
        let manifest: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        manifest.check()?;
        Ok(manifest)
    }

    fn check(&self) -> Result<(), String> {
        if self.schema != SCHEMA {
            return Err(format!("schema {} is not {SCHEMA}", self.schema));
        }
        let known = |src: &str, at: &str| {
            if self.sources.contains_key(src) {
                Ok(())
            } else {
                Err(format!("{at}: unknown source {src}"))
            }
        };
        for (key, source) in &self.sources {
            for relation in &source.relations {
                known(&relation.target, key)?;
                if !["requires", "supersedes"].contains(&relation.kind.as_str()) {
                    return Err(format!("{key}: relation {}", relation.kind));
                }
            }
        }
        let mut probes = BTreeSet::new();
        for case in &self.cases {
            if self.shared_store && !case.store.is_empty() {
                return Err(format!("{}: a shared store has no case store", case.id));
            }
            for src in &case.store {
                known(src, &case.id)?;
            }
            for probe in &case.probes {
                let at = probe.probe.as_str();
                if !probes.insert(at) {
                    return Err(format!("{at}: probe id repeated"));
                }
                if !STATUSES.contains(&probe.expect_status.as_str()) {
                    return Err(format!("{at}: status {}", probe.expect_status));
                }
                if !["single", "multi"].contains(&probe.budget.as_str()) {
                    return Err(format!("{at}: budget {}", probe.budget));
                }
                if !CHANNELS.contains(&self.channel(probe)) {
                    return Err(format!("{at}: channel {}", self.channel(probe)));
                }
                let mut groups = BTreeSet::new();
                for group in &probe.groups {
                    if !groups.insert(group.id.as_str()) {
                        return Err(format!("{at}: group {} repeated", group.id));
                    }
                    if group.accept.is_empty() {
                        return Err(format!("{at}: group {} accepts nothing", group.id));
                    }
                    for accept in &group.accept {
                        known(&accept.src, at)?;
                        if !self.shared_store && !case.store.contains(&accept.src) {
                            return Err(format!("{at}: {} not in the case store", accept.src));
                        }
                        if accept.lines[0] == 0 || accept.lines[0] > accept.lines[1] {
                            return Err(format!("{at}: lines {:?}", accept.lines));
                        }
                    }
                }
                for forbidden in &probe.forbidden {
                    known(&forbidden.src, at)?;
                }
                if let Some(top) = &probe.rank.top1 {
                    known(top, at)?;
                }
            }
        }
        Ok(())
    }

    /// The sources loaded for `case`: all of them in a shared store.
    pub fn store_of<'a>(&'a self, case: &'a Case) -> Vec<&'a str> {
        if self.shared_store {
            self.sources.keys().map(String::as_str).collect()
        } else {
            case.store.iter().map(String::as_str).collect()
        }
    }

    /// Every probe with its case, in manifest order.
    pub fn probes(&self) -> impl Iterator<Item = (&Case, &Probe)> {
        self.cases
            .iter()
            .flat_map(|case| case.probes.iter().map(move |probe| (case, probe)))
    }

    pub fn as_of<'a>(&'a self, probe: &'a Probe) -> &'a str {
        probe.as_of.as_deref().unwrap_or(&self.defaults.as_of)
    }

    pub fn channel<'a>(&'a self, probe: &'a Probe) -> &'a str {
        probe.channel.as_deref().unwrap_or(&self.defaults.channel)
    }

    pub fn principal<'a>(&'a self, probe: &'a Probe) -> &'a str {
        probe
            .principal
            .as_deref()
            .unwrap_or(&self.defaults.principal)
    }

    pub fn budget(&self, probe: &Probe) -> Budget {
        if probe.budget == "multi" {
            self.defaults.budget_multi
        } else {
            self.defaults.budget_single
        }
    }
}
