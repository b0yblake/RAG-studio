//! The backup file: one encrypted, marked stream.
//!
//! ```text
//! "RAGBKP1\n"  header length (u32 LE)  header (JSON)
//! frame*       length (u32 LE, top bit on the last frame)  sealed bytes
//! mark         HMAC-SHA256 over everything before it
//! ```
//!
//! The frames are one HPKE context (RFC 9180: X25519, HKDF-SHA256,
//! AES-256-GCM), so a frame that is changed, dropped, repeated or moved does
//! not open, and a stream without its last frame is not whole. HPKE alone
//! would accept a file from anybody who knows the public key; the mark is
//! made with a secret of the pair, so a planted file is refused before
//! anything in it is read.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use aws_lc_rs::{digest, hmac};
use rustls::crypto::hpke::{EncapsulatedSecret, HpkeOpener};
use serde::{Deserialize, Serialize};

use crate::key::{BackupKey, RestoreKey, suite};
use crate::{BackupError, Result, hex, unhex};

const MAGIC: &[u8; 8] = b"RAGBKP1\n";
const FRAME: usize = 1024 * 1024;
const LAST: u32 = 1 << 31;
/// AES-GCM tag.
const TAG: usize = 16;
const MARK: usize = 32;
const MAX_HEADER: usize = 4096;

/// What a container holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Library,
    Access,
}

/// Readable without a key, and covered by the mark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub kind: Kind,
    pub id: String,
    pub created_at: String,
    pub key_id: String,
    enc: String,
}

/// Size and SHA-256 of a finished file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub bytes: u64,
    pub sha256: String,
}

fn info(kind: Kind, id: &str, created_at: &str) -> Vec<u8> {
    let kind = match kind {
        Kind::Library => "library",
        Kind::Access => "access",
    };
    format!("rag-studio-backup/1\n{kind}\n{id}\n{created_at}").into_bytes()
}

/// Everything written goes through the mark and the digest too.
struct Marked<'a> {
    out: &'a mut dyn Write,
    mark: hmac::Context,
    digest: digest::Context,
    bytes: u64,
}

impl Marked<'_> {
    fn put(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.out.write_all(bytes)?;
        self.mark.update(bytes);
        self.digest.update(bytes);
        self.bytes += bytes.len() as u64;
        Ok(())
    }
}

/// Fills `buffer` as far as `input` goes.
fn fill(input: &mut dyn Read, buffer: &mut [u8]) -> std::io::Result<usize> {
    let mut at = 0;
    while at < buffer.len() {
        match input.read(&mut buffer[at..]) {
            Ok(0) => break,
            Ok(n) => at += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(at)
}

/// Seals all of `input` into `out`.
pub fn seal(
    out: &mut dyn Write,
    key: &BackupKey,
    kind: Kind,
    id: &str,
    created_at: &str,
    input: &mut dyn Read,
) -> Result<Written> {
    let (enc, mut sealer) = suite()
        .setup_sealer(&info(kind, id, created_at), &key.public())
        .map_err(|_| BackupError::Crypto)?;
    let header = serde_json::to_vec(&Header {
        kind,
        id: id.to_owned(),
        created_at: created_at.to_owned(),
        key_id: key.id(),
        enc: hex(&enc.0),
    })
    .map_err(|_| BackupError::Crypto)?;

    let write = || BackupError::io("cannot write the backup");
    let read = || BackupError::io("cannot read the copy");
    let mut out = Marked {
        out,
        mark: hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA256, &key.mark)),
        digest: digest::Context::new(&digest::SHA256),
        bytes: 0,
    };
    out.put(MAGIC).map_err(write())?;
    out.put(&(header.len() as u32).to_le_bytes())
        .map_err(write())?;
    out.put(&header).map_err(write())?;

    // One frame ahead, to know which one is the last.
    let mut now = vec![0; FRAME];
    let mut next = vec![0; FRAME];
    let mut have = fill(input, &mut now).map_err(read())?;
    loop {
        let after = fill(input, &mut next).map_err(read())?;
        let last = if after == 0 { LAST } else { 0 };
        let frame = ((have + TAG) as u32 | last).to_le_bytes();
        let sealed = sealer
            .seal(&frame, &now[..have])
            .map_err(|_| BackupError::Crypto)?;
        out.put(&frame).map_err(write())?;
        out.put(&sealed).map_err(write())?;
        if after == 0 {
            break;
        }
        std::mem::swap(&mut now, &mut next);
        have = after;
    }
    let Marked {
        out,
        mark,
        mut digest,
        bytes,
    } = out;
    let mark = mark.sign();
    out.write_all(mark.as_ref())
        .and_then(|()| out.flush())
        .map_err(write())?;
    digest.update(mark.as_ref());
    Ok(Written {
        bytes: bytes + MARK as u64,
        sha256: hex(digest.finish().as_ref()),
    })
}

/// Size and SHA-256 of a file as it lies on the disk now.
pub fn measure(path: &Path) -> Result<Written> {
    let cannot = || BackupError::io(format!("cannot read {}", path.display()));
    let mut file = File::open(path).map_err(cannot())?;
    let mut context = digest::Context::new(&digest::SHA256);
    let mut buffer = vec![0; FRAME];
    let mut bytes = 0;
    loop {
        let n = file.read(&mut buffer).map_err(cannot())?;
        if n == 0 {
            break;
        }
        context.update(&buffer[..n]);
        bytes += n as u64;
    }
    Ok(Written {
        bytes,
        sha256: hex(context.finish().as_ref()),
    })
}

/// The decrypted stream of a container whose mark was checked. Reading ends
/// without an error only after the last frame.
pub struct Plain {
    pub header: Header,
    input: std::io::Take<BufReader<File>>,
    opener: Box<dyn HpkeOpener>,
    frame: Vec<u8>,
    at: usize,
    done: bool,
}

impl std::fmt::Debug for Plain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plain")
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

/// Checks the mark of the whole file, then hands out its content.
pub fn open(path: &Path, key: &RestoreKey, kind: Kind) -> Result<Plain> {
    let cannot = || BackupError::io(format!("cannot read {}", path.display()));
    let mut file = File::open(path).map_err(cannot())?;
    let bytes = file.metadata().map_err(cannot())?.len();
    let body = bytes
        .checked_sub(MARK as u64)
        .filter(|body| *body > (MAGIC.len() + 4) as u64)
        .ok_or(BackupError::Container("too short"))?;

    let mut magic = [0; MAGIC.len()];
    file.read_exact(&mut magic).map_err(cannot())?;
    if &magic != MAGIC {
        return Err(BackupError::Container("not a backup file"));
    }
    file.seek(SeekFrom::Start(0)).map_err(cannot())?;
    let mark_key = hmac::Key::new(hmac::HMAC_SHA256, &key.backup.mark);
    let mut mark = hmac::Context::with_key(&mark_key);
    let mut buffer = vec![0; FRAME];
    let mut left = body;
    while left > 0 {
        let want = usize::try_from(left).unwrap_or(FRAME).min(FRAME);
        let n = file.read(&mut buffer[..want]).map_err(cannot())?;
        if n == 0 {
            return Err(BackupError::Container("cut short"));
        }
        mark.update(&buffer[..n]);
        left -= n as u64;
    }
    let mut stored = [0; MARK];
    file.read_exact(&mut stored).map_err(cannot())?;
    if !same(mark.sign().as_ref(), &stored) {
        return Err(BackupError::Container(
            "changed, cut short, or made with another key",
        ));
    }

    file.seek(SeekFrom::Start(MAGIC.len() as u64))
        .map_err(cannot())?;
    let mut length = [0; 4];
    file.read_exact(&mut length).map_err(cannot())?;
    let length = u32::from_le_bytes(length) as usize;
    if length > MAX_HEADER {
        return Err(BackupError::Container("header too long"));
    }
    let mut header = vec![0; length];
    file.read_exact(&mut header).map_err(cannot())?;
    let header: Header = serde_json::from_slice(&header)
        .map_err(|_| BackupError::Container("header not readable"))?;
    if header.kind != kind {
        return Err(BackupError::Container(match kind {
            Kind::Library => "this file holds access rights, not a library",
            Kind::Access => "this file holds a library, not access rights",
        }));
    }
    let enc = unhex(&header.enc).ok_or(BackupError::Container("header not readable"))?;
    let opener = suite()
        .setup_opener(
            &EncapsulatedSecret(enc),
            &info(kind, &header.id, &header.created_at),
            &key.private,
        )
        .map_err(|_| BackupError::Container("made for another key"))?;
    let rest = body - (MAGIC.len() + 4 + length) as u64;
    Ok(Plain {
        header,
        input: BufReader::new(file).take(rest),
        opener,
        frame: Vec::new(),
        at: 0,
        done: false,
    })
}

/// Compares without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Plain {
    fn next_frame(&mut self) -> std::io::Result<()> {
        let bad = |what: &'static str| std::io::Error::new(std::io::ErrorKind::InvalidData, what);
        let mut frame = [0; 4];
        self.input.read_exact(&mut frame)?;
        let word = u32::from_le_bytes(frame);
        let length = (word & !LAST) as usize;
        if !(TAG..=FRAME + TAG).contains(&length) {
            return Err(bad("frame length"));
        }
        let mut sealed = vec![0; length];
        self.input.read_exact(&mut sealed)?;
        self.frame = self
            .opener
            .open(&frame, &sealed)
            .map_err(|_| bad("a frame does not open"))?;
        self.at = 0;
        self.done = word & LAST != 0;
        if self.done && self.input.limit() != 0 {
            return Err(bad("bytes after the last frame"));
        }
        Ok(())
    }
}

impl Read for Plain {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.at == self.frame.len() {
            if self.done {
                return Ok(0);
            }
            self.next_frame()?;
        }
        let n = out.len().min(self.frame.len() - self.at);
        out[..n].copy_from_slice(&self.frame[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}
