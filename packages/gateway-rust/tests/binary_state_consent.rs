//! Session state, project state and consent routes through the production binary.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-state-consent-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-state-consent-secret")
            .env("HOOK_SECRET", "isolated-hook-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value["event"] == "gateway.ready"
                {
                    let _ = tx.send(value["address"].as_str().unwrap_or("").to_owned());
                    return;
                }
            }
        });
        let address = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(address) => address,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("gateway failed to become ready: {error}");
            }
        };
        assert!(address.starts_with("127.0.0.1:"));
        Self {
            child,
            directory,
            base: format!("http://{address}"),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[tokio::test]
async fn state_trust_and_consent_routes_are_owned_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username":name, "password":"owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;
    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let private_read = method == M::GET
                && matches!(
                    path.as_str(),
                    "/api/consent/tool-approvals" | "/api/consent/policy" | "/api/trust/levels"
                );
            let approval_status = method == M::GET
                && path.starts_with("/api/consent/pending/")
                && path.ends_with("/approve-all");
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            if private_read || (approval_status && status == 200) {
                assert_eq!(response.headers()["cache-control"], "private, no-store");
            }
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    // Unauthenticated consent access is rejected.
    let response = client
        .get(url("/api/consent/pending"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);

    // Consent: empty queues, counts and ownership of unknown ids.
    let (status, pending) = call(M::GET, "/api/consent/pending".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{pending}");
    let (status, count) = call(M::GET, "/api/consent/count".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{count}");
    let (status, policy) = call(M::GET, "/api/consent/policy".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{policy}");
    assert!(policy.get("activeProfileName").is_some());
    assert_eq!(policy["unknownToolsRequireConsent"], true);
    assert_eq!(
        policy["toolCount"],
        policy["permissions"].as_array().unwrap().len()
    );
    let (status, other_policy) =
        call(M::GET, "/api/consent/policy".into(), other.clone(), None).await;
    assert_eq!(status, 200, "{other_policy}");
    assert_eq!(other_policy, policy);

    let anonymous = client.get(url("/api/consent/policy")).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    let error = anonymous.text().await.unwrap();
    for field in [
        "permissions",
        "activeProfileName",
        "toolCount",
        "unknownToolsRequireConsent",
    ] {
        assert!(!error.contains(field), "Anonymous response exposed {field}");
    }

    // Per-user permanent tool approvals: auth, eligibility, CRUD and cross-user isolation.
    let approvals_path = "/api/consent/tool-approvals";
    assert_eq!(
        client
            .get(url(approvals_path))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(url(approvals_path))
            .json(&json!({"toolName":"file.write"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .delete(url(approvals_path))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .delete(url("/api/consent/tool-approvals/file.write"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let (status, initial) = call(M::GET, approvals_path.into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{initial}");
    assert_eq!(initial["approvals"], json!([]));
    let eligible_names: Vec<&str> = initial["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["name"].as_str())
        .collect();
    assert!(
        eligible_names.contains(&"file.write"),
        "expected file.write in eligible tools: {eligible_names:?}"
    );
    assert!(
        eligible_names.contains(&"terminal.run"),
        "expected terminal.run in eligible tools: {eligible_names:?}"
    );
    assert!(
        !eligible_names.contains(&"file.read"),
        "read-only tools must not appear in permanent approvals: {eligible_names:?}"
    );
    for ineligible in [
        "settings.update",
        "email_send",
        "browser.eval",
        "file.read",
        "unknown.tool",
    ] {
        let (status, rejected) = call(
            M::POST,
            approvals_path.into(),
            owner.clone(),
            Some(json!({"toolName": ineligible})),
        )
        .await;
        assert_eq!(status, 400, "{ineligible}: {rejected}");
        assert_eq!(rejected["error"], "TOOL_APPROVAL_UNAVAILABLE");
    }
    let (status, missing_field) = call(
        M::POST,
        approvals_path.into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 400, "{missing_field}");
    assert_eq!(missing_field["error"], "TOOL_APPROVAL_UNAVAILABLE");

    let (status, added_write) = call(
        M::POST,
        approvals_path.into(),
        owner.clone(),
        Some(json!({"toolName":"file.write"})),
    )
    .await;
    assert_eq!(status, 200, "{added_write}");
    assert_eq!(added_write["approvals"].as_array().unwrap().len(), 1);
    assert_eq!(added_write["approvals"][0]["toolName"], "file.write");
    assert!(
        added_write["approvals"][0]["approvedAt"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
    );
    let (status, added_term) = call(
        M::POST,
        approvals_path.into(),
        owner.clone(),
        Some(json!({"toolName":"terminal.run"})),
    )
    .await;
    assert_eq!(status, 200, "{added_term}");
    assert_eq!(
        added_term["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["toolName"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["file.write", "terminal.run"]
    );
    // Other users have an independent approval table and cannot mutate owner's approvals.
    let (status, other_list) = call(M::GET, approvals_path.into(), other.clone(), None).await;
    assert_eq!(status, 200, "{other_list}");
    assert_eq!(other_list["approvals"], json!([]));
    let (status, other_rm) = call(
        M::DELETE,
        "/api/consent/tool-approvals/file.write".into(),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{other_rm}");
    assert_eq!(other_rm["approvals"], json!([]));
    let (status, other_clear) = call(M::DELETE, approvals_path.into(), other.clone(), None).await;
    assert_eq!(status, 200, "{other_clear}");
    assert_eq!(other_clear["approvals"], json!([]));
    let (status, owner_still) = call(M::GET, approvals_path.into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{owner_still}");
    assert_eq!(owner_still["approvals"].as_array().unwrap().len(), 2);

    // Owner can remove a single tool approval or clear all approvals.
    let (status, after_remove) = call(
        M::DELETE,
        "/api/consent/tool-approvals/file.write".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{after_remove}");
    assert_eq!(
        after_remove["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["toolName"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["terminal.run"]
    );
    let (status, after_clear) = call(M::DELETE, approvals_path.into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{after_clear}");
    assert_eq!(after_clear["approvals"], json!([]));

    let (status, body) = call(M::GET, "/api/consent/nope".into(), owner.clone(), None).await;
    assert_eq!(status, 404, "{body}");
    for action in ["approve", "reject"] {
        let (status, body) = call(
            M::POST,
            format!("/api/consent/nope/{action}"),
            owner.clone(),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, 404, "{action} {body}");
    }

    // Trust levels.
    let (status, levels) = call(M::GET, "/api/trust/levels".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{levels}");
    assert!(
        levels["levels"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| entry["actionType"] != "fixture.trust")
    );
    let (status, reset) = call(
        M::POST,
        "/api/trust/levels/fixture.trust/reset".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{reset}");
    assert_eq!(
        reset,
        json!({"actionType":"fixture.trust","approvedCount":0,"revertedCount":0,"currentLevel":0})
    );
    for token in [&owner, &other] {
        let (status, updated) = call(M::GET, "/api/trust/levels".into(), token.clone(), None).await;
        assert_eq!(status, 200, "{updated}");
        assert!(updated["levels"].as_array().unwrap().contains(&reset));
    }
    let denied = client.get(url("/api/trust/levels")).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    let body = denied.json::<Value>().await.unwrap();
    assert!(body.get("levels").is_none());
    assert!(!body.to_string().contains("fixture.trust"));
    let (status, trust) = call(M::GET, "/api/trust".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{trust}");

    // Session state and archive are owner-scoped.
    let (status, session) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap().to_owned();

    // Session-wide approval can only be inspected or changed by its owner.
    let approve_all = format!("/api/consent/pending/{id}/approve-all");
    let pending_for_session = format!("/api/consent/pending/{id}");
    let response = client.get(url(&approve_all)).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let denied = response.json::<Value>().await.unwrap();
    assert!(denied.get("approveAllEnabled").is_none());
    for method in [M::GET, M::POST, M::DELETE] {
        let (status, body) = call(method, approve_all.clone(), other.clone(), None).await;
        assert_eq!(status, 404, "{body}");
        assert!(body.get("approveAllEnabled").is_none());
    }
    let (status, body) = call(M::GET, pending_for_session.clone(), other.clone(), None).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = call(M::GET, pending_for_session, owner.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["requests"], json!([]));
    let (status, body) = call(M::GET, approve_all.clone(), owner.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["sessionId"], id);
    assert_eq!(body["approveAllEnabled"], false);
    let (status, body) = call(M::POST, approve_all.clone(), owner.clone(), Some(json!({}))).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["approveAllEnabled"], true);
    assert_eq!(body["approvedCount"], 0);
    let (status, body) = call(M::GET, approve_all.clone(), other.clone(), None).await;
    assert_eq!(status, 404, "{body}");
    assert!(body.get("approveAllEnabled").is_none());
    let (status, body) = call(M::DELETE, approve_all.clone(), other.clone(), None).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = call(M::GET, approve_all.clone(), owner.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["sessionId"], id);
    assert_eq!(body["approveAllEnabled"], true);
    let (status, body) = call(M::DELETE, approve_all.clone(), owner.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["approveAllEnabled"], false);
    let (status, body) = call(M::GET, approve_all.clone(), owner.clone(), None).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["sessionId"], id);
    assert_eq!(body["approveAllEnabled"], false);
    let state_path = format!("/api/sessions/{id}/state");
    let filtered = format!("{state_path}?keys=%20panel%20");
    let (status, saved) = call(
        M::PATCH,
        state_path.clone(),
        owner.clone(),
        Some(json!({"panel":"open","draft":"private"})),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    for (path, token, expected) in [
        (state_path.as_str(), Some(&owner), 200),
        (filtered.as_str(), Some(&owner), 200),
        (state_path.as_str(), Some(&other), 404),
        (state_path.as_str(), None, 401),
        ("/api/sessions/missing-session/state", Some(&owner), 404),
    ] {
        for method in [M::GET, M::HEAD] {
            let mut request = client.request(method.clone(), url(path));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            if method == M::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if expected == 200 {
                let body = response.json::<Value>().await.unwrap();
                if path == filtered {
                    assert_eq!(body, json!({"panel":"open"}));
                } else {
                    assert_eq!(body["panel"], "open");
                    assert_eq!(body["draft"], "private");
                }
            }
        }
    }
    let (status, state) = call(
        M::GET,
        format!("/api/sessions/{id}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    let (status, _) = call(
        M::GET,
        format!("/api/sessions/{id}/state"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::PATCH,
        format!("/api/sessions/{id}/state"),
        other.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, body) = call(
        M::POST,
        format!("/api/sessions/{id}/archive"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(status == 200 || status == 204, "{status} {body}");
    let (_, got) = call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
    assert_eq!(got["status"], "archived", "{got}");

    // Project state and project sessions are owner-scoped.
    let (status, project) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title":"Gamma"})),
    )
    .await;
    assert_eq!(status, 201, "{project}");
    let pid = project["id"].as_str().unwrap().to_owned();
    let state_path = format!("/api/projects/{pid}/state");
    let filtered = format!("{state_path}?keys=%20panel%20,unknown");
    let (status, saved) = call(
        M::PATCH,
        state_path.clone(),
        owner.clone(),
        Some(json!({"panel":"open","draft":"private"})),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    for (path, token, expected) in [
        (state_path.as_str(), Some(&owner), 200),
        (filtered.as_str(), Some(&owner), 200),
        (state_path.as_str(), Some(&other), 404),
        (state_path.as_str(), None, 401),
        ("/api/projects/missing-project/state", Some(&owner), 404),
    ] {
        for method in [M::GET, M::HEAD] {
            let mut request = client.request(method.clone(), url(path));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            if method == M::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if expected == 200 {
                let body = response.json::<Value>().await.unwrap();
                if path == filtered {
                    assert_eq!(body, json!({"panel":"open"}));
                } else {
                    assert_eq!(body["panel"], "open");
                    assert_eq!(body["draft"], "private");
                }
            }
        }
    }
    for (query, expected) in [
        ("keys=unknown", json!({})),
        ("keys=", json!({"panel":"open","draft":"private"})),
        (
            "keys=panel&keys=unknown",
            json!({"panel":"open","draft":"private"}),
        ),
    ] {
        let (status, body) =
            call(M::GET, format!("{state_path}?{query}"), owner.clone(), None).await;
        assert_eq!(status, 200);
        assert_eq!(body, expected);
    }
    let (status, _) = call(
        M::PATCH,
        state_path.clone(),
        owner.clone(),
        Some(json!({"project.panel":"legacy"})),
    )
    .await;
    assert_eq!(status, 200);
    for (keys, expected) in [
        ("%EF%BB%BFpanel%20,unknown", json!({"panel":"open"})),
        ("project.panel", json!({"project.panel":"legacy"})),
    ] {
        let (status, body) = call(
            M::GET,
            format!("{state_path}?keys={keys}"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(body, expected);
    }
    let (status, migrated) = call(
        M::GET,
        format!("{state_path}?keys=project.ui"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(migrated["project.ui"]["panel"], "legacy");
    assert_eq!(migrated.as_object().unwrap().len(), 1);
    let (status, state) = call(
        M::GET,
        format!("/api/projects/{pid}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    let (status, _) = call(
        M::GET,
        format!("/api/projects/{pid}/state"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, body) = call(
        M::GET,
        format!("/api/projects/{pid}/sessions"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, _) = call(
        M::GET,
        format!("/api/projects/{pid}/sessions"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);

    let (status, _) = call(
        M::POST,
        format!("/api/projects/{pid}/sessions"),
        other.clone(),
        Some(json!({"name":"intruder","projectPath":"/etc"})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, created) = call(
        M::POST,
        format!("/api/projects/{pid}/sessions"),
        owner.clone(),
        Some(json!({"name":"inside","projectPath":"/etc"})),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    assert_ne!(created["projectPath"], "/etc", "{created}");
    let (_, listed) = call(
        M::GET,
        format!("/api/projects/{pid}/sessions"),
        owner.clone(),
        None,
    )
    .await;
    assert!(listed.to_string().contains("inside"), "{listed}");

    for (query, token, expected) in [
        ("", Some(&owner), 200),
        ("?status=archived&%73tatus=all", Some(&owner), 200),
        ("", Some(&other), 404),
        ("", None, 401),
    ] {
        for method in [M::GET, M::HEAD] {
            let path = format!("/api/projects/{pid}/sessions{query}");
            let mut request = client.request(method.clone(), url(&path));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            if method == M::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if expected == 200 {
                let body = response.json::<Value>().await.unwrap();
                assert!(body.to_string().contains("inside"), "{body}");
            }
        }
    }

    // Repositories start empty and are not shared between users.
    let (status, repos) = call(M::GET, "/api/repos".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{repos}");
    let (status, _) = call(M::DELETE, "/api/repos/nope".into(), other.clone(), None).await;
    assert_eq!(status, 404);
}

/// Minimal WebSocket client over the gateway's own frame codec.
struct WsClient(tokio::net::TcpStream);

impl WsClient {
    async fn connect(base: &str, token: &str) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"));
        Self(stream)
    }

    /// Next text message, or None if nothing arrives within `wait`.
    async fn next(&mut self, wait: Duration) -> Option<serde_json::Value> {
        use jait_gateway::ws::{OpCode, read_frame, write_client_frame};
        tokio::time::timeout(wait, async {
            loop {
                let frame = read_frame(&mut self.0, 1 << 20).await.unwrap()?;
                match frame.opcode {
                    OpCode::Text => return serde_json::from_str(frame.text()?).ok(),
                    OpCode::Ping => {
                        write_client_frame(&mut self.0, OpCode::Pong, &frame.payload, [1, 2, 3, 4])
                            .await
                            .unwrap()
                    }
                    OpCode::Pong => {}
                    _ => return None,
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn until(&mut self, kind: &str, wait: Duration) -> Option<serde_json::Value> {
        let deadline = tokio::time::Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            let message = self.next(left).await?;
            if message["type"] == kind {
                return Some(message);
            }
        }
        None
    }
}

#[tokio::test]
async fn session_events_reach_only_the_owner_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"event-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let invite: Value = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client.post(url("/api/auth/register"))
        .json(&json!({"username":"event-other","password":"owner-pass-123","invitation":invite["invitation"]}))
        .send().await.unwrap().json().await.unwrap();
    let other = other["access_token"].as_str().unwrap();
    let mut owner_socket = WsClient::connect(&gateway.base, owner).await;
    let mut other_socket = WsClient::connect(&gateway.base, other).await;
    // Consume the connection greeting before issuing mutations.
    assert_eq!(
        owner_socket.next(Duration::from_secs(5)).await.unwrap()["type"],
        "session.created"
    );
    assert_eq!(
        other_socket.next(Duration::from_secs(5)).await.unwrap()["type"],
        "session.created"
    );
    let created: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(owner)
        .json(&json!({"name":"original"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap();
    let event = owner_socket
        .until("chat.created", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(event["sessionId"], "");
    assert_eq!(event["payload"]["session"]["id"], id);
    let response = client
        .patch(url(&format!("/api/sessions/{id}")))
        .bearer_auth(owner)
        .json(&json!({"name":"renamed"}))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let event = owner_socket
        .until("chat.updated", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(event["payload"]["session"]["name"], "renamed");

    let settings = json!({
        "chat.provider":"codex",
        "chat.cliModels":{"codex":"test-model"},
        "chat.reasoningEffort":"high",
        "chat.providerRuntimeMode":"acp",
    });
    let mut parent_state = settings.clone();
    parent_state["draft"] = json!("parent draft");
    let response = client
        .patch(url(&format!("/api/sessions/{id}/state")))
        .bearer_auth(owner)
        .json(&parent_state)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);

    let fork = format!("/api/sessions/{id}/fork");
    for (token, status) in [(owner, 400), (other, 404)] {
        let response = client
            .post(url(&format!("{fork}?kind=unknown")))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if token == owner {
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({
                    "error":"VALIDATION_ERROR", "details":"Unknown fork kind",
                })
            );
        }
    }
    for (query, kind, name) in [
        ("", "question", "Question · renamed"),
        ("?kind=manual", "manual", "Fork · renamed"),
    ] {
        let response = client
            .post(url(&format!("{fork}{query}")))
            .bearer_auth(owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
        let branch: Value = response.json().await.unwrap();
        let metadata: Value = serde_json::from_str(branch["metadata"].as_str().unwrap()).unwrap();
        assert_eq!(branch["name"], name);
        assert_eq!(
            metadata["branch"],
            json!({
                "kind":kind, "parentSessionId":id, "forkedAt":branch["createdAt"],
            })
        );
        let event = owner_socket
            .until("chat.created", Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(
            event,
            json!({
                "type":"chat.created", "sessionId":"", "timestamp":branch["createdAt"],
                "payload":{"projectId":null,"session":branch},
            })
        );
        let branch_id = branch["id"].as_str().unwrap();
        let response = client
            .get(url(&format!("/api/sessions/{branch_id}/state")))
            .bearer_auth(owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.json::<Value>().await.unwrap(), settings);
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let count = db.query_row(
            "SELECT count(*) FROM audit_log WHERE session_id=? AND action_type='session.fork' AND status='executed' AND consent_method='auto'",
            [branch_id], |row| row.get::<_, i64>(0),
        ).unwrap();
        assert_eq!(count, 1);
    }
    assert!(
        other_socket
            .until("chat.created", Duration::from_millis(300))
            .await
            .is_none()
    );
    assert!(
        other_socket
            .until("chat.updated", Duration::from_millis(300))
            .await
            .is_none()
    );
}

#[tokio::test]
async fn email_and_hooks_enforce_composed_runtime_boundaries() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let response = client.get(url("/api/email/accounts")).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let token = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let response = client
        .get(url("/api/email/accounts"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["accounts"],
        json!([])
    );
    let response = client
        .post(url("/api/email/accounts"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    for (path, expected) in [
        ("/hooks/wake", json!({"ok": true})),
        (
            "/hooks/agent",
            json!({"ok": true, "result": {"accepted": true}}),
        ),
    ] {
        let response = client
            .post(url(path))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        let response = client
            .post(url(path))
            .header("x-hook-token", "isolated-hook-secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.json::<Value>().await.unwrap(), expected);
    }
}

#[tokio::test]
async fn email_configuration_and_saved_accounts_are_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let base = &gateway.base;
    let register = |name, invitation: Option<Value>| {
        let client = &client;
        async move {
            let mut body = json!({"username": name, "password": "owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            client
                .post(format!("{base}/api/auth/register"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invitation: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = register("other", Some(invitation["invitation"].clone())).await;
    let call = |method, path: &str, token: &str, body: Option<Value>| {
        let mut request = client
            .request(method, format!("{base}{path}"))
            .bearer_auth(token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        async move {
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    use reqwest::Method as M;
    let config = "/api/email/config";
    let gmail = "/api/email/config/gmail";
    let connect = "/api/email/connect/gmail";
    let discover = "/api/email/discover";
    for (path, message) in [
        (discover, "Email is required"),
        (
            "/api/email/discover?email=owner%40localhost",
            "Automatic settings unavailable. Enter your provider's IMAP and SMTP settings.",
        ),
    ] {
        let response = client
            .get(format!("{base}{path}"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let status = response.status().as_u16();
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(status, 400, "{path}");
        assert_eq!(body, json!({"error": message}), "{path}");
        let head = client
            .head(format!("{base}{path}"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(head.status().as_u16(), 400, "{path}");
        assert_eq!(head.headers()["cache-control"], "private, no-store");
        assert!(head.bytes().await.unwrap().is_empty());
    }
    for method in [M::GET, M::HEAD] {
        let response = client
            .request(method.clone(), format!("{base}{discover}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        if method == M::HEAD {
            assert!(response.bytes().await.unwrap().is_empty());
        }
    }
    let reset = json!({"providers":{"gmail":false,"outlook":false}});
    for path in [config, connect] {
        assert_eq!(
            client
                .get(format!("{base}{path}"))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    assert_eq!(
        client
            .post(format!("{base}{gmail}"))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        call(
            M::POST,
            gmail,
            &owner,
            Some(json!({"clientId":"fixture-client","clientSecret":" "}))
        )
        .await,
        (
            400,
            json!({"error":"clientId and clientSecret are required"})
        )
    );
    assert_eq!(
        call(M::GET, config, &owner, None).await,
        (200, reset.clone())
    );
    assert_eq!(
        call(
            M::POST,
            gmail,
            &owner,
            Some(json!({"clientId":" fixture-client ","clientSecret":"test-secret"}))
        )
        .await,
        (200, json!({"ok":true}))
    );
    assert_eq!(
        call(M::GET, config, &owner, None).await,
        (200, json!({"providers":{"gmail":true,"outlook":false}}))
    );
    assert_eq!(
        call(M::GET, config, &other, None).await,
        (200, reset.clone())
    );
    for method in [M::GET, M::HEAD] {
        for (token, status) in [(Some(&owner), 200), (Some(&other), 200), (None, 401)] {
            let mut request = client.request(method.clone(), format!("{base}{config}"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            assert!(!body.contains("fixture-client") && !body.contains("test-secret"));
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if token.is_some() {
                assert_eq!(
                    serde_json::from_str::<Value>(&body).unwrap(),
                    json!({"providers":{"gmail":token == Some(&owner),"outlook":false}})
                );
            } else {
                assert!(!body.contains("providers"));
            }
        }
    }
    let (status, connection) = call(M::GET, connect, &owner, None).await;
    assert_eq!(status, 200, "{connection}");
    let auth_url = url::Url::parse(connection["authUrl"].as_str().unwrap()).unwrap();
    assert_eq!(auth_url.scheme(), "https");
    assert_eq!(auth_url.host_str(), Some("accounts.google.com"));
    let query: std::collections::HashMap<_, _> = auth_url.query_pairs().collect();
    assert_eq!(query["client_id"], "fixture-client");
    assert_eq!(
        query["redirect_uri"],
        format!("{base}/api/email/oauth/callback")
    );
    assert_eq!(query["code_challenge_method"], "S256");
    assert!(!query["state"].is_empty());
    assert!(!auth_url.as_str().contains("test-secret"));
    assert_eq!(call(M::GET, connect, &other, None).await.0, 400);
    for method in [M::GET, M::HEAD] {
        for (token, path, status) in [
            (Some(&owner), connect, 200),
            (Some(&other), connect, 400),
            (None, connect, 401),
            (Some(&owner), "/api/email/connect/unknown", 400),
        ] {
            let mut request = client.request(method.clone(), format!("{base}{path}"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            assert!(!body.contains("test-secret"));
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if status == 200 {
                let payload: Value = serde_json::from_str(&body).unwrap();
                let next = url::Url::parse(payload["authUrl"].as_str().unwrap()).unwrap();
                assert_eq!(next.origin(), auth_url.origin());
                let fresh: std::collections::HashMap<_, _> = next.query_pairs().collect();
                assert!(!fresh["state"].is_empty());
                assert_ne!(fresh["state"], query["state"]);
            } else {
                assert!(!body.contains("authUrl") && !body.contains("fixture-client"));
            }
        }
    }
    assert_eq!(
        call(
            M::POST,
            gmail,
            &owner,
            Some(json!({"clientId":"","clientSecret":""}))
        )
        .await,
        (200, json!({"ok":true}))
    );
    assert_eq!(call(M::GET, config, &owner, None).await, (200, reset));

    let callback = url::Url::parse(&format!("{base}/api/email/oauth/callback")).unwrap();
    let blocked = client
        .get(callback.clone())
        .header("origin", "https://unrelated.example.test")
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 403);
    for (query, message, content_type, policy) in [
        (
            "",
            "Missing authorization code.",
            "text/html; charset=utf-8",
            "private, no-store",
        ),
        (
            "error=access_denied",
            "access_denied",
            "text/html; charset=utf-8",
            "private, no-store",
        ),
        (
            "state=teams-calendar.unknown&error=access_denied",
            "Calendar access was not granted.",
            "text/plain; charset=utf-8",
            "no-store",
        ),
    ] {
        let mut url = callback.clone();
        url.set_query(Some(query));
        for method in [M::GET, M::HEAD] {
            let response = client
                .request(method.clone(), url.clone())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()["content-type"], content_type);
            assert_eq!(response.headers()["cache-control"], policy);
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if content_type.starts_with("text/plain") {
                assert_eq!(body, message);
            } else {
                assert!(body.contains(message));
            }
        }
    }
    let rejected = client
        .get(
            url::Url::parse_with_params(
                callback.as_str(),
                [
                    ("error", "access_denied"),
                    ("error_description", "Review <mail> & retry"),
                ],
            )
            .unwrap(),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 200);
    assert_eq!(rejected.headers()["cache-control"], "private, no-store");
    assert_eq!(
        rejected.headers()["content-type"],
        "text/html; charset=utf-8"
    );
    let html = rejected.text().await.unwrap();
    assert!(html.contains("Review &lt;mail&gt; &amp; retry"));
    assert!(html.contains("type:'jait-email-oauth',ok:false"));
    // With credentials removed, a valid state is consumed without contacting the provider.
    for message in [
        "OAuth credentials are no longer configured.",
        "OAuth state is invalid or expired.",
    ] {
        let response = client
            .get(
                url::Url::parse_with_params(
                    callback.as_str(),
                    [("code", "fixture-code"), ("state", query["state"].as_ref())],
                )
                .unwrap(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.text().await.unwrap().contains(message));
    }

    // Exercise account management against an imported record without contacting a mailbox.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(db.execute(
        "INSERT INTO email_accounts (id,user_id,provider,email,display_name,created_at,updated_at)
         SELECT 'fixture-account',id,'gmail','user@example.test','Old name',
                '2026-01-01T00:00:00Z','2026-01-01T00:00:00Z' FROM users WHERE username='owner'", [],
    ).unwrap(), 1);
    drop(db);
    let accounts = "/api/email/accounts";
    let account = "/api/email/accounts/fixture-account";
    let (_, listed) = call(M::GET, accounts, &owner, None).await;
    assert_eq!(listed["accounts"][0]["id"], "fixture-account");
    assert_eq!(
        call(M::GET, accounts, &other, None).await,
        (200, json!({"accounts":[]}))
    );
    for method in [M::GET, M::HEAD] {
        for (token, status) in [(Some(&owner), 200), (Some(&other), 200), (None, 401)] {
            let mut request = client.request(method.clone(), format!("{base}{accounts}"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if token == Some(&owner) {
                assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), listed);
            } else {
                assert!(!body.contains("fixture-account"));
                assert!(!body.contains("user@example.test"));
                if token.is_some() {
                    assert_eq!(
                        serde_json::from_str::<Value>(&body).unwrap(),
                        json!({"accounts":[]})
                    );
                }
            }
        }
    }
    // The same body must never select mailbox setup on HEAD.
    let response = client
        .head(format!("{base}{accounts}"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    assert!(response.bytes().await.unwrap().is_empty());
    assert_eq!(
        call(M::POST, accounts, &owner, Some(json!({}))).await.0,
        400
    );
    assert_eq!(
        call(M::GET, accounts, &owner, None).await,
        (200, listed.clone())
    );
    let cached = "cached=true&accountId=fixture-account";
    for method in [M::GET, M::HEAD] {
        for (token, query, status) in [
            (Some(&owner), cached, 200),
            (Some(&other), cached, 400),
            (None, cached, 401),
            (Some(&owner), "accountId=missing", 400),
        ] {
            let mut request =
                client.request(method.clone(), format!("{base}/api/email/messages?{query}"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if status == 200 {
                assert_eq!(
                    serde_json::from_str::<Value>(&body).unwrap(),
                    json!({"messages":null})
                );
            } else {
                let error = serde_json::from_str::<Value>(&body).unwrap();
                assert!(error.get("messages").is_none());
                assert!(!body.contains("user@example.test"));
            }
        }
    }
    let images = "/api/email/images";
    let image_request = json!({
        "accountId":"fixture-account",
        "urls":["http://images.example.test/photo.png", "https://127.0.0.1/photo.png"]
    });
    assert_eq!(
        client
            .post(format!("{base}{images}"))
            .json(&image_request)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        call(M::POST, images, &other, Some(image_request.clone())).await,
        (404, json!({"error":"Account not found"}))
    );
    assert_eq!(
        call(M::POST, images, &owner, Some(image_request)).await,
        (200, json!({"images":{}}))
    );
    let patch =
        Some(json!({"displayName":"My mailbox","signature":"Regards","signatureEnabled":false}));
    for (method, body) in [(M::PATCH, patch.clone()), (M::DELETE, None)] {
        assert_eq!(
            call(method, account, &other, body).await,
            (404, json!({"error":"Account not found"}))
        );
    }
    let (status, updated) = call(M::PATCH, account, &owner, patch).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["account"]["displayName"], "My mailbox");
    assert_eq!(updated["account"]["signature"], "Regards");
    assert_eq!(updated["account"]["signatureEnabled"], false);
    let (_, listed) = call(M::GET, accounts, &owner, None).await;
    assert_eq!(listed["accounts"], json!([updated["account"]]));
    assert_eq!(
        call(M::DELETE, account, &owner, None).await,
        (200, json!({"ok":true}))
    );
    assert_eq!(
        call(M::GET, accounts, &owner, None).await,
        (200, json!({"accounts":[]}))
    );
}

#[tokio::test]
async fn removed_account_cannot_read_saved_tool_approvals() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let account = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"retired", "password":"fixture-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let url = format!("{}/api/consent/tool-approvals", gateway.base);
    let saved = client
        .post(&url)
        .bearer_auth(token)
        .json(&json!({"toolName":"file.write"}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let read = || client.get(&url).bearer_auth(token);
    let before = read().send().await.unwrap();
    assert_eq!(before.status(), 200);
    assert_eq!(before.headers()["cache-control"], "private, no-store");
    let list = before.json::<Value>().await.unwrap();
    assert_eq!(list["approvals"].as_array().unwrap().len(), 1);
    assert_eq!(list["approvals"][0]["toolName"], "file.write");

    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
        assert_eq!(
            db.execute("DELETE FROM users WHERE username='retired'", [])
                .unwrap(),
            1
        );
    }
    for request in [read(), client.get(&url)] {
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), 401);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"detail":"login_required"})
        );
    }
}
