//! K01 baseline of the L03 keyword search: every case of the seed manifest
//! is loaded from its `sources` into a project of its own, every probe runs
//! through the real search (scope, K03 effect, ranking) and its serialized
//! reply is graded by `rag-eval`. Synthetic data only.
//!
//! The baseline is recorded, not tuned: R09 and R10 need a calibrated
//! relevance threshold (eval-spec §4 traps, L07), so they fail here with
//! `WRONG_STATUS`. Any other failure, or R09/R10 starting to pass, changes
//! the baseline and must be looked at.

#[path = "../../documents/tests/common/mod.rs"]
mod common;

use std::collections::BTreeMap;

use common::Lab;
use rag_auth::Principal;
use rag_auth::policy::Role;
use rag_documents::rules::{self, NewRuleVersion, Origin};
use rag_documents::service::{self, NewDocument};
use rag_eval::grade::{Call, Mapping, Verdict, grade};
use rag_eval::manifest::{Case, Manifest};
use rag_search::Channel;
use rag_search::service::{SearchRequest, search};
use rag_search::wire::SearchReply;

const MANIFEST: &str = include_str!("../../../docs/quality/seed-manifest.json");
const BASE: &str = "https://hub.lab.test:8443";
/// Probes the L03 keyword search is known to fail, and why.
const KNOWN_FAILURES: [(&str, &str); 2] = [("R09", "WRONG_STATUS"), ("R10", "WRONG_STATUS")];

struct Seed {
    lab: Lab,
    operator: Principal,
    admin: Principal,
    reader: Principal,
}

impl Seed {
    fn new(manifest: &Manifest) -> Self {
        let lab = Lab::new();
        let operator = lab.operator();
        let admin = lab.user(&operator, "seed-admin");
        let reader = lab.user(&operator, &manifest.defaults.principal);
        Self {
            lab,
            operator,
            admin,
            reader,
        }
    }

    fn create(&self, project: &str, path: &str, text: &str) -> (String, String) {
        let (admin, project, path, text) = (
            self.admin.clone(),
            project.to_owned(),
            path.to_owned(),
            text.to_owned(),
        );
        let (doc, draft) = self
            .lab
            .write(move |tx| {
                service::create_document(
                    tx,
                    &admin,
                    &project,
                    &NewDocument {
                        path: &path,
                        media_type: None,
                        content: &text,
                        sha256: None,
                        restricted: false,
                    },
                    None,
                )
            })
            .expect("create");
        let revision = self.lab.publish(&draft.id);
        (doc.id, revision)
    }

    #[allow(clippy::too_many_arguments)]
    fn approve(
        &self,
        project: &str,
        rule_id: &str,
        doc: &str,
        from: &str,
        to: Option<&str>,
        supersedes: Option<&str>,
        requires: Vec<String>,
    ) -> String {
        let (admin, project, rule_id, doc, from) = (
            self.admin.clone(),
            project.to_owned(),
            rule_id.to_owned(),
            doc.to_owned(),
            from.to_owned(),
        );
        let (to, supersedes) = (to.map(str::to_owned), supersedes.map(str::to_owned));
        self.lab
            .write(move |tx| {
                let requires: Vec<&str> = requires.iter().map(String::as_str).collect();
                rules::approve(
                    tx,
                    &admin,
                    &project,
                    &NewRuleVersion {
                        rule_id: &rule_id,
                        scope: "seed",
                        document_id: &doc,
                        effective_from: &from,
                        effective_to: to.as_deref(),
                        supersedes: supersedes.as_deref(),
                        requires: &requires,
                        origin: Origin::Approved,
                    },
                    None,
                )
            })
            .expect("approve")
            .id
    }

    /// Loads one case's store from `sources` into a new project; returns
    /// the project and where each source landed.
    fn load(&self, manifest: &Manifest, case: &Case) -> (String, Mapping) {
        let project = self
            .lab
            .project(&self.operator, &format!("seed {}", case.id), &self.admin);
        self.lab
            .add(&self.admin, &project, &self.reader, Role::Reader);
        let mut docs: BTreeMap<&str, String> = BTreeMap::new();
        let mut mapping = Mapping::default();
        for src in &case.store {
            let source = &manifest.sources[src];
            let (doc, revision) = self.create(&project, &source.path, &source.document_text());
            // Cloud sharing waits for the user's approval (`cloud_approval`):
            // every seed source stays `internal_only` until then.
            mapping.insert(src, &doc, &[(&source.revision, &revision)]);
            docs.insert(src, doc);
        }
        let requires = |src: &str| -> Vec<String> {
            manifest.sources[src]
                .targets("requires")
                .filter_map(|target| docs.get(target).cloned())
                .collect()
        };
        // Rule versions: a superseded source first, then the one replacing
        // it, then every other source that requires an exception.
        let mut versions: BTreeMap<&str, (String, String)> = BTreeMap::new();
        for src in &case.store {
            let source = &manifest.sources[src];
            for target in source.targets("supersedes") {
                if !docs.contains_key(target) {
                    continue;
                }
                let rule_id = format!("rule-{target}");
                if !versions.contains_key(target) {
                    let t = &manifest.sources[target];
                    let id = self.approve(
                        &project,
                        &rule_id,
                        &docs[target],
                        &t.effective_from,
                        t.effective_to.as_deref(),
                        None,
                        requires(target),
                    );
                    versions.insert(target, (rule_id.clone(), id));
                }
                let replaced = versions[target].1.clone();
                let id = self.approve(
                    &project,
                    &rule_id,
                    &docs[src.as_str()],
                    &source.effective_from,
                    source.effective_to.as_deref(),
                    Some(&replaced),
                    requires(src),
                );
                versions.insert(src, (rule_id, id));
            }
        }
        for src in &case.store {
            let source = &manifest.sources[src];
            if versions.contains_key(src.as_str()) || source.targets("requires").next().is_none() {
                continue;
            }
            let id = self.approve(
                &project,
                &format!("rule-{src}"),
                &docs[src.as_str()],
                &source.effective_from,
                source.effective_to.as_deref(),
                None,
                requires(src),
            );
            versions.insert(src, (format!("rule-{src}"), id));
        }
        (project, mapping)
    }
}

fn channel(name: &str) -> Channel {
    match name {
        "claude_cloud" => Channel::ClaudeCloud,
        "chatgpt" => Channel::Chatgpt,
        _ => Channel::Internal,
    }
}

#[test]
fn the_seed_cases_through_the_real_search_match_the_recorded_baseline() {
    let manifest = Manifest::parse(MANIFEST).expect("manifest");
    let seed = Seed::new(&manifest);
    let mut verdicts: Vec<Verdict> = Vec::new();
    for case in &manifest.cases {
        let (project, mapping) = seed.load(&manifest, case);
        for probe in &case.probes {
            assert_eq!(manifest.principal(probe), seed.reader.login);
            let reply = seed.lab.read(|conn| {
                search(
                    conn,
                    &seed.reader,
                    &project,
                    channel(manifest.channel(probe)),
                    &SearchRequest {
                        query: &case.request,
                        k: Some(manifest.defaults.k),
                        ..SearchRequest::default()
                    },
                    BASE,
                    manifest.as_of(probe),
                )
            });
            let body = match reply {
                Ok(found) => serde_json::to_string(&SearchReply::from(found)).expect("json"),
                Err(error) => format!("{{\"error\":\"{error}\"}}"),
            };
            verdicts.push(grade(
                &manifest,
                case,
                probe,
                &mapping,
                &[Call::Search(body)],
            ));
        }
    }
    let table: Vec<String> = verdicts
        .iter()
        .map(|v| {
            format!(
                "{:<13} {} {}",
                v.probe,
                if v.pass { "PASS" } else { "FAIL" },
                v.reasons.join(",")
            )
        })
        .collect();
    let table = table.join("\n");
    println!("{table}");
    assert_eq!(verdicts.len(), 15, "{table}");
    for verdict in &verdicts {
        match KNOWN_FAILURES.iter().find(|(id, _)| *id == verdict.probe) {
            Some((_, reason)) => assert!(
                !verdict.pass && verdict.reasons.iter().any(|r| r == reason),
                "baseline changed for {}:\n{table}",
                verdict.probe
            ),
            None => assert!(verdict.pass, "{} fails:\n{table}", verdict.probe),
        }
    }
}
