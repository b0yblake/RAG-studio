//! L02-T02..T04 over real HTTP on loopback: sign-in, sessions, CSRF and
//! Origin, projects and memberships, revocation on the next request,
//! fail-closed permission lookups and an audit without secrets.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::Browser;
use rag_hub::runtime::NetProfile;
use rag_hub::{Hub, HubConfig, RunningHub};
use rag_store::rusqlite;
use rag_store::{Store, StoreError};
use serde_json::json;

const PASSWORD: &str = "lab only passphrase 0001";

/// (label, headers, expected status, expected error code)
type Attempt<'a> = (&'a str, Vec<(&'a str, &'a str)>, u16, &'a str);

struct Lab {
    _dir: tempfile::TempDir,
    rt: tokio::runtime::Runtime,
    hub: Option<RunningHub>,
    addr: SocketAddr,
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.take() {
            let _ = self.rt.block_on(hub.shutdown());
        }
    }
}

impl Lab {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = common::data_root(dir.path());
        rag_hub::admin::create_operator(&root, "operator", "Operator", PASSWORD).expect("operator");
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .expect("runtime");
        let config = HubConfig {
            data_root: root,
            bind: "127.0.0.1:0".parse().expect("bind"),
            web_dir: None,
            net: NetProfile::Dev,
        };
        let hub = rt.block_on(Hub::start(config)).expect("hub");
        let addr = hub.local_addr();
        let started = Instant::now();
        while common::get(addr, "/readyz").0 != 200 {
            assert!(
                started.elapsed() < Duration::from_secs(20),
                "hub never became ready"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        Self {
            _dir: dir,
            rt,
            hub: Some(hub),
            addr,
        }
    }

    fn browser(&self) -> Browser<'static> {
        Browser::dev(self.addr)
    }

    fn signed_in(&self, login: &str) -> Browser<'static> {
        let mut browser = self.browser();
        let reply = browser.login(login, PASSWORD);
        assert_eq!(reply.status, 200, "login {login}: {}", reply.body);
        browser
    }

    fn store(&self) -> Arc<Store> {
        self.hub
            .as_ref()
            .expect("hub")
            .state()
            .store()
            .expect("store ready")
    }

    fn sql(&self, sql: &'static str) {
        self.store()
            .write(move |tx| tx.execute_batch(sql).map_err(StoreError::from))
            .expect("sql");
    }
}

fn create_user(op: &Browser<'_>, login: &str) -> String {
    let body = json!({ "login": login, "display_name": login, "password": PASSWORD }).to_string();
    let reply = op.request("POST", "/api/v1/users", Some(&body));
    assert_eq!(reply.status, 201, "create {login}: {}", reply.body);
    reply.json()["user"]["id"].as_str().expect("id").to_owned()
}

fn create_project(op: &Browser<'_>, name: &str, admin_id: &str) -> String {
    let body = json!({ "name": name, "admin_user_id": admin_id }).to_string();
    let reply = op.request("POST", "/api/v1/projects", Some(&body));
    assert_eq!(reply.status, 201, "create project: {}", reply.body);
    reply.json()["project"]["id"]
        .as_str()
        .expect("id")
        .to_owned()
}

fn add_member(admin: &Browser<'_>, project: &str, login: &str, role: &str) -> u16 {
    let body = json!({ "login": login, "role": role }).to_string();
    admin
        .request(
            "POST",
            &format!("/api/v1/projects/{project}/members"),
            Some(&body),
        )
        .status
}

// ---------------------------------------------------------------- T02 ----

#[test]
fn users_log_in_and_out_independently() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    create_user(&op, "usera");
    create_user(&op, "userb");
    let a = lab.signed_in("usera");
    let b = lab.signed_in("userb");
    assert_ne!(a.session, b.session);
    assert_eq!(
        a.request("GET", "/api/v1/me", None).json()["user"]["login"],
        "usera"
    );
    assert_eq!(
        b.request("GET", "/api/v1/me", None).json()["user"]["login"],
        "userb"
    );

    let logout = a.request("POST", "/api/v1/auth/logout", None);
    assert_eq!(logout.status, 204);
    assert!(
        logout
            .all("set-cookie")
            .iter()
            .any(|c| c.starts_with("rag_session=;") && c.contains("Max-Age=0"))
    );
    assert_eq!(
        a.request("GET", "/api/v1/me", None).status,
        401,
        "A's old cookie is dead"
    );
    assert_eq!(
        b.request("GET", "/api/v1/me", None).status,
        200,
        "B unaffected"
    );
    assert_eq!(lab.browser().request("GET", "/api/v1/me", None).status, 401);
}

#[test]
fn disabling_an_account_ends_its_existing_session() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let b_id = create_user(&op, "userb");
    let b = lab.signed_in("userb");
    assert_eq!(b.request("GET", "/api/v1/me", None).status, 200);
    let reply = op.request(
        "PATCH",
        &format!("/api/v1/users/{b_id}"),
        Some(r#"{"status":"disabled"}"#),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        b.request("GET", "/api/v1/me", None).status,
        401,
        "next request after disabling"
    );
    assert_eq!(lab.browser().login("userb", PASSWORD).status, 401);
    let reply = op.request(
        "PATCH",
        &format!("/api/v1/users/{b_id}"),
        Some(r#"{"status":"active"}"#),
    );
    assert_eq!(reply.status, 200);
    assert_eq!(
        b.request("GET", "/api/v1/me", None).status,
        401,
        "re-enabling does not revive old sessions"
    );
    assert_eq!(lab.browser().login("userb", PASSWORD).status, 200);
}

#[test]
fn role_changes_and_removal_apply_to_existing_sessions_on_the_next_request() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let admin_id = create_user(&op, "admin1");
    create_user(&op, "carol");
    let project = create_project(&op, "Lab project", &admin_id);
    let admin = lab.signed_in("admin1");
    assert_eq!(add_member(&admin, &project, "carol", "project_admin"), 201);
    let carol = lab.signed_in("carol");
    let members = format!("/api/v1/projects/{project}/members");
    assert_eq!(carol.request("GET", &members, None).status, 200);
    let rev_before = carol
        .request("GET", &format!("/api/v1/projects/{project}"), None)
        .json()["project"]["policy_rev"]
        .as_i64()
        .expect("rev");

    let carol_id = carol.request("GET", "/api/v1/me", None).json()["user"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let reply = admin.request(
        "PUT",
        &format!("{members}/{carol_id}"),
        Some(r#"{"role":"reader"}"#),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        carol.request("GET", &members, None).status,
        403,
        "demoted on the next request"
    );
    let project_view = carol
        .request("GET", &format!("/api/v1/projects/{project}"), None)
        .json();
    assert_eq!(project_view["project"]["role"], "reader");
    assert!(
        project_view["project"]["policy_rev"].as_i64().expect("rev") > rev_before,
        "policy_rev raised"
    );

    assert_eq!(
        admin
            .request("DELETE", &format!("{members}/{carol_id}"), None)
            .status,
        204
    );
    assert_eq!(
        carol
            .request("GET", &format!("/api/v1/projects/{project}"), None)
            .status,
        404,
        "removed"
    );
    assert_eq!(
        carol.request("GET", "/api/v1/projects", None).json()["projects"],
        json!([])
    );
}

#[test]
fn state_changing_requests_from_another_origin_or_without_csrf_fail() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let body =
        json!({ "login": "mallory1", "display_name": "M", "password": PASSWORD }).to_string();
    let cookie = format!("rag_session={}", op.session.as_deref().expect("session"));
    let csrf = op.csrf.clone().expect("csrf");
    let origin = op.origin.clone();
    let attempts: [Attempt<'_>; 5] = [
        (
            "foreign origin",
            vec![
                ("Cookie", &cookie),
                ("Origin", "http://evil.example"),
                ("X-CSRF-Token", &csrf),
            ],
            403,
            "origin_rejected",
        ),
        (
            "no origin",
            vec![("Cookie", &cookie), ("X-CSRF-Token", &csrf)],
            403,
            "origin_rejected",
        ),
        (
            "no CSRF token",
            vec![("Cookie", &cookie), ("Origin", &origin)],
            403,
            "csrf_rejected",
        ),
        (
            "token of another shape",
            vec![
                ("Cookie", &cookie),
                ("Origin", &origin),
                (
                    "X-CSRF-Token",
                    "0000000000000000000000000000000000000000000000000000000000000000",
                ),
            ],
            403,
            "csrf_rejected",
        ),
        (
            "no session",
            vec![("Origin", &origin), ("X-CSRF-Token", &csrf)],
            401,
            "unauthenticated",
        ),
    ];
    for (label, headers, status, code) in attempts {
        let reply = common::send(
            lab.addr,
            None,
            &op.host,
            "POST",
            "/api/v1/users",
            &headers,
            Some(&body),
        )
        .expect("http");
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (status, code),
            "{label}: {}",
            reply.body
        );
    }
    // Nothing was created by the refused attempts.
    let users = op.request("GET", "/api/v1/users", None).json();
    assert!(
        users["users"]
            .as_array()
            .expect("users")
            .iter()
            .all(|u| u["login"] != "mallory1")
    );
    // The same request from the Hub's page works.
    assert_eq!(op.request("POST", "/api/v1/users", Some(&body)).status, 201);
}

#[test]
fn login_failures_look_the_same_and_are_rate_limited() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    create_user(&op, "alice");
    let wrong = lab.browser().login("alice", "wrong passphrase 12345");
    let unknown = lab.browser().login("nobody", PASSWORD);
    assert_eq!(
        (wrong.status, wrong.code()),
        (401, "invalid_credentials".to_owned())
    );
    assert_eq!(
        (unknown.status, unknown.code()),
        (401, "invalid_credentials".to_owned())
    );
    assert_eq!(
        wrong.json()["error"]["message"],
        unknown.json()["error"]["message"]
    );
    assert!(wrong.cookie("rag_session").is_none());

    let mut last = wrong;
    for _ in 0..rag_hub::limiter::LOGIN_ATTEMPTS_PER_WINDOW {
        last = lab.browser().login("nobody", PASSWORD);
        if last.status == 429 {
            break;
        }
    }
    assert_eq!(last.status, 429, "{}", last.body);
    assert!(
        last.header("retry-after")
            .and_then(|v| v.parse::<u64>().ok())
            .is_some_and(|s| s >= 1)
    );
}

#[test]
fn password_change_over_http_needs_the_current_password_and_ends_other_sessions() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    create_user(&op, "alice");
    let keep = lab.signed_in("alice");
    let other = lab.signed_in("alice");
    let wrong = json!({ "current_password": "not the right one 123", "new_password": "a brand new passphrase 77" }).to_string();
    assert_eq!(
        keep.request("POST", "/api/v1/me/password", Some(&wrong))
            .status,
        401
    );
    let weak = json!({ "current_password": PASSWORD, "new_password": "short" }).to_string();
    let reply = keep.request("POST", "/api/v1/me/password", Some(&weak));
    assert_eq!(
        (reply.status, reply.code()),
        (400, "password_too_short".to_owned())
    );
    let good = json!({ "current_password": PASSWORD, "new_password": "a brand new passphrase 77" })
        .to_string();
    assert_eq!(
        keep.request("POST", "/api/v1/me/password", Some(&good))
            .status,
        204
    );
    assert_eq!(keep.request("GET", "/api/v1/me", None).status, 200);
    assert_eq!(other.request("GET", "/api/v1/me", None).status, 401);
    assert_eq!(lab.browser().login("alice", PASSWORD).status, 401);
    assert_eq!(
        lab.browser()
            .login("alice", "a brand new passphrase 77")
            .status,
        200
    );
}

// ---------------------------------------------------------------- T03 ----

#[test]
fn operators_manage_accounts_but_gain_no_project_content() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let op_id = op.request("GET", "/api/v1/me", None).json()["user"]["id"]
        .as_str()
        .expect("id")
        .to_owned();
    let admin_id = create_user(&op, "admin1");
    let body = json!({ "name": "Mine", "admin_user_id": op_id }).to_string();
    let reply = op.request("POST", "/api/v1/projects", Some(&body));
    assert_eq!((reply.status, reply.code()), (403, "self_grant".to_owned()));
    let project = create_project(&op, "Lab project", &admin_id);
    assert_eq!(
        op.request("GET", "/api/v1/projects", None).json()["projects"],
        json!([])
    );
    assert_eq!(
        op.request("GET", &format!("/api/v1/projects/{project}"), None)
            .status,
        404
    );
    assert_eq!(
        add_member(&op, &project, "operator", "project_admin"),
        404,
        "operator cannot add itself"
    );

    let admin = lab.signed_in("admin1");
    assert_eq!(
        admin.request("GET", "/api/v1/users", None).status,
        403,
        "project admins are not operators"
    );
    let body = json!({ "login": "x-user", "display_name": "X", "password": PASSWORD }).to_string();
    assert_eq!(
        admin.request("POST", "/api/v1/users", Some(&body)).code(),
        "operator_required"
    );
    let reply = admin.request(
        "PUT",
        &format!("/api/v1/projects/{project}/members/{admin_id}"),
        Some(r#"{"role":"reader"}"#),
    );
    assert_eq!(reply.status, 403, "no change to one's own membership");
}

#[test]
fn guessed_ids_lists_and_counts_reveal_nothing() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let admin_id = create_user(&op, "admin1");
    create_user(&op, "outsider");
    create_user(&op, "reader1");
    let project = create_project(&op, "Secret project name", &admin_id);
    let admin = lab.signed_in("admin1");
    assert_eq!(add_member(&admin, &project, "reader1", "reader"), 201);
    let outsider = lab.signed_in("outsider");
    let reader = lab.signed_in("reader1");

    let listed = outsider.request("GET", "/api/v1/projects", None);
    assert_eq!(listed.json(), json!({ "projects": [] }));
    let random = "00000000-0000-4000-8000-000000000000";
    for path in ["", "/members"] {
        let real = outsider.request("GET", &format!("/api/v1/projects/{project}{path}"), None);
        let fake = outsider.request("GET", &format!("/api/v1/projects/{random}{path}"), None);
        assert_eq!(
            (real.status, real.code()),
            (404, "not_found".to_owned()),
            "{path}"
        );
        assert_eq!(
            (fake.status, fake.code()),
            (real.status, real.code()),
            "{path}: same answer as a random ID"
        );
        assert_eq!(
            real.json()["error"]["message"],
            fake.json()["error"]["message"]
        );
        assert!(!real.body.contains("Secret project name"));
    }
    let rename = outsider.request(
        "PATCH",
        &format!("/api/v1/projects/{project}"),
        Some(r#"{"name":"pwned"}"#),
    );
    assert_eq!(rename.status, 404);
    assert_eq!(add_member(&outsider, &project, "outsider", "reader"), 404);

    let mine = reader.request("GET", "/api/v1/projects", None).json();
    assert_eq!(mine["projects"].as_array().map(Vec::len), Some(1));
    assert_eq!(mine["projects"][0]["role"], "reader");
    let members = reader.request("GET", &format!("/api/v1/projects/{project}/members"), None);
    assert_eq!(members.status, 403, "readers do not list members");
    assert!(!members.body.contains("admin1"));
}

#[test]
fn rename_over_http_keeps_the_project_id() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let admin_id = create_user(&op, "admin1");
    let project = create_project(&op, "Before", &admin_id);
    let admin = lab.signed_in("admin1");
    let reply = admin.request(
        "PATCH",
        &format!("/api/v1/projects/{project}"),
        Some(r#"{"name":"After"}"#),
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["project"]["id"], project.as_str());
    assert_eq!(
        admin
            .request("GET", &format!("/api/v1/projects/{project}"), None)
            .json()["project"]["name"],
        "After"
    );
}

// ---------------------------------------------------------------- T04 ----

#[test]
fn permission_lookup_failure_denies_the_request() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let admin_id = create_user(&op, "admin1");
    let project = create_project(&op, "Lab project", &admin_id);
    let admin = lab.signed_in("admin1");
    assert_eq!(
        admin
            .request("GET", &format!("/api/v1/projects/{project}"), None)
            .status,
        200
    );

    // Break the membership lookup the way a damaged or locked store would.
    lab.sql("ALTER TABLE memberships RENAME TO memberships_unavailable");
    for path in [
        format!("/api/v1/projects/{project}"),
        "/api/v1/projects".to_owned(),
        format!("/api/v1/projects/{project}/members"),
    ] {
        let reply = admin.request("GET", &path, None);
        assert_eq!(
            (reply.status, reply.code()),
            (503, "unavailable".to_owned()),
            "{path}: {}",
            reply.body
        );
        assert!(!reply.body.contains("Lab project"));
    }
    let rename = admin.request(
        "PATCH",
        &format!("/api/v1/projects/{project}"),
        Some(r#"{"name":"x"}"#),
    );
    assert_eq!(rename.status, 503);
    lab.sql("ALTER TABLE memberships_unavailable RENAME TO memberships");
    assert_eq!(
        admin
            .request("GET", &format!("/api/v1/projects/{project}"), None)
            .json()["project"]["name"],
        "Lab project"
    );
}

#[test]
fn audit_records_denials_and_holds_no_secret() {
    let lab = Lab::new();
    let op = lab.signed_in("operator");
    let admin_id = create_user(&op, "admin1");
    let project = create_project(&op, "Lab project", &admin_id);
    create_user(&op, "outsider");
    let outsider = lab.signed_in("outsider");
    let _ = lab.browser().login("outsider", "wrong passphrase 98765");
    let _ = outsider.request("GET", &format!("/api/v1/projects/{project}"), None);
    let cookie = format!(
        "rag_session={}",
        outsider.session.as_deref().expect("session")
    );
    let _ = common::send(
        lab.addr,
        None,
        &outsider.host,
        "POST",
        "/api/v1/auth/logout",
        &[("Cookie", &cookie), ("Origin", "http://evil.example")],
        None,
    );
    let _ = common::send(
        lab.addr,
        None,
        &outsider.host,
        "POST",
        "/api/v1/auth/logout",
        &[("Cookie", &cookie), ("Origin", &outsider.origin)],
        None,
    );

    let rows: Vec<(String, String, Option<String>, Option<String>)> = lab
        .store()
        .read(|conn| {
            let mut stmt =
                conn.prepare("SELECT action, result, reason, project_id FROM audit ORDER BY seq")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .expect("audit");
    let has = |action: &str, reason: &str| {
        rows.iter()
            .any(|(a, r, why, _)| a == action && r == "denied" && why.as_deref() == Some(reason))
    };
    assert!(has("auth.login", "invalid_credentials"), "{rows:#?}");
    assert!(has("project.view", "not_visible"), "{rows:#?}");
    assert!(has("request.origin", "origin_rejected"), "{rows:#?}");
    assert!(has("request.csrf", "csrf_rejected"), "{rows:#?}");
    assert!(
        rows.iter()
            .any(|(a, r, _, _)| a == "auth.login" && r == "ok")
    );

    let dump: String = lab
        .store()
        .read(|conn| {
            let mut stmt = conn.prepare("SELECT * FROM audit")?;
            let columns = stmt.column_count();
            let mut rows = stmt.query([])?;
            let mut out = String::new();
            while let Some(row) = rows.next()? {
                for i in 0..columns {
                    let value: rusqlite::types::Value = row.get(i)?;
                    out.push_str(&format!("{value:?}|"));
                }
                out.push('\n');
            }
            Ok(out)
        })
        .expect("dump");
    let secrets = [
        PASSWORD.to_owned(),
        "wrong passphrase 98765".to_owned(),
        op.session.clone().expect("token"),
        op.csrf.clone().expect("csrf"),
        outsider.session.clone().expect("token"),
    ];
    for secret in &secrets {
        assert!(!dump.contains(secret.as_str()), "audit holds a secret");
    }
}
