//! What chosen code uses that was not chosen, asked of CodeGraph (L11-T03).
//!
//! Only when the repository already has a CodeGraph index and the
//! `codegraph` command is installed. This never makes, updates or copies an
//! index: the one command it ever runs is `callees`, which reads. The
//! answers stay on this machine and only help a person choose; the Hub gets
//! neither them nor the index.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rag_bridge::connect::{run_to_end, without_window};
use rag_parser::{Language, outline};
use serde::{Deserialize, Serialize};

use crate::SyncError;
use crate::disk::{entry_flags, shown};
use crate::place::Place;
use crate::rules::SourceKind;
use crate::scan::{read_checked, scan};

const INDEX_FOLDER: &str = ".codegraph";
/// Symbols asked about at once: each is a program started.
const MAX_SYMBOLS: usize = 40;
const WORKERS: usize = 4;
const ONE_LIMIT: Duration = Duration::from_secs(8);
const ALL_LIMIT: Duration = Duration::from_secs(20);
/// Users of one file that are named.
const SHOWN_USERS: usize = 3;

/// Whether relations can be asked about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Graph {
    /// The repository has no index. None is made.
    NoIndex,
    /// It has one, but the command to read it is not installed.
    NoTool,
    Ready,
}

/// A file the chosen ones use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Related {
    pub rel: String,
    /// Symbols of the chosen files that use it.
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Relations {
    pub related: Vec<Related>,
    /// How many of the symbols in the chosen files were asked about.
    pub asked: usize,
    pub symbols: usize,
    /// Files changed since the index was made.
    pub outdated: bool,
}

/// `codegraph` on `path_var`. Only absolute folders count: the command must
/// not come from the repository that is being looked at.
pub fn find_tool(path_var: Option<OsString>) -> Option<PathBuf> {
    let path_var = path_var?;
    std::env::split_paths(&path_var)
        .filter(|folder| folder.is_absolute())
        .flat_map(|folder| ["codegraph.exe", "codegraph.cmd"].map(|name| folder.join(name)))
        .find(|file| file.is_file())
}

/// What can be asked about `place`.
pub fn graph_of(place: &Place, tool: Option<&Path>) -> Graph {
    // A link would be somebody else's index.
    let own = std::fs::symlink_metadata(place.root.join(INDEX_FOLDER))
        .is_ok_and(|meta| meta.is_dir() && !entry_flags(&meta).0);
    if place.kind != SourceKind::Code || !own {
        Graph::NoIndex
    } else if tool.is_none() {
        Graph::NoTool
    } else {
        Graph::Ready
    }
}

/// The part of `codegraph callees --json` that is used.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    #[serde(default)]
    callees: Vec<Callee>,
    #[serde(default)]
    changed_on_disk: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Callee {
    file_path: String,
}

struct Question {
    rel: String,
    /// The name asked for, and the way it is shown.
    name: String,
    shown: String,
}

/// A name that cannot be taken for an option of the command.
fn askable(name: &str) -> bool {
    name.chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '$'))
}

/// The symbols of the chosen files that can be asked about.
fn questions(place: &Place, chosen: &[String]) -> Vec<Question> {
    let mut out = Vec::new();
    for rel in chosen {
        let found = Language::of(rel).and_then(|language| {
            let text = read_checked(place, rel).ok()?;
            outline(language, &text)
        });
        let symbols = found.unwrap_or_default();
        for (index, symbol) in symbols.iter().enumerate() {
            let holds_others = symbols.iter().any(|s| s.parent == Some(index));
            if holds_others || !askable(&symbol.name) {
                continue;
            }
            let shown = match symbol.parent {
                Some(at) => format!("{} > {}", symbols[at].name, symbol.name),
                None => symbol.name.clone(),
            };
            out.push(Question {
                rel: rel.clone(),
                name: symbol.name.clone(),
                shown,
            });
        }
    }
    out
}

fn ask(tool: &Path, place: &Place, question: &Question) -> Option<Answer> {
    let mut command = Command::new(tool);
    // Started from its own folder: a command file looks for programs in the
    // current one first, and the repository could hold a `node.exe`.
    command.current_dir(tool.parent()?);
    without_window(&mut command)
        .args(["callees", &question.name, "--file", &question.rel])
        .args(["--path", &shown(&place.root)])
        .args(["--limit", "50", "--json"])
        // Nothing about this repository leaves the machine, and no
        // background server is left behind.
        .env("CODEGRAPH_TELEMETRY", "0")
        .env("DO_NOT_TRACK", "1")
        .env("CODEGRAPH_NO_DAEMON", "1");
    let ran = run_to_end(command, ONE_LIMIT).ok()?;
    if ran.code != Some(0) {
        return None;
    }
    // A symbol the index does not know is told in words, not in JSON.
    serde_json::from_str(&ran.stdout).ok()
}

/// Files `chosen` uses that a preview of `place` offers and that are not
/// among them.
pub fn relations(
    place: &Place,
    chosen: &[String],
    tool: Option<&Path>,
) -> Result<Relations, SyncError> {
    let tool = match (graph_of(place, tool), tool) {
        (Graph::Ready, Some(tool)) => tool,
        (Graph::NoTool, _) => {
            return Err(SyncError::new(
                "no_codegraph",
                "the codegraph command is not installed",
            ));
        }
        _ => {
            return Err(SyncError::new(
                "no_codegraph_index",
                "the repository has no CodeGraph index, and none is made",
            ));
        }
    };
    let offered: BTreeSet<String> = scan(place)?.files.into_iter().map(|f| f.rel).collect();
    let chosen: Vec<String> = chosen
        .iter()
        .filter(|rel| offered.contains(*rel))
        .cloned()
        .collect();
    let mut asked = questions(place, &chosen);
    let symbols = asked.len();
    asked.truncate(MAX_SYMBOLS);

    let started = Instant::now();
    let next = Mutex::new(asked.iter());
    let answers = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..WORKERS {
            scope.spawn(|| {
                while started.elapsed() < ALL_LIMIT {
                    let question = next.lock().ok().and_then(|mut left| left.next());
                    let Some(question) = question else { return };
                    if let Some(answer) = ask(tool, place, question)
                        && let Ok(mut answers) = answers.lock()
                    {
                        answers.push((question, answer));
                    }
                }
            });
        }
    });
    let answers = answers.into_inner().unwrap_or_default();
    if answers.is_empty() && symbols > 0 {
        return Err(SyncError::new(
            "codegraph_failed",
            "codegraph gave no answer that could be read",
        ));
    }

    let mut related: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut outdated = false;
    for (question, answer) in &answers {
        outdated |= !answer.changed_on_disk.is_empty();
        for callee in &answer.callees {
            let rel = callee.file_path.replace('\\', "/");
            if offered.contains(&rel) && !chosen.contains(&rel) {
                related
                    .entry(rel)
                    .or_default()
                    .insert(question.shown.clone());
            }
        }
    }
    Ok(Relations {
        related: related
            .into_iter()
            .map(|(rel, users)| Related {
                rel,
                used_by: users.into_iter().take(SHOWN_USERS).collect(),
            })
            .collect(),
        asked: answers.len(),
        symbols,
        outdated,
    })
}
