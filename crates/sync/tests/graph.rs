//! L11-T03: CodeGraph is only read, and only where a repository already has
//! its index. The command is a stand-in that writes down how it was called
//! and answers from files; the real one is tried by a person (UAT).
#![cfg(windows)]

#[path = "common/tree.rs"]
#[allow(dead_code)]
mod tree;

use std::path::{Path, PathBuf};

use rag_sync::graph::{Graph, Related, find_tool, graph_of, relations};
use rag_sync::{Place, SourceKind};
use tree::{Tree, write};

const PAY: &str = "src/pay.ts";

/// `src/pay.ts` uses `src/db.ts`, `src/log.ts` and a file that is never
/// offered.
fn repository() -> Tree {
    let tree = Tree::new();
    write(
        &tree.file(PAY),
        "export class PaymentService {\n  close(day) {\n    return db.close(day);\n  }\n  'odd name'() {}\n}\nexport function report() {\n  log();\n}\n",
    );
    for rel in [
        "src/db.ts",
        "src/log.ts",
        "src/other.ts",
        "src/env.generated.ts",
    ] {
        write(&tree.file(rel), "export const x = 1;\n");
    }
    tree
}

struct Tool {
    dir: tempfile::TempDir,
}

impl Tool {
    /// Answers `callees <symbol>` with `<symbol>.json`, or in words.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tmp");
        write(
            &dir.path().join("codegraph.cmd"),
            "@echo off\r\n>\"%~dp0%2.call\" echo %* ^| %CODEGRAPH_TELEMETRY%%DO_NOT_TRACK%%CODEGRAPH_NO_DAEMON% ^| %CD%\r\nif exist \"%~dp0%2.json\" (type \"%~dp0%2.json\") else (echo Symbol not found)\r\n",
        );
        Self { dir }
    }

    fn path(&self) -> PathBuf {
        find_tool(Some(self.dir.path().into())).expect("found on PATH")
    }

    fn answer(&self, symbol: &str, files: &[&str], extra: &str) {
        let callees: Vec<String> = files
            .iter()
            .map(|rel| {
                format!(r#"{{"name":"n","kind":"function","filePath":"{rel}","startLine":1}}"#)
            })
            .collect();
        let text = format!(
            r#"{{"symbol":"{symbol}","callees":[{}]{extra},"total":1}}"#,
            callees.join(",")
        );
        write(&self.dir.path().join(format!("{symbol}.json")), &text);
    }

    fn calls(&self) -> Vec<String> {
        // One file per call: they run side by side.
        let mut lines: Vec<String> = std::fs::read_dir(self.dir.path())
            .expect("dir")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "call"))
            .map(|path| {
                std::fs::read_to_string(path)
                    .expect("call")
                    .trim()
                    .to_owned()
            })
            .collect();
        lines.sort();
        lines
    }
}

fn code(tree: &Tree) -> Place {
    Place::choose(SourceKind::Code, &tree.root(), None).expect("place")
}

fn every_file(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.push((path.clone(), Vec::new()));
            out.extend(every_file(&path));
        } else {
            out.push((path.clone(), std::fs::read(&path).expect("read")));
        }
    }
    out.sort();
    out
}

#[test]
fn without_an_index_nothing_is_run_and_none_is_made() {
    let tree = repository();
    let tool = Tool::new();
    let before = every_file(&tree.root());
    let place = code(&tree);
    assert_eq!(graph_of(&place, Some(&tool.path())), Graph::NoIndex);
    let refused = relations(&place, &[PAY.into()], Some(&tool.path())).expect_err("no index");
    assert_eq!(refused.code, "no_codegraph_index");
    assert_eq!(tool.calls(), [""; 0]);
    assert_eq!(every_file(&tree.root()), before);

    // An index without the command to read it is said to be just that.
    std::fs::create_dir(tree.file(".codegraph")).expect("mkdir");
    assert_eq!(graph_of(&place, None), Graph::NoTool);
    let refused = relations(&place, &[PAY.into()], None).expect_err("no tool");
    assert_eq!(refused.code, "no_codegraph");
    // Documents have no relations to ask about.
    let docs = Place::choose(SourceKind::Docs, &tree.root(), None).expect("docs");
    assert_eq!(graph_of(&docs, Some(&tool.path())), Graph::NoIndex);
}

#[test]
fn an_index_tells_what_the_chosen_files_use_and_is_only_read() {
    let tree = repository();
    write(&tree.file(".codegraph/codegraph.db"), "index");
    let before = every_file(&tree.root());
    let tool = Tool::new();
    tool.answer(
        "close",
        &["src/db.ts", PAY, "src/env.generated.ts", "../outside.ts"],
        "",
    );
    tool.answer(
        "report",
        &["src/log.ts", "src\\\\db.ts"],
        r#","changedOnDisk":["src/pay.ts"]"#,
    );
    let place = code(&tree);
    assert_eq!(graph_of(&place, Some(&tool.path())), Graph::Ready);
    let found = relations(&place, &[PAY.into()], Some(&tool.path())).expect("relations");
    let related = |rel: &str, users: &[&str]| Related {
        rel: rel.into(),
        used_by: users.iter().map(|user| (*user).to_owned()).collect(),
    };
    // Neither the chosen file, nor what a preview does not offer.
    assert_eq!(
        found.related,
        [
            related("src/db.ts", &["PaymentService > close", "report"]),
            related("src/log.ts", &["report"]),
        ]
    );
    assert_eq!((found.asked, found.symbols, found.outdated), (2, 2, true));

    // `callees` and nothing else, silent, and not from the repository.
    let calls = tool.calls();
    assert_eq!(calls.len(), 2);
    let root = rag_sync::disk::shown(&place.root);
    for (call, symbol) in calls.iter().zip(["close", "report"]) {
        assert!(
            call.starts_with(&format!("callees {symbol} --file {PAY} --path ")),
            "{call}"
        );
        assert!(call.contains(" --json | 011 | "), "{call}");
        assert!(!call.ends_with(&root), "{call}");
    }
    assert_eq!(
        every_file(&tree.root()),
        before,
        "the repository is untouched"
    );
}

#[test]
fn a_command_that_gives_nothing_readable_is_a_failure_not_an_empty_answer() {
    let tree = repository();
    std::fs::create_dir(tree.file(".codegraph")).expect("mkdir");
    let tool = Tool::new();
    let refused = relations(&code(&tree), &[PAY.into()], Some(&tool.path())).expect_err("words");
    assert_eq!(refused.code, "codegraph_failed");
    // Only absolute folders of PATH are looked in.
    assert_eq!(find_tool(Some(".;bin".into())), None);
    assert_eq!(find_tool(None), None);
}
