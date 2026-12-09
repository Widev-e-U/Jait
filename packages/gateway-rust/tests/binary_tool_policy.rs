//! Live user tool settings must apply to direct execution through the production binary.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-tool-policy-tests")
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
            .env("JWT_SECRET", "isolated-tool-policy-test-secret")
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
async fn direct_execution_tracks_live_disabled_tool_settings() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 200);
    let registered: Value = registered.json().await.unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 201);
    let session: Value = session.json().await.unwrap();
    let session_id = session["id"].as_str().unwrap();
    let execute = || async {
        let response = client
            .post(url("/api/tools/execute"))
            .bearer_auth(token)
            .json(
                &json!({"tool":"file.read", "sessionId":session_id, "input":{"path":"notes.txt"}}),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        response.json::<Value>().await.unwrap()
    };
    let missing_input = client
        .post(url("/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"file.read", "sessionId":session_id}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let null_input = client
        .post(url("/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"file.read", "sessionId":session_id, "input":null}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(null_input, missing_input);
    let initial = execute().await;
    assert!(
        initial.to_string().contains("binary-policy-marker"),
        "{initial}"
    );
    for disabled in [true, false] {
        let tools = if disabled {
            json!(["file.read"])
        } else {
            json!([])
        };
        let response = client
            .patch(url("/api/auth/settings"))
            .bearer_auth(token)
            .json(&json!({"disabled_tools": tools}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let result = execute().await;
        if disabled {
            assert_eq!(result["ok"], false, "{result}");
            assert!(result.to_string().contains("disabled"), "{result}");
            assert!(
                !result.to_string().contains("binary-policy-marker"),
                "{result}"
            );
        } else {
            assert!(
                result.to_string().contains("binary-policy-marker"),
                "{result}"
            );
        }
    }
}

#[tokio::test]
async fn file_stat_returns_metadata_for_allowed_paths_over_http_and_mcp() {
    let gateway = Gateway::start();
    let notes = gateway.directory.join("notes.txt");
    let time = std::time::UNIX_EPOCH + Duration::from_millis(1_700_000_000_123);
    std::fs::File::open(&notes)
        .unwrap()
        .set_modified(time)
        .unwrap();
    let denied_dir = gateway.directory.join(".ssh");
    std::fs::create_dir(&denied_dir).unwrap();
    std::fs::write(denied_dir.join("private"), "blocked").unwrap();
    std::os::unix::fs::symlink(&notes, gateway.directory.join("alias")).unwrap();
    std::os::unix::fs::symlink(&denied_dir, gateway.directory.join("redirect")).unwrap();

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let execute = |path: &str| {
        client
            .post(url("/api/tools/execute"))
            .bearer_auth(token)
            .json(&json!({
                "tool":"file.stat", "sessionId":session["id"], "input":{"path":path},
            }))
    };
    let result: Value = execute("notes.txt")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let metadata = json!({
        "path":"notes.txt", "size":20, "isDirectory":false, "modified":"2023-11-14T22:13:20.123Z",
    });
    let mut data = result["data"].clone();
    data.as_object_mut().unwrap().remove("pageLinks");
    assert_eq!(data, metadata);

    let mcp: Value = client
        .post(url("/mcp"))
        .bearer_auth(token)
        .header("x-jait-session-id", session["id"].as_str().unwrap())
        .json(&json!({"jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":"file_stat", "arguments":{"path":"notes.txt"}}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mcp["result"]["isError"], false, "{mcp}");
    let mcp_result: Value =
        serde_json::from_str(mcp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(mcp_result["data"], result["data"]);

    let root: Value = execute(".")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(root["ok"], true, "{root}");
    assert_eq!(root["data"]["isDirectory"], true);

    for path in [
        ".ssh/private",
        "../outside",
        "alias",
        "redirect/private",
        "missing",
    ] {
        let result: Value = execute(path)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result["ok"], false, "{path}: {result}");
        assert!(result["data"]["size"].is_null(), "{path}: {result}");
        assert!(result["data"]["modified"].is_null(), "{path}: {result}");
    }
}

#[tokio::test]
async fn direct_file_patch_replaces_first_match_after_owner_approval() {
    let gateway = Gateway::start();
    let notes = gateway.directory.join("notes.txt");
    std::fs::write(&notes, "marker marker").unwrap();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let request = client
        .post(url("/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({
            "tool":"file.patch", "sessionId":session["id"],
            "input":{"path":"notes.txt", "search":"marker", "replace":"updated"}
        }));
    let running = tokio::spawn(async move { request.send().await.unwrap() });
    let consent_id = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending: Value = client
                .get(url("/api/consent/pending"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(id) = pending["requests"][0]["id"].as_str() {
                break id.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("file.patch must request consent");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "marker marker");
    let approved = client
        .post(url(&format!("/api/consent/{consent_id}/approve")))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(approved.status(), 200);
    let result: Value = running
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(std::fs::read_to_string(&notes).unwrap(), "updated marker");
}

#[tokio::test]
async fn direct_execution_rejects_invalid_request_bodies() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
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
    for (content_type, body, status, code) in [
        (
            "application/json",
            "{",
            400,
            "FST_ERR_CTP_INVALID_JSON_BODY",
        ),
        ("application/json", "", 400, "FST_ERR_CTP_EMPTY_JSON_BODY"),
        (
            "application/json",
            r#"{"tool":"file.read","input":{"__proto__":{}}}"#,
            400,
            "FST_ERR_CTP_INVALID_JSON_BODY",
        ),
        (
            "application/octet-stream",
            "{}",
            415,
            "FST_ERR_CTP_INVALID_MEDIA_TYPE",
        ),
    ] {
        let response = client
            .post(url("/api/tools/execute"))
            .bearer_auth(&token)
            .header("content-type", content_type)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(response.json::<Value>().await.unwrap()["code"], code);
    }
    let response = client
        .post(url("/api/tools/execute"))
        .bearer_auth(&token)
        .header("content-type", "application/json")
        .body("x".repeat(256 * 1024 + 1))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
}

#[tokio::test]
async fn direct_execution_does_not_treat_remote_project_as_local() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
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
    let project = client
        .post(url("/api/projects"))
        .bearer_auth(&token)
        .json(&json!({"title":"Remote", "rootPath":gateway.directory, "nodeId":"remote-node"}))
        .send()
        .await
        .unwrap();
    assert_eq!(project.status(), 201);
    let project = project.json::<Value>().await.unwrap();
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({"projectId":project["id"], "projectPath":gateway.directory}))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 201);
    let session = session.json::<Value>().await.unwrap();
    for node in [Value::Null, json!("gateway"), json!("remote-node")] {
        let response = client.post(url("/api/tools/execute")).bearer_auth(&token)
            .json(&json!({"tool":"file.read", "sessionId":session["id"], "nodeId":node, "input":{"path":"notes.txt"}}))
            .send().await.unwrap();
        assert_eq!(response.status(), 503);
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(body["error"], "REMOTE_NODE_UNAVAILABLE");
        assert!(!body.to_string().contains("binary-policy-marker"));
    }
    // A child with a local node can inherit remote project authority.
    let child = client
        .post(url("/api/projects"))
        .bearer_auth(&token)
        .json(&json!({"title":"Child", "parentId":project["id"], "nodeId":"gateway"}))
        .send()
        .await
        .unwrap();
    assert_eq!(child.status(), 201);
    let child = child.json::<Value>().await.unwrap();
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({"projectId":child["id"], "projectPath":gateway.directory}))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 201);
    let session = session.json::<Value>().await.unwrap();
    let mcp = client
        .post(url("/mcp"))
        .bearer_auth(&token)
        .header("x-jait-session-id", session["id"].as_str().unwrap())
        .json(&json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"file_read", "arguments":{"path":"notes.txt"}}}))
        .send().await.unwrap();
    assert_eq!(mcp.status(), 200);
    let mcp = mcp.json::<Value>().await.unwrap();
    assert_eq!(mcp["result"]["isError"], true, "{mcp}");
    assert!(!mcp.to_string().contains("binary-policy-marker"));
    // The next call uses current ancestry, not authority cached when the session was created.
    for (node, allowed) in [("gateway", true), ("remote-node", false)] {
        let update = client
            .patch(url(&format!(
                "/api/projects/{}",
                project["id"].as_str().unwrap()
            )))
            .bearer_auth(&token)
            .json(&json!({"nodeId":node}))
            .send()
            .await
            .unwrap();
        assert_eq!(update.status(), 200);
        let mcp = client.post(url("/mcp")).bearer_auth(&token)
            .header("x-jait-session-id", session["id"].as_str().unwrap())
            .json(&json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{"name":"file_read", "arguments":{"path":"notes.txt"}}}))
            .send().await.unwrap().json::<Value>().await.unwrap();
        assert_eq!(mcp["result"]["isError"], !allowed, "{mcp}");
        assert_eq!(
            mcp.to_string().contains("binary-policy-marker"),
            allowed,
            "{mcp}"
        );
    }
    let response = client
        .post(url("/api/chat"))
        .bearer_auth(&token)
        .json(&json!({"sessionId":session["id"], "content":"read notes"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 503);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "REMOTE_NODE_UNAVAILABLE"
    );
    let providers = client
        .get(url("/api/providers"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let list = providers["providers"]
        .as_array()
        .or(providers.as_array())
        .unwrap();
    let provider = list[0]["id"].as_str().unwrap();
    let thread = client
        .post(url("/api/threads"))
        .bearer_auth(&token)
        .json(&json!({"title":"Remote", "sessionId":session["id"], "providerId":provider}))
        .send()
        .await
        .unwrap();
    assert_eq!(thread.status(), 201);
    let thread = thread.json::<Value>().await.unwrap();
    let response = client
        .post(url(&format!(
            "/api/threads/{}/start",
            thread["id"].as_str().unwrap()
        )))
        .bearer_auth(&token)
        .json(&json!({"message":"read notes"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 503);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "REMOTE_NODE_UNAVAILABLE"
    );
    let response = client
        .post(url("/api/tools/execute"))
        .bearer_auth(&token)
        .json(&json!({"tool":"file.read", "sessionId":session["id"], "input":{"path":"notes.txt"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 503);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "REMOTE_NODE_UNAVAILABLE"
    );
}

#[tokio::test]
async fn project_authority_is_rechecked_after_tool_consent() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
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
    let project = client
        .post(url("/api/projects"))
        .bearer_auth(&token)
        .json(&json!({"title":"Local", "rootPath":gateway.directory, "nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({"projectId":project["id"], "projectPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    for mcp in [false, true] {
        let patch = client
            .patch(url(&format!(
                "/api/projects/{}",
                project["id"].as_str().unwrap()
            )))
            .bearer_auth(&token)
            .json(&json!({"nodeId":"gateway"}))
            .send()
            .await
            .unwrap();
        assert_eq!(patch.status(), 200);
        let request = if mcp {
            client.post(url("/mcp")).bearer_auth(&token).header("x-jait-session-id", session_id)
                .json(&json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"file_write", "arguments":{"path":"notes.txt", "content":"unauthorized-change"}}}))
        } else {
            client.post(url("/api/tools/execute")).bearer_auth(&token)
                .json(&json!({"tool":"file.write", "sessionId":session_id, "input":{"path":"notes.txt", "content":"unauthorized-change"}}))
        };
        let running = tokio::spawn(async move { request.send().await.unwrap() });
        let consent_id = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let pending = client
                    .get(url("/api/consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(id) = pending["requests"]
                    .as_array()
                    .and_then(|r| r.first())
                    .and_then(|r| r["id"].as_str())
                {
                    break id.to_owned();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("tool must request consent");
        let patch = client
            .patch(url(&format!(
                "/api/projects/{}",
                project["id"].as_str().unwrap()
            )))
            .bearer_auth(&token)
            .json(&json!({"nodeId":"remote-node"}))
            .send()
            .await
            .unwrap();
        assert_eq!(patch.status(), 200);
        let approved = client
            .post(url(&format!("/api/consent/{consent_id}/approve")))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(approved.status(), 200);
        let response = running.await.unwrap();
        let body = response.text().await.unwrap();
        assert!(
            body.contains("Project execution authority is no longer available"),
            "{body}"
        );
        assert_eq!(
            std::fs::read_to_string(gateway.directory.join("notes.txt")).unwrap(),
            "binary-policy-marker"
        );
    }
}

#[tokio::test]
async fn session_root_removal_is_rechecked_after_tool_consent() {
    let gateway = Gateway::start();
    let original_root = gateway.directory.join("original");
    std::fs::create_dir(&original_root).unwrap();
    std::fs::write(original_root.join("notes.txt"), "binary-policy-marker").unwrap();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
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
    let project = client
        .post(url("/api/projects"))
        .bearer_auth(&token)
        .json(&json!({"title":"Local", "rootPath":original_root, "nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({"projectId":project["id"], "projectPath":original_root}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    for mcp in [false, true] {
        let patch = client
            .post(url(&format!("/api/sessions/{session_id}/move")))
            .bearer_auth(&token)
            .json(&json!({"projectId":project["id"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(patch.status(), 200);
        let request = if mcp {
            client.post(url("/mcp")).bearer_auth(&token).header("x-jait-session-id", session_id)
                .json(&json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"file_write", "arguments":{"path":"notes.txt", "content":"unauthorized-change"}}}))
        } else {
            client.post(url("/api/tools/execute")).bearer_auth(&token)
                .json(&json!({"tool":"file.write", "sessionId":session_id, "input":{"path":"notes.txt", "content":"unauthorized-change"}}))
        };
        let running = tokio::spawn(async move { request.send().await.unwrap() });
        let consent_id = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let pending = client
                    .get(url("/api/consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(id) = pending["requests"]
                    .as_array()
                    .and_then(|r| r.first())
                    .and_then(|r| r["id"].as_str())
                {
                    break id.to_owned();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("tool must request consent");
        let patch = client
            .post(url(&format!("/api/sessions/{session_id}/move")))
            .bearer_auth(&token)
            .json(&json!({"projectId":null}))
            .send()
            .await
            .unwrap();
        assert_eq!(patch.status(), 200);
        let approved = client
            .post(url(&format!("/api/consent/{consent_id}/approve")))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(approved.status(), 200);
        let response = running.await.unwrap();
        let body = response.text().await.unwrap();
        assert!(
            body.contains("Project execution authority is no longer available"),
            "{body}"
        );
        assert_eq!(
            std::fs::read_to_string(original_root.join("notes.txt")).unwrap(),
            "binary-policy-marker"
        );
    }
}

#[tokio::test]
async fn jait_link_renders_scoped_destinations_over_http_and_mcp() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let execute = |input: Value| {
        client
            .post(url("/api/tools/execute"))
            .bearer_auth(token)
            .json(&json!({
                "tool":"jait.link", "sessionId":session["id"], "input":input,
            }))
    };
    let result: Value = execute(json!({
        "destination":"agents.team", "parameters":{"teamRoom":"a&b c"}, "label":" Open team ",
    }))
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["kind"], "jait-link");
    assert_eq!(
        result["data"]["href"],
        "/agents?panel=team-chats&teamRoom=a%26b+c"
    );
    assert_eq!(result["data"]["label"], "Open team");
    for input in [
        json!({"href":"//example.invalid/agents", "label":"External"}),
        json!({"destination":"agents.team", "parameters":{"roomId":"wrong key"}, "label":"Team"}),
        json!({"destination":"agents.team", "href":"/agents", "label":"Both"}),
    ] {
        let result: Value = execute(input).send().await.unwrap().json().await.unwrap();
        assert_eq!(result["ok"], false, "{result}");
        assert!(result["data"]["href"].is_null(), "{result}");
    }
    let mcp: Value = client.post(url("/mcp")).bearer_auth(token)
        .header("x-jait-session-id", session["id"].as_str().unwrap())
        .json(&json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{
            "name":"jait_link", "arguments":{"href":"/emails?q=old", "search":"from:alice", "label":"Email"},
        }})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(mcp["result"]["isError"], false, "{mcp}");
    let mcp_result: Value =
        serde_json::from_str(mcp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(mcp_result["data"]["href"], "/emails?q=from%3Aalice");
}

#[tokio::test]
async fn jait_catalog_reports_mounted_tools_and_exact_destinations_over_http_and_mcp() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"disabled_tools":["file.read"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let result: Value = client
        .post(url("/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"jait.catalog", "sessionId":session["id"], "input":{"pageId":"chat"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let page = &result["data"]["pages"][0];
    assert_eq!(page["link"]["href"], "/");
    assert_eq!(page["destinations"][0]["id"], "chat.session");
    assert_eq!(
        page["destinations"][0]["parameters"]["sessionId"],
        "Chat session ID"
    );
    let names = page["tools"].as_array().unwrap();
    assert!(names.iter().any(|tool| tool["name"] == "jait.link"));
    assert!(names.iter().all(|tool| tool["name"] != "file.read"));

    let mcp: Value = client
        .post(url("/mcp"))
        .bearer_auth(token)
        .header("x-jait-session-id", session["id"].as_str().unwrap())
        .json(
            &json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{
                "name":"jait_catalog", "arguments":{"query":"team chat and members"},
            }}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(mcp["result"]["isError"], false, "{mcp}");
    let mcp_result: Value =
        serde_json::from_str(mcp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let pages = mcp_result["data"]["pages"].as_array().unwrap();
    assert!(
        pages.iter().any(|page| page["id"] == "agents"
            && page["destinations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|destination| destination["id"] == "agents.team")),
        "{mcp_result}"
    );
}

#[tokio::test]
async fn tool_discovery_respects_visibility_over_http_and_mcp() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"disabled_tools":["file.read", "jait.link"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let direct: Value = client
        .post(url("/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"tools.list", "sessionId":session["id"],
            "input":{"category":"filesystem"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(direct["ok"], true, "{direct}");
    assert_eq!(direct["data"]["categories"], json!(["filesystem"]));
    let catalogue = direct["data"]["catalogue"].as_str().unwrap();
    assert!(catalogue.contains("**file.list**"), "{direct}");
    assert!(!catalogue.contains("**file.read**"), "{direct}");
    assert!(!catalogue.contains("**tools.list**"), "{direct}");

    let direct_search: Value = client
        .post(url("/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"tools.search", "sessionId":session["id"],
            "input":{"query":"file stat", "limit":1}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(direct_search["ok"], true, "{direct_search}");
    let matches = direct_search["data"]["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 1, "{direct_search}");
    assert_eq!(matches[0]["name"], "file.stat", "{direct_search}");
    assert_eq!(matches[0]["openai_name"], "file_stat", "{direct_search}");
    assert_eq!(
        matches[0]["parameters"]["type"], "object",
        "{direct_search}"
    );

    let mcp = |method: &str, params: Value| {
        client
            .post(url("/mcp"))
            .bearer_auth(token)
            .header("x-jait-session-id", session["id"].as_str().unwrap())
            .json(&json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params}))
    };
    let advertised: Value = mcp("tools/list", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        advertised["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "tools_list"),
        "{advertised}"
    );
    let invoked: Value = mcp("tools/call", json!({"name":"tools_list", "arguments":{}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(invoked["result"]["isError"], false, "{invoked}");
    let result: Value =
        serde_json::from_str(invoked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let catalogue = result["data"]["catalogue"].as_str().unwrap();
    assert!(catalogue.contains("**tools.list**"), "{result}");
    assert!(catalogue.contains("**jait.catalog**"), "{result}");
    assert!(!catalogue.contains("**jait.link**"), "{result}");
    assert!(catalogue.contains("**file.write**"), "{result}");
    assert!(!catalogue.contains("**file.read**"), "{result}");

    let searched: Value = mcp(
        "tools/call",
        json!({"name":"tools_search", "arguments":{"query":"file read", "limit":20}}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(searched["result"]["isError"], false, "{searched}");
    let result: Value =
        serde_json::from_str(searched["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let matches = result["data"]["matches"].as_array().unwrap();
    assert!(
        matches.iter().any(|tool| tool["name"] == "file.list"),
        "{result}"
    );
    assert!(
        matches.iter().all(|tool| tool["name"] != "file.read"),
        "{result}"
    );
}

#[tokio::test]
async fn tool_catalogue_lists_the_runnable_tools_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let anonymous = client.get(url("/api/tools")).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let response = client
        .get(url("/api/tools"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let catalogue: Value = response.json().await.unwrap();
    let tools = catalogue["tools"].as_array().unwrap();
    let mut names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap_or_default())
        .collect();
    names.sort_unstable();
    // The catalogue offers exactly the tools the gateway can run, not the reference registry.
    assert_eq!(
        names,
        [
            "calendar_events",
            "calendar_list",
            "file.list",
            "file.patch",
            "file.read",
            "file.stat",
            "file.write",
            "jait.catalog",
            "jait.link",
            "terminal.run",
            "tools.list",
            "tools.search",
        ],
        "{catalogue}"
    );
    for tool in tools {
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "{tool}"
        );
    }
}

#[tokio::test]
async fn project_revocation_stops_running_terminal_effect() {
    let gateway = Gateway::start();
    let original_root = gateway.directory.join("terminal-original");
    std::fs::create_dir(&original_root).unwrap();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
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
    let project = client
        .post(url("/api/projects"))
        .bearer_auth(&token)
        .json(&json!({"title":"Local", "rootPath":original_root, "nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session = client
        .post(url("/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({"projectId":project["id"], "projectPath":original_root}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    let started_at = Instant::now();
    let request = client
        .post(url("/api/tools/execute"))
        .bearer_auth(&token)
        .json(&json!({"tool":"terminal.run", "sessionId":session_id, "input":{"command":"touch started && sleep 8 && touch finished"}}));
    let running = tokio::spawn(async move { request.send().await.unwrap().text().await.unwrap() });
    let consent_id = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending = client
                .get(url("/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(id) = pending["requests"]
                .as_array()
                .and_then(|r| r.first())
                .and_then(|r| r["id"].as_str())
            {
                break id.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("terminal command must request consent");
    let approved = client
        .post(url(&format!("/api/consent/{consent_id}/approve")))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(approved.status(), 200);
    // Revoke only once the command is running, so the test covers an effect already in flight.
    tokio::time::timeout(Duration::from_secs(10), async {
        while !original_root.join("started").exists() {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("approved command must start");
    let moved = client
        .post(url(&format!("/api/sessions/{session_id}/move")))
        .bearer_auth(&token)
        .json(&json!({"projectId":null}))
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), 200);
    // The command sleeps for 8 seconds; revocation must end it within the recheck period.
    let body = tokio::time::timeout(Duration::from_secs(5), running)
        .await
        .expect("revoked command must stop before its sleep ends")
        .unwrap();
    let body: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["ok"], json!(false), "{body}");
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Project execution authority is no longer available"),
        "{body}"
    );
    // A surviving shell or sleep child would still create `finished` after its sleep.
    tokio::time::sleep(Duration::from_secs(10).saturating_sub(started_at.elapsed())).await;
    assert!(!original_root.join("finished").exists());
}

#[tokio::test]
async fn mcp_user_question_reaches_owner_and_cannot_resume_in_another_session() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let create_session = || async {
        let session: Value = client
            .post(url("/api/sessions"))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        session["id"].as_str().unwrap().to_owned()
    };
    let session_id = create_session().await;
    let other_session_id = create_session().await;
    let mcp = |session: &str, method: &str, params: Value| {
        client
            .post(url("/mcp"))
            .bearer_auth(token)
            .header("x-jait-session-id", session)
            .json(&json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params}))
    };
    let listed: Value = mcp(&session_id, "tools/list", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "user_ask")
    );
    let call = mcp(
        &session_id,
        "tools/call",
        json!({
            "name":"user_ask", "arguments":{"questions":[{
                "id":"choice", "header":"Choice", "question":"Which option?", "allowFreeformInput":true
            }]}
        }),
    );
    let question = tokio::spawn(async move {
        call.send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let mut pending_url = reqwest::Url::parse(&url("/api/user-questions/requests")).unwrap();
    pending_url
        .query_pairs_mut()
        .append_pair("sessionId", &session_id);
    let request_id = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let pending: Value = client
                .get(pending_url.clone())
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(id) = pending["requests"][0]["id"].as_str() {
                break id.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("MCP question appears in the owner's session");
    let wrong_session: Value = mcp(
        &other_session_id,
        "tools/call",
        json!({
            "name":"user_ask", "arguments":{"requestId":request_id}
        }),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(wrong_session["result"]["isError"], true, "{wrong_session}");
    assert!(
        wrong_session
            .to_string()
            .contains("not found for this user and session")
    );
    client
        .post(url(&format!(
            "/api/user-questions/requests/{request_id}/submit"
        )))
        .bearer_auth(token)
        .json(&json!({"answers":{"choice":{"freeText":"fixture answer"}}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let answered = question.await.unwrap();
    assert_eq!(answered["result"]["isError"], false, "{answered}");
    let tool_result: Value =
        serde_json::from_str(answered["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        tool_result["data"]["answers"]["choice"]["freeText"],
        "fixture answer"
    );
}
