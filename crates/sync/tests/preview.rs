//! L11-T01: what a preview lists and what it leaves out, on a temporary
//! folder with links, ignored, hidden, generated and secret files. Nothing
//! here opens a socket.
#![cfg(windows)]

#[path = "common/tree.rs"]
mod tree;

use rag_sync::disk::NoText;
use rag_sync::rules::hub_path;
use rag_sync::scan::{recheck, scan};
use rag_sync::{Place, Reason, SourceKind};
use tree::{LEFT_OUT, MARK, Tree, junction, write};

fn docs(tree: &Tree) -> Place {
    Place::choose(SourceKind::Docs, &tree.root(), None).expect("place")
}

fn names(scan: &rag_sync::scan::Scan) -> Vec<&str> {
    scan.files.iter().map(|file| file.rel.as_str()).collect()
}

#[test]
fn only_plain_markdown_of_docs_rag_is_offered_and_each_exclusion_has_its_reason() {
    let tree = Tree::new().with_everything_left_out();
    let found = scan(&docs(&tree)).expect("scan");
    assert_eq!(
        names(&found),
        ["docs/rag/payment.md", "docs/rag/quy định/hoàn tiền.md"]
    );
    assert_eq!(found.files[0].path, "payment.md");
    assert_eq!(found.files[1].path, "quy định/hoàn tiền.md");
    assert_eq!(found.files[0].sha256.len(), 64);
    let mut left_out: Vec<(String, String)> = found
        .left_out
        .iter()
        .map(|item| {
            let reason = serde_json::to_value(item.reason).expect("json");
            (item.rel.clone(), reason.as_str().expect("str").to_owned())
        })
        .collect();
    left_out.sort();
    let mut expected: Vec<(String, String)> = LEFT_OUT
        .iter()
        .map(|(rel, reason)| ((*rel).to_owned(), (*reason).to_owned()))
        .collect();
    expected.sort();
    assert_eq!(left_out, expected);
    // What is shown of an excluded file is its name, never its text; the
    // instructions for agents are the exception, for the person to read.
    assert!(!format!("{:?}{:?}", found.files, found.left_out).contains(MARK));
    assert_eq!(found.instructions.len(), 1);
    assert_eq!(found.instructions[0].rel, "docs/rag/AGENTS.md");
    // A folder explains the files below it.
    assert_eq!(
        found.why_not("docs/rag/riêng/lương.md"),
        Some(Reason::Ignored)
    );
    assert_eq!(found.why_not("docs/rag/không có.md"), None);
}

#[test]
fn a_file_is_judged_again_right_before_it_is_sent() {
    let tree = Tree::new();
    let place = docs(&tree);
    let check = |rel: &str| recheck(&place, rel).expect("recheck");
    let rel = "docs/rag/quy định/hoàn tiền.md";
    assert!(check(rel).expect("text").starts_with("# Hoàn tiền"));
    // Not below the folder that was chosen, whatever a stored list says.
    write(&tree.file("docs/khác.md"), "# x\n");
    for outside in ["docs/khác.md", "docs/rag/../khác.md", "../ngoài.md", ""] {
        assert!(check(outside).is_err(), "{outside:?}");
    }

    // The text got a key after the person confirmed the file.
    write(&tree.file(rel), "# x\n-----BEGIN PRIVATE KEY-----\nMII\n");
    assert_eq!(check(rel), Err(NoText::LeftOut(Reason::Secret)));
    write(&tree.file(rel), "# x\n");
    assert!(check(rel).is_ok());
    // Git ignores it now.
    write(&tree.file("docs/rag/quy định/.gitignore"), "hoàn*\n");
    assert_eq!(check(rel), Err(NoText::LeftOut(Reason::Ignored)));
    std::fs::remove_file(tree.file("docs/rag/quy định/.gitignore")).expect("rm");
    // The folder was swapped for a junction with a file of the same name.
    write(&tree.outside().join("hoàn tiền.md"), "# MARKER-SWAPPED\n");
    std::fs::rename(
        tree.file("docs/rag/quy định"),
        tree.file("docs/rag/quy định cũ"),
    )
    .expect("rename");
    junction(&tree.file("docs/rag/quy định"), &tree.outside());
    assert_eq!(check(rel), Err(NoText::LeftOut(Reason::Link)));
    // Removed.
    assert_eq!(check("docs/rag/không có.md"), Err(NoText::Gone));
}

#[test]
fn a_rule_that_cannot_be_read_stops_the_scan() {
    use std::os::windows::fs::OpenOptionsExt;
    let tree = Tree::new();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(tree.file(".gitignore"))
        .expect("hold");
    assert_eq!(
        scan(&docs(&tree)).expect_err("unreadable rules").code,
        "ignore_unreadable"
    );
    drop(held);
    assert_eq!(scan(&docs(&tree)).expect("scan").files.len(), 2);
}

#[test]
fn an_excluded_way_to_the_folder_excludes_all_of_it() {
    let tree = Tree::new();
    write(&tree.file(".gitignore"), "docs/\n");
    let found = scan(&docs(&tree)).expect("scan");
    assert!(found.files.is_empty());
    assert_eq!(found.why_not("docs/rag/payment.md"), Some(Reason::Ignored));
}

#[test]
fn code_is_typescript_and_javascript_with_the_rules_of_the_whole_repository() {
    let tree = Tree::new();
    for (rel, text) in [
        ("AGENTS.md", "# Quy tắc cho cả kho\n"),
        ("app/src/AGENTS.md", "# Quy tắc cho src\n"),
        ("app/src/a.ts", "export const a = 1;\n"),
        ("app/src/App.tsx", "export const App = () => <form />;\n"),
        ("app/src/util.mjs", "export const u = 1;\n"),
        ("app/src/vendor.min.js", "MARKER-MIN\n"),
        ("app/src/[id].ts", "export const id = 1;\n"),
        ("app/src/style.css", "MARKER-CSS{}\n"),
        ("app/src/riêng/bí mật.ts", "// MARKER-IGNORED\n"),
        ("app/.gitignore", "*.local.ts\n!keep.local.ts\n"),
        ("app/src/x.local.ts", "// MARKER-LOCAL\n"),
        ("app/src/keep.local.ts", "export const k = 1;\n"),
        ("app/node_modules/p/i.js", "// MARKER-DEP\n"),
        ("other/b.ts", "// outside the chosen folder\n"),
    ] {
        write(&tree.file(rel), text);
    }
    let place = Place::choose(SourceKind::Code, &tree.file("app/src"), None).expect("place");
    let found = scan(&place).expect("scan");
    assert_eq!(
        names(&found),
        [
            "app/src/App.tsx",
            "app/src/a.ts",
            "app/src/keep.local.ts",
            "app/src/util.mjs"
        ]
    );
    assert_eq!(found.files[1].path, "code/kho/app/src/a.ts");
    // Both the instructions above the folder and those inside it.
    let shown: Vec<&str> = found.instructions.iter().map(|i| i.rel.as_str()).collect();
    assert_eq!(shown, ["AGENTS.md", "app/src/AGENTS.md"]);
    assert_eq!(found.why_not("app/src/x.local.ts"), Some(Reason::Ignored));
    assert_eq!(found.why_not("app/src/[id].ts"), Some(Reason::UnsafeName));
    // Choosing a dependency folder on purpose does not make it a source.
    let dependency = Place::choose(SourceKind::Code, &tree.file("app/node_modules/p"), None);
    assert!(
        scan(&dependency.expect("place"))
            .expect("scan")
            .files
            .is_empty()
    );
    assert_eq!(hub_path("code/kho", "app/src/[id].ts"), None);
}
