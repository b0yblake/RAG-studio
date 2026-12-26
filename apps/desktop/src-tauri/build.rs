//! Builds the window's permissions from the command list and embeds the UI.

use std::path::Path;

/// Every command of the window. Only `capabilities/main.json` hands them
/// out, one by one, to the local page of the `main` window.
const COMMANDS: &[&str] = &[
    "overview",
    "check_hub",
    "trust_hub",
    "forget_hub",
    "hub_health",
    "open_web",
    "project_status",
    "start_pairing",
    "pair_state",
    "cancel_pairing",
    "preview_folder",
    "connect_folder",
    "verify_folder",
    "disconnect_folder",
    "revoke",
    "chatgpt_state",
    "set_close_to_tray",
    "sources",
    "start_source_pairing",
    "preview_source",
    "related_files",
    "add_source",
    "review_source",
    "agree_source",
    "decide_source_file",
    "pause_source",
    "check_source",
    "remove_source",
    "disconnect_source",
    "abandon_source",
    "pick_folder",
    "pick_ca_file",
    "quit",
];

const PLACEHOLDER: &str = "<!doctype html><html lang=\"vi\"><meta charset=\"utf-8\"><title>RAG Studio</title>\
<p id=\"ui-not-built\">Giao diện chưa được build. Chạy: npm.cmd --prefix apps/desktop run build</p></html>\n";

fn main() {
    // The UI is built by Vite. A debug build without it still compiles (so
    // `cargo test --workspace` needs no Node), with a page that says so; a
    // release build without it stops here.
    let dist = Path::new("../dist");
    println!("cargo:rerun-if-changed=../dist");
    if !dist.join("index.html").is_file() {
        assert!(
            std::env::var("PROFILE").as_deref() != Ok("release"),
            "apps/desktop/dist is missing: run `npm.cmd --prefix apps/desktop run build:ui` first"
        );
        std::fs::create_dir_all(dist).expect("create dist");
        std::fs::write(dist.join("index.html"), PLACEHOLDER).expect("write placeholder");
    }
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build");
}
