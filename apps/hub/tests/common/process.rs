//! The real `rag-hub` executable, for tests of whole processes. Not part
//! of `common`, which other crates include.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};

pub const EXE: &str = env!("CARGO_BIN_EXE_rag-hub");

pub struct HubProcess {
    pub child: Child,
    pub addr: SocketAddr,
}

impl Drop for HubProcess {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn spawn_hub(data_root: &std::path::Path) -> HubProcess {
    spawn_hub_with(data_root, |_| {})
}

pub fn spawn_hub_with(
    data_root: &std::path::Path,
    customize: impl FnOnce(&mut Command),
) -> HubProcess {
    let mut command = Command::new(EXE);
    command
        .args(["run", "--bind", "127.0.0.1:0", "--data-root"])
        .arg(data_root)
        .env_remove("RAG_HUB_DATA_ROOT")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    customize(&mut command);
    let mut child = command.spawn().expect("spawn rag-hub");
    let stdout = child.stdout.take().expect("stdout");
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("read listening line");
    let addr = line
        .trim()
        .strip_prefix("listening http://")
        .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
        .parse()
        .expect("addr");
    HubProcess { child, addr }
}

pub fn run_to_exit(args: &[&str]) -> (i32, String) {
    let output = Command::new(EXE)
        .args(args)
        .env_remove("RAG_HUB_DATA_ROOT")
        .output()
        .expect("run rag-hub");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

pub const LAB_PASSWORD: &str = "lab only passphrase 0001";

pub fn create_operator(
    data_root: &std::path::Path,
    login: &str,
    stdin_text: &str,
) -> (i32, String, String) {
    with_password("create-operator", data_root, login, stdin_text)
}

pub fn set_password(
    data_root: &std::path::Path,
    login: &str,
    stdin_text: &str,
) -> (i32, String, String) {
    with_password("set-password", data_root, login, stdin_text)
}

fn with_password(
    command: &str,
    data_root: &std::path::Path,
    login: &str,
    stdin_text: &str,
) -> (i32, String, String) {
    let mut child = Command::new(EXE)
        .args([
            "admin",
            command,
            "--password-stdin",
            "--login",
            login,
            "--data-root",
        ])
        .arg(data_root)
        .env_remove("RAG_HUB_DATA_ROOT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn admin");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(stdin_text.as_bytes())
        .expect("write stdin");
    let output = child.wait_with_output().expect("admin output");
    (
        output.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}
