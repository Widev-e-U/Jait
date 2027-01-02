//! Live user tool settings must apply to direct execution through the production binary.
use axum::response::IntoResponse;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Child, Command},
    time::{Duration, Instant},
};

#[path = "tool_policy/discovery.rs"]
mod discovery;
#[path = "support/gateway.rs"]
mod gateway_process;

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::start_with(|_, _| {})
    }

    fn start_with(configure: impl FnOnce(&mut Command, &std::path::Path)) -> Self {
        let directory = gateway_process::directory("tool-policy");
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let setup = |cmd: &mut Command| configure(cmd, &directory);
        let secret = "isolated-tool-policy-test-secret";
        let (child, base) = if let Some(binary) = std::env::var_os("SMOKE_GATEWAY_BIN") {
            gateway_process::launch_binary(binary, &directory, secret, setup)
        } else {
            gateway_process::launch(&directory, secret, setup)
        };
        Self {
            child,
            directory,
            base,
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
    let dispatch = || {
        client
            .post(url("/api/tools/execute"))
            .bearer_auth(token)
            .json(
                &json!({"tool":"file.read", "sessionId":session_id, "input":{"path":"notes.txt"}}),
            )
            .send()
    };
    let execute = || async {
        let response = dispatch().await.unwrap();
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

    {
        let database =
            rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        database.busy_timeout(Duration::from_secs(5)).unwrap();
        let changed = database
            .execute(
                "UPDATE user_settings SET disabled_tools=?1 WHERE user_id=?2",
                [
                    r#"["file.write",false]"#,
                    registered["user"]["id"].as_str().unwrap(),
                ],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }
    let assert_refused = || async {
        let response = dispatch().await.unwrap();
        assert_eq!(response.status(), 500);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["message"], "Internal Server Error");
        assert!(!body.to_string().contains("binary-policy-marker"));
    };
    assert_refused().await;

    let preference = client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"theme":"dark"}))
        .send()
        .await
        .unwrap();
    assert_eq!(preference.status(), 200);
    let preference: Value = preference.json().await.unwrap();
    assert_eq!(preference["theme"], "dark");
    assert_refused().await;

    let repair = client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"disabled_tools":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(repair.status(), 200);
    let restored = execute().await;
    assert!(
        restored.to_string().contains("binary-policy-marker"),
        "{restored}"
    );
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
    // Check the owner inventory independently of the session-specific tool menu.
    // The discovery suite separately checks disabled tools and restricted sessions.
    assert_eq!(
        names,
        [
            "agent.github",
            #[cfg(unix)]
            "browser.check",
            #[cfg(unix)]
            "browser.click",
            #[cfg(unix)]
            "browser.close",
            #[cfg(unix)]
            "browser.eval",
            #[cfg(unix)]
            "browser.extract",
            #[cfg(unix)]
            "browser.handoff",
            #[cfg(unix)]
            "browser.logs",
            #[cfg(unix)]
            "browser.navigate",
            #[cfg(unix)]
            "browser.network",
            #[cfg(unix)]
            "browser.observe",
            #[cfg(unix)]
            "browser.open",
            "browser.profiles",
            #[cfg(target_os = "linux")]
            "browser.record",
            #[cfg(unix)]
            "browser.restart",
            #[cfg(target_os = "linux")]
            "browser.screenshot",
            #[cfg(unix)]
            "browser.scroll",
            #[cfg(unix)]
            "browser.select",
            #[cfg(unix)]
            "browser.snapshot",
            #[cfg(unix)]
            "browser.task",
            #[cfg(unix)]
            "browser.type",
            #[cfg(unix)]
            "browser.wait",
            #[cfg(unix)]
            "browser.workflow.cancel",
            #[cfg(unix)]
            "browser.workflow.get",
            #[cfg(unix)]
            "browser.workflow.list",
            #[cfg(unix)]
            "browser.workflow.run",
            #[cfg(unix)]
            "browser.workflow.runs",
            #[cfg(unix)]
            "browser.workflow.save",
            "calendar_events",
            "calendar_list",
            "camera.inspect",
            "camera.install",
            "camera.live",
            "camera.plan",
            "camera.snapshot",
            "camera.stop",
            "chat.attachment.list",
            "chat.attachment.read",
            "chat.attachment.save",
            "chat.control",
            "chat.traces",
            "codegraph.index",
            "codegraph.path",
            "codegraph.prepare_graphrag",
            "codegraph.query",
            "codegraph.status",
            "computer.targets",
            "decision.evaluate",
            "email_accounts",
            #[cfg(target_os = "linux")]
            "email_attachment_save",
            "email_attachments",
            "email_conversation_draft",
            "email_delete",
            "email_draft",
            #[cfg(target_os = "linux")]
            "email_draft_attachment_add",
            "email_draft_attachment_remove",
            "email_draft_send",
            "email_draft_update",
            "email_folder_copy",
            "email_folder_create",
            "email_folder_delete",
            "email_folder_move",
            "email_folder_rename",
            "email_folders",
            "email_list",
            "email_message_state",
            "email_message_transfer",
            "email_message_transfer_many",
            "email_read",
            "email_rule_create",
            "email_rule_delete",
            "email_rule_update",
            "email_rules",
            "email_send",
            "email_tag",
            "email_view",
            "file.batch",
            "file.list",
            "file.patch",
            "file.read",
            "file.stat",
            "file.write",
            #[cfg(target_os = "linux")]
            "file.write_secret",
            "floorplan.build",
            "floorplan.query",
            "floorplan.scan",
            "floorplan.status",
            "homeassistant.assist",
            "homeassistant.call_service",
            "homeassistant.services",
            "homeassistant.states",
            "jait.catalog",
            "jait.link",
            "machine.doctor",
            "machine.exec",
            "machine.list",
            "machine.run",
            "mcp.add_server",
            "mcp.review_tools",
            "memory.forget",
            "memory.save",
            "memory.search",
            "messenger.attachment",
            "messenger.connect",
            "messenger.messages",
            "messenger.open",
            "messenger.recover",
            "messenger.rooms",
            "messenger.search",
            "messenger.status",
            "network.machines",
            "plan.create",
            "plan.run.apply",
            "plan.run.attempts",
            "plan.run.cancel",
            "plan.run.cleanup",
            "plan.run.integration",
            "plan.run.list",
            "plan.run.resume",
            "plan.run.start",
            "plan.run.status",
            "plan.template.list",
            "project.chat.create",
            "read",
            "resource.worker",
            #[cfg(unix)]
            "search",
            "session.search",
            "settings.get",
            "settings.update",
            "skills.propose",
            "skills.read",
            "skills.search",
            "team.chat",
            #[cfg(unix)]
            "terminal.execution",
            "terminal.run",
            "todo",
            "tools.list",
            "tools.search",
            "tui.layout",
            "tui.pane",
            "tui.peek",
            "tui.snapshot",
            "tui.tab",
            "ui.activate",
            "ui.inspect",
            "ui.navigate",
            "ui.show",
            "user.notify",
            "utcp.list_manuals",
            "web.fetch",
            "web.search"
        ]
    );
    for (name, category, risk) in [
        ("network.machines", "network", "low"),
        ("skills.search", "skills", "low"),
        ("skills.read", "skills", "low"),
        ("computer.targets", "screen", "low"),
        ("resource.worker", "terminal", "high"),
        ("agent.github", "agent", "medium"),
    ] {
        let tool = tools.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(tool["source"], "builtin", "{name}");
        assert_eq!(tool["category"], category, "{name}");
        assert_eq!(tool["risk"], risk, "{name}");
    }
    for tool in tools {
        assert!(
            tool["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "{tool}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn tool_catalogue_lists_the_runnable_search_and_enforces_scope() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let account = client
        .post(url("auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let root = gateway.directory.join("source");
    std::fs::create_dir_all(root.join("module")).unwrap();
    let target = root.join("module/one.rs");
    std::fs::write(&target, "first\nfn marker_only() {}\n").unwrap();
    std::fs::write(root.join("module/other.rs"), "marker_sibling").unwrap();
    std::fs::write(root.join("module/.env"), "marker_private").unwrap();
    std::fs::hard_link(
        gateway.directory.join("notes.txt"),
        root.join("module/hard"),
    )
    .unwrap();
    std::os::unix::fs::symlink(gateway.directory.join("notes.txt"), root.join("module/sym"))
        .unwrap();
    let session = client
        .post(url("sessions"))
        .bearer_auth(token)
        .json(&json!({"projectPath":root}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let search = |input: Value| {
        let request = client
            .post(url("tools/execute"))
            .bearer_auth(token)
            .json(&json!({"tool":"search","sessionId":session["id"],"input":input}));
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let single = search(json!({"path":"module/one.rs","pattern":"marker"})).await;
    assert_eq!(single["ok"], true, "{single}");
    assert_eq!(
        single["data"]["matches"].as_array().unwrap().len(),
        1,
        "{single}"
    );
    assert_eq!(single["data"]["matches"][0]["line"], 2);
    assert!(!single.to_string().contains("marker_sibling"));
    let nested =
        search(json!({"path":"module","pattern":"marker","includeIgnoredFiles":true})).await;
    assert_eq!(
        nested["data"]["matches"].as_array().unwrap().len(),
        2,
        "{nested}"
    );
    assert!(!nested.to_string().contains("marker_private"));
    assert!(!nested.to_string().contains("binary-policy-marker"));
    let files = search(json!({"path":"module","pattern":"one.rs","mode":"files"})).await;
    assert_eq!(files["data"]["files"], json!([target]), "{files}");
    for path in ["../notes.txt", "module/sym", "module/.env"] {
        let refused = search(json!({"path":path,"pattern":"marker"})).await;
        assert_eq!(refused["ok"], false, "{refused}");
    }
}

#[tokio::test]
async fn tool_catalogue_lists_the_runnable_web_calls_but_consent_never_survives_a_key_change() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let account = client
        .post(url("auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let session = client
        .post(url("sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let settings = |key: &str| {
        let request=client.patch(url("auth/settings")).bearer_auth(token)
            .json(&json!({"api_keys":{"OPENAI_API_KEY":key,"OPENAI_BASE_URL":"https://search.invalid/v1"}}));
        async move {
            request.send().await.unwrap().error_for_status().unwrap();
        }
    };
    let tool = |name: &str, input: Value| {
        let request = client
            .post(url("tools/execute"))
            .bearer_auth(token)
            .json(&json!({"tool":name,"sessionId":session["id"],"input":input}));
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    for args in [
        json!({"url":"http://127.0.0.1/"}),
        json!({"url":"https://name:secret@example.invalid/"}),
        json!({"url":"https://example.invalid/","headers":{"Authorization":"private"}}),
    ] {
        let result = tool("web.fetch", args).await;
        assert_eq!(result["ok"], false, "{result}");
        assert!(!result.to_string().contains("secret") && !result.to_string().contains("private"));
    }
    settings("fixture-private-one").await;
    for (name, args, decision) in [
        (
            "web.fetch",
            json!({"url":"https://example.invalid/","method":"GET"}),
            "reject",
        ),
        (
            "web.search",
            json!({"query":"fixture phrase","provider":"openai"}),
            "approve",
        ),
    ] {
        let pending = tokio::spawn(tool(name, args));
        let req = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let page = client
                    .get(url("consent/pending"))
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(req) = page["requests"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["sessionId"] == session["id"] && r["toolName"] == name)
                {
                    break req.clone();
                }
                assert!(!pending.is_finished(), "missing consent for {name}");
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(req["individualApproval"], true, "{req}");
        assert!(!req.to_string().contains("fixture-private"));
        let consent = format!("consent/{}", req["id"].as_str().unwrap());
        let denied = client
            .post(url(&format!("{consent}/approve-all")))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 409);
        if name == "web.search" {
            assert_eq!(req["preview"]["provider"], "openai");
            assert_eq!(req["preview"]["destination"], "https://search.invalid/v1");
            settings("fixture-private-two").await;
        }
        client
            .post(url(&format!("{consent}/{decision}")))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let response = pending.await.unwrap();
        assert_eq!(response["ok"], false, "{response}");
        assert!(!response.to_string().contains("fixture-private"));
        if name == "web.search" {
            assert!(
                response["message"]
                    .as_str()
                    .unwrap()
                    .contains("changed during approval"),
                "{response}"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn local_agent_terminals_recheck_named_source_policy_through_the_binary() {
    use std::os::unix::fs::MetadataExt;

    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let account: Value = client
        .post(url("auth/register"))
        .json(&json!({"username": "owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let root = gateway.directory.join("terminal-project");
    std::fs::create_dir(&root).unwrap();
    let source = root.join("private.md");
    std::fs::write(&source, "isolated-source-content").unwrap();
    let project: Value = client
        .post(url("projects"))
        .bearer_auth(token)
        .json(&json!({"title": "Local", "rootPath": root, "nodeId": "gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();

    let new_session = async || {
        let session: Value = client
            .post(url("sessions"))
            .bearer_auth(token)
            .json(&json!({"projectId": project["id"], "projectPath": root}))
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
    let idle = new_session().await;
    let active = new_session().await;
    let fresh = new_session().await;
    let tool = |session: &str, name: &str, input: Value| {
        client
            .post(url("tools/execute"))
            .bearer_auth(token)
            .json(&json!({"tool": name, "sessionId": session, "input": input}))
    };
    let pending_consent = async |session: &str| {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let pending: Value = client
                    .get(url("consent/pending"))
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(request) =
                    pending["requests"].as_array().unwrap().iter().find(|row| {
                        row["toolName"] == "terminal.run" && row["sessionId"] == session
                    })
                {
                    return request["id"].as_str().unwrap().to_owned();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("terminal command must request consent")
    };
    let approve = async |id: &str| {
        client
            .post(url(&format!("consent/{id}/approve")))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    };
    let run_approved = async |session: &str, input: Value| -> Value {
        let running = tokio::spawn(tool(session, "terminal.run", input).send());
        approve(&pending_consent(session).await).await;
        running
            .await
            .unwrap()
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    };

    let warm = run_approved(&idle, json!({"command":"printf terminal-ready"})).await;
    assert_eq!(warm["ok"], true, "{warm}");
    assert_eq!(warm["data"]["output"], "terminal-ready");
    let terminal_id = warm["data"]["terminalId"].as_str().unwrap();

    let running = run_approved(
        &active,
        json!({
            "command": "sleep 20",
            "timeout": 25_000,
            "yieldTimeMs": 50,
        }),
    )
    .await;
    assert_eq!(running["ok"], true, "{running}");
    assert_eq!(running["data"]["watched"], true, "{running}");

    let first = tokio::spawn(
        tool(
            &fresh,
            "terminal.run",
            json!({
                "command": "touch restricted-new-shell",
            }),
        )
        .send(),
    );
    let approval = pending_consent(&fresh).await;
    {
        let metadata = std::fs::metadata(&source).unwrap();
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            db.execute(
                "INSERT INTO project_source_restrictions
                 (user_id,project_id,source_path,is_directory,device,inode)
                 SELECT id,?1,?2,0,?3,?4 FROM users WHERE username='owner'",
                rusqlite::params![
                    project["id"].as_str().unwrap(),
                    source.to_str().unwrap(),
                    metadata.dev() as i64,
                    metadata.ino() as i64,
                ],
            )
            .unwrap(),
            1,
        );
    }
    approve(&approval).await;
    let blocked: Value = first
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let reused = run_approved(
        &idle,
        json!({
            "command": "touch restricted-reused-shell",
            "terminalId": terminal_id,
        }),
    )
    .await;
    for denied in [blocked, reused] {
        assert_eq!(denied["ok"], false, "{denied}");
        assert_eq!(
            denied["message"],
            "Reading this project source is restricted by account policy"
        );
        assert!(denied["data"].get("output").is_none(), "{denied}");
        assert!(denied["data"].get("terminalId").is_none(), "{denied}");
        assert!(!denied.to_string().contains("private.md"));
    }
    assert!(!root.join("restricted-new-shell").exists());
    assert!(!root.join("restricted-reused-shell").exists());
    let terminals: Value = client
        .get(url("terminals"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let terminals = terminals["terminals"].as_array().unwrap();
    assert_eq!(terminals.len(), 2, "{terminals:?}");
    assert!(terminals.iter().any(|entry| entry["id"] == terminal_id));

    for (session, action, expected) in [
        (&fresh, "inspect", false),
        (&active, "inspect", true),
        (&active, "cancel", true),
    ] {
        let result: Value = tool(
            session,
            "terminal.execution",
            json!({
                "action": action,
                "terminalId": running["data"]["terminalId"],
                "executionId": running["data"]["executionId"],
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
        assert_eq!(result["ok"], expected, "{result}");
    }
}

#[tokio::test]
async fn project_revocation_stops_running_terminal_effect() {
    assert_terminal_revocation(false).await;
}

#[tokio::test]
async fn project_revocation_stops_yielded_terminal_effect() {
    assert_terminal_revocation(true).await;
}

async fn assert_terminal_revocation(yielded: bool) {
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
        .json(&json!({
            "tool": "terminal.run",
            "sessionId": session_id,
            "input": {"command": "touch started && sleep 8 && touch finished", "yieldMs": if yielded { 100 } else { 10_000 }},
        }));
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
    let mut running = Some(running);
    let execution =
        if yielded {
            let response = running.take().unwrap().await.unwrap();
            let response: Value = serde_json::from_str(&response).unwrap();
            assert_eq!(response["ok"], true, "{response}");
            assert_eq!(response["data"]["watched"], true, "{response}");
            let execution = json!({
                "action": "inspect",
                "terminalId": response["data"]["terminalId"],
                "executionId": response["data"]["executionId"],
            });
            let other_session = client
                .post(url("/api/sessions"))
                .bearer_auth(&token)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            for (chat, expected) in [
                (other_session["id"].as_str().unwrap(), false),
                (session_id, true),
            ] {
                let response = client
                .post(url("/api/tools/execute"))
                .bearer_auth(&token)
                .json(&json!({"tool": "terminal.execution", "sessionId": chat, "input": execution}))
                .send().await.unwrap().json::<Value>().await.unwrap();
                assert_eq!(response["ok"], expected, "{response}");
                if expected {
                    assert_eq!(response["data"]["status"], "running", "{response}");
                }
            }
            Some(execution)
        } else {
            None
        };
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
    if let Some(execution) = execution {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let response = client
                    .post(url("/api/tools/execute"))
                    .bearer_auth(&token)
                    .json(&json!({"tool": "terminal.execution", "sessionId": session_id, "input": execution}))
                    .send().await.unwrap().json::<Value>().await.unwrap();
                if response["data"]["status"] == "failed" {
                    break;
                }
                assert_eq!(response["data"]["status"], "running", "{response}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }).await.expect("tracked command must settle after revocation");
    } else {
        let body = tokio::time::timeout(Duration::from_secs(5), running.unwrap())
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
    }
    // A surviving shell or sleep child would still create `finished` after its sleep.
    tokio::time::sleep(Duration::from_secs(10).saturating_sub(started_at.elapsed())).await;
    assert!(!original_root.join("finished").exists());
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
        "/?panel=team-chats&teamRoom=a%26b+c"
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
        pages.iter().any(|page| page["id"] == "chat"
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
    // A session id alone is not a live interactive provider grant.
    for name in [
        "email_accounts",
        "plan_template_list",
        "thread_control",
        "agent_profiles_inspect",
        "meeting_notes_list",
    ] {
        assert!(
            !advertised["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == name)
        );
        let denied: Value = mcp("tools/call", json!({"name":name, "arguments":{}}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(denied["result"]["isError"], true, "{denied}");
    }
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
    for name in [
        "email_accounts",
        "plan.template.list",
        "thread.control",
        "meeting.notes.list",
        "agent.profiles.inspect",
    ] {
        assert!(!catalogue.contains(&format!("**{name}**")), "{name}");
    }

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

#[cfg(unix)]
async fn check_acp_chat_tools(client: &reqwest::Client, base: &str, token: &str, refs: &[Value]) {
    let core = refs.iter().find(|r| r["name"] == "jait_core").unwrap();
    let rpc = async |server: &Value, method: &str, params: Value| {
        let body: Value = client
            .post(server["url"].as_str().unwrap())
            .header(
                "Authorization",
                server["headers"][0]["value"].as_str().unwrap(),
            )
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        body["result"].clone()
    };
    let call = async |server: &Value, name: &str, args: Value| {
        let result = rpc(server, "tools/call", json!({"name":name, "arguments":args})).await;
        assert_eq!(result["isError"], false, "{name}: {result}");
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };

    let list = rpc(core, "tools/list", json!({})).await;
    for name in [
        "network_machines",
        "skills_search",
        "skills_read",
        "email_accounts",
        "email_list",
        "email_read",
        "email_draft",
        "email_send",
        "email_draft_attachment_add",
        "email_attachment_save",
        "plan_template_list",
        "thread_control",
        "meeting_notes_list",
        "agent_profiles_inspect",
    ] {
        assert_eq!(
            list["tools"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|t| t["name"] == name)
                .count(),
            1,
            "{name}"
        );
    }
    let inventory = call(
        core,
        "jait_catalog",
        json!({"query":"Which of my machines can you access over SSH?"}),
    )
    .await;
    assert_eq!(inventory["data"]["matches"][0]["name"], "network.machines");
    let known = call(core, "network_machines", json!({})).await;
    assert_eq!(known["data"]["machines"][0]["kind"], "gateway");
    let settings = call(core, "jait_catalog", json!({"pageId":"settings"})).await;
    let account = settings["data"]["pages"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "account")
        .unwrap();
    assert_eq!(account["directTools"]["settings.get"], "jait", "{account}");
    assert_eq!(
        account["directTools"]["settings.update"], "jait",
        "{account}"
    );
    let chat = call(core, "jait_catalog", json!({"pageId":"chat"})).await;
    let features = chat["data"]["pages"][0]["features"].as_array().unwrap();
    let workspace = features.iter().find(|f| f["id"] == "workspace").unwrap();
    assert_eq!(
        workspace["directTools"]["jait.terminal"], "jait_core",
        "{workspace}"
    );
    let goal = features.iter().find(|f| f["id"] == "goal_loop").unwrap();
    assert_eq!(goal["directTools"]["loop.status"], "jait_core", "{goal}");

    let accounts = call(core, "email_accounts", json!({})).await;
    assert_eq!(accounts["data"]["accounts"], json!([]), "{accounts}");
    // The test user has no mailbox. An account error proves the second call
    // reached the mail service instead of failing at tool lookup.
    let inbox = rpc(
        core,
        "tools/call",
        json!({"name":"email_list","arguments":{}}),
    )
    .await;
    assert_eq!(inbox["isError"], true, "{inbox}");
    assert!(
        inbox["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("No email account connected"),
        "{inbox}"
    );
    let templates = call(core, "plan_template_list", json!({})).await;
    assert!(templates["data"].is_array(), "{templates}");
    let catalog = call(core, "jait_catalog", json!({"pageId":"email"})).await;
    assert!(catalog["data"]["pages"][0]["toolCount"].as_u64().unwrap() > 0);
    let search = call(core, "tools_search", json!({"query":"email_accounts"})).await;
    assert!(
        search["data"]["matches"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "email_accounts"),
        "{search}"
    );

    let script = json!({"name":"tools_execute","arguments":{"code":r#"return call("email_accounts", #{});"#}});
    for server in refs {
        let nested = call(server, "tools_execute", script["arguments"].clone()).await;
        assert_eq!(nested["data"]["data"]["accounts"], json!([]), "{nested}");
    }

    // A settings change must take effect even on an already-open turn.
    for disabled in ["file.write", "file.read"] {
        client
            .patch(format!("{base}/api/auth/settings"))
            .bearer_auth(token)
            .json(&json!({"disabled_tools":["email_accounts", disabled]}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let list = rpc(core, "tools/list", json!({})).await;
        let tools = list["tools"].as_array().unwrap();
        let listed = call(core, "tools_list", json!({})).await;
        let text = listed["data"]["catalogue"].as_str().unwrap();
        for (name, visible) in [
            ("email_accounts", false),
            ("email_draft_attachment_add", disabled != "file.read"),
            ("email_attachment_save", disabled != "file.write"),
            ("email_list", true),
        ] {
            assert_eq!(tools.iter().any(|t| t["name"] == name), visible, "{name}");
            assert_eq!(text.contains(&format!("**{name}**")), visible, "{name}");
        }
    }
    let direct = rpc(
        core,
        "tools/call",
        json!({"name":"email_accounts","arguments":{}}),
    )
    .await;
    assert_eq!(direct["isError"], true, "{direct}");
    for server in refs {
        let denied = rpc(server, "tools/call", script.clone()).await;
        assert_eq!(denied["isError"], true, "{denied}");
        assert!(
            denied
                .to_string()
                .contains("Unavailable tool: email_accounts"),
            "{denied}"
        );
    }
}

#[cfg(unix)]
#[path = "tools/mcp_settings.rs"]
mod mcp_settings;

#[tokio::test]
#[cfg(unix)]
async fn acp_question_grant_is_bound_to_the_turn_and_session() {
    run_acp_question(AcpQuestion::Attached).await;
}

#[tokio::test]
#[cfg(unix)]
async fn detached_acp_question_resumes_on_the_interrupted_model() {
    run_acp_question(AcpQuestion::Answered).await;
}

#[cfg(unix)]
#[tokio::test]
async fn cancelled_detached_acp_question_resumes_with_cancellation() {
    run_acp_question(AcpQuestion::Cancelled).await;
}

#[cfg(unix)]
#[tokio::test]
async fn detached_acp_question_does_not_resume_after_project_move() {
    run_acp_question(AcpQuestion::Moved).await;
}

#[tokio::test]
#[cfg(unix)]
async fn configured_acp_chat_gets_project_tools_without_terminal_opt_in() {
    run_acp_question(AcpQuestion::ProjectTools).await;
}

#[tokio::test]
#[cfg(unix)]
async fn full_access_acp_chat_runs_project_terminal_without_prompting() {
    run_acp_question(AcpQuestion::FullAccessProjectTools).await;
}

#[tokio::test]
#[cfg(unix)]
async fn configured_acp_chat_denies_a_named_source_before_provider_startup() {
    run_acp_question(AcpQuestion::RestrictedSources).await;
}

#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum AcpQuestion {
    Attached,
    Answered,
    Cancelled,
    Moved,
    ProjectTools,
    FullAccessProjectTools,
    RestrictedSources,
}

#[cfg(unix)]
async fn run_acp_question(scenario: AcpQuestion) {
    let restricted_sources = scenario == AcpQuestion::RestrictedSources;
    let full_access = restricted_sources || scenario == AcpQuestion::FullAccessProjectTools;
    let project_tools = full_access || scenario == AcpQuestion::ProjectTools;
    // The test agent exposes its own test-only MCP references to the harness and
    // stays in the prompt until the harness verifies what they authorize.
    let gateway = Gateway::start_with(|command, directory| {
        let agent = r#"
import assert from "node:assert/strict";
import {existsSync, renameSync, writeFileSync} from "node:fs";
import {createInterface} from "node:readline";
import {setTimeout as delay} from "node:timers/promises";
const lines = createInterface({input:process.stdin, crlfDelay:Infinity})[Symbol.asyncIterator]();
async function request(method) {
  const {done,value}=await lines.next();
  if (done) process.exit(0);
  const req=JSON.parse(value);
  assert.equal(req.method,method);
  return req;
}
function respond(req,result) {
  console.log(JSON.stringify({jsonrpc:"2.0",id:req.id,result}));
}
if (trackProviderStartup) writeFileSync(new URL("./acp-started",import.meta.url), "");
respond(await request("initialize"), {protocolVersion:1});
const session = await request("session/new");
const turn = existsSync("mcp-refs-1.json") ? 2 : 1;
if (existsSync("mcp-refs-2.json")) {
  writeFileSync("duplicate-acp", "");
  process.exit(1);
}
respond(session,{sessionId:"test-acp"});
const model=await request("session/set_config_option");
assert.equal(model.params.configId,"model");
respond(model,{});
const prompt=await request("session/prompt");
writeFileSync("mcp-refs.partial", JSON.stringify({
  servers:session.params.mcpServers,model:model.params.value,prompt:prompt.params.prompt,
}), {mode:0o600});
renameSync("mcp-refs.partial","mcp-refs-"+turn+".json");
const deadline=performance.now()+75000;
while (!existsSync("finish-acp-"+turn)) {
  if (performance.now()>=deadline) throw Error("ACP fixture timed out waiting for the test to finish the turn");
  await delay(20);
}
respond(prompt,{stopReason:"end_turn"});
await lines.next();
"#;
        let node = std::env::var_os("JAIT_TEST_NODE_BIN")
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::split_paths(&std::env::var_os("PATH")?)
                    .filter(|dir| dir.is_absolute())
                    .map(|dir| dir.join("node"))
                    .find(|path| path.is_file())
            })
            .expect("the offline fixture needs Node");
        let script = directory.join("agent.mjs");
        std::fs::write(
            &script,
            format!("const trackProviderStartup = {restricted_sources};\n{agent}"),
        )
        .unwrap();
        command
            .env("JAIT_ACP_COMMAND", &node)
            .env("JAIT_ACP_ARGS", json!([script]).to_string());
        if project_tools {
            command.env(
                "JAIT_ACP_PROVIDERS",
                json!([{
                    "id":"project-acp", "auth":false, "command":&node, "args":[script]
                }])
                .to_string(),
            );
        }
        // No terminal opt-in env anywhere: every provider (operator ACP
        // included) gets the same catalog and terminal as TS. The Moved
        // scenario additionally moves the session after the turn.
        if scenario == AcpQuestion::Moved {
            command.stderr(std::fs::File::create(directory.join("gateway.stderr")).unwrap());
        }
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let user: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"acp-tool-owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = user["access_token"].as_str().unwrap();
    client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"JAIT_CHAT_PROVIDER":"acp"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session_body = if project_tools || scenario == AcpQuestion::Moved {
        let project: Value = client
            .post(url("/api/projects"))
            .bearer_auth(token)
            .json(&json!({"title":"Question project", "rootPath":gateway.directory, "nodeId":"gateway"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        json!({"projectId":project["id"], "projectPath":gateway.directory})
    } else {
        json!({})
    };
    let create_session = |body: Value| {
        let request = client
            .post(url("/api/sessions"))
            .bearer_auth(token)
            .json(&body);
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let session = create_session(session_body.clone()).await;
    if scenario == AcpQuestion::Moved {
        assert_eq!(session["projectId"], session_body["projectId"]);
    }
    let sibling = create_session(json!({})).await;
    let chat_request = |content: &str| {
        let mut body =
            json!({"sessionId":session["id"], "content":content, "model":"original-model"});
        if project_tools {
            body["provider"] = json!("project-acp");
        }
        if full_access {
            body["runtimeMode"] = json!("full-access");
        }
        client
            .post(url("/api/chat"))
            .timeout(Duration::from_secs(60))
            .bearer_auth(token)
            .json(&body)
    };
    if restricted_sources {
        use std::os::unix::fs::MetadataExt;

        let source = gateway.directory.join("notes.txt");
        let metadata = std::fs::metadata(&source).unwrap();
        {
            let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
            db.busy_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(
                db.execute(
                    "INSERT INTO project_source_restrictions
                     (user_id,project_id,source_path,is_directory,device,inode)
                     SELECT id,?1,?2,0,?3,?4 FROM users WHERE username='acp-tool-owner'",
                    rusqlite::params![
                        session_body["projectId"].as_str().unwrap(),
                        source.to_str().unwrap(),
                        metadata.dev() as i64,
                        metadata.ino() as i64,
                    ],
                )
                .unwrap(),
                1,
            );
        }
        let response = chat_request("Use the configured provider")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"PROJECT_SOURCE_RESTRICTED"})
        );
        assert!(!gateway.directory.join("acp-started").exists());
        return;
    }
    let chat = chat_request("Use the question tool");
    let turn = tokio::spawn(async move {
        chat.send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap()
    });
    let first = read_acp_question_turn(&gateway, 1).await;
    assert_eq!(first["model"], "original-model");
    let refs = first["servers"].as_array().unwrap();
    assert_eq!(refs.len(), 2);
    if matches!(scenario, AcpQuestion::Attached | AcpQuestion::ProjectTools) {
        check_acp_chat_tools(&client, &gateway.base, token, refs).await;
    }
    if project_tools {
        let server = refs
            .iter()
            .find(|server| server["name"] == "jait_core")
            .unwrap();
        let request = |body: Value| {
            client
                .post(server["url"].as_str().unwrap())
                .header(
                    "Authorization",
                    server["headers"][0]["value"].as_str().unwrap(),
                )
                .json(&body)
        };
        let listing = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        let tools: Value = request(listing.clone())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let tools = tools["result"]["tools"].as_array().unwrap();
        for name in [
            "file_list",
            "browser_open",
            "jait_terminal",
            "terminal_execution",
        ] {
            assert!(
                tools.iter().any(|tool| tool["name"] == name),
                "missing {name}"
            );
        }
        assert!(
            tools
                .iter()
                .find(|tool| tool["name"] == "jait_terminal")
                .unwrap()["inputSchema"]["properties"]["yieldTimeMs"]
                .is_object()
        );
        let listed: Value = request(
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{
                "name":"file_list","arguments":{"path":"."}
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
        assert_eq!(listed["result"]["isError"], false, "{listed}");
        assert!(
            listed["result"]["content"]
                .to_string()
                .contains("agent.mjs")
        );

        let terminal = request(
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
                "name":"jait_terminal","arguments":{"command":"touch approved-acp-command"}
            }}),
        );
        let terminal = tokio::spawn(async move {
            terminal
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        });
        let marker = gateway.directory.join("approved-acp-command");
        if !full_access {
            let approval = tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let pending: Value = client
                        .get(url("/api/consent/pending"))
                        .bearer_auth(token)
                        .send()
                        .await
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if let Some(id) = pending["requests"][0]["id"].as_str() {
                        break id.to_owned();
                    }
                    assert!(
                        !terminal.is_finished(),
                        "terminal call returned before approval"
                    );
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .expect("ACP terminal must ask for approval");
            assert!(!marker.exists());
            client
                .post(url(&format!("/api/consent/{approval}/approve")))
                .bearer_auth(token)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        }
        let result = tokio::time::timeout(Duration::from_secs(10), terminal)
            .await
            .expect("project terminal should finish after receiving authority")
            .unwrap();
        assert_eq!(result["result"]["isError"], false, "{result}");
        assert!(marker.exists());

        if full_access {
            // Verify the actual provider sees the choice before a tool call.
            let prompt = first["prompt"].to_string();
            assert!(prompt.contains("evaluate each external request before calling a tool"));
            assert!(prompt.contains("ask the user in chat whether to proceed"));
            assert!(prompt.contains("Wait for a clear yes before calling the tool"));

            // Port zero passes request preparation but the transport refuses it
            // before DNS. Reaching that refusal proves neither nested call waited
            // for approval, without sending the fixture query or key anywhere.
            client
                .patch(url("/api/auth/settings"))
                .bearer_auth(token)
                .json(&json!({"api_keys":{
                    "OPENAI_API_KEY":"fixture-only",
                    "OPENAI_BASE_URL":"https://search.invalid:0/v1"
                }}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let code = r#"
                let search = call("web.search", #{query: "fixture", provider: "openai"});
                let fetch = call("web.fetch", #{url: "https://example.invalid:0/"});
                return [search, fetch];
            "#;
            let response: Value = request(json!({"jsonrpc":"2.0","id":4,"method":"tools/call",
                "params":{"name":"tools_execute","arguments":{"code":code}}
            }))
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .expect("Full Access web requests must not wait for approval")
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
            let result: Value =
                serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            for (index, operation) in ["openai search failed", "Fetch failed"].iter().enumerate() {
                let message = result["data"][index]["message"].as_str().unwrap();
                assert!(message.starts_with(operation), "{result}");
                assert!(message.contains("public web destination"), "{result}");
            }
            assert!(!result.to_string().contains("fixture-only"));
        }

        std::fs::write(gateway.directory.join("finish-acp-1"), b"").unwrap();
        turn.await.unwrap();
        assert!(!request(listing).send().await.unwrap().status().is_success());
        return;
    }
    if scenario == AcpQuestion::Attached {
        mcp_settings::check(
            &client,
            &gateway.base,
            token,
            session["id"].as_str().unwrap(),
            refs,
        )
        .await;
    }
    let mut callable = None;
    let mut terminal_advertised = false;
    for server in refs {
        assert_eq!(server["type"], "http");
        let endpoint = server["url"].as_str().unwrap();
        assert!(endpoint.starts_with(&url("/mcp?toolSet=")));
        let authorization = server["headers"][0]["value"].as_str().unwrap();
        let tools: Value = client
            .post(endpoint)
            .header("Authorization", authorization)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        // Every provider gets the full catalog on both tool sets, terminal
        // included (dispatch is consent-gated at execution, exercised by the
        // project-terminal scenarios above — never dispatched blind here).
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        terminal_advertised |= names
            .iter()
            .any(|name| matches!(*name, "terminal_run" | "jait_terminal"));
        for tool in tools["result"]["tools"].as_array().unwrap() {
            if tool["name"] == "user_ask" {
                assert!(callable.replace((endpoint, authorization)).is_none())
            }
        }
        {
            let response: Value = client.post(endpoint)
                .header("Authorization", authorization)
                .json(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{
                    "name":"tools_execute","arguments":{"code":r#"let status = call("loop.status", #{}); let check = call("loop.check", #{revision: 1, outcome: "continue", summary: "Fixture checkpoint"}); let execution = call("terminal.execution", #{action: "inspect", terminalId: "missing", executionId: "missing"}); return #{status: status, check: check, execution: execution};"#}
                }}))
                .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
            assert_eq!(response["result"]["isError"], false, "{response}");
            let content: Value =
                serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            assert_eq!(content["data"]["status"]["ok"], true, "{response}");
            assert_eq!(content["data"]["check"]["ok"], false, "{response}");
            assert_eq!(content["data"]["execution"]["ok"], false, "{response}");
            assert!(
                content["data"]["execution"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("Tracked execution not found"),
                "{response}"
            );
            assert!(
                content["data"]["check"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("Loop changed or is stopped"),
                "{response}"
            );
            assert!(
                content["data"]["status"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("No loop goal"),
                "{response}"
            );
        }
    }
    assert!(
        terminal_advertised,
        "terminal must be advertised to every ACP provider"
    );
    let (endpoint, authorization) = callable.expect("ACP must be offered user.ask");
    let call = |method: &str, params: Value| {
        client
            .post(endpoint)
            .header("Authorization", authorization)
            .json(&json!({"jsonrpc":"2.0","id":2,"method":method,"params":params}))
    };
    let wrong =
        call("tools/list", json!({})).header("x-jait-session-id", sibling["id"].as_str().unwrap());
    assert_eq!(wrong.send().await.unwrap().status(), 401);
    let wrong_query = client
        .post(format!(
            "{endpoint}&sessionId={}",
            sibling["id"].as_str().unwrap()
        ))
        .header("Authorization", authorization)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}));
    assert_eq!(wrong_query.send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(url("/api/sessions"))
            .header("Authorization", authorization)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .get(url("/mcp/sse"))
            .header("Authorization", authorization)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // Settings tools stay signature-gated: the core endpoint (no settings
    // signature header) must refuse them even though the catalog is full.
    let forbidden: Value = call("tools/call", json!({"name":"settings_get","arguments":{}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(forbidden.get("error").is_some() || forbidden["result"]["isError"] == true);

    let ask = call(
        "tools/call",
        json!({"name":"user_ask","arguments":{"questions":[{
            "id":"q1","header":"Choice","question":"Which?","options":[{"id":"a","label":"A"},{"id":"b","label":"B"}]
        }]}}),
    );
    let question = tokio::spawn(async move {
        ask.send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let pending = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response: Value = client
                .get(url("/api/user-questions/requests"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(request) = response["requests"].as_array().unwrap().first() {
                break request.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the ACP MCP call did not ask a question");
    assert_eq!(pending["sessionId"], session["id"]);
    let request_id = pending["id"].as_str().unwrap();
    let finish =
        |turn| std::fs::write(gateway.directory.join(format!("finish-acp-{turn}")), []).unwrap();
    let submit = |answer: Value| {
        client
            .post(url(&format!(
                "/api/user-questions/requests/{request_id}/submit"
            )))
            .bearer_auth(token)
            .json(&answer)
    };
    if scenario == AcpQuestion::Attached {
        submit(json!({"answers":{"q1":{"selected":["a"]}}}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(question.await.unwrap()["result"]["isError"], false);
        finish(1);
        let transcript = turn.await.unwrap();
        assert!(transcript.contains("\"type\":\"done\""), "{transcript}");
        assert_eq!(
            call("tools/list", json!({})).send().await.unwrap().status(),
            401
        );
        return;
    }

    finish(1);
    let transcript = turn.await.unwrap();
    assert!(transcript.contains("\"type\":\"done\""), "{transcript}");
    assert_ne!(question.await.unwrap()["result"]["isError"], false);
    if scenario == AcpQuestion::Moved {
        let session_id = session["id"].as_str().unwrap();
        client
            .post(url(&format!("/api/sessions/{session_id}/move")))
            .bearer_auth(token)
            .json(&json!({"projectId":null}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    } else {
        client
            .patch(url("/api/auth/settings"))
            .bearer_auth(token)
            .json(&json!({"api_keys":{"JAIT_CHAT_PROVIDER":"jait"}}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }

    let unread_count = || async {
        client
            .get(url("/api/sessions/unread-count"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    if scenario == AcpQuestion::Answered {
        assert_eq!(unread_count().await, json!({"count":1}));
    }

    let settle = || {
        if scenario == AcpQuestion::Cancelled {
            client
                .post(url(&format!(
                    "/api/user-questions/requests/{request_id}/cancel"
                )))
                .bearer_auth(token)
                .json(&json!({}))
        } else {
            submit(
                json!({"answers":{"q1":{"selected":["a"],"freeText":"private-question-answer"}}}),
            )
        }
    };
    settle().send().await.unwrap().error_for_status().unwrap();
    let repeated = settle().send().await.unwrap();
    assert_eq!(repeated.status(), 409);
    assert_eq!(
        repeated.json::<Value>().await.unwrap(),
        json!({"error":"Question request already resolved"})
    );
    if scenario == AcpQuestion::Moved {
        let session_id = session["id"].as_str().unwrap();
        let rejection =
            format!("[user-question] Could not continue session {session_id}: 409 Conflict");
        let log = gateway.directory.join("gateway.stderr");
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if std::fs::read_to_string(&log).unwrap().contains(&rejection) {
                    break;
                }
                assert!(!gateway.directory.join("mcp-refs-2.json").exists());
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the dispatcher must reject the old project binding");

        let manual_chat = chat_request("Ordinary chat after moving projects");
        let manual_turn = tokio::spawn(async move {
            manual_chat
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .await
                .unwrap()
        });
        let manual = read_acp_question_turn(&gateway, 2).await;
        let prompt = manual["prompt"].to_string();
        assert!(prompt.contains("Ordinary chat after moving projects"));
        assert!(!prompt.contains("pending question resolved"));
        finish(2);
        let transcript = manual_turn.await.unwrap();
        assert!(transcript.contains("\"type\":\"done\""), "{transcript}");
        return;
    }

    let resumed = read_acp_question_turn(&gateway, 2).await;
    if scenario == AcpQuestion::Answered {
        assert_eq!(unread_count().await, json!({"count":0}));
    }
    assert_eq!(resumed["model"], "original-model");
    let prompt = resumed["prompt"].to_string();
    assert!(prompt.contains("pending question resolved"));
    let resolution = if scenario == AcpQuestion::Cancelled {
        "The user cancelled the pending user.ask request."
    } else {
        "The user answered the pending user.ask request."
    };
    assert!(prompt.contains(resolution), "{prompt}");
    assert!(prompt.contains(request_id));
    assert!(!prompt.contains("private-question-answer"));
    assert!(!prompt.contains("Your answer was received"));
    assert!(!prompt.contains("Question cancelled."));
    let new_ref = resumed["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|server| server["url"] == endpoint)
        .unwrap();
    let new_authorization = new_ref["headers"][0]["value"].as_str().unwrap();
    assert_ne!(new_authorization, authorization);
    let retrieve = |authorization: &str| {
        client
            .post(endpoint)
            .header("Authorization", authorization)
            .json(
                &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{
                    "name":"user_ask","arguments":{"requestId":request_id}
                }}),
            )
    };
    assert_eq!(retrieve(authorization).send().await.unwrap().status(), 401);
    let result: Value = retrieve(new_authorization)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let content = result["result"]["content"].to_string();
    if scenario == AcpQuestion::Cancelled {
        assert_eq!(result["result"]["isError"], true, "{result}");
        assert!(
            content.contains("The user cancelled the question request."),
            "{result}"
        );
    } else {
        assert_eq!(result["result"]["isError"], false, "{result}");
        assert!(content.contains("private-question-answer"), "{result}");
    }
    finish(2);
    assert!(!gateway.directory.join("duplicate-acp").exists());
}

#[cfg(unix)]
async fn read_acp_question_turn(gateway: &Gateway, turn: u8) -> Value {
    read_agent_request(gateway, &format!("mcp-refs-{turn}.json")).await
}

#[cfg(unix)]
async fn read_agent_request(gateway: &Gateway, filename: &str) -> Value {
    let path = gateway.directory.join(filename);
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(data) = std::fs::read(&path) {
                return serde_json::from_slice(&data).unwrap();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("ACP agent did not write {filename}"))
}

#[cfg(unix)]
#[tokio::test]
async fn active_acp_steering_waits_for_ack_and_replays_its_receipt() {
    run_active_acp_steering("injected").await;
}

#[cfg(unix)]
#[tokio::test]
async fn active_acp_steering_follows_up_on_the_owned_connection() {
    run_active_acp_steering("promptRequired").await;
}

#[cfg(unix)]
#[tokio::test]
async fn active_acp_steering_cancellation_tears_down_both_requests() {
    run_active_acp_steering("cancelled").await;
}

#[cfg(unix)]
#[tokio::test]
async fn active_acp_steering_uses_antigravity_concurrent_prompts() {
    run_active_acp_steering("concurrent").await;
}

#[cfg(unix)]
#[tokio::test]
async fn active_acp_unsupported_steering_waits_for_the_main_prompt() {
    run_active_acp_steering("unsupported").await;
}

#[cfg(unix)]
async fn run_active_acp_steering(outcome: &str) {
    let gateway = Gateway::start_with(|command, directory| {
        let agent = r#"
import json, pathlib, select, sys, time

def request():
    return json.loads(sys.stdin.readline())

def respond(req, result):
    print(json.dumps({"jsonrpc": "2.0", "id": req["id"], "result": result}), flush=True)

def note(name, value):
    path = pathlib.Path(name)
    witness = path.with_suffix('.partial')
    witness.write_text(json.dumps(value))
    witness.rename(path)

def wait_for_release(name):
    while not pathlib.Path(name).exists():
        time.sleep(0.02)

def token(text):
    print(json.dumps({"jsonrpc":"2.0", "method":"session/update", "params":{
        "sessionId":"steered-agent", "update":{"sessionUpdate":"agent_message_chunk", "content":{"type":"text", "text":text}}
    }}), flush=True)

outcome = sys.argv[1]
capabilities = {"protocolVersion":1}
if outcome == "concurrent":
    capabilities["agentInfo"] = {"name":"Antigravity ACP Server", "version":"1"}
elif outcome != "unsupported":
    capabilities["_meta"] = {"steering":{"supported":True}}
respond(request(), capabilities)
new = request()
assert new["method"] == "session/new"
respond(new, {"sessionId":"steered-agent"})
main = request()
assert main["method"] == "session/prompt"
token("Initial response. ")
note("steering-request-1.json", main)
if outcome == "unsupported":
    # The gateway probes with a concurrent prompt; this agent busy-rejects it
    # (mistral-vibe style), so the steer must arrive as a follow-up prompt.
    steer = request()
    assert steer["method"] == "session/prompt"
    note("steering-probe.json", steer)
    print(json.dumps({"jsonrpc":"2.0","id":steer["id"],"error":{"code":-31010,"message":"A prompt is already running in this session. Wait for it to finish or cancel it, then send your message again."}}), flush=True)
    wait_for_release("release-steering")
    respond(main, {"stopReason":"end_turn"})
    followup = request()
    assert followup["method"] == "session/prompt"
    note("steering-request-2.json", followup)
    token("Follow-up response.")
    respond(followup, {"stopReason":"end_turn"})
else:
    steer = request()
    method = "session/prompt" if outcome == "concurrent" else "_session/steering"
    assert steer["method"] == method
    note("steering-request-2.json", steer)
    if outcome != "cancelled":
        respond(main, {"stopReason":"end_turn"})
    wait_for_release("release-steering")
    result = {"stopReason":"end_turn"} if outcome == "concurrent" else {"outcome":outcome}
    respond(steer, result)
if outcome == "promptRequired":
    next_prompt = request()
    assert next_prompt["method"] == "session/prompt"
    note("steering-request-3.json", next_prompt)
    token("Follow-up response. ")
    wait_for_release("release-followup")
    respond(next_prompt, {"stopReason":"end_turn"})
    last_prompt = request()
    assert last_prompt["method"] == "session/prompt"
    note("steering-request-4.json", last_prompt)
    token("Final follow-up response.")
    respond(last_prompt, {"stopReason":"end_turn"})
else:
    unexpected = sys.stdin.readline()
    if unexpected:
        note("steering-request-3.json", json.loads(unexpected))
"#;
        let script = directory.join("steering-agent.py");
        std::fs::write(&script, agent).unwrap();
        command
            .env("JAIT_ACP_COMMAND", "/usr/bin/python3")
            .env("JAIT_ACP_ARGS", json!([script, outcome]).to_string());
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name, invitation: Value| {
        let request = client.post(url("/api/auth/register")).json(&json!({
            "username": name,
            "password": "owner-pass-123",
            "invitation": invitation,
        }));
        async move {
            let user: Value = request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            user["access_token"].as_str().unwrap().to_owned()
        }
    };
    let owner = register("acp-steering-owner", Value::Null).await;
    let invitation: Value = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let stranger = register("acp-steering-stranger", invitation["invitation"].clone()).await;
    client
        .patch(url("/api/auth/settings"))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"JAIT_CHAT_PROVIDER":"acp"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let chat: Value = client
        .post(url("/api/sessions"))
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
    let chat_id = chat["id"].as_str().unwrap();
    let chat_path = format!("/api/sessions/{chat_id}");
    let request = client
        .post(url("/api/chat"))
        .bearer_auth(&owner)
        .json(&json!({"sessionId":chat_id,"content":"Start the main prompt"}));
    let turn = tokio::spawn(async move {
        request
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap()
    });
    let main = read_agent_request(&gateway, "steering-request-1.json").await;
    let stream_url = url(&format!("{chat_path}/stream"));
    let snapshot = || read_owner_snapshot(&client, &stream_url, &owner);
    let active = snapshot().await;
    let turn_id = active["turnId"].as_str().unwrap();
    let steer = |token, input| {
        client
            .post(url(&format!("{chat_path}/steer")))
            .bearer_auth(token)
            .json(&input)
            .send()
    };
    let stale = json!({"message":"Never deliver stale text","expectedTurnId":"stale-turn"});
    assert_eq!(steer(&stranger, stale.clone()).await.unwrap().status(), 404);
    assert_eq!(steer(&owner, stale).await.unwrap().status(), 409);
    assert_eq!(
        steer(&owner, json!({"message":"Invalid","expectedTurnId":null}))
            .await
            .unwrap()
            .status(),
        400
    );
    let image =
        json!({"name":"sample.png","mimeType":"image/png","data":"data:image/png;base64,eA=="});
    let file = json!({"name":"steer-notes.txt","mimeType":"text/plain","data":"c3RlZXIgbm90ZXM="});
    let receipt: Value = steer(
        &owner,
        json!({
            "expectedTurnId":turn_id, "queuedMessageId":" steering-receipt ",
            "displayContent":"Visible steering", "attachments":[image.clone(),file],
        }),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(
        receipt,
        json!({"ok":true,"steered":true,"deferred":true,"queuedMessageId":"steering-receipt","turnId":turn_id})
    );
    let delivered = if outcome == "unsupported" {
        None
    } else {
        let delivered = read_agent_request(&gateway, "steering-request-2.json").await;
        if outcome != "concurrent" {
            assert_eq!(
                delivered["params"]["_meta"]["steering"]["idleBehavior"],
                "promptRequired"
            );
        }
        Some(delivered)
    };
    let active = snapshot().await;
    assert_eq!(active["turnId"], turn_id);
    assert!(!active.to_string().contains("Visible steering"), "{active}");
    assert!(!turn.is_finished());
    if outcome == "cancelled" {
        client
            .post(url(&format!("{chat_path}/cancel")))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let sse = turn.await.unwrap();
        assert!(!sse.contains("steering-receipt"), "{sse}");
        assert!(!gateway.directory.join("release-steering").exists());
        assert!(!gateway.directory.join("steering-request-3.json").exists());
        return;
    }
    let release = gateway.directory.join("release.partial");
    std::fs::write(&release, outcome).unwrap();
    std::fs::rename(release, gateway.directory.join("release-steering")).unwrap();
    let delivered = match delivered {
        Some(delivered) => delivered,
        None => read_agent_request(&gateway, "steering-request-2.json").await,
    };
    assert_eq!(
        delivered["params"]["sessionId"],
        main["params"]["sessionId"]
    );
    assert_eq!(
        delivered["params"]["prompt"][1],
        json!({"type":"image","mimeType":"image/png","data":"eA=="})
    );
    assert!(
        delivered["params"]["prompt"][0]["text"]
            .as_str()
            .unwrap()
            .contains("steer notes")
    );
    if outcome == "promptRequired" {
        let followup = read_agent_request(&gateway, "steering-request-3.json").await;
        assert_eq!(followup["params"]["sessionId"], main["params"]["sessionId"]);
        assert_eq!(followup["params"]["prompt"], delivered["params"]["prompt"]);
        assert_eq!(
            steer(
                &owner,
                json!({
                    "expectedTurnId": turn_id,
                    "queuedMessageId": "second-guidance",
                    "message": "Steer while the first follow-up is pending",
                })
            )
            .await
            .unwrap()
            .status(),
            200,
        );
        std::fs::write(gateway.directory.join("release-followup"), "").unwrap();
        let last = read_agent_request(&gateway, "steering-request-4.json").await;
        assert_eq!(last["params"]["sessionId"], main["params"]["sessionId"]);
        assert_eq!(
            last["params"]["prompt"][0]["text"],
            "[STEERING] Steer while the first follow-up is pending"
        );
    }
    let sse = turn.await.unwrap();
    if outcome == "promptRequired" {
        assert_eq!(sse.matches("second-guidance").count(), 1, "{sse}");
    }
    assert!(sse.contains("\"type\":\"done\""), "{sse}");
    assert_eq!(sse.matches("steering-receipt").count(), 1, "{sse}");
    assert!(!sse.contains("steer-notes.txt"), "{sse}");
    if matches!(outcome, "injected" | "concurrent" | "unsupported") {
        assert!(!gateway.directory.join("steering-request-3.json").exists());
    }
    let response: Value = client
        .get(url(&format!("{chat_path}/messages")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let has_segment = response["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["segments"].as_array())
        .flatten()
        .any(|segment| {
            segment["type"] == "steering"
                && segment["displayContent"] == "Visible steering"
                && segment["attachments"] == json!([image])
        });
    assert!(has_segment, "{response}");
    let mut replay = client
        .get(url(&format!("{chat_path}/events")))
        .bearer_auth(&owner)
        .header("Last-Event-ID", "0")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let mut frames = Vec::new();
    while let Some(chunk) = replay.chunk().await.unwrap() {
        frames.extend(chunk);
        if String::from_utf8_lossy(&frames).contains("\"type\":\"done\"") {
            break;
        }
    }
    let replayed = String::from_utf8(frames).unwrap();
    assert_eq!(
        replayed.matches("steering-receipt").count(),
        1,
        "{replayed}"
    );
    assert!(replayed.contains("\"replay\":true"), "{replayed}");
    assert!(!replayed.contains("steer-notes.txt"), "{replayed}");
}

#[tokio::test]
async fn active_native_steering_runs_a_followup_and_replays_its_receipt() {
    run_native_steering(NativeSteeringRetry::None).await;
}

#[tokio::test]
async fn native_http_retry_preserves_steering_and_reconnect_order() {
    run_native_steering(NativeSteeringRetry::Http).await;
}

#[tokio::test]
async fn native_stream_retry_discards_the_attempt_and_preserves_steering() {
    run_native_steering(NativeSteeringRetry::Stream).await;
}

#[derive(Clone, Copy)]
enum NativeSteeringRetry {
    None,
    Http,
    Stream,
}

async fn run_native_steering(mode: NativeSteeringRetry) {
    use axum::{Json, Router, body::Body, http::StatusCode, response::IntoResponse, routing::post};
    use futures_util::{StreamExt, stream};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::{
        sync::{Semaphore, mpsc},
        time::timeout,
    };

    let retry = !matches!(mode, NativeSteeringRetry::None);
    let (requests, mut received) = mpsc::channel::<Value>(4);
    let release = Arc::new(Semaphore::new(0));
    let release_error = Arc::new(Semaphore::new(0));
    let provider = Router::new().route(
        "/v1/chat/completions",
        post({
            let release = Arc::clone(&release);
            let release_error = Arc::clone(&release_error);
            let calls = Arc::new(AtomicUsize::new(0));
            move |Json(body): Json<Value>| {
                let attempt = calls.fetch_add(1, Ordering::Relaxed);
                let requests = requests.clone();
                let release = Arc::clone(&release);
                let release_error = Arc::clone(&release_error);
                async move {
                    let followup = body["messages"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|message| message["role"] == "assistant");
                    requests.send(body).await.unwrap();
                    if matches!(mode, NativeSteeringRetry::Stream) && attempt == 1 {
                        let partial = json!({"choices":[{"delta":{
                            "content":"Discarded text.",
                            "reasoning_content":"Discarded reasoning.",
                            "tool_calls":[{"index":0,"function":{"name":"discarded_tool","arguments":"{}"}}],
                        }}]});
                        let error = json!({"error":{"code":"overloaded_error","message":"test-key: try again in 1s"}});
                        let chunks = stream::once(async move {
                            Ok::<_, std::io::Error>(format!("data: {partial}\n\n"))
                        }).chain(stream::once(async move {
                            release_error.acquire().await.unwrap().forget();
                            Ok(format!("data: {error}\n\n"))
                        }));
                        return ([("content-type", "text/event-stream")], Body::from_stream(chunks)).into_response();
                    }
                    if matches!(mode, NativeSteeringRetry::Http) && attempt == 1 {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            [("retry-after", "1")],
                            "Service unavailable for test-key",
                        )
                            .into_response();
                    }
                    release.acquire().await.unwrap().forget();
                    if matches!(mode, NativeSteeringRetry::Stream) && attempt == 2 {
                        let frame = json!({"choices":[{"delta":{"tool_calls":[{
                            "index":0,"id":"replacement-call","type":"function",
                            "function":{"name":"jait_catalog","arguments":"{}"},
                        }]},"finish_reason":"tool_calls"}]});
                        return (
                            [("content-type", "text/event-stream")],
                            format!("data: {frame}\n\ndata: [DONE]\n\n"),
                        )
                            .into_response();
                    }
                    let text = if followup {
                        "Updated answer."
                    } else {
                        "Initial answer. "
                    };
                    let frame =
                        json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]});
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {frame}\n\ndata: [DONE]\n\n"),
                    )
                        .into_response()
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, session) = prepare_native_chat(&client, &gateway, &model_base).await;
    let owner = owner.as_str();
    let session_url = format!("{}/api/sessions/{session}", gateway.base);
    let request = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(owner)
        .json(&json!({"sessionId":session,"content":"Start"}));
    let chat = tokio::spawn(async move {
        request
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap()
    });

    let first = timeout(Duration::from_secs(15), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first["messages"].as_array().unwrap().last().unwrap(),
        &json!({"role":"user","content":"Start"})
    );
    let stream_url = format!("{session_url}/stream");
    let snapshot = read_owner_snapshot(&client, &stream_url, owner).await;
    let turn = snapshot["turnId"].as_str().unwrap();
    let image = json!({"name":"image.png","mimeType":"image/png","data":"eA=="});
    let receipt: Value = client
        .post(format!("{session_url}/steer"))
        .bearer_auth(owner)
        .json(&json!({
            "message":"Update this", "displayContent":"Visible correction", "expectedTurnId":turn,
            "queuedMessageId":"native-guidance", "attachments":[image.clone(),
                {"name":"notes.txt","mimeType":"text/plain","data":"bm90ZXM="}],
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        receipt,
        json!({"ok":true,"steered":true,"deferred":true,"queuedMessageId":"native-guidance","turnId":turn})
    );
    release.add_permits(1);
    let second = timeout(Duration::from_secs(15), received.recv())
        .await
        .unwrap()
        .unwrap();
    let messages = second["messages"].as_array().unwrap();
    assert_eq!(messages[messages.len() - 2]["content"], "Initial answer. ");
    assert_eq!(
        messages.last().unwrap(),
        &json!({"role":"user","content":[
            {"type":"text","text":"Update this"},
            {"type":"image_url","image_url":{"url":"data:image/png;base64,eA==","detail":"auto"}},
            {"type":"text","text":"[File: notes.txt]\nnotes"},
        ]})
    );
    if matches!(mode, NativeSteeringRetry::Stream) {
        let partial = timeout(Duration::from_secs(10), async {
            loop {
                let snapshot = read_owner_snapshot(&client, &stream_url, owner).await;
                if snapshot.to_string().contains("discarded_tool") {
                    break snapshot;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap();
        assert!(partial.to_string().contains("Discarded text."), "{partial}");
        assert!(
            partial.to_string().contains("Discarded reasoning."),
            "{partial}"
        );
        release_error.add_permits(1);
    }
    if retry {
        let retried = timeout(Duration::from_secs(15), received.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retried, second, "retry changed the provider request");
    }
    let active = read_owner_snapshot(&client, &stream_url, owner).await;
    assert_eq!(active["turnId"], turn);
    assert!(!active.to_string().contains("Discarded"), "{active}");
    assert!(!active.to_string().contains("discarded_tool"), "{active}");
    if retry {
        assert_eq!(
            active.to_string().matches("provider_retry").count(),
            1,
            "{active}"
        );
        assert!(!active.to_string().contains("test-key"), "{active}");
    }
    assert_eq!(
        active.to_string().matches("Visible correction").count(),
        1,
        "{active}"
    );

    release.add_permits(1);
    if matches!(mode, NativeSteeringRetry::Stream) {
        let after_tool = timeout(Duration::from_secs(15), received.recv())
            .await
            .unwrap()
            .unwrap();
        let tool_result = after_tool["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(tool_result["role"], "tool");
        assert_eq!(tool_result["tool_call_id"], "replacement-call");
        let result: Value = serde_json::from_str(tool_result["content"].as_str().unwrap()).unwrap();
        assert_eq!(result["ok"], true, "{result}");
        release.add_permits(1);
    }
    let sse = chat.await.unwrap();
    assert!(
        sse.contains("Updated answer.") && sse.contains("\"type\":\"done\""),
        "{sse}"
    );
    assert_eq!(sse.matches("native-guidance").count(), 1, "{sse}");
    assert!(!sse.contains("notes.txt"), "{sse}");
    if retry {
        let retry_frame = sse
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str::<Value>(data).unwrap())
            .find(|event| event["type"] == "provider_retry")
            .unwrap();
        assert_eq!(retry_frame["attempt"], 1);
        assert_eq!(retry_frame["maxAttempts"], 5);
        assert_eq!(retry_frame["delayMs"], 1000);
        assert_eq!(retry_frame["reason"], "overloaded");
        assert!(!sse.contains("test-key"), "{sse}");
    }
    if matches!(mode, NativeSteeringRetry::Stream) {
        assert!(sse.contains("Discarded text."), "{sse}");
        assert!(!sse.contains("providerAttemptId"), "{sse}");
        let rollback = sse.find("content_rollback").unwrap();
        let retry = sse.find("provider_retry").unwrap();
        assert!(
            sse.find("discarded_tool").unwrap() < rollback && rollback < retry,
            "{sse}"
        );
        let started: Vec<Value> = sse
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|data| serde_json::from_str(data).unwrap())
            .filter(|event: &Value| event["type"] == "tool_start")
            .collect();
        assert_eq!(started.len(), 1, "{sse}");
        assert_eq!(started[0]["call_id"], "replacement-call");
    }
    let history: Value = client
        .get(format!("{session_url}/messages"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!history.to_string().contains("Discarded"), "{history}");
    assert!(!history.to_string().contains("discarded_tool"), "{history}");
    let rows = history["messages"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{history}");
    assert_eq!(rows[1]["content"], "Initial answer. Updated answer.");
    let mut segments = rows[1]["segments"].as_array().unwrap().clone();
    if retry {
        let notice = segments.remove(2);
        assert_eq!(notice["type"], "provider_retry");
        assert_eq!(notice["delayMs"], 1000);
        assert!(!notice.to_string().contains("test-key"), "{notice}");
    }
    if matches!(mode, NativeSteeringRetry::Stream) {
        assert_eq!(
            segments.remove(2),
            json!({"type":"toolGroup","callIds":["replacement-call"]})
        );
    }
    assert_eq!(
        segments,
        vec![
            json!({"type":"text","content":"Initial answer. "}),
            json!({"type":"steering","content":"Update this","displayContent":"Visible correction","queuedMessageId":"native-guidance","attachments":[image]}),
            json!({"type":"text","content":"Updated answer."}),
        ]
    );
    let mut replay = client
        .get(format!("{session_url}/events"))
        .bearer_auth(owner)
        .header("Last-Event-ID", "0")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let mut bytes = Vec::new();
    while let Some(chunk) = replay.chunk().await.unwrap() {
        bytes.extend(chunk);
        if String::from_utf8_lossy(&bytes).contains("\"type\":\"done\"") {
            break;
        }
    }
    let frames = String::from_utf8(bytes).unwrap();
    assert_eq!(frames.matches("native-guidance").count(), 1, "{frames}");
    assert!(frames.contains("\"replay\":true"), "{frames}");
    assert_eq!(
        frames.matches("provider_retry").count(),
        usize::from(retry),
        "{frames}"
    );
    if matches!(mode, NativeSteeringRetry::Stream) {
        assert!(!frames.contains("providerAttemptId"), "{frames}");
        let rollback = frames.find("content_rollback").unwrap();
        let retry = frames.find("provider_retry").unwrap();
        assert!(
            frames.find("discarded_tool").unwrap() < rollback && rollback < retry,
            "{frames}"
        );
    }
    model.abort();
}

#[tokio::test]
async fn native_http_retry_is_cancellable_during_backoff() {
    run_native_retry_failure(NativeRetryFailure::HttpCancellation).await;
}

#[tokio::test]
async fn native_http_permanent_quota_does_not_retry() {
    run_native_retry_failure(NativeRetryFailure::PermanentQuota).await;
}

#[tokio::test]
async fn native_stream_retry_is_cancellable_after_rollback() {
    run_native_retry_failure(NativeRetryFailure::StreamCancellation).await;
}

#[tokio::test]
async fn native_mixed_retries_stop_at_the_round_limit() {
    run_native_retry_failure(NativeRetryFailure::MixedExhaustion).await;
}

#[derive(Clone, Copy)]
enum NativeRetryFailure {
    HttpCancellation,
    StreamCancellation,
    PermanentQuota,
    MixedExhaustion,
}

async fn run_native_retry_failure(mode: NativeRetryFailure) {
    use axum::{Router, http::StatusCode, response::IntoResponse, routing::post};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::time::timeout;

    let calls = Arc::new(AtomicUsize::new(0));
    let provider = Router::new().route(
        "/v1/chat/completions",
        post({
            let calls = Arc::clone(&calls);
            move || async move {
                let attempt = calls.fetch_add(1, Ordering::Relaxed);
                let (status, retry_after, content_type, response) = match mode {
                    NativeRetryFailure::PermanentQuota => (
                        StatusCode::TOO_MANY_REQUESTS,
                        "30",
                        "application/json",
                        r#"{"error":{"code":"insufficient_quota","message":"Quota exhausted"}}"#.to_owned(),
                    ),
                    NativeRetryFailure::HttpCancellation => (
                        StatusCode::TOO_MANY_REQUESTS,
                        "30",
                        "application/json",
                        r#"{"error":{"message":"Please slow down"}}"#.to_owned(),
                    ),
                    NativeRetryFailure::MixedExhaustion if attempt.is_multiple_of(2) => (
                        StatusCode::SERVICE_UNAVAILABLE,
                        "0",
                        "application/json",
                        r#"{"error":{"message":"Service unavailable"}}"#.to_owned(),
                    ),
                    NativeRetryFailure::StreamCancellation | NativeRetryFailure::MixedExhaustion => {
                        let wait = if matches!(mode, NativeRetryFailure::StreamCancellation) {
                            "30s"
                        } else {
                            "0ms"
                        };
                        let partial = json!({"choices":[{"delta":{"content":"Abandoned retry text"}}]});
                        let error = json!({"error":{"code":"overloaded_error","message":format!("Try again in {wait}")}});
                        (
                            StatusCode::OK,
                            "0",
                            "text/event-stream",
                            format!("data: {partial}\n\ndata: {error}\n\n"),
                        )
                    }
                };
                (status, [("retry-after", retry_after), ("content-type", content_type)], response).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, session) = prepare_native_chat(&client, &gateway, &model_base).await;
    let mut chat = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"sessionId": session, "content": "Start"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    if matches!(
        mode,
        NativeRetryFailure::PermanentQuota | NativeRetryFailure::MixedExhaustion
    ) {
        let sse = timeout(Duration::from_secs(10), chat.text())
            .await
            .unwrap()
            .unwrap();
        assert!(sse.contains(r#""type":"error""#), "{sse}");
        if matches!(mode, NativeRetryFailure::MixedExhaustion) {
            assert_eq!(
                sse.matches(r#""type":"provider_retry""#).count(),
                5,
                "{sse}"
            );
            assert_eq!(
                sse.matches(r#""type":"content_rollback""#).count(),
                3,
                "{sse}"
            );
            assert!(
                sse.contains("The provider kept failing after 5 retries."),
                "{sse}"
            );
        } else {
            assert!(!sse.contains("provider_retry"), "{sse}");
        }
    } else {
        let sse = timeout(Duration::from_secs(10), async {
            let mut sse = Vec::new();
            while let Some(chunk) = chat.chunk().await.unwrap() {
                sse.extend(chunk);
                let text = String::from_utf8_lossy(&sse);
                if text.contains("provider_retry") && text.ends_with("\n\n") {
                    break;
                }
            }
            String::from_utf8(sse).unwrap()
        })
        .await
        .unwrap();
        assert!(sse.contains(r#""delayMs":30000"#), "{sse}");
        if matches!(mode, NativeRetryFailure::StreamCancellation) {
            let partial = sse.find("Abandoned retry text").unwrap();
            let rollback = sse.find("content_rollback").unwrap();
            assert!(
                partial < rollback && rollback < sse.find("provider_retry").unwrap(),
                "{sse}"
            );
        }
        client
            .post(format!("{}/api/sessions/{session}/cancel", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let sse = timeout(Duration::from_secs(10), chat.text())
            .await
            .unwrap()
            .unwrap();
        assert!(sse.contains(r#""cancelled":true"#), "{sse}");
    }
    let expected_calls = if matches!(mode, NativeRetryFailure::MixedExhaustion) {
        6
    } else {
        1
    };
    assert_eq!(calls.load(Ordering::Relaxed), expected_calls);
    if matches!(
        mode,
        NativeRetryFailure::StreamCancellation | NativeRetryFailure::MixedExhaustion
    ) {
        let history: Value = client
            .get(format!("{}/api/sessions/{session}/messages", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            !history.to_string().contains("Abandoned retry text"),
            "{history}"
        );
    }
    model.abort();
}

#[tokio::test]
async fn native_chat_continues_across_tool_round_checkpoints() {
    use axum::{Json, Router, response::IntoResponse, routing::post};

    let (observed, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let router = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let observed = observed.clone();
            async move {
                if body["stream"] != true {
                    return Json(json!({"choices":[{"message":{"content":"Checked fixture"}}]}))
                        .into_response();
                }
                let round = body["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|message| message["role"] == "tool")
                    .count();
                observed.send(body).unwrap();
                let frame = if round < 5 {
                    json!({"choices":[{"delta":{"tool_calls":[{
                        "index":0,"id":format!("checkpoint-{round}"),"type":"function",
                        "function":{"name":"file_read","arguments":"{\"path\":\"notes.txt\"}"},
                    }]},"finish_reason":"tool_calls"}]})
                } else {
                    json!({"choices":[{"delta":{"content":"Review done"},"finish_reason":"stop"}]})
                };
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {frame}\n\ndata: [DONE]\n\n"),
                )
                    .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let gateway = Gateway::start_with(|command, _| {
        command.env("JAIT_MAX_ROUNDS", "3");
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, session) = prepare_native_chat(&client, &gateway, &model_base).await;
    client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{
            "OPENAI_BASE_URL":model_base, "OPENAI_API_KEY":"test-key", "JAIT_MAX_ROUNDS":"2",
        }}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let stream = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"sessionId":session,"clientMessageId":"review","content":"Read the notes."}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(stream.contains("Review done"), "{stream}");
    assert!(!stream.contains(r#""hit_max_rounds":true"#), "{stream}");
    assert!(!stream.contains("[AUTONOMOUS CHECKPOINT]"));

    let requests: Vec<_> = std::iter::from_fn(|| requests.try_recv().ok()).collect();
    assert_eq!(requests.len(), 6);
    for (round, request) in requests.iter().enumerate() {
        let messages = request["messages"].as_array().unwrap();
        let endpoint = jait_gateway::prompts::ModelEndpoint {
            model: request["model"].as_str().unwrap().into(),
            ..Default::default()
        };
        let reminder = jait_gateway::prompts::PromptRegistry::for_chat()
            .reminder("agent", &endpoint)
            .unwrap();
        let reminders = messages
            .iter()
            .filter(|message| message["role"] == "system" && message["content"] == reminder)
            .count();
        assert_eq!(reminders, usize::from(round == 4), "round {round}");
        assert!(!stream.contains(&reminder));
        let checkpoints: Vec<_> = messages
            .iter()
            .enumerate()
            .filter(|(_, message)| {
                message["role"] == "system"
                    && message["content"]
                        .as_str()
                        .is_some_and(|content| content.starts_with("[AUTONOMOUS CHECKPOINT]"))
            })
            .collect();
        assert_eq!(checkpoints.len(), usize::from(round >= 2), "round {round}");
        if let Some((index, _)) = checkpoints.first() {
            let previous_call = 2 * (round / 2) - 1;
            assert_eq!(
                messages[index - 1]["tool_call_id"],
                format!("checkpoint-{previous_call}")
            );
        }
    }
    let last = requests.last().unwrap()["messages"].as_array().unwrap();
    assert!(
        last.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("binary-policy-marker")
    );
    let history = client
        .get(format!("{}/api/sessions/{session}/messages", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(history.contains("Review done"));
    assert!(!history.contains("[AUTONOMOUS CHECKPOINT]"));
    model.abort();
}

#[tokio::test]
async fn native_homeassistant_states_respects_operator_scope_through_the_binary() {
    use axum::{
        Json, Router,
        http::HeaderMap,
        response::IntoResponse,
        routing::{get, post},
    };

    const USER_PROMPT: &str = "Read the example light";
    const CALL_ID: &str = "ha-states";

    let (tools, mut catalog) = tokio::sync::mpsc::unbounded_channel();
    let (results, mut reported) = tokio::sync::mpsc::unbounded_channel();
    let (requests, mut received) = tokio::sync::mpsc::unbounded_channel();
    let fixture = Router::new()
        .route("/ha/api/states/light.example", get(move |headers: HeaderMap| {
            let requests = requests.clone();
            async move {
                requests.send(headers["authorization"].clone()).unwrap();
                Json(json!({"entity_id":"light.example", "state":"on", "attributes":{"token":"fixture-ha-user-token"}}))
            }
        }))
        .route("/v1/chat/completions", post(move |Json(body): Json<Value>| {
            let tools = tools.clone();
            let results = results.clone();
            async move {
                let message = body["messages"].as_array().unwrap().last().unwrap();
                let frame = if message["role"] == "tool" && message["tool_call_id"] == CALL_ID {
                    let result: Value = serde_json::from_str(message["content"].as_str().unwrap()).unwrap();
                    results.send(result).unwrap();
                    json!({"choices":[{"delta":{"content":"Checked Home Assistant."},"finish_reason":"stop"}]})
                } else if message["role"] == "user" && message["content"] == USER_PROMPT {
                    tools.send(body["tools"].clone()).unwrap();
                    json!({"choices":[{"delta":{"tool_calls":[{
                        "index":0,"id":CALL_ID,"type":"function",
                        "function":{"name":"homeassistant_states","arguments":"{\"entity_id\":\"light.example\"}"},
                    }]},"finish_reason":"tool_calls"}]})
                } else if body["stream"] == true {
                    json!({"choices":[{"delta":{"content":"Home Assistant example"},"finish_reason":"stop"}]})
                } else {
                    return Json(json!({"choices":[{"message":{"content":"Home Assistant example"},"finish_reason":"stop"}]})).into_response();
                };
                ([("content-type", "text/event-stream")], format!("data: {frame}\n\ndata: [DONE]\n\n")).into_response()
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let model_base = format!("{base}/v1");
    let ha_base = format!("{base}/ha");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();

    for configured in [false, true] {
        let gateway = Gateway::start_with(|command, _| {
            if configured {
                command.env("HA_URL", &ha_base);
                command.env("HA_TOKEN", "fixture-operator-token");
            }
        });
        let (owner, session) = prepare_native_chat(&client, &gateway, &model_base).await;
        client.patch(format!("{}/api/auth/settings", gateway.base)).bearer_auth(&owner)
            .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base, "OPENAI_API_KEY":"test-key", "HA_URL":ha_base, "HA_TOKEN":"fixture-ha-user-token"}}))
            .send().await.unwrap().error_for_status().unwrap();
        let request = client
            .post(format!("{}/api/chat", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"sessionId":session,"content":USER_PROMPT}));
        let chat = tokio::spawn(async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .await
                .unwrap()
        });
        let advertised = tokio::time::timeout(Duration::from_secs(10), catalog.recv())
            .await
            .unwrap()
            .unwrap();
        for name in [
            "homeassistant_assist",
            "homeassistant_call_service",
            "homeassistant_services",
            "homeassistant_states",
        ] {
            assert!(
                advertised
                    .as_array()
                    .is_some_and(|tools| tools.iter().any(|tool| tool["function"]["name"] == name)),
                "expected {name} in the model's tools: {advertised}"
            );
        }
        let approve = async |received_requests: &mut tokio::sync::mpsc::UnboundedReceiver<
            reqwest::header::HeaderValue,
        >| {
            let approval = tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    let pending: Value = client
                        .get(format!("{}/api/consent/pending", gateway.base))
                        .bearer_auth(&owner)
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if let Some(request) = pending["requests"].as_array().unwrap().first() {
                        assert_eq!(request["toolName"], "homeassistant.states");
                        assert_eq!(request["sessionId"], session);
                        return request["id"].as_str().unwrap().to_owned();
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            })
            .await
            .expect("Home Assistant consent request");
            assert!(
                received_requests.try_recv().is_err(),
                "HA was contacted before the owner approved the call"
            );
            client
                .post(format!("{}/api/consent/{approval}/approve", gateway.base))
                .bearer_auth(&owner)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
        };
        approve(&mut received).await;
        let stream = chat.await.unwrap();
        assert!(stream.contains("Checked Home Assistant."), "{stream}");
        let result = reported.try_recv().unwrap();
        if configured {
            assert_eq!(received.try_recv().unwrap(), "Bearer fixture-ha-user-token");
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["data"]["state"], "on");
            assert_eq!(result["data"]["attributes"]["token"], "[REDACTED]");
        } else {
            assert!(
                received.try_recv().is_err(),
                "HA was contacted without operator scope"
            );
            assert_eq!(result["ok"], false, "{result}");
            assert_eq!(result["message"], "Home Assistant request not authorized");
        }

        let discovered: Value = client
            .get(format!("{}/api/tools", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            discovered["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == "homeassistant.states")
        );
        let direct_request = client
            .post(format!("{}/api/tools/execute", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"tool":"homeassistant.states","sessionId":session,
                "input":{"entity_id":"light.example"}}));
        let direct = tokio::spawn(async move {
            direct_request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        });
        approve(&mut received).await;
        let direct = direct.await.unwrap();
        assert_eq!(direct["ok"], result["ok"], "{direct}");
        if configured {
            assert_eq!(received.try_recv().unwrap(), "Bearer fixture-ha-user-token");
            assert_eq!(direct["data"], result["data"], "{direct}");
        } else {
            assert!(
                received.try_recv().is_err(),
                "HA was contacted without operator scope"
            );
            assert_eq!(direct["message"], result["message"], "{direct}");
        }

        let job: Value = client
            .post(format!("{}/api/jobs", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({
                "name":"Scheduled Home Assistant state",
                "cron_expression":"0 3 * * *",
                "enabled":false,
                "payload":{"command":"homeassistant.states","args":{"entity_id":"light.example"}},
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let job_id = job["id"].as_str().unwrap();
        let run: Value = client
            .post(format!("{}/api/jobs/{job_id}/trigger", gateway.base))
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
        if configured {
            assert_eq!(run["status"], "completed", "{run}");
            assert_eq!(received.try_recv().unwrap(), "Bearer fixture-ha-user-token");
        } else {
            assert_eq!(run["status"], "failed", "{run}");
            assert!(
                received.try_recv().is_err(),
                "HA was contacted without operator scope"
            );
        }
    }
    server.abort();
}

async fn prepare_native_chat(
    client: &reqwest::Client,
    gateway: &Gateway,
    model_base: &str,
) -> (String, String) {
    let url = |suffix: &str| format!("{}{suffix}", gateway.base);
    let owner: Value = client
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
    let owner = owner["access_token"].as_str().unwrap().to_string();
    client.patch(url("/api/auth/settings")).bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"test-key"}, "selected_model":"test-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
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
    (owner, session["id"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn native_chat_file_write_consent_delivers_result_and_continues_streaming() {
    use axum::{Json, Router, routing::post};

    const CALL_ID: &str = "fixture-write";
    const MARKER: &str = "consent-marker.txt";
    const CONTENT: &str = "approved fixture write\n";
    const CONTINUATION: &str = "Received the fixture tool result.";

    for (decision, allowed) in [("reject", false), ("approve", true)] {
        let (reported, mut results) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let provider = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(body): Json<Value>| {
                let reported = reported.clone();
                async move {
                    if body["stream"] != true {
                        return Json(json!({"choices":[{"message":{"content":"Fixture summary"}}]}))
                            .into_response();
                    }
                    let last = body["messages"].as_array().unwrap().last().unwrap();
                    let frame = if last["role"] == "tool" {
                        reported.send(last.clone()).unwrap();
                        json!({"choices":[{"delta":{"content":CONTINUATION},"finish_reason":"stop"}]})
                    } else {
                        assert!(body["tools"].as_array().unwrap().iter().any(|tool| {
                            tool["function"]["name"] == "file_write"
                        }));
                        let arguments = json!({"path":MARKER,"content":CONTENT}).to_string();
                        json!({"choices":[{"delta":{"tool_calls":[{
                            "index":0,"id":CALL_ID,"type":"function",
                            "function":{"name":"file_write","arguments":arguments},
                        }]},"finish_reason":"tool_calls"}]})
                    };
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {frame}\n\ndata: [DONE]\n\n"),
                    )
                        .into_response()
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
        let model = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
        let gateway = Gateway::start();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap();
        let (owner, session) = prepare_native_chat(&client, &gateway, &model_base).await;
        let url = |path: &str| format!("{}{path}", gateway.base);
        let marker = gateway.directory.join(MARKER);
        let mut stream = client
            .post(url("/api/chat"))
            .bearer_auth(&owner)
            .json(&json!({"sessionId":session,"content":"Write the fixture marker."}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        let mut before_decision = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(chunk) = stream.chunk().await.unwrap() {
                before_decision.extend_from_slice(&chunk);
                let text = String::from_utf8_lossy(&before_decision);
                if text.lines().any(|line| {
                    line.strip_prefix("data: ")
                        .and_then(|payload| serde_json::from_str::<Value>(payload).ok())
                        .is_some_and(|event| {
                            event["type"] == "tool_start" && event["call_id"] == CALL_ID
                        })
                }) {
                    return;
                }
            }
            panic!("chat ended before starting the fixture tool");
        })
        .await
        .expect("chat must stream the tool start before consent");

        let approval = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let pending: Value = client
                    .get(url("/api/consent/pending"))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(request) = pending["requests"].as_array().unwrap().first() {
                    assert_eq!(request["toolName"], "file.write");
                    assert_eq!(request["sessionId"], session);
                    break request["id"].as_str().unwrap().to_owned();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("file.write must request consent from the owner");
        assert!(!marker.exists(), "file.write ran before {decision}");
        assert!(
            results.try_recv().is_err(),
            "result reached provider before consent"
        );
        client
            .post(url(&format!("/api/consent/{approval}/{decision}")))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();

        before_decision.extend_from_slice(&stream.bytes().await.unwrap());
        let stream = String::from_utf8(before_decision).unwrap();
        let frames: Vec<Value> = stream
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|payload| serde_json::from_str(payload).unwrap())
            .collect();
        let result_index = frames
            .iter()
            .position(|frame| frame["type"] == "tool_result" && frame["call_id"] == CALL_ID)
            .unwrap_or_else(|| panic!("{decision}: missing tool result: {stream}"));
        let result = &frames[result_index];
        assert_eq!(result["tool"], "file.write");
        assert_eq!(result["ok"], allowed, "{decision}: {result}");
        assert!(
            frames[result_index + 1..]
                .iter()
                .any(|frame| { frame["type"] == "token" && frame["content"] == CONTINUATION }),
            "{decision}: missing continuation after tool result: {stream}"
        );
        let done = frames.last().unwrap();
        assert_eq!(done["type"], "done", "{decision}: {stream}");
        assert_ne!(done["cancelled"], true);

        let delivered = results
            .try_recv()
            .expect("provider must receive the tool result");
        assert_eq!(delivered["tool_call_id"], CALL_ID);
        let delivered: Value =
            serde_json::from_str(delivered["content"].as_str().unwrap()).unwrap();
        assert_eq!(delivered["ok"], allowed, "{decision}: {delivered}");
        if allowed {
            assert_eq!(std::fs::read_to_string(&marker).unwrap(), CONTENT);
        } else {
            assert!(
                delivered["message"]
                    .as_str()
                    .unwrap()
                    .contains("User rejected file.write")
            );
            assert!(!marker.exists(), "file.write ran despite rejection");
        }
        model.abort();
    }
}

async fn read_owner_snapshot(client: &reqwest::Client, url: &str, owner: &str) -> Value {
    let mut response = client.get(url).bearer_auth(owner).send().await.unwrap();
    let status = response.status();
    if !status.is_success() {
        panic!(
            "Owner stream returned {status}: {}",
            response.text().await.unwrap()
        );
    }
    let mut frame = Vec::new();
    while let Some(chunk) = response.chunk().await.unwrap() {
        frame.extend_from_slice(&chunk);
        if let Some(end) = frame.windows(2).position(|bytes| bytes == b"\n\n") {
            let data = frame[..end].strip_prefix(b"data: ").unwrap();
            let snapshot: Value = serde_json::from_slice(data).unwrap();
            assert_eq!(snapshot["type"], "snapshot");
            return snapshot;
        }
    }
    panic!("Owner stream closed without a snapshot");
}

#[cfg(unix)]
#[tokio::test]
async fn direct_tool_consent_controls_project_writes() {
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
    for (tool, name, input) in [
        (
            "file.write",
            "file.txt",
            json!({"path":"file.txt","content":"done"}),
        ),
        (
            "terminal.run",
            "shell.txt",
            json!({"command":"printf done > shell.txt"}),
        ),
    ] {
        let marker = original_root.join(name);
        for decision in ["reject", "approve"] {
            let request = client
                .post(url("/api/tools/execute"))
                .bearer_auth(&token)
                .json(&json!({"tool":tool,"sessionId":session_id,"input":input}));
            let running =
                tokio::spawn(async move { request.send().await.unwrap().text().await.unwrap() });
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
            assert!(!marker.exists(), "{tool} ran before consent");
            let resolved = client
                .post(url(&format!("/api/consent/{consent_id}/{decision}")))
                .bearer_auth(&token)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(resolved.status(), 200);
            let body = running.await.unwrap();
            if decision == "reject" {
                assert!(body.contains(&format!("User rejected {tool}")), "{body}");
                assert!(!marker.exists(), "{tool} ran despite rejection: {body}");
            } else {
                assert_eq!(
                    std::fs::read_to_string(&marker).as_deref().ok(),
                    Some("done"),
                    "{tool}: {body}"
                );
            }
        }
    }
}

// Completed chats also use the fixture provider to write a notification. Keep those
// completions out of the conversation request channels used by the assertions.
fn chat_notification_response(body: &Value) -> Option<axum::response::Response> {
    use jait_gateway::services::chat_notification::CHAT_NOTIFICATION_DETAIL_PROMPT;

    (body["messages"][0]["content"] == CHAT_NOTIFICATION_DETAIL_PROMPT).then(|| {
        axum::Json(json!({"choices":[{"message":{"content":"Checked the fixture"}}]}))
            .into_response()
    })
}

#[cfg(unix)]
#[tokio::test]
async fn native_preview_lifecycle_and_sharing_run_through_the_binary() {
    use axum::{Json, Router, routing::post};
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        MaybeTlsStream, WebSocketStream,
        tungstenite::{Message, client::IntoClientRequest},
    };

    type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

    async fn preview_frame(socket: &mut Socket, kind: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(8), async {
            while let Some(frame) = socket.next().await {
                if let Message::Text(frame) = frame.unwrap() {
                    let frame: Value = serde_json::from_str(&frame).unwrap();
                    if frame["type"] == kind
                        && (kind != "ui.state-sync"
                            || frame["payload"]["key"] == "dev-preview.panel")
                    {
                        return frame;
                    }
                }
            }
            panic!("socket closed before {kind}");
        })
        .await
        .unwrap_or_else(|_| panic!("missing {kind}"))
    }

    let (schedule, calls) = tokio::sync::mpsc::unbounded_channel::<(String, String, Value)>();
    let calls = std::sync::Arc::new(tokio::sync::Mutex::new(calls));
    let (requests, mut received) = tokio::sync::mpsc::unbounded_channel();
    let provider = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let calls = calls.clone();
            let requests = requests.clone();
            async move {
                if let Some(response) = chat_notification_response(&body) {
                    return response;
                }
                let followup = body["messages"].as_array().unwrap().last().unwrap()["role"] == "tool";
                requests.send(body).unwrap();
                let frame = if followup {
                    json!({"choices":[{"delta":{"content":"Checked preview."},"finish_reason":"stop"}]})
                } else {
                    let (call_id, name, args) = calls.lock().await.recv().await.unwrap();
                    json!({"choices":[{"delta":{"tool_calls":[{
                        "index":0,"id":call_id,"type":"function",
                        "function":{"name":name,"arguments":args.to_string()},
                    }]},"finish_reason":"tool_calls"}]})
                };
                ([("content-type", "text/event-stream")], format!("data: {frame}\n\ndata: [DONE]\n\n")).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let gateway = Gateway::start_with(|command, _| {
        command.env("PATH", std::env::var_os("PATH").unwrap());
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(35))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let (owner, initial_session) = prepare_native_chat(&client, &gateway, &model_base).await;
    let mut run = async |session: &str, name: &str, input: Value| {
        let call_id = format!("preview-{}", uuid::Uuid::new_v4());
        schedule
            .send((call_id.clone(), name.replace('.', "_"), input))
            .unwrap();
        let request = client
            .post(url("/api/chat"))
            .bearer_auth(&owner)
            .json(&json!({"sessionId":session,"content":format!("Call {name}")}));
        let chat = tokio::spawn(async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .await
                .unwrap()
        });
        let request = tokio::time::timeout(Duration::from_secs(10), received.recv())
            .await
            .unwrap()
            .expect("initial provider request");
        let tools = request["tools"].as_array().unwrap();
        for name in [
            "browser_open",
            "browser_close",
            "browser_restart",
            "browser_logs",
        ] {
            assert!(
                tools.iter().any(|tool| tool["function"]["name"] == name),
                "provider did not receive {name}"
            );
        }
        assert!(tools.iter().all(|tool| {
            let name = tool["function"]["name"].as_str().unwrap();
            !name.starts_with("preview_") && !matches!(name, "browser_status" | "browser_inspect")
        }));
        let (stream, approvals) =
            await_preview_approval(&client, &gateway.base, &owner, session, name, chat).await;
        let followup = received.try_recv().unwrap_or_else(|_| {
            panic!("{name} did not return a tool result to the provider: {stream}")
        });
        let tool = followup["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(tool["role"], "tool");
        assert_eq!(tool["tool_call_id"], call_id);
        let result: Value = serde_json::from_str(tool["content"].as_str().unwrap()).unwrap();
        assert!(stream.contains("Checked preview."), "{stream}");
        (result, approvals)
    };

    async fn await_preview_approval<T>(
        client: &reqwest::Client,
        base: &str,
        owner: &str,
        session: &str,
        name: &str,
        mut response: tokio::task::JoinHandle<T>,
    ) -> (T, Vec<Value>) {
        tokio::time::timeout(Duration::from_secs(25), async {
            let mut approvals = Vec::new();
            loop {
                tokio::select! {
                    result = &mut response => break (result.unwrap(), approvals),
                    () = tokio::time::sleep(Duration::from_millis(40)) => {
                        let pending: Value = client.get(format!("{base}/api/consent/pending"))
                            .bearer_auth(owner).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
                        for request in pending["requests"].as_array().unwrap() {
                            let launch = name == "preview.open" && request["toolName"] == "preview.start";
                            assert!(request["toolName"] == name || launch, "unexpected approval: {request}");
                            assert_eq!(request["sessionId"], session);
                            let id = request["id"].as_str().unwrap();
                            client.post(format!("{base}/api/consent/{id}/approve"))
                                .bearer_auth(owner).json(&json!({})).send().await.unwrap().error_for_status().unwrap();
                            approvals.push(request.clone());
                        }
                    }
                }
            }
        }).await.unwrap_or_else(|_| panic!("waiting for {name} to finish"))
    }

    let (status, approvals) = run(&initial_session, "preview.status", json!({})).await;
    assert!(!approvals.is_empty(), "preview tool must ask the owner");
    assert_eq!(status["ok"], true, "{status}");
    assert_eq!(status["data"]["active"], false, "{status}");

    let direct = client
        .post(url("/api/tools/execute"))
        .bearer_auth(&owner)
        .json(&json!({"tool":"browser.status","sessionId":initial_session,"input":{}}));
    let direct = tokio::spawn(async move {
        direct
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    });
    let (direct, approvals) = await_preview_approval(
        &client,
        &gateway.base,
        &owner,
        &initial_session,
        "browser.status",
        direct,
    )
    .await;
    assert!(
        !approvals.is_empty(),
        "the direct Preview call must ask the owner"
    );
    assert_eq!(direct["ok"], true, "{direct}");
    assert_eq!(direct["data"]["active"], false, "{direct}");
    let denied = client
        .post(url("/api/tools/execute"))
        .bearer_auth(&owner)
        .json(&json!({"tool":"browser.status","sessionId":"missing-session","input":{}}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), reqwest::StatusCode::NOT_FOUND);

    let project: Value = client
        .post(url("/api/projects"))
        .bearer_auth(&owner)
        .json(&json!({"title":"Preview fixture", "nodeId":"gateway", "rootPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({"projectId":project["id"], "projectPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session = session["id"].as_str().unwrap();
    std::fs::write(gateway.directory.join("server.mjs"), r#"import http from "node:http";
import { existsSync } from "node:fs";
// Release the listening socket if the test gateway is killed before preview.stop.
setInterval(() => {
  if (!existsSync(new URL(import.meta.url))) process.exit(0);
}, 500).unref();
http.createServer((_, res) => res.end("Preview fixture")).listen(Number(process.env.PORT), "127.0.0.1");
"#).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let target = format!("http://127.0.0.1:{port}/fixture");
    let connect = || async {
        let mut request = url("/ws")
            .replacen("http://", "ws://", 1)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {owner}").parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        socket
            .send(Message::Text(
                json!({"type":"subscribe", "sessionId":session})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        socket
    };
    let mut socket = connect().await;
    preview_frame(&mut socket, "ui.full-state").await;
    let (started, approvals) = run(
        session,
        "preview.open",
        json!({"target":target, "port":port, "command":"node server.mjs"}),
    )
    .await;
    assert!(
        approvals.iter().any(|request| {
            request["toolName"] == "preview.start"
                && request["preview"]["command"] == "node server.mjs"
                && request["preview"]["destination"] == target
        }),
        "launch requires approval for the command and destination"
    );
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["data"]["sharedWithAgent"], false);
    let command = preview_frame(&mut socket, "ui.command").await;
    assert_eq!(command["sessionId"], session);
    assert_eq!(command["payload"]["command"], "dev-preview.open");
    assert_eq!(command["payload"]["data"]["target"], target);
    let opened = preview_frame(&mut socket, "ui.state-sync").await;
    assert_eq!(opened["payload"]["value"]["displayState"], "connected");
    let mut reconnected = connect().await;
    let snapshot = preview_frame(&mut reconnected, "ui.full-state").await;
    assert_eq!(
        snapshot["payload"]["dev-preview.panel"],
        opened["payload"]["value"]
    );

    let (private, _) = run(session, "preview.inspect", json!({"screenshot": true})).await;
    assert_eq!(private["ok"], false, "{private}");
    assert!(
        private["message"]
            .as_str()
            .unwrap()
            .contains("browser controls")
    );
    let shared: Value = client
        .post(url("/api/preview/share"))
        .bearer_auth(&owner)
        .json(&json!({"sessionId":session, "sharedWithAgent":true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shared["session"]["sharedWithAgent"], true);
    let (inspected, _) = run(session, "preview.inspect", json!({})).await;
    assert_eq!(inspected["ok"], true, "{inspected}");
    assert!(inspected["data"]["screenshot"].is_null());

    let (logs, _) = run(session, "browser.logs", json!({"stream":"stderr"})).await;
    assert_eq!(logs["ok"], true, "{logs}");
    let (stopped, _) = run(session, "browser.close", json!({})).await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    let command = preview_frame(&mut socket, "ui.command").await;
    assert_eq!(command["payload"]["command"], "dev-preview.open");
    assert!(command["payload"]["data"]["target"].is_null());
    let closed = preview_frame(&mut socket, "ui.state-sync").await;
    assert_eq!(closed["payload"]["value"]["displayState"], "hidden");
    model.abort();
}

#[tokio::test]
async fn utcp_intake_lists_only_authenticated_manuals() {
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
    let mut fixture: Value = serde_json::from_str(include_str!("fixtures/utcp-list.json")).unwrap();
    let rows = fixture["manuals"].as_array_mut().unwrap();
    for row in rows.iter_mut().filter(|row| row["ownerId"] == "owner") {
        row["ownerId"] = registered["user"]["id"].clone();
    }
    for id in ["conflict", "literal", "unmapped", "wrong", "foreign_header"] {
        let mut row = rows[2].clone();
        row["id"] = json!(id);
        row["callTemplate"]["name"] = json!(id);
        match id {
            "conflict" => row["callTemplate"]["auth_tools"]["location"] = json!("query"),
            "literal" => {
                for key in ["auth", "auth_tools"] {
                    row["callTemplate"][key]["api_key"] = json!("literal-canary");
                }
            }
            "unmapped" => row["vaultVariables"] = json!({}),
            "wrong" => row["vaultVariables"] = json!({"team__api_JAIT_API_KEY":"vault-canary"}),
            _ => row["ownerId"] = json!("another"),
        }
        rows.push(row);
    }
    let mut ambiguous = rows[0].clone();
    ambiguous["id"] = json!("duplicate");
    ambiguous["callTemplate"]["name"] = json!("duplicate");
    rows.push(ambiguous.clone());
    ambiguous["ownerId"] = json!("another");
    rows.push(ambiguous);
    let path = gateway.directory.join("utcp-manuals.json");
    std::fs::write(&path, json!({"manuals":rows}).to_string()).unwrap();
    let execute = || async {
        client
            .post(url("/api/tools/execute"))
            .bearer_auth(token)
            .json(&json!({"tool":"utcp.list_manuals","sessionId":session_id,
                "input":{"userId":"another","ownerId":"another"}}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Reject writable shared state, then match the TypeScript writer regardless of umask.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o660)).unwrap();
        let unsafe_file = execute().await;
        assert_eq!(unsafe_file["ok"], false);
        assert_eq!(unsafe_file["message"], "Could not read UTCP manuals");
        assert!(unsafe_file["data"]["manuals"].is_null());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let result = execute().await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["message"], "Found 4 UTCP manual(s)");
    assert_eq!(
        result["data"],
        json!({"manuals":fixture["expected"],
            "pageLinks":[{"pageId":"settings","title":"Settings","href":"/settings"}]})
    );
    assert!(!result.to_string().contains("canary"));
    client
        .patch(url("/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"disabled_tools":["utcp.list_manuals"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let denied = execute().await;
    assert_ne!(denied["ok"], true);
    assert!(denied["data"]["manuals"].is_null());
}
