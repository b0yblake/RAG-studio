//! L09-T02 on loopback: the Hub as an OAuth resource server for MCP over
//! HTTPS, against the lab identity provider. Each kind of bad token gets
//! its own refusal; a good token still reads only what the Hub allows at
//! that moment (person linked, client allowed, member, document shared);
//! revoking, signing out and changing a link take effect; and when the
//! provider cannot be asked, nothing is accepted instead.
//!
//! The provider here is a lab stand-in. A maintained one has not been
//! tried by these tests.

mod common;
#[path = "common/idp.rs"]
mod idp;
#[path = "common/mcp_lab.rs"]
mod mcp_lab;

use std::time::Duration;

use common::Reply;
use idp::{Key, base64url, now};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use mcp_lab::{
    CHATGPT, CLAUDE, Lab, REDIRECT, SUB_B, SUB_C, Setup, allow, allowed, link, list_tools, ok,
    share, team,
};
use rag_mcp_http::issuer::Timing;
use rag_mcp_http::token::{LEEWAY_SECS, MAX_TOKEN_AGE_SECS};
use serde_json::{Value, json};

fn status_code(reply: &Reply) -> (u16, String) {
    let code = if reply.status == 200 {
        String::new()
    } else {
        reply.code()
    };
    (reply.status, code)
}

fn refused(reply: &Reply, status: u16, code: &str, what: &str) {
    assert_eq!(
        status_code(reply),
        (status, code.to_owned()),
        "{what}: {}",
        reply.body
    );
    assert!(!reply.body.contains("search_knowledge"), "{what}");
}

#[test]
fn bad_tokens_are_refused_and_say_why() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let url = lab.mcp_url(&t.p1);
    let key = lab.idp.key();
    let good = lab.idp.claims(&url, SUB_B, CHATGPT);
    let with = |edits: Value| {
        let mut claims = good.clone();
        for (name, value) in edits.as_object().expect("object") {
            if value.is_null() {
                claims.as_object_mut().expect("claims").remove(name);
            } else {
                claims[name] = value.clone();
            }
        }
        key.sign(&claims)
    };
    let send = |token: &str| lab.post(&t.p1, Some(token), &[], &list_tools());

    // Good ones: also with several audiences, `azp`, a scope list, and the
    // plain `JWT` type many providers use.
    let mut plain = Header::new(Algorithm::RS256);
    plain.kid = Some(key.kid().to_owned());
    for token in [
        with(json!({})),
        with(json!({ "aud": ["https://other.lab.test", url] })),
        with(json!({ "client_id": null, "azp": CHATGPT })),
        with(json!({ "scope": null, "scp": ["openid", "rag:read"] })),
        key.sign_with(&plain, &good),
    ] {
        let reply = send(&token);
        assert_eq!(reply.status, 200, "{}", reply.body);
    }

    let old = now() - MAX_TOKEN_AGE_SECS - LEEWAY_SECS - 5;
    let cases = [
        (
            "expired",
            json!({ "exp": now() - LEEWAY_SECS - 5, "iat": now() - 600 }),
            "token_expired",
        ),
        (
            "issued too long ago, whatever its own end",
            json!({ "iat": old, "exp": now() + 86_400 }),
            "token_expired",
        ),
        (
            "not valid yet",
            json!({ "nbf": now() + LEEWAY_SECS + 60 }),
            "invalid_token",
        ),
        (
            "issued in the future",
            json!({ "iat": now() + LEEWAY_SECS + 60, "exp": now() + 900 }),
            "invalid_token",
        ),
        (
            "for another project",
            json!({ "aud": lab.mcp_url(&t.p2) }),
            "wrong_audience",
        ),
        (
            "for the whole Hub",
            json!({ "aud": lab.url() }),
            "wrong_audience",
        ),
        (
            "an id token (for the client itself)",
            json!({ "aud": CHATGPT }),
            "wrong_audience",
        ),
        (
            "from another issuer",
            json!({ "iss": "https://idp.other.test" }),
            "wrong_issuer",
        ),
        ("no audience", json!({ "aud": null }), "invalid_token"),
        ("no issuer", json!({ "iss": null }), "invalid_token"),
        ("no end", json!({ "exp": null }), "invalid_token"),
        ("no start", json!({ "iat": null }), "invalid_token"),
        ("no person", json!({ "sub": null }), "invalid_token"),
        ("no client", json!({ "client_id": null }), "invalid_token"),
        ("two clients", json!({ "azp": CLAUDE }), "invalid_token"),
    ];
    for (what, edits, code) in cases {
        let reply = send(&with(edits));
        refused(&reply, 401, code, what);
        let challenge = reply.header("www-authenticate").expect("challenge");
        assert!(
            challenge.contains("error=\"invalid_token\"")
                && challenge.contains("resource_metadata="),
            "{what}: {challenge}"
        );
    }

    // Not signed by the provider's key, whatever the header says.
    let stranger = Key::new(Algorithm::RS256);
    let mut posing = Header::new(Algorithm::RS256);
    posing.kid = Some(key.kid().to_owned());
    let mut shared = Header::new(Algorithm::HS256);
    shared.kid = Some(key.kid().to_owned());
    let secret = EncodingKey::from_secret(key.kid().as_bytes()).expect("secret");
    let body = base64url(good.to_string().as_bytes());
    let unsigned = |alg: &str| {
        let header = json!({ "alg": alg, "typ": "at+jwt", "kid": key.kid() });
        format!("{}.{body}.", base64url(header.to_string().as_bytes()))
    };
    let real = with(json!({}));
    let parts: Vec<&str> = real.split('.').collect();
    let forged = good.to_string().replace(SUB_B, SUB_C);
    let mut wrong_type = plain.clone();
    wrong_type.typ = Some("logout+jwt".to_owned());
    for (what, token) in [
        ("unknown key", stranger.sign(&good)),
        (
            "another key under the same name",
            stranger.sign_with(&posing, &good),
        ),
        (
            "shared secret",
            encode(&shared, &good, &secret).expect("sign"),
        ),
        ("alg none", unsigned("none")),
        ("no signature", unsigned("RS256")),
        (
            "changed claims",
            format!("{}.{}.{}", parts[0], base64url(forged.as_bytes()), parts[2]),
        ),
        ("another kind of token", key.sign_with(&wrong_type, &good)),
        ("not a token", "abc.def.ghi".to_owned()),
        ("too long", "a".repeat(9 * 1024)),
    ] {
        refused(&send(&token), 401, "invalid_token", what);
    }

    // The right token without the scope: the client is told which one.
    for scope in [json!("openid"), json!("rag:write"), json!(null)] {
        let reply = send(&with(json!({ "scope": scope })));
        refused(&reply, 403, "insufficient_scope", "scope");
        let challenge = reply.header("www-authenticate").expect("challenge");
        assert!(
            challenge.contains("error=\"insufficient_scope\"")
                && challenge.contains("scope=\"rag:read\""),
            "{challenge}"
        );
    }

    // Refusals are written down with their reason, never with the token;
    // expiry is routine and is not.
    let written = lab.denials("mcp.auth");
    for code in [
        "invalid_token",
        "wrong_audience",
        "wrong_issuer",
        "insufficient_scope",
    ] {
        assert!(written.iter().any(|w| w == code), "{code}: {written:?}");
    }
    assert!(!written.iter().any(|w| w == "token_expired"), "{written:?}");
}

#[test]
fn a_good_token_reads_only_what_the_hub_allows_now() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    let url = lab.mcp_url(&t.p1);
    let token = lab.idp.token(&url, SUB_B, CHATGPT);
    let send = |token: &str| lab.post(&t.p1, Some(token), &[], &list_tools());
    let found = || {
        let query = json!({ "query": "ALPHA731" });
        let (value, failed) = lab.tool(&t.p1, &token, "search_knowledge", query);
        if failed {
            return Err(value["error"]["code"].as_str().expect("code").to_owned());
        }
        Ok(value["hits"].as_array().expect("hits").len())
    };

    // Valid, but the person did not allow the client; then a client the
    // Hub does not know, and a person nobody linked.
    refused(&send(&token), 403, "client_not_allowed", "not allowed");
    allowed(&t.reader_b, &t.p1, CHATGPT);
    assert_eq!(found(), Ok(1));
    let other = lab.idp.token(&url, SUB_B, CLAUDE);
    refused(&send(&other), 403, "client_not_allowed", "another client");
    let other = lab.idp.token(&url, SUB_B, "some-app");
    refused(
        &send(&other),
        403,
        "client_not_registered",
        "unknown client",
    );
    let other = lab.idp.token(&url, "idp|stranger", CHATGPT);
    refused(&send(&other), 403, "identity_not_linked", "unknown person");

    // The document is no longer shared with this channel, or the project
    // closed it: the same token finds nothing.
    share(&t.admin1, &t.p1, Some(&t.doc1), &["claude_cloud"]);
    assert_eq!(found(), Ok(0));
    share(
        &t.admin1,
        &t.p1,
        Some(&t.doc1),
        &["chatgpt", "claude_cloud"],
    );
    assert_eq!(found(), Ok(1));
    share(&t.admin1, &t.p1, None, &["claude_cloud"]);
    assert_eq!(found(), Ok(0));
    share(&t.admin1, &t.p1, None, &["chatgpt", "claude_cloud"]);
    share(
        &t.admin1,
        &t.p1,
        Some(&t.doc1),
        &["chatgpt", "claude_cloud"],
    );
    assert_eq!(found(), Ok(1));

    // The person is taken out of the project: the scope is still right.
    let member = format!("/api/v1/projects/{}/members/{}", t.p1, t.ids["readerb"]);
    let removed = t.admin1.request("DELETE", &member, None);
    assert!((200..300).contains(&removed.status), "{}", removed.body);
    let after = found();
    assert!(after.is_err(), "a removed member still reads: {after:?}");
    let body = json!({ "login": "readerb", "role": "reader" }).to_string();
    let members = format!("/api/v1/projects/{}/members", t.p1);
    ok(t.admin1.request("POST", &members, Some(&body)), 201);

    // The account is disabled.
    let user = format!("/api/v1/users/{}", t.ids["readerb"]);
    let set = |status: &str| {
        let body = json!({ "status": status }).to_string();
        ok(t.op.request("PATCH", &user, Some(&body)), 200);
    };
    set("disabled");
    refused(&send(&token), 403, "account_inactive", "disabled account");
    set("active");
}

#[test]
fn revoking_and_signing_out_end_access() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    let binding = allowed(&t.reader_b, &t.p1, CHATGPT);
    lab.idp.sign_in(SUB_B);
    let auth = lab
        .rt
        .block_on(lab.sign_in(&t.p1, CHATGPT))
        .expect("sign in");
    let refresh = || {
        lab.rt.block_on(async {
            let manager = auth.auth_manager.lock().await;
            manager.refresh_token().await.map_err(|e| e.to_string())?;
            manager.get_access_token().await.map_err(|e| e.to_string())
        })
    };
    let first = lab.rt.block_on(auth.get_access_token()).expect("token");
    let send = |token: &str| lab.post(&t.p1, Some(token), &[], &list_tools());
    assert_eq!(send(&first).status, 200);

    // Revoked in RAG Studio: the next request is refused, and a fresh
    // token from the provider changes nothing.
    let path = format!("/api/v1/bindings/{binding}/revoke");
    let revoked = t.reader_b.request("POST", &path, Some("{}"));
    assert!((200..300).contains(&revoked.status), "{}", revoked.body);
    refused(&send(&first), 403, "client_not_allowed", "revoked");
    let second = refresh().expect("the provider still renews");
    assert_ne!(first, second);
    refused(
        &send(&second),
        403,
        "client_not_allowed",
        "revoked, renewed",
    );

    // Only the person can allow it again; it is a new permission.
    assert_ne!(allowed(&t.reader_b, &t.p1, CHATGPT), binding);
    assert_eq!(send(&second).status, 200);

    // Signed out at the provider: no new token. The last one ends by
    // itself; the Hub does not stretch it.
    lab.idp.sign_out(SUB_B);
    assert!(refresh().is_err(), "renewed after signing out");
    let again = lab.rt.block_on(lab.sign_in(&t.p1, CHATGPT));
    let error = again.expect_err("nobody is signed in");
    assert!(error.contains("login_required"), "{error}");
    let mut last = lab.idp.claims(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    last["iat"] = json!(now() - 900);
    last["exp"] = json!(now() - LEEWAY_SECS - 1);
    refused(
        &send(&lab.idp.key().sign(&last)),
        401,
        "token_expired",
        "after signing out",
    );
}

#[test]
fn without_the_provider_nothing_is_accepted() {
    let lab = Lab::new(Setup {
        timing: Timing {
            fresh: Duration::from_millis(100),
            usable: Duration::from_millis(2500),
            pause: Duration::from_millis(50),
        },
        ..Setup::default()
    });
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    let send = |token: Option<&str>| lab.post(&t.p1, token, &[], &list_tools());
    let unavailable = |what: &str| {
        let reply = send(Some(&token));
        refused(&reply, 503, "identity_provider_unavailable", what);
        assert_eq!(reply.header("retry-after"), Some("30"), "{what}");
        let reply = send(None);
        refused(&reply, 401, "access_token_required", what);
        let reply = send(Some("abc.def.ghi"));
        refused(&reply, 401, "invalid_token", what);
    };

    // Never reached since the Hub started.
    lab.idp.down(true);
    unavailable("never reached");
    lab.idp.down(false);
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(send(Some(&token)).status, 200, "back");

    // A short outage is bridged with the keys already read; a long one
    // is not.
    lab.idp.down(true);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(send(Some(&token)).status, 200, "a short outage");
    std::thread::sleep(Duration::from_millis(2500));
    unavailable("a long outage");

    // Metadata that names another issuer is no metadata.
    lab.idp.down(false);
    lab.idp.name_issuer(Some("https://idp.other.test"));
    std::thread::sleep(Duration::from_millis(80));
    unavailable("another issuer's metadata");
    lab.idp.name_issuer(None);
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(send(Some(&token)).status, 200, "back again");
}

#[test]
fn a_provider_with_an_unknown_certificate_is_not_asked() {
    let lab = Lab::new(Setup {
        other_ca: true,
        ..Setup::default()
    });
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    let reply = lab.post(&t.p1, Some(&token), &[], &list_tools());
    refused(&reply, 503, "identity_provider_unavailable", "other CA");
    assert_eq!(lab.idp.key_reads(), 0);
}

#[test]
fn new_keys_are_found_and_old_ones_dropped() {
    let lab = Lab::new(Setup {
        timing: Timing {
            fresh: Duration::from_secs(60),
            usable: Duration::from_secs(60),
            pause: Duration::from_millis(1),
        },
        ..Setup::default()
    });
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let url = lab.mcp_url(&t.p1);
    let send = |token: &str| lab.post(&t.p1, Some(token), &[], &list_tools());
    let old = lab.idp.token(&url, SUB_B, CHATGPT);
    assert_eq!(send(&old).status, 200);
    lab.idp.rotate(Algorithm::ES256);
    std::thread::sleep(Duration::from_millis(5));
    let new = lab.idp.token(&url, SUB_B, CHATGPT);
    assert_eq!(send(&new).status, 200);
    refused(&send(&old), 401, "invalid_token", "withdrawn key");
}

#[test]
fn unknown_keys_do_not_make_the_hub_ask_again_and_again() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    allowed(&t.reader_b, &t.p1, CHATGPT);
    let claims = lab.idp.claims(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    for _ in 0..10 {
        let token = Key::new(Algorithm::ES256).sign(&claims);
        let reply = lab.post(&t.p1, Some(&token), &[], &list_tools());
        refused(&reply, 401, "invalid_token", "unknown key");
    }
    assert_eq!(lab.idp.key_reads(), 1);
}

#[test]
fn links_belong_to_the_operator_and_permissions_to_the_person() {
    let lab = Lab::new(Setup::default());
    let t = team(&lab);
    let (b, c) = (&t.ids["readerb"], &t.ids["readerc"]);

    // Links: operators only, one account per person at the provider.
    for who in [&t.reader_b, &t.admin1] {
        let reply = link(who, b, Some("idp|mine"));
        assert_eq!(status_code(&reply), (403, "operator_required".into()));
        let path = format!("/api/v1/users/{b}/identity");
        assert_eq!(who.request("GET", &path, None).status, 403);
    }
    let reply = link(&t.op, c, Some(SUB_B));
    assert_eq!(status_code(&reply), (409, "subject_taken".into()));
    let path = format!("/api/v1/users/{b}/identity");
    let shown = ok(t.op.request("GET", &path, None), 200);
    assert_eq!(
        shown["identity"],
        json!({ "issuer": lab.idp.url(), "subject": SUB_B })
    );

    // Permissions: the person, for a project they read, a client the Hub
    // knows and a channel the project opened.
    let refusal = |reply: Reply| status_code(&reply);
    assert_eq!(refusal(allow(&t.reader_b, &t.p2, CHATGPT)).0, 404);
    assert_eq!(
        refusal(allow(&t.reader_b, &t.p1, "some-app")),
        (400, "invalid_client".into())
    );
    share(&t.admin1, &t.p1, None, &["claude_cloud"]);
    assert_eq!(
        refusal(allow(&t.reader_b, &t.p1, CHATGPT)),
        (403, "channel_not_enabled".into())
    );
    share(&t.admin1, &t.p1, None, &["chatgpt", "claude_cloud"]);
    assert_eq!(
        refusal(allow(&t.admin1, &t.p1, CHATGPT)),
        (409, "identity_not_linked".into())
    );
    let offers = format!("/api/v1/projects/{}/mcp-clients", t.p1);
    let offer = ok(t.reader_b.request("GET", &offers, None), 200);
    assert_eq!(offer["enabled"], true);
    assert_eq!(offer["identity_linked"], true);
    assert_eq!(offer["mcp_url"], json!(lab.mcp_url(&t.p1)));
    assert_eq!(
        offer["clients"][0],
        json!({ "id": CHATGPT, "label": "ChatGPT", "channel": "chatgpt", "channel_open": true })
    );
    assert_eq!(t.reader_c.request("GET", &offers, None).status, 404);

    // Allowing again keeps the same permission; it is listed as a client.
    let binding = allowed(&t.reader_b, &t.p1, CHATGPT);
    assert_eq!(allowed(&t.reader_b, &t.p1, CHATGPT), binding);
    // The screen learns what was allowed, to which client, and whether the
    // Hub ever took a request from it.
    let permission = |client: usize| {
        let offer = ok(t.reader_b.request("GET", &offers, None), 200);
        offer["clients"][client]["permission"].clone()
    };
    let given = permission(0);
    assert_eq!(
        (&given["id"], &given["status"], &given["last_used_at"]),
        (&json!(binding), &json!("active"), &Value::Null)
    );
    assert_eq!(permission(1), Value::Null, "the other client has none");
    let token = lab.idp.token(&lab.mcp_url(&t.p1), SUB_B, CHATGPT);
    assert_eq!(
        lab.post(&t.p1, Some(&token), &[], &list_tools()).status,
        200
    );
    assert!(permission(0)["last_used_at"].is_string());
    let listed = ok(t.reader_b.request("GET", "/api/v1/bindings", None), 200);
    let listed = listed["bindings"].as_array().expect("bindings");
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (&listed[0]["id"], &listed[0]["kind"], &listed[0]["channel"]),
        (&json!(binding), &json!("client"), &json!("chatgpt"))
    );

    // Another person at the provider: what the first one allowed ends.
    let url = lab.mcp_url(&t.p1);
    let send = |subject: &str| {
        let token = lab.idp.token(&url, subject, CHATGPT);
        status_code(&lab.post(&t.p1, Some(&token), &[], &list_tools()))
    };
    assert_eq!(send(SUB_B).0, 200);
    ok(link(&t.op, b, Some("idp|new")), 200);
    assert_eq!(send(SUB_B), (403, "identity_not_linked".into()));
    assert_eq!(send("idp|new"), (403, "client_not_allowed".into()));
    allowed(&t.reader_b, &t.p1, CHATGPT);
    assert_eq!(send("idp|new").0, 200);
    ok(link(&t.op, b, None), 200);
    assert_eq!(send("idp|new"), (403, "identity_not_linked".into()));
}

/// The lab provider itself: a code works once, for the client, address and
/// verifier it was made for. Otherwise the sign-in above proves little.
#[test]
fn the_lab_provider_keeps_its_side() {
    let lab = Lab::new(Setup::default());
    lab.idp.sign_in(SUB_B);
    let http = lab.http_client();
    let verifier = "v".repeat(64);
    let challenge = {
        use sha2::Digest;
        base64url(&sha2::Sha256::digest(verifier.as_bytes()))
    };
    let url = lab.idp.url().to_owned();
    let code = |redirect: &str| {
        let query = format!(
            "{url}/authorize?response_type=code&client_id={CHATGPT}&redirect_uri={redirect}\
             &code_challenge={challenge}&code_challenge_method=S256&resource=https://r.test&state=s"
        );
        let reply = lab.rt.block_on(async { http.get(query).send().await });
        let reply = reply.expect("authorize");
        let to = reply.headers().get("location")?.to_str().ok()?.to_owned();
        let code = to.split("code=").nth(1)?.split('&').next()?;
        Some(code.to_owned())
    };
    let redeem = |code: &str, verifier: &str| {
        let form = format!(
            "grant_type=authorization_code&code={code}&client_id={CHATGPT}\
             &redirect_uri={REDIRECT}&code_verifier={verifier}"
        );
        let request = http
            .post(format!("{url}/token"))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(form);
        let reply = lab.rt.block_on(async { request.send().await });
        reply.expect("token").status()
    };
    assert_eq!(code("https://evil.test/"), None);
    assert_eq!(redeem(&code(REDIRECT).expect("code"), "wrong"), 400);
    let good = code(REDIRECT).expect("code");
    assert_eq!(redeem(&good, &verifier), 200);
    assert_eq!(redeem(&good, &verifier), 400);
}
