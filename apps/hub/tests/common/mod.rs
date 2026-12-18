#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::{Duration, Instant};

use rag_core::data_root::DataRoot;

pub fn data_root(dir: &Path) -> DataRoot {
    DataRoot::validate_system(&dir.join("hub")).expect("temp data root is local")
}

/// Minimal HTTP/1.1 client: returns (status, headers, body).
pub fn http(addr: SocketAddr, method: &str, path: &str) -> std::io::Result<(u16, String, String)> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    )?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw)?;
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    Ok((status, head.to_owned(), body.to_owned()))
}

pub fn get(addr: SocketAddr, path: &str) -> (u16, String) {
    let (status, _, body) = http(addr, "GET", path).expect("http get");
    (status, body)
}

/// Polls `/readyz` until it is no longer `db_starting`; returns the last body.
pub fn wait_until_settled(addr: SocketAddr) -> (u16, String) {
    let started = Instant::now();
    loop {
        let (status, body) = get(addr, "/readyz");
        if !body.contains("db_starting") || started.elapsed() > Duration::from_secs(20) {
            return (status, body);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
