//! L09-T01 end to end on loopback: MCP over HTTPS on a Hub of the `lan`
//! profile, with the lab identity provider. The rmcp client SDK discovers
//! the provider from the challenge, signs in with PKCE and uses exactly the
//! three tools, with both ways of starting a connection. Checked besides:
//! nothing but an access token for this project is a credential (Web
//! session, device credential, session id, URL), other projects are
//! refused, foreign origins and hosts too, and requests are limited in
//! size, number and what runs at once, and end with their connection.
//!
//! A lab provider and a lab client: this says nothing about ChatGPT.

mod common;
#[path = "common/embed.rs"]
mod embed;
#[path = "common/idp.rs"]
mod idp;
#[path = "common/mcp_lab.rs"]
mod mcp_lab;

use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

use embed::{Fake, fake_preview};
use mcp_lab::{
    CHATGPT, CLAUDE, Lab, SUB_B, Setup, allowed, list_tools, ok, result_json, team, tool_call,
};
use rag_hub::turns::{RUNNING_EACH, SearchLimits};
use rag_models::registry;
use rmcp::model::ProtocolVersion;
use rmcp::service::ClientLifecycleMode;
use serde_json::{Value, json};

const TOOLS: [&str; 3] = ["get_chunk", "index_status", "search_knowledge"];

#[test]
fn a_client_signs_in_and_uses_the_three_tools() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    lab.idp.sign_in(SUB_B);
    for (client_id, channel, lifecycle) in [
        (CHATGPT, "chatgpt", ClientLifecycleMode::Initialize),
        (
            CLAUDE,
            "claude_cloud",
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        ),
    ] {
        let binding = allowed(&t.reader_b, &t.p1, client_id);
        let (client, _auth) = lab.connect(&t.p1, client_id, lifecycle);
        let tools = lab
            .rt
            .block_on(client.peer().list_all_tools())
            .expect("tools");
        let mut names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        names.sort_unstable();
        assert_eq!(names, TOOLS);
        for tool in &tools {
            let hints = tool.annotations.as_ref().expect("annotations");
            assert_eq!(hints.read_only_hint, Some(true), "{}", tool.name);
            assert_eq!(hints.destructive_hint, Some(false), "{}", tool.name);
        }

        let read = |tool: &str, args: Value| {
            let (value, failed) = result_json(&lab.call(&client, tool, args).expect(tool));
            assert!(!failed, "{tool}: {value}");
            value
        };
        let status = read("index_status", json!({}));
        assert_eq!(status["project_id"], json!(t.p1));
        assert_eq!(status["channel"], channel);
        let found = read("search_knowledge", json!({ "query": "ALPHA731" }));
        let hit = &found["hits"][0];
        assert!(
            hit["excerpt"].as_str().expect("excerpt").contains("24 giờ"),
            "{found}"
        );
        let args = json!({ "chunk_id": hit["chunk_id"], "snapshot": found["snapshot"] });
        let chunk = read("get_chunk", args);
        assert_eq!(chunk["chunk_id"], hit["chunk_id"], "{chunk}");
        assert_eq!(chunk["project_id"], json!(t.p1), "{chunk}");

        // The reads are this person's, through this client's permission.
        let used = lab.count(
            "SELECT count(*) FROM bindings WHERE id = ?1 AND last_used_at IS NOT NULL",
            &binding,
        );
        assert_eq!(used, 1);
        lab.rt.block_on(client.cancel()).expect("close");
    }

    // No token the provider handed out is anywhere in the Hub's data.
    let issued = lab.idp.issued();
    assert_eq!(issued.len(), 4);
    let mut files = 0;
    let mut dirs = vec![lab.root.path().to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(dir).expect("dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            // The lock file cannot be read while the Hub runs.
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            files += 1;
            for token in &issued {
                assert!(
                    !bytes.windows(token.len()).any(|w| w == token.as_bytes()),
                    "a token is in {}",
                    path.display()
                );
            }
        }
    }
    assert!(files > 0);
}

#[test]
fn nothing_but_an_access_token_is_a_credential() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    let good = lab.post(&t.p1, Some(&token), &[], &list_tools());
    assert_eq!(good.status, 200, "{}", good.body);
    assert_eq!(good.header("mcp-session-id"), None, "no session to steal");
    assert_eq!(good.header("cache-control"), Some("no-store"));

    let cookie = format!(
        "__Host-rag_session={}",
        t.reader_b.session.as_deref().expect("session")
    );
    let csrf = t.reader_b.csrf.clone().expect("csrf");
    let challenged = |reply: &common::Reply, what: &str| {
        assert_eq!(reply.status, 401, "{what}: {}", reply.body);
        let challenge = reply.header("www-authenticate").expect("challenge");
        assert!(
            challenge.starts_with("Bearer ")
                && challenge.contains(&format!(
                    "resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp/projects/{}\"",
                    lab.url(),
                    t.p1
                ))
                && challenge.contains("scope=\"rag:read\""),
            "{what}: {challenge}"
        );
        assert!(!reply.body.contains("search_knowledge"), "{what}");
    };

    // The Web session of the same person, even complete with CSRF token.
    let web = [
        ("Cookie", cookie.as_str()),
        ("X-CSRF-Token", csrf.as_str()),
        ("Origin", &lab.url()),
    ];
    let reply = lab.post(&t.p1, None, &web, &list_tools());
    challenged(&reply, "Web session");
    assert_eq!(reply.code(), "access_token_required");
    // Nor both together.
    let reply = lab.post(&t.p1, Some(&token), &web[..1], &list_tools());
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (400, "ambiguous_credentials")
    );
    let second = [("Authorization", "Bearer other")];
    let reply = lab.post(&t.p1, Some(&token), &second, &list_tools());
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (400, "ambiguous_credentials")
    );

    // A device credential of the bridge, an id that looks like a session,
    // another scheme, a token in the URL.
    let device = pair_device(&lab, &t.reader_b, &t.p1);
    challenged(
        &lab.post(&t.p1, Some(&device), &[], &list_tools()),
        "device credential",
    );
    for (what, header) in [
        (
            "session id",
            ("Mcp-Session-Id", "5f0c3c1e-0000-4000-8000-000000000001"),
        ),
        ("basic", ("Authorization", "Basic cmVhZGVyYjp4")),
        ("empty bearer", ("Authorization", "Bearer ")),
    ] {
        challenged(&lab.post(&t.p1, None, &[header], &list_tools()), what);
    }
    let path = format!("/mcp/projects/{}?access_token={token}", t.p1);
    let accept = [("Accept", "application/json, text/event-stream")];
    let reply = lab.send("POST", &path, &accept, Some(&list_tools().to_string()));
    challenged(&reply, "token in the URL");

    // The provider's token opens nothing outside the endpoint.
    let auth = format!("Bearer {token}");
    let bearer = [("Authorization", auth.as_str())];
    for path in [
        format!("/api/v1/projects/{}/status", t.p1),
        format!("/api/v1/projects/{}/documents", t.p1),
        "/api/v1/me".to_owned(),
        "/api/v1/bindings".to_owned(),
    ] {
        let reply = lab.get(&path, &bearer);
        assert_eq!(reply.status, 401, "{path}: {}", reply.body);
    }
    let query = json!({ "query": "ALPHA731" }).to_string();
    let path = format!("/api/v1/projects/{}/search", t.p1);
    let reply = lab.send("POST", &path, &bearer, Some(&query));
    assert_eq!(reply.status, 401, "{}", reply.body);
}

/// A device credential on the internal channel, as the bridge gets it.
fn pair_device(lab: &Lab, person: &common::Browser<'_>, project: &str) -> String {
    let body = json!({ "project_id": project, "channel": "internal", "device_label": "Laptop B" });
    let made = ok(
        person.request("POST", "/api/v1/pairings", Some(&body.to_string())),
        201,
    );
    let (id, code) = (
        made["pairing"]["id"].as_str().expect("id"),
        made["pairing"]["code"].as_str().expect("code"),
    );
    let secret = "5a".repeat(32);
    let post = |path: &str, body: Value| lab.send("POST", path, &[], Some(&body.to_string()));
    let claim = json!({
        "code": code,
        "project_id": project,
        "device_name": "Laptop B",
        "claim_challenge": rag_models::manifest::sha256_hex(secret.as_bytes()),
    });
    ok(post("/api/v1/pairings/claim", claim), 200);
    ok(
        person.request(
            "POST",
            &format!("/api/v1/pairings/{id}/confirm"),
            Some(&json!({ "project_id": project }).to_string()),
        ),
        201,
    );
    let redeem = post(
        &format!("/api/v1/pairings/{id}/redeem"),
        json!({ "claim_secret": secret }),
    );
    ok(redeem, 200)["access_token"]
        .as_str()
        .expect("access")
        .to_owned()
}

#[test]
fn another_project_is_refused() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    allowed(&t.reader_c, &t.p2, CHATGPT);
    let b1 = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    let c2 = lab.idp.token(&lab.mcp_url(&t.p2), mcp_lab::SUB_C, CHATGPT);

    // B's token for P1, sent to P2.
    let reply = lab.post(&t.p2, Some(&b1), &[], &list_tools());
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (401, "wrong_audience")
    );

    // B asks the provider for a token for P2, and for a project that does
    // not exist: the same refusal, so the answer does not tell them apart.
    let nowhere = "00000000-0000-4000-8000-00000000000a";
    let refused: Vec<Value> = [t.p2.as_str(), nowhere]
        .iter()
        .map(|project| {
            let token = lab.idp.token(&lab.mcp_url(project), SUB_B, CHATGPT);
            let reply = lab.post(
                project,
                Some(&token),
                &[],
                &tool_call("index_status", json!({})),
            );
            assert_eq!(reply.status, 403, "{}", reply.body);
            let mut body = reply.json();
            body["request_id"] = json!("-");
            body
        })
        .collect();
    assert_eq!(refused[0], refused[1]);
    assert_eq!(refused[0]["error"]["code"], "client_not_allowed");

    // C's hit in P2 cannot be read, scoped or found through B's P1.
    let (found, _) = lab.tool(
        &t.p2,
        &c2,
        "search_knowledge",
        json!({ "query": "BRAVO942" }),
    );
    let chunk = found["hits"][0]["chunk_id"].as_str().expect("chunk");
    let (own, _) = lab.tool(&t.p1, &b1, "index_status", json!({}));
    let args = json!({ "chunk_id": chunk, "snapshot": own["snapshot"] });
    let (error, failed) = lab.tool(&t.p1, &b1, "get_chunk", args);
    assert!(failed, "{error}");
    assert_eq!(error["error"]["code"], "not_found");
    let (none, _) = lab.tool(
        &t.p1,
        &b1,
        "search_knowledge",
        json!({ "query": "BRAVO942" }),
    );
    assert_eq!(none["hits"], json!([]), "{none}");
    let named = json!({ "query": "BRAVO942", "project_id": t.p2 });
    let (error, failed) = lab.tool(&t.p1, &b1, "search_knowledge", named);
    assert!(failed);
    assert_eq!(error["error"]["code"], "invalid_argument");

    // Ids that could not be ids reach neither a header nor the store.
    for bad in ["x%0d%0aSet-Cookie:a", "a%20b", &"a".repeat(65)] {
        let reply = lab.post(bad, Some(&b1), &[], &list_tools());
        assert_eq!(reply.status, 404, "{bad}: {}", reply.body);
        assert_eq!(reply.header("www-authenticate"), None, "{bad}");
        let path = format!("/.well-known/oauth-protected-resource/mcp/projects/{bad}");
        assert_eq!(lab.get(&path, &[]).status, 404, "{bad}");
    }
}

#[test]
fn metadata_is_public_and_names_the_provider() {
    let lab = Lab::new(Setup::default());
    for project in ["any-id", "00000000-0000-4000-8000-00000000000a"] {
        let path = format!("/.well-known/oauth-protected-resource/mcp/projects/{project}");
        let reply = lab.get(&path, &[]);
        assert_eq!(
            ok(reply, 200),
            json!({
                "resource": lab.mcp_url(project),
                "authorization_servers": [lab.idp.url()],
                "scopes_supported": ["rag:read"],
                "bearer_methods_supported": ["header"],
                "resource_name": "RAG Studio",
            })
        );
    }
}

#[test]
fn origin_host_method_and_size_are_limited() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);

    // A browser page of another site, with or without a good token; the
    // answer allows no other origin to read it.
    for origin in ["https://evil.test", "null", "http://127.0.0.1"] {
        for sent in [Some(token.as_str()), None] {
            let reply = lab.post(&t.p1, sent, &[("Origin", origin)], &list_tools());
            assert_eq!(
                (reply.status, reply.code().as_str()),
                (403, "origin_rejected")
            );
            assert_eq!(reply.header("access-control-allow-origin"), None);
        }
    }
    let own = [("Origin", &*lab.url())];
    assert_eq!(
        lab.post(&t.p1, Some(&token), &own, &list_tools()).status,
        200
    );

    let auth = format!("Bearer {token}");
    let headers = [
        ("Authorization", auth.as_str()),
        ("Accept", "application/json, text/event-stream"),
    ];
    let path = format!("/mcp/projects/{}", t.p1);
    let reply = common::send(
        lab.addr,
        Some(&lab.tls),
        "rebound.evil.test",
        "POST",
        &path,
        &headers,
        Some(&list_tools().to_string()),
    )
    .expect("send");
    assert_eq!((reply.status, reply.code().as_str()), (421, "invalid_host"));

    // No stream to open and no session to delete.
    for method in ["GET", "DELETE"] {
        assert_eq!(
            lab.send(method, &path, &headers, None).status,
            405,
            "{method}"
        );
        assert_eq!(lab.send(method, &path, &[], None).status, 401, "{method}");
    }

    let long = "x".repeat(rag_mcp_http::MAX_REQUEST_BYTES);
    let reply = lab.post(
        &t.p1,
        Some(&token),
        &[],
        &tool_call("search_knowledge", json!({ "query": long })),
    );
    assert_eq!(reply.status, 413, "{}", reply.body);

    // What is not a request of the protocol is refused as such.
    let reply = lab.send("POST", &path, &headers, Some("{not json"));
    assert!((400..500).contains(&reply.status), "{}", reply.status);
    let unknown = json!({ "jsonrpc": "2.0", "id": 1, "method": "resources/list" });
    let reply = lab.post(&t.p1, Some(&token), &[], &unknown);
    assert!(reply.json()["result"].is_null(), "{}", reply.body);
    let write = lab.post(&t.p1, Some(&token), &[], &tool_call("publish", json!({})));
    assert!(write.json()["error"].is_object(), "{}", write.body);
}

#[test]
fn running_requests_are_limited_and_end_with_their_connection() {
    let preview = fake_preview("fake-a", 8);
    let row = preview.clone();
    let lab = Lab::new(Setup {
        prepare: Some(Box::new(move |store| {
            registry::change(store, move |tx| {
                registry::record_import(tx, &row, None)?;
                registry::publish(tx, &row.id, None)?;
                Ok(())
            })
            .expect("model");
        })),
        ..Setup::default()
    });
    let fake = Fake::new(&preview);
    let started = Instant::now();
    while !matches!(
        lab.state().models().slot(),
        rag_hub::models::ModelSlot::Failed { .. }
    ) {
        assert!(started.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    lab.state()
        .models()
        .install(Arc::clone(&fake) as Arc<dyn rag_models::Embedder>, None);
    let t = team(&lab);
    embed::settle(&t.op);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);

    // As many searches as one person may run wait inside the model, the
    // others for their turn: longer than this test takes.
    lab.state().set_search_limits(SearchLimits {
        wait: Duration::from_secs(60),
        work: Duration::from_secs(60),
    });
    let open = |searches: usize| {
        let started = Instant::now();
        while lab.state().open_searches() != searches {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "{} searches open, not {searches}",
                lab.state().open_searches()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let (mut running, mut waiting) = (Vec::new(), Vec::new());
    for i in 0..rag_hub::mcp_routes::IN_FLIGHT {
        let ask = || begin(&lab, &t.p1, &token, &format!("ALPHA731 {i}"));
        if i < RUNNING_EACH {
            let (entered, release) = fake.hold();
            let request = ask();
            entered
                .recv_timeout(Duration::from_secs(10))
                .expect("the model is asked");
            running.push((request, release));
        } else {
            waiting.push(ask());
        }
        open(i + 1);
    }
    let list = || lab.post(&t.p1, Some(&token), &[], &list_tools());
    let refused = list();
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (429, "rate_limited")
    );
    assert!(refused.header("retry-after").is_some());
    assert_eq!(lab.denials("mcp.request"), ["too_many_running"]);
    // Another client of the same person is not held up.
    allowed(&t.reader_b, &t.p1, CLAUDE);
    let other = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CLAUDE);
    let reply = lab.post(&t.p1, Some(&other), &[], &list_tools());
    assert_eq!(reply.status, 200, "{}", reply.body);

    // The client gives one up that still waits: its place is free.
    drop(waiting.pop().expect("waiting"));
    let started = Instant::now();
    while list().status != 200 {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the abandoned request still counts"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    open(rag_hub::mcp_routes::IN_FLIGHT - 1);
    // And one that runs: it ends, though the model has not answered it, and
    // the others get its turn one after the other.
    let (request, held) = running.remove(0);
    drop(request);
    open(1);
    drop((running, waiting, held));
}

/// Sends a search and leaves the connection open without reading.
fn begin(lab: &Lab, project: &str, token: &str, query: &str) -> impl Write + use<> {
    let body = tool_call("search_knowledge", json!({ "query": query })).to_string();
    let request = format!(
        "POST /mcp/projects/{project} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\n\
         Accept: application/json, text/event-stream\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n{body}",
        lab.host(),
        body.len()
    );
    let tcp = std::net::TcpStream::connect(lab.addr).expect("connect");
    let name = rustls::pki_types::ServerName::try_from(lab.tls.server_name.clone()).expect("name");
    let conn = rustls::ClientConnection::new(Arc::clone(&lab.tls.config), name).expect("tls");
    let mut stream = rustls::StreamOwned::new(conn, tcp);
    stream.write_all(request.as_bytes()).expect("send");
    stream.flush().expect("flush");
    stream
}

#[test]
fn reads_count_against_the_same_budget_as_a_device() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    let mut refused = None;
    for i in 0..=rag_hub::limiter::DEVICE_READS_PER_MINUTE {
        let (value, failed) = lab.tool(&t.p1, &token, "index_status", json!({}));
        if failed {
            refused = Some((i, value));
            break;
        }
    }
    let (i, value) = refused.expect("the budget ends");
    assert_eq!(i, rag_hub::limiter::DEVICE_READS_PER_MINUTE);
    assert_eq!(value["error"]["code"], "rate_limited", "{value}");
    // The transport itself still answers: the client can show the reason.
    let listed = lab.post(&t.p1, Some(&token), &[], &list_tools());
    assert_eq!(listed.status, 200);

    // Every message counts for the larger budget of the transport, reads
    // or not.
    lab.state().set_message_budget(1);
    let listed = lab.post(&t.p1, Some(&token), &[], &list_tools());
    assert_eq!(
        (listed.status, listed.code().as_str()),
        (429, "rate_limited")
    );
}
