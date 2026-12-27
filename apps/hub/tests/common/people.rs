//! People and devices at a Hub over HTTP, for tests of whole situations.
//! Not part of `common`, which other crates include.

#![allow(dead_code)]

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::common::{self, Browser, Reply};
use crate::hub_process::LAB_PASSWORD;

pub fn signed_in(addr: SocketAddr, login: &str) -> Browser<'static> {
    let mut browser = Browser::dev(addr);
    let reply = browser.login(login, LAB_PASSWORD);
    assert_eq!(reply.status, 200, "{login}: {}", reply.body);
    browser
}

pub fn may_sign_in(addr: SocketAddr, login: &str) -> bool {
    Browser::dev(addr).login(login, LAB_PASSWORD).status == 200
}

pub fn wanted(reply: Reply, status: u16) -> Value {
    assert_eq!(reply.status, status, "{}", reply.body);
    if reply.body.is_empty() {
        Value::Null
    } else {
        reply.json()
    }
}

pub fn string(value: &Value) -> String {
    value.as_str().expect("string").to_owned()
}

/// Creates a document with a draft: `{document, draft}`.
pub fn new_document(
    who: &Browser<'_>,
    project: &str,
    path: &str,
    content: &str,
    restricted: bool,
) -> Value {
    let body = json!({ "path": path, "content": content, "restricted": restricted });
    let documents = format!("/api/v1/projects/{project}/documents");
    wanted(
        who.request("POST", &documents, Some(&body.to_string())),
        201,
    )
}

/// Asks for a draft to be published on the head the document has now.
pub fn request_publish(
    who: &Browser<'_>,
    project: &str,
    doc: &str,
    draft: &str,
    key: &str,
) -> Reply {
    let path = format!("/api/v1/projects/{project}/documents/{doc}");
    let meta = who.request("GET", &path, None);
    let etag = meta.header("etag").expect("etag").to_owned();
    let base = &meta.json()["document"]["head"]["revision_id"];
    let body = json!({ "draft_id": draft, "base_revision_id": base });
    who.request_with(
        "POST",
        &format!("{path}/publish"),
        &[("If-Match", &etag), ("Idempotency-Key", key)],
        Some(&body.to_string()),
    )
}

/// The job at `location` once it is over.
pub fn wait_job(who: &Browser<'_>, location: &str) -> Value {
    let started = Instant::now();
    loop {
        let job = who.request("GET", location, None).json()["job"].clone();
        if !matches!(
            job["state"].as_str(),
            Some("queued" | "indexing" | "validating")
        ) {
            return job;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "job stuck");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Creates and publishes a document. Returns its id.
pub fn publish(
    who: &Browser<'_>,
    project: &str,
    path: &str,
    content: &str,
    restricted: bool,
) -> String {
    let made = new_document(who, project, path, content, restricted);
    let doc = string(&made["document"]["id"]);
    let key = uuid::Uuid::new_v4().to_string();
    let accepted = request_publish(who, project, &doc, &string(&made["draft"]["id"]), &key);
    assert_eq!(accepted.status, 202, "{}", accepted.body);
    let job = wait_job(who, accepted.header("location").expect("location"));
    assert_eq!(job["state"], "published", "{job}");
    doc
}

pub fn withdraw(who: &Browser<'_>, project: &str, doc: &str) {
    let path = format!("/api/v1/projects/{project}/documents/{doc}");
    let etag = who
        .request("GET", &path, None)
        .header("etag")
        .expect("etag")
        .to_owned();
    let body = json!({ "reason": "hết hiệu lực" }).to_string();
    let reply = who.request_with(
        "POST",
        &format!("{path}/withdraw"),
        &[("If-Match", &etag)],
        Some(&body),
    );
    assert!(reply.status < 300, "{}", reply.body);
}

pub fn channels(who: &Browser<'_>, project: &str, doc: Option<&str>, list: &[&str]) {
    let path = match doc {
        Some(doc) => format!("/api/v1/projects/{project}/documents/{doc}/channels"),
        None => format!("/api/v1/projects/{project}/channels"),
    };
    wanted(
        who.request("PUT", &path, Some(&json!({ "channels": list }).to_string())),
        200,
    );
}

// ---------------------------------------------------------------- device ----

/// What the bridge on machine B keeps for one binding.
#[derive(Clone)]
pub struct Device {
    pub addr: SocketAddr,
    pub access: String,
    pub refresh: String,
    pub binding: String,
}

pub fn device(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> Reply {
    let auth = token.map(|token| format!("Bearer {token}"));
    let headers: Vec<(&str, &str)> = auth
        .iter()
        .map(|value| ("Authorization", value.as_str()))
        .collect();
    let body = body.map(|body| body.to_string());
    common::send(
        addr,
        None,
        &addr.to_string(),
        method,
        path,
        &headers,
        body.as_deref(),
    )
    .expect("request")
}

pub fn pair(person: &Browser<'_>, project: &str, channel: &str) -> Device {
    let addr = person.addr;
    let body = json!({ "project_id": project, "channel": channel, "device_label": "Laptop B" });
    let made = wanted(
        person.request("POST", "/api/v1/pairings", Some(&body.to_string())),
        201,
    );
    let id = string(&made["pairing"]["id"]);
    let secret = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    let claim = json!({
        "code": made["pairing"]["code"], "project_id": project, "device_name": "LAB-B",
        "claim_challenge": sha256_hex(secret.as_bytes()),
    });
    wanted(
        device(addr, "POST", "/api/v1/pairings/claim", None, Some(claim)),
        200,
    );
    let confirm = json!({ "project_id": project }).to_string();
    wanted(
        person.request(
            "POST",
            &format!("/api/v1/pairings/{id}/confirm"),
            Some(&confirm),
        ),
        201,
    );
    let redeem = json!({ "claim_secret": secret });
    let issued = wanted(
        device(
            addr,
            "POST",
            &format!("/api/v1/pairings/{id}/redeem"),
            None,
            Some(redeem),
        ),
        200,
    );
    Device {
        addr,
        access: string(&issued["access_token"]),
        refresh: string(&issued["refresh_token"]),
        binding: string(&issued["binding_id"]),
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Asks as a device (with a token) or as a person on the Web.
pub enum Asks<'a> {
    Device(&'a Device),
    Person(&'a Browser<'a>),
}

impl Asks<'_> {
    pub fn search(&self, project: &str, query: &str) -> Reply {
        let path = format!("/api/v1/projects/{project}/search");
        let body = json!({ "query": query });
        match self {
            Self::Device(d) => device(d.addr, "POST", &path, Some(&d.access), Some(body)),
            Self::Person(b) => b.request("POST", &path, Some(&body.to_string())),
        }
    }

    pub fn chunk(&self, project: &str, found: &Value) -> Reply {
        let path = format!(
            "/api/v1/projects/{project}/snapshots/{}/chunks/{}",
            string(&found["snapshot"]),
            string(&found["hits"][0]["chunk_id"])
        );
        match self {
            Self::Device(d) => device(d.addr, "GET", &path, Some(&d.access), None),
            Self::Person(b) => b.request("GET", &path, None),
        }
    }
}

pub fn docs(found: &Value) -> Vec<String> {
    let hits = found["hits"].as_array().expect("hits");
    hits.iter().map(|hit| string(&hit["doc_id"])).collect()
}
