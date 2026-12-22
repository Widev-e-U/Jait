//! Thread and persona-agent routes through the production binary.
#[path = "thread/chat_actions.rs"]
mod chat_actions;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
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
        Self::start_with_acp(None)
    }

    fn start_with_acp(script: Option<&str>) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-thread-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let (child, base) = Self::spawn(&directory, script);
        Self {
            child,
            directory,
            base,
        }
    }

    fn spawn(directory: &Path, script: Option<&str>) -> (Child, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if let Some(script) = script {
            command.env("JAIT_ACP_COMMAND", "/bin/sh");
            command.env("JAIT_ACP_ARGS", json!(["-c", script]).to_string());
        }
        let mut child = command.spawn().unwrap();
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
        (child, format!("http://{address}"))
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
#[test]
fn gateway_restart_recovers_team_deliveries_before_accepting_requests() {
    let mut gateway = Gateway::start();
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let path = gateway.directory.join("gateway.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "INSERT INTO team_rooms VALUES ('room', 'owner', 'agent', '{}');
         INSERT INTO team_room_messages VALUES ('message', 'room', 'key', '{}');
         INSERT INTO agent_threads (id, user_id, title, provider_id, status, created_at, updated_at) VALUES
           ('work', 'owner', 'In flight', 'jait', 'running', '2026-01-01', '2026-01-01'),
           ('manual', 'owner', 'Manual', 'jait', 'interrupted', '2026-01-01', '2026-01-01'),
           ('foreign', 'other', 'Private', 'jait', 'running', '2026-01-01', '2026-01-01');
         INSERT INTO team_room_deliveries VALUES
           ('auto', 'room', 'message', 'agent', 'work', 'running', 'stale'),
           ('lost', 'room', 'message', 'agent', 'gone', 'running', NULL),
           ('manual', 'room', 'message', 'agent', 'manual', 'running', NULL),
           ('foreign', 'room', 'message', 'agent', 'foreign', 'running', NULL),
           ('stopped', 'room', 'message', 'agent', 'work', 'cancelled', 'Stopped'),
           ('next', 'room', 'message', 'agent', 'work', 'queued', NULL);",
    ).unwrap();
    drop(db);
    // Check once at readiness and again after a second restart. Never requeue
    // a delivery whose thread recovery is already responsible for the turn.
    for boot in 0..2 {
        if boot == 1 {
            gateway.child.kill().unwrap();
            gateway.child.wait().unwrap();
        }
        (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);
        let db = rusqlite::Connection::open(&path).unwrap();
        let read = |id: &str| -> (String, Option<String>) {
            db.query_row(
                "SELECT status, error FROM team_room_deliveries WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap()
        };
        assert_eq!(read("auto"), ("delivered".into(), None));
        for id in ["manual", "lost", "foreign"] {
            assert_eq!(
                read(id),
                (
                    "interrupted".into(),
                    Some("Gateway restarted. Review the work chat before retrying.".into())
                ),
                "{id}"
            );
        }
        assert_eq!(read("next"), ("queued".into(), None));
        assert_eq!(
            read("stopped"),
            ("cancelled".into(), Some("Stopped".into()))
        );
    }
}

#[tokio::test]
async fn gateway_restart_reconciles_interrupted_thread_runtime() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let created = client
        .post(format!("{}/api/threads", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title":"Saved work", "providerId":"jait"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let thread_id = created["id"].as_str().unwrap();
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let database_path = gateway.directory.join("gateway.sqlite");
    {
        // Recreate the durable state left by an active provider at process death.
        let database = rusqlite::Connection::open(&database_path).unwrap();
        assert_eq!(
            database
                .execute(
                    "UPDATE agent_threads SET status = 'running', provider_session_id = 'stale-session' WHERE id = ?1",
                    [thread_id],
                )
                .unwrap(),
            1
        );
    }
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);

    let thread_url = format!("{}/api/threads/{thread_id}", gateway.base);
    let thread = client
        .get(&thread_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(thread["status"], "interrupted");
    assert_eq!(thread["providerSessionId"], Value::Null);
    assert_eq!(
        thread["error"],
        "Gateway restarted. Resume this thread to continue saved work."
    );
    let runtime = client
        .get(format!("{thread_url}/runtime"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        runtime,
        json!({"running":false,"startedAt":null,"state":"queued"})
    );
    let database = rusqlite::Connection::open(database_path).unwrap();
    let recovery = database.query_row(
            "SELECT pending, attempts, stale_provider_session_id FROM thread_recovery WHERE thread_id = ?1",
            [thread_id],
            |row| Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)),
        )
        .unwrap();
    assert_eq!(recovery, (true, 0, "stale-session".into()));

    // The Rust turn path must keep a persisted paired-node assignment separate from local execution.
    database
        .execute(
            "UPDATE agent_threads SET execution_node_id = 'paired-node' WHERE id = ?1",
            [thread_id],
        )
        .unwrap();
    let refused = client
        .post(format!("{thread_url}/resume"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 503);
    assert_eq!(
        refused.json::<Value>().await.unwrap()["error"],
        "REMOTE_NODE_UNAVAILABLE"
    );

    let deleted = client
        .delete(thread_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);
    let queued: i64 = database
        .query_row(
            "SELECT COUNT(*) FROM thread_recovery WHERE thread_id = ?1",
            [thread_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(queued, 0);
}

#[tokio::test]
async fn thread_routes_through_the_binary() {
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
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    let (st, provs) = call(M::GET, "/api/providers".into(), owner.clone(), None).await;
    assert_eq!(st, 200, "{provs}");
    let list = provs["providers"]
        .as_array()
        .or(provs.as_array())
        .cloned()
        .unwrap_or_default();
    let pid = list
        .first()
        .and_then(|p| p["id"].as_str())
        .unwrap_or_else(|| panic!("no registered provider: {provs}"))
        .to_owned();
    let r = client.get(url("/api/threads")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    let (st, b) = call(M::GET, "/api/threads".into(), owner.clone(), None).await;
    assert!(
        st == 200 && b["threads"] == json!([]) && b["hasMore"] == false,
        "{b}"
    );

    // No provider is guessed for the user.
    let (st, b) = call(
        M::POST,
        "/api/threads".into(),
        owner.clone(),
        Some(json!({"title":"x"})),
    )
    .await;
    assert_eq!(st, 400, "{b}");
    // A thread cannot attach to someone else's session.
    let (_, s) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    let sid = s["id"].as_str().unwrap().to_owned();
    let (st, _) = call(
        M::POST,
        "/api/threads".into(),
        other.clone(),
        Some(json!({"sessionId":sid,"providerId":pid})),
    )
    .await;
    assert_eq!(st, 404);
    let (st, b) = call(
        M::POST,
        "/api/threads".into(),
        owner.clone(),
        Some(json!({"title":"T1","providerId":pid.as_str(),"sessionId":sid})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    let tid = b["id"].as_str().unwrap().to_owned();
    let (st, _) = call(
        M::POST,
        "/api/agent-control/halt".into(),
        owner.clone(),
        Some(json!({"reason":"maintenance"})),
    )
    .await;
    assert_eq!(st, 200);
    for (path, action) in [
        ("start", "start-thread"),
        ("send", "send-message"),
        ("steer", "steer-thread"),
    ] {
        let (st, response) = call(
            M::POST,
            format!("/api/threads/{tid}/{path}"),
            owner.clone(),
            Some(json!({"message":"continue"})),
        )
        .await;
        assert_eq!(st, 409, "{path}: {response}");
        assert_eq!(response["code"], "agent_halted");
        assert_eq!(response["action"], action);
        assert_eq!(response["reason"], "maintenance");
    }
    let (st, response) = call(
        M::POST,
        format!("/api/threads/{tid}/start"),
        other.clone(),
        Some(json!({"message":"continue"})),
    )
    .await;
    assert_eq!(st, 404, "{response}");
    let (st, _) = call(
        M::POST,
        "/api/agent-control/resume".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 200);
    assert!(
        b["status"] == "idle" && b["providerId"] == pid.as_str() && b["userId"] == s["userId"],
        "{b}"
    );

    // The body can arrive after the first halt check. Recheck before admitting work.
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let address = gateway.base.strip_prefix("http://").unwrap();
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let body = json!({"message":"continue"}).to_string();
        let headers = format!(
            "POST /api/threads/{tid}/send HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {owner}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(headers.as_bytes()).await.unwrap();
        let mut interim = [0; 25];
        tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut interim))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
        let (st, _) = call(
            M::POST,
            "/api/agent-control/halt".into(),
            owner.clone(),
            Some(json!({"reason":"body race"})),
        )
        .await;
        assert_eq!(st, 200);
        stream.write_all(body.as_bytes()).await.unwrap();
        let mut response = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        let response = String::from_utf8(response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("HTTP/1.1 409"), "{response}");
        let payload: Value = serde_json::from_str(body).unwrap();
        assert_eq!(payload["code"], "agent_halted");
        assert_eq!(payload["action"], "send-message");
        assert_eq!(payload["reason"], "body race");
        let (st, _) = call(
            M::POST,
            "/api/agent-control/resume".into(),
            owner.clone(),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, 200);
    }

    let (st, b) = call(M::GET, "/api/threads".into(), owner.clone(), None).await;
    assert!(
        st == 200 && b["threads"].as_array().unwrap().len() == 1,
        "{b}"
    );
    let (_, b) = call(M::GET, "/api/threads".into(), other.clone(), None).await;
    assert_eq!(b["threads"], json!([]));
    let (_, b) = call(
        M::GET,
        format!("/api/threads?sessionId={sid}"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(b["threads"], json!([]), "{b}");
    let (st, b) = call(M::GET, format!("/api/threads/{tid}"), owner.clone(), None).await;
    assert!(st == 200 && b["title"] == "T1", "{b}");
    let (st, b) = call(
        M::GET,
        format!("/api/threads/{tid}/runtime"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(
        (st, b),
        (
            200,
            json!({"running":false,"startedAt":null,"state":"idle"})
        )
    );
    let (st, b) = call(
        M::GET,
        format!("/api/threads/{tid}/activities"),
        owner.clone(),
        None,
    )
    .await;
    assert!(st == 200 && b["activities"] == json!([]), "{b}");

    // Patch, including the PR-state activity.
    let (st, b) = call(
        M::PATCH,
        format!("/api/threads/{tid}"),
        owner.clone(),
        Some(json!({"title":"T2","prState":"open"})),
    )
    .await;
    assert!(
        st == 200 && b["title"] == "T2" && b["prState"] == "open",
        "{b}"
    );
    let (_, b) = call(
        M::GET,
        format!("/api/threads/{tid}/activities"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(b["activities"][0]["kind"], "pr_state", "{b}");
    // Paired-node threads accept model selection changes and keep their node.
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE agent_threads SET execution_node_id = 'paired-node' WHERE id = ?1",
                [&tid],
            )
            .unwrap(),
            1
        );
    }
    let (st, b) = call(
        M::PATCH,
        format!("/api/threads/{tid}"),
        owner.clone(),
        Some(json!({"model":"gpt-5.2-codex"})),
    )
    .await;
    assert!(st == 200 && b["model"] == "gpt-5.2-codex", "{b}");
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let (model, node): (Option<String>, Option<String>) = db
            .query_row(
                "SELECT model, execution_node_id FROM agent_threads WHERE id = ?1",
                [&tid],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(model.as_deref(), Some("gpt-5.2-codex"));
        assert_eq!(node.as_deref(), Some("paired-node"));
        db.execute(
            "UPDATE agent_threads SET execution_node_id = NULL, model = NULL WHERE id = ?1",
            [&tid],
        )
        .unwrap();
    }
    let (st, _) = call(
        M::PATCH,
        format!("/api/threads/{tid}"),
        owner.clone(),
        Some(json!({"providerId":""})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = call(
        M::PATCH,
        format!("/api/threads/{tid}"),
        owner.clone(),
        Some(json!({"personaAgentId":"nope"})),
    )
    .await;
    assert_eq!(st, 400);

    // A supervision-required handoff cannot be upgraded to full access.
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute(
            "INSERT INTO team_rooms (id, user_id, root_agent_id, data)
             SELECT 'room-supervised', user_id, 'agent-supervised', '{}'
             FROM agent_threads WHERE id = ?1",
            [&tid],
        )
        .unwrap();
        let message = json!({
            "handoffAuthority": {
                "runtimeMode": "supervised",
                "allowedTools": ["read_file"],
                "consentSessionId": "origin-session",
            }
        })
        .to_string();
        db.execute(
            "INSERT INTO team_room_messages (id, room_id, client_key, data)
             VALUES ('msg-supervised', 'room-supervised', 'msg-supervised', ?1)",
            [&message],
        )
        .unwrap();
        db.execute(
            "INSERT INTO team_room_deliveries
             (id, room_id, message_id, agent_id, session_id, status)
             VALUES ('del-supervised', 'room-supervised', 'msg-supervised',
                     'agent-supervised', ?1, 'running')",
            [&tid],
        )
        .unwrap();
    }
    // TS PATCH ignores `runtimeMode` (no provider switch in this body), so
    // the supervised handoff stays supervised instead of being upgraded.
    let (st, b) = call(
        M::PATCH,
        format!("/api/threads/{tid}"),
        owner.clone(),
        Some(json!({"runtimeMode":"full-access"})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert!(b.get("runtimeMode").is_none(), "ThreadInfo omits runtimeMode: {b}");
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute("DELETE FROM team_room_deliveries WHERE id = 'del-supervised'", [])
            .unwrap();
        db.execute("DELETE FROM team_room_messages WHERE id = 'msg-supervised'", [])
            .unwrap();
        db.execute("DELETE FROM team_rooms WHERE id = 'room-supervised'", [])
            .unwrap();
    }
    // Everything is invisible to another user.
    for (m, p, body) in [
        (M::GET, format!("/api/threads/{tid}"), None),
        (
            M::PATCH,
            format!("/api/threads/{tid}"),
            Some(json!({"title":"hijack"})),
        ),
        (M::GET, format!("/api/threads/{tid}/runtime"), None),
        (M::GET, format!("/api/threads/{tid}/activities"), None),
        (M::POST, format!("/api/threads/{tid}/stop"), Some(json!({}))),
        (
            M::POST,
            format!("/api/threads/{tid}/interrupt"),
            Some(json!({})),
        ),
        (M::DELETE, format!("/api/threads/{tid}"), None),
    ] {
        let (st, b) = call(m.clone(), p.clone(), other.clone(), body).await;
        assert_eq!(st, 404, "{m} {p} {b}");
    }
    let (st, b) = call(
        M::POST,
        format!("/api/threads/{tid}/interrupt"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 409, "{b}");

    // Persona agents are per user.
    let (st, b) = call(
        M::PUT,
        "/api/persona-agents/pa1".into(),
        owner.clone(),
        Some(json!({
            "name": "Helper", "persona": "Help the owner", "avatar": "Nova", "providerId": pid.as_str(),
            "requiresApproval": false, "paused": false, "repositoryIds": [], "skillIds": [],
            "allowedTools": [], "schedule": { "kind": "adaptive", "rules": "" },
            "notificationChannels": [], "notificationEvents": []
        })),
    )
    .await;
    assert!(
        st == 200 && b["name"] == "Helper" && b["id"] == "pa1",
        "{b}"
    );
    let (_, b) = call(M::GET, "/api/persona-agents".into(), owner.clone(), None).await;
    assert_eq!(b["agents"].as_array().unwrap().len(), 1, "{b}");
    let (_, b) = call(M::GET, "/api/persona-agents".into(), other.clone(), None).await;
    assert_eq!(b["agents"], json!([]), "{b}");
    let (st, b) = call(
        M::POST,
        "/api/threads".into(),
        owner.clone(),
        Some(json!({"providerId":pid.as_str(),"personaAgentId":"pa1"})),
    )
    .await;
    assert!(st == 201 && b["personaAgentId"] == "pa1", "{b}");
    let (_, _) = call(
        M::DELETE,
        "/api/persona-agents/pa1".into(),
        other.clone(),
        None,
    )
    .await;
    let (_, b) = call(M::GET, "/api/persona-agents".into(), owner.clone(), None).await;
    assert_eq!(
        b["agents"].as_array().unwrap().len(),
        1,
        "other user must not delete: {b}"
    );
    let (st, _) = call(
        M::DELETE,
        "/api/persona-agents/pa1".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200);
    let (_, b) = call(M::GET, "/api/persona-agents".into(), owner.clone(), None).await;
    assert_eq!(b["agents"], json!([]), "{b}");

    // Delete.
    let (st, _) = call(
        M::DELETE,
        format!("/api/threads/{tid}"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 204);
    let (st, _) = call(M::GET, format!("/api/threads/{tid}"), owner.clone(), None).await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn stored_team_handoff_authority_fences_thread_settings_and_turn_admission() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let created = client
        .post(format!("{}/api/threads", gateway.base))
        .bearer_auth(token)
        .json(
            &json!({"title":"From team handoff", "providerId":"jait","runtimeMode":"full-access"}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let thread_id = created["id"].as_str().unwrap();
    let url = format!("{}/api/threads/{thread_id}", gateway.base);
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute_batch(
        r#"INSERT INTO team_rooms VALUES ('room', 'another-owner', 'agent', '{}');
         INSERT INTO team_room_messages VALUES ('message', 'room', 'key',
           '{"sender":{"kind":"agent","sourceSessionId":"source"}}');"#,
    )
    .unwrap();
    db.execute(
        "INSERT INTO team_room_deliveries VALUES ('delivery', 'room', 'message', 'agent', ?1, 'running', NULL)",
        [thread_id],
    )
    .unwrap();

    let full_access = || {
        client
            .patch(&url)
            .bearer_auth(token)
            .json(&json!({"runtimeMode":"full-access"}))
    };
    assert!(created.get("runtimeMode").is_none(), "ThreadInfo omits runtimeMode: {created}");
    let response = full_access()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(response.get("runtimeMode").is_none(), "ThreadInfo omits runtimeMode: {response}");
    let saved: String = db
        .query_row(
            "SELECT runtime_mode FROM agent_threads WHERE id=?1",
            [thread_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(saved, "supervised");
    db.execute(
        "UPDATE team_rooms SET user_id = (SELECT user_id FROM agent_threads WHERE id = ?1)",
        [thread_id],
    )
    .unwrap();
    assert_eq!(full_access().send().await.unwrap().status(), 200);

    db.execute("UPDATE team_room_deliveries SET status = 'completed'", [])
        .unwrap();
    assert_eq!(full_access().send().await.unwrap().status(), 200);
    db.execute(
        "INSERT INTO team_room_messages VALUES ('other-message', 'room', 'other-key', ?1)",
        [json!({"sender":{"kind":"agent"}, "handoffAuthority":{
            "runtimeMode":"supervised", "allowedTools":[], "consentSessionId":"source"
        }})
        .to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO team_room_deliveries VALUES ('other-delivery', 'room', 'other-message', 'agent', ?1, 'completed', NULL)",
        [thread_id],
    )
    .unwrap();
    assert_eq!(full_access().send().await.unwrap().status(), 200);
    db.execute(
        "UPDATE agent_threads SET provider_id = 'codex', execution_node_id = 'paired-node' WHERE id = ?1",
        [thread_id],
    )
    .unwrap();
    for action in ["start", "send", "steer"] {
        let response = client
            .post(format!("{url}/{action}"))
            .bearer_auth(token)
            .json(&json!({"message":"Continue the team handoff."}))
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body: Value = response.json().await.unwrap();
        // TS rejects a supervised legacy handoff with 403 before any
        // provider tool-limit or remote-node availability check.
        assert_eq!(status, 403, "{action}: {body}");
        assert_eq!(
            body["error"],
            "Start a new assignment to authorize this legacy chat handoff.",
            "{action}: {body}"
        );
    }
    let saved = client
        .patch(&url)
        .bearer_auth(token)
        .json(&json!({"title":"Renamed handoff"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(saved["title"], "Renamed handoff");
    assert_eq!(saved["providerSessionId"], Value::Null);
}

#[tokio::test]
async fn thread_creation_rechecks_halt_after_body_wait() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let providers: Value = client
        .get(url("/api/providers"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let provider = providers["providers"]
        .as_array()
        .or(providers.as_array())
        .and_then(|list| list.first())
        .and_then(|item| item["id"].as_str())
        .expect("test gateway must have a provider");
    let body = json!({"title":"race", "providerId":provider}).to_string();
    let address = gateway.base.strip_prefix("http://").unwrap();
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let headers = format!(
        "POST /api/threads HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {owner}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(headers.as_bytes()).await.unwrap();
    let mut interim = [0; 25];
    tokio::time::timeout(Duration::from_secs(10), stream.read_exact(&mut interim))
        .await
        .expect("server did not begin reading the body")
        .unwrap();
    assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");

    // The server polls the body only after the first halt check has passed.
    let halt = client
        .post(url("/api/agent-control/halt"))
        .bearer_auth(owner)
        .json(&json!({"reason":"race"}))
        .send()
        .await
        .unwrap();
    assert_eq!(halt.status(), 200);
    stream.write_all(body.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut response))
        .await
        .expect("server did not finish the thread request")
        .unwrap();
    let response = String::from_utf8(response).unwrap();
    let (head, payload) = response.split_once("\r\n\r\n").unwrap();
    assert!(head.starts_with("HTTP/1.1 409"), "{response}");
    let payload: Value = serde_json::from_str(payload).unwrap();
    assert_eq!(payload["code"], "agent_halted");
    assert_eq!(payload["action"], "create-thread");
    assert_eq!(payload["reason"], "race");
    let threads: Value = client
        .get(url("/api/threads"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(threads["threads"], json!([]));

    let resume = client
        .post(url("/api/agent-control/resume"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resume.status(), 200);
    let created = client
        .post(url("/api/threads"))
        .bearer_auth(owner)
        .header("Content-Type", "application/json")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
}

#[tokio::test]
async fn gateway_restart_claims_and_runs_the_saved_local_thread() {
    let script = r#"read initialize; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read session; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"recovery-fixture"}}'
read prompt
printf '%s\n' "$prompt" > "$HOME/recovery-prompt"
read keep"#;
    let mut gateway = Gateway::start_with_acp(Some(script));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let registered: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"JAIT_CHAT_PROVIDER":"acp"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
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
    let mut thread_ids = Vec::new();
    for title in ["Local", "Paired", "Exhausted"] {
        let thread: Value = client
            .post(format!("{}/api/threads", gateway.base))
            .bearer_auth(token)
            .json(&json!({"title":title,"providerId":"jait","sessionId":session["id"]}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        thread_ids.push(thread["id"].as_str().unwrap().to_owned());
    }
    let [local, paired, exhausted] = thread_ids.as_slice() else {
        unreachable!()
    };
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let db_path = gateway.directory.join("gateway.sqlite");
    {
        let db = rusqlite::Connection::open(&db_path).unwrap();
        db.execute(
            "UPDATE agent_threads SET status = 'running', provider_session_id = 'stale'",
            [],
        )
        .unwrap();
        db.execute(
            "UPDATE agent_threads SET execution_node_id = 'paired-node' WHERE id = ?1",
            [paired],
        )
        .unwrap();
        db.execute(
            "INSERT INTO thread_recovery (thread_id, attempts, pending) VALUES (?1, 3, 0)",
            [exhausted],
        )
        .unwrap();
    }
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, Some(script));
    let prompt_path = gateway.directory.join("recovery-prompt");
    let wait_for_prompt = async |timeout| {
        tokio::time::timeout(timeout, async {
            loop {
                if let Ok(prompt) = std::fs::read_to_string(&prompt_path)
                    && !prompt.is_empty()
                {
                    break prompt;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("gateway-local recovery should reach the configured provider")
    };
    let prompt = wait_for_prompt(Duration::from_secs(8)).await;
    assert!(prompt.contains("verify side effects before repeating actions"));
    let db = rusqlite::Connection::open(&db_path).unwrap();
    let recover = |id: &str| {
        db.query_row(
        "SELECT pending, attempts, stale_provider_session_id FROM thread_recovery WHERE thread_id = ?1",
        [id], |row| Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)),
    )
    };
    assert_eq!(recover(local).unwrap(), (false, 1, "stale".to_owned()));
    assert_eq!(recover(paired).unwrap(), (true, 0, "stale".to_owned()));
    let exhausted_url = format!("{}/api/threads/{exhausted}", gateway.base);
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            let thread: Value = client.get(&exhausted_url).bearer_auth(token)
                .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
            if thread["status"] == "error" {
                assert_eq!(thread["error"], "Automatic recovery stopped after repeated gateway failures. Resume this thread manually.");
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }).await.expect("recovery attempt limit should be exposed through the thread API");
    assert!(matches!(
        recover(exhausted),
        Err(rusqlite::Error::QueryReturnedNoRows)
    ));

    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    std::fs::remove_file(&prompt_path).unwrap();
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, Some(script));
    wait_for_prompt(Duration::from_secs(8)).await;
    assert_eq!(recover(local).unwrap(), (false, 2, "stale".to_owned()));

    client
        .post(format!("{}/api/threads/{local}/stop", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert!(matches!(
        recover(local),
        Err(rusqlite::Error::QueryReturnedNoRows)
    ));

    // Requeue the same key after the first sweep consumed it. Its key is at or
    // before that sweep's cursor, so only a later sweep can claim the new row.
    std::fs::remove_file(&prompt_path).unwrap();
    db.execute(
        "INSERT INTO thread_recovery (thread_id, attempts, pending, stale_provider_session_id) \
         VALUES (?1, 0, 1, 'stale')",
        [local],
    )
    .unwrap();
    let prompt = wait_for_prompt(Duration::from_secs(25)).await;
    assert!(prompt.contains("verify side effects before repeating actions"));
    assert_eq!(recover(local).unwrap(), (false, 1, "stale".to_owned()));
    assert_eq!(recover(paired).unwrap(), (true, 0, "stale".to_owned()));
}

#[tokio::test]
async fn gateway_restart_enforces_the_saved_native_thread_tool_budget() {
    use jait_gateway::services::{execution_guard::ExecutionCheckpoint, thread_activity};

    let history = "Read the local fixture after recovery.";
    let private_evidence = "saved-guard-evidence-marker";
    let block_reason = "Execution blocked: the same tool failure persisted after two retries.";
    let budget_stop = "Execution stopped at 120 tool calls. Review the checkpoint before resuming.";
    let read_call = "recovered-file-read";
    let read_args = json!({"path":"notes.txt"}).to_string();
    let (base, mut requests, model) = recorded_model_with_reply(json!({"choices":[{
        "delta":{"tool_calls":[{
            "index":0,"id":read_call,"type":"function",
            "function":{"name":"file_read","arguments":read_args}
        }]},
        "finish_reason":"tool_calls"
    }]}))
    .await;
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let owner: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(token)
        .json(&json!({
            "api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},
            "selected_model":"default-model"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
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
    let session_id = session["id"].as_str().unwrap();
    let thread: Value = client
        .post(format!("{}/api/threads", gateway.base))
        .bearer_auth(token)
        .json(&json!({
            "title":"Local guard recovery","providerId":"jait",
            "sessionId":session_id,"model":"saved-thread-model"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let thread_id = thread["id"].as_str().unwrap();
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();

    let db_path = gateway.directory.join("gateway.sqlite");
    let checkpoint = {
        let mut db = rusqlite::Connection::open(&db_path).unwrap();
        let tx = db.transaction().unwrap();
        let mut payload = serde_json::to_value(ExecutionCheckpoint {
            calls: 120,
            evidence: vec![private_evidence.into()],
            stop_reason: Some(block_reason.into()),
            ..Default::default()
        })
        .unwrap();
        payload["sessionId"] = json!(session_id);
        let activity = thread_activity::append_activity(
            &tx,
            thread_id,
            "execution.checkpoint",
            block_reason,
            Some(&payload),
        )
        .unwrap();
        tx.execute(
            "UPDATE agent_threads SET status='blocked', error=?2, execution_node_id='gateway'
             WHERE id=?1 AND session_id=?3",
            rusqlite::params![thread_id, block_reason, session_id],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO thread_recovery (thread_id, pending) VALUES (?1, 1)",
            [thread_id],
        )
        .unwrap();
        let event = json!({"version":1,"event":{"type":"user","content":history}});
        tx.execute(
            "INSERT INTO session_events (session_id, log_id, type, payload, created_at)
             VALUES (?1, 1, 'rust.chat.message', ?2, 0)",
            rusqlite::params![session_id, event.to_string()],
        )
        .unwrap();
        tx.commit().unwrap();
        activity
    };
    let checkpoint_id = checkpoint["id"].as_str().unwrap();
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);

    let request = tokio::time::timeout(Duration::from_secs(10), requests.recv())
        .await
        .expect("startup recovery should reach the saved native model")
        .unwrap();
    assert_eq!(request["model"], "saved-thread-model");
    assert!(
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| { tool["function"]["name"] == "file_read" })
    );
    let replay = request["messages"].to_string();
    assert!(replay.contains(history));
    assert!(replay.contains("The execution guard stopped the previous turn."));
    for private_value in [
        checkpoint_id,
        private_evidence,
        block_reason,
        "recoveryCheckpointId",
    ] {
        assert!(
            !replay.contains(private_value),
            "checkpoint detail entered model history"
        );
    }

    let thread_url = format!("{}/api/threads/{thread_id}", gateway.base);
    let finished = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let thread: Value = client
                .get(&thread_url)
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if !matches!(thread["status"].as_str(), Some("blocked" | "running")) {
                break thread;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the recovered thread should finish at the saved tool limit");
    assert_eq!(finished["status"], "error");
    assert_eq!(finished["error"], budget_stop);
    assert!(
        requests.try_recv().is_err(),
        "the stopped turn asked the model to continue"
    );

    let db = rusqlite::Connection::open(&db_path).unwrap();
    let (admitted_checkpoint, read_started, pending): (String, bool, bool) = db
        .query_row(
            "SELECT
               (SELECT json_extract(payload,'$.recoveryCheckpointId') FROM agent_thread_activities
                 WHERE thread_id=?1 AND kind='message' ORDER BY rowid DESC LIMIT 1),
               EXISTS(SELECT 1 FROM agent_thread_activities WHERE thread_id=?1 AND kind='tool.start'
                       AND json_extract(payload,'$.callId')=?2),
               EXISTS(SELECT 1 FROM thread_recovery WHERE thread_id=?1)",
            rusqlite::params![thread_id, read_call],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(admitted_checkpoint, checkpoint_id);
    assert!(!read_started, "the guarded file read reached dispatch");
    assert!(
        !pending,
        "the exhausted tool budget queued another recovery"
    );
    let result: String = db
        .query_row(
            "SELECT json_extract(payload,'$.event.result') FROM session_events
              WHERE session_id=?1 AND type='rust.chat.message'
                AND json_extract(payload,'$.event.tool_call_id')=?2",
            rusqlite::params![session_id, read_call],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&result).unwrap(),
        json!({"ok":false,"message":budget_stop})
    );
    model.abort();
}

#[tokio::test]
async fn halt_interrupts_running_acp_thread_through_binary() {
    let script = r#"read a; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read b; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'
read c
printf "started\n" >> "$HOME/provider-started"
read keep"#;
    let gateway = Gateway::start_with_acp(Some(script));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let registered: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    assert_eq!(
        client
            .patch(url("/api/auth/settings"))
            .bearer_auth(token)
            .json(&json!({"api_keys":{"JAIT_CHAT_PROVIDER":"acp"}}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let session: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let response = client
        .post(url("/api/threads"))
        .bearer_auth(token)
        .json(&json!({"title":"halt test","providerId":"jait","sessionId":session["id"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let thread: Value = response.json().await.unwrap();
    let id = thread["id"].as_str().unwrap();
    let start = client
        .post(url(&format!("/api/threads/{id}/start")))
        .bearer_auth(token)
        .json(&json!({"message":"start"}))
        .send()
        .await
        .unwrap();
    assert_eq!(start.status(), 200, "{}", start.text().await.unwrap());
    tokio::time::timeout(Duration::from_secs(10), async {
        while !gateway.directory.join("provider-started").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("ACP provider did not start");
    let halted = client
        .post(url("/api/agent-control/halt"))
        .bearer_auth(token)
        .json(&json!({"reason":"test"}))
        .send()
        .await
        .unwrap();
    assert_eq!(halted.status(), 200);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let thread: Value = client
                .get(url(&format!("/api/threads/{id}")))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if thread["status"] == "interrupted" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("halt did not interrupt the running ACP thread");
    let rejected = client
        .post(url(&format!("/api/threads/{id}/resume")))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 409);
    let body: Value = rejected.json().await.unwrap();
    assert_eq!(body["code"], "agent_halted");

    let resumed = client
        .post(url("/api/agent-control/resume"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(resumed.status(), 200);
    let restarted = client
        .post(url(&format!("/api/threads/{id}/resume")))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        restarted.status(),
        200,
        "{}",
        restarted.text().await.unwrap()
    );
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let starts = std::fs::read_to_string(gateway.directory.join("provider-started"))
                .unwrap_or_default();
            if starts.lines().count() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("resumed thread did not start a new ACP turn");
}

#[tokio::test]
async fn thread_transcript_pages_and_owner_tool_details_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = format!("{}/api/auth/register", gateway.base);
        async move {
            let mut body = json!({"username":name, "password":"transcript-password-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            client
                .post(target)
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
    let owner = register("transcript-owner", None).await;
    let invitation = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("transcript-other", Some(invitation["invitation"].clone())).await;
    let thread = client
        .post(format!("{}/api/threads", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"title":"Transcript", "providerId":"jait"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let thread_id = thread["id"].as_str().unwrap();
    let full_output = "α".repeat(12_000);
    let inline_output = "frame".repeat(1_000);
    {
        let mut database =
            rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let tx = database.transaction().unwrap();
        let insert = |id: &str, kind: &str, summary: &str, payload: Value| {
            tx.execute(
                "INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '2026-01-02T03:04:05.000Z')",
                rusqlite::params![id, thread_id, kind, summary, payload.to_string()],
            ).unwrap();
        };
        for index in 0..65 {
            let role = if index == 10 { "user" } else { "assistant" };
            insert(
                &format!("row-{index:02}"),
                "message",
                "Line",
                json!({"role":role}),
            );
        }
        insert(
            "terminal-result",
            "tool.result",
            &full_output,
            json!({
                "tool":"functions.mcp__jait_core__terminal_run",
                "output":full_output,
                "data":{"executionId":"saved-receipt", "stdout":full_output, "body":full_output},
            }),
        );
        insert(
            "inline-result",
            "tool.error",
            "Image output",
            json!({
                "tool":"file.read", "output":inline_output, "args":{"path":"snapshot.webp"},
            }),
        );
        insert("todo-row", "todo", "Checklist", json!({"items":[]}));
        insert(
            "checkpoint-row",
            "execution.checkpoint",
            "Recovery",
            json!({"private":true}),
        );
        tx.commit().unwrap();
    }

    let activities = format!("{}/api/threads/{thread_id}/activities", gateway.base);
    let transcript = format!("{activities}?view=transcript");
    let page = client
        .get(&transcript)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(page.headers()["cache-control"], "private, no-store");
    let page: Value = page.json().await.unwrap();
    let rows = page["activities"].as_array().unwrap();
    assert_eq!(page["latestTodo"]["id"], "todo-row");
    assert_eq!(rows.len(), 57);
    assert_eq!(rows[0]["id"], "row-10");
    let preview = &rows[55];
    assert_eq!(preview["id"], "terminal-result");
    assert_eq!(preview["detailsDeferred"], true);
    assert!(preview["summary"].as_str().unwrap().len() <= 1_024);
    assert!(preview["payload"]["output"].as_str().unwrap().len() <= 2_048);
    assert_eq!(preview["payload"]["data"]["executionId"], "saved-receipt");
    assert!(preview["payload"]["data"].get("body").is_none());
    assert_eq!(rows[56]["payload"]["output"], inline_output);
    assert!(rows[56].get("detailsDeferred").is_none());

    let cursor = page["olderCursor"].as_str().unwrap();
    let older: Value = client
        .get(format!("{transcript}&before={cursor}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(older["activities"].as_array().unwrap().len(), 10);
    assert_eq!(older["activities"][0]["id"], "row-00");
    assert_eq!(older["activities"][9]["id"], "row-09");
    assert!(older["olderCursor"].is_null());
    assert!(older.get("latestTodo").is_none());

    let detail_url = format!("{activities}/terminal-result/tool-details");
    let detail = client
        .get(&detail_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(detail.headers()["cache-control"], "private, no-store");
    let detail: Value = detail.json().await.unwrap();
    assert_eq!(detail["activity"]["payload"]["output"], full_output);
    assert_eq!(detail["activity"]["payload"]["data"]["body"], full_output);
    assert!(detail["activity"].get("detailsDeferred").is_none());

    let old_view: Value = client
        .get(format!("{activities}?limit=3"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(old_view["activities"][0]["id"], "checkpoint-row");
    assert_eq!(
        old_view["activities"][2]["payload"]["output"],
        inline_output
    );
    assert!(old_view.get("olderCursor").is_none());

    let invalid_cursor = format!("{transcript}&before=invalid%21");
    for (url, token, status) in [
        (detail_url, &other, 404),
        (format!("{activities}/row-10/tool-details"), &owner, 404),
        (invalid_cursor.clone(), &other, 404),
        (invalid_cursor, &owner, 400),
    ] {
        let response = client.get(url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), status);
    }

    let context_payload = json!({"provider":"fixture", "rounds":[{"response":"private trace"}]});
    rusqlite::Connection::open(gateway.directory.join("gateway.sqlite"))
        .unwrap()
        .execute(
            "INSERT INTO agent_thread_activities (id, thread_id, kind, summary, payload, created_at)
             VALUES ('trace', ?1, 'context_flow', 'Model context', ?2, '2026-01-03T03:04:05.000Z')",
            rusqlite::params![thread_id, context_payload.to_string()],
        )
        .unwrap();
    for (url, deferred) in [
        (transcript.clone(), false),
        (format!("{transcript}&context=deferred"), true),
    ] {
        let page: Value = client
            .get(url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let trace = page["activities"].as_array().unwrap().last().unwrap();
        assert_eq!(trace["id"], "trace");
        if deferred {
            assert_eq!(trace["detailsDeferred"], true);
            assert!(trace.get("payload").is_none());
        } else {
            assert!(trace.get("detailsDeferred").is_none());
            assert_eq!(trace["payload"], context_payload);
        }
    }

    let context_url = format!("{activities}/trace/context-flow");
    let detail = client
        .get(&context_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(detail.headers()["cache-control"], "private, no-store");
    let detail: Value = detail.json().await.unwrap();
    assert_eq!(detail["activity"]["payload"], context_payload);
    assert!(detail["activity"].get("detailsDeferred").is_none());
    assert_eq!(client.get(&context_url).send().await.unwrap().status(), 401);
    for (url, token, message) in [
        (context_url, &other, "Thread not found"),
        (
            format!("{activities}/row-10/context-flow"),
            &owner,
            "Context flow not found",
        ),
    ] {
        let response = client.get(url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), 404);
        assert_eq!(response.json::<Value>().await.unwrap()["error"], message);
    }
}

#[tokio::test]
async fn team_room_delivery_waits_for_resume_and_runs_once_in_its_own_worktree() {
    // The operator adapter only speaks to this fixture, with no external provider or credentials.
    let gateway = Gateway::start_with_acp(Some(
        r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"team-fixture"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' "$line" >> "$HOME/team-prompts"
      pwd > "$HOME/team-worktree"
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"team-fixture","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"The fixture checked the project."}}}}'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *) if [ -n "$id" ]; then printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"; fi ;;
  esac
done"#,
    ));
    let root = gateway.directory.join("demo");
    std::fs::create_dir(&root).unwrap();
    for args in [
        vec!["init", "-q", "--initial-branch=main"],
        vec!["commit", "--allow-empty", "-qm", "fixture"],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "user.name=Test",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgSign=false"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let owner: Value = client
        .post(url("auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(token).json(&body);
    client
        .patch(url("auth/settings"))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"JAIT_CHAT_PROVIDER":"acp"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client.put(url("persona-agents/worker")).bearer_auth(token).json(&json!({
        "name":"Keeper","persona":"Review the assigned project","avatar":"Nova","providerId":"jait",
        "paused":false,"requiresApproval":false,"skillIds":[],"repositoryIds":[],"allowedTools":[],
        "schedule":{"kind":"adaptive","rules":""},"notificationChannels":[],"notificationEvents":[]
    })).send().await.unwrap().error_for_status().unwrap();
    let project: Value = post(
        "projects",
        json!({"title":"Delivery test","rootPath":root,"nodeId":"gateway"}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let session: Value = post(
        "sessions",
        json!({"projectId":project["id"],"projectPath":root}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let room: Value = post(
        "team-rooms",
        json!({"agentId":"worker","sourceSessionId":session["id"]}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let endpoint = format!("team-rooms/{}", room["room"]["id"].as_str().unwrap());
    let room_state = || async {
        client
            .get(url(&endpoint))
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
    post("agent-control/halt", json!({"reason":"test"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let attachment = json!({"name":"review.txt","mimeType":"text/plain","data":"VGVhbSBhdHRhY2htZW50IGZpeHR1cmU="});
    let request = json!({"content":"Review the project fixture.","kind":"assignment","recipientIds":["worker"],"clientKey":"only-once","attachments":[attachment]});
    let send = || post(&format!("{endpoint}/messages"), request.clone()).send();
    // Fail the last write, after the room message and thread were inserted.
    // The failed request must be retryable with the original client key.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_delivery BEFORE INSERT ON team_room_deliveries BEGIN SELECT RAISE(FAIL,'fixture'); END;").unwrap();
    assert_eq!(send().await.unwrap().status(), 500);
    for table in [
        "team_room_messages",
        "agent_threads",
        "team_room_deliveries",
    ] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "{table}"
        );
    }
    db.execute_batch("DROP TRIGGER reject_delivery").unwrap();
    drop(db);
    for _ in 0..2 {
        send().await.unwrap().error_for_status().unwrap();
    }
    let pending = room_state().await;
    assert_eq!(pending["deliveries"].as_array().unwrap().len(), 1);
    assert_eq!(pending["deliveries"][0]["status"], "queued");
    let prompts = gateway.directory.join("team-prompts");
    assert!(!prompts.exists());
    assert_eq!(
        std::fs::read_dir(root.join(".git/refs/heads"))
            .unwrap()
            .count(),
        1
    );
    post("agent-control/resume", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let done = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let data = room_state().await;
            if !matches!(
                data["deliveries"][0]["status"].as_str(),
                Some("queued" | "running")
            ) {
                break data;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("resumed delivery should settle");
    assert_eq!(done["deliveries"][0]["status"], "completed", "{done}");
    let thread = &done["deliveries"][0]["threadId"];
    let messages = done["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["kind"], "result");
    assert_eq!(messages[1]["parentMessageId"], messages[0]["id"]);
    assert_eq!(&messages[1]["sender"]["sourceSessionId"], thread);
    assert_eq!(messages[1]["content"], "The fixture checked the project.");
    let prompt = std::fs::read_to_string(prompts).unwrap();
    assert_eq!(prompt.lines().count(), 1);
    assert!(prompt.contains("Review the project fixture.") && prompt.contains("Keeper"));
    assert!(prompt.contains("Review the assigned project"));
    assert!(prompt.contains("Team attachment fixture"));
    assert_eq!(messages[0]["attachments"], json!([attachment]));
    let cwd = std::fs::read_to_string(gateway.directory.join("team-worktree")).unwrap();
    let cwd = Path::new(cwd.trim_end());
    assert_ne!(cwd, root);
    assert_eq!(cwd.parent(), Some(gateway.directory.as_path()));
    assert!(cwd.join(".git").is_file());
}

async fn team_tools_fixture(gateway: &Gateway, tools: Value) -> (reqwest::Client, String, Value) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let owner: Value = client
        .post(url("auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(token).json(&body);
    let get = |path: &str| client.get(url(path)).bearer_auth(token);
    let registry: Value = get("tools")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        registry["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["name"] == "team.chat")
    );
    client.put(url("persona-agents/worker")).bearer_auth(token).json(&json!({
        "name":"Keeper","persona":"Review the assigned project","avatar":"Nova","providerId":"jait",
        "paused":false,"requiresApproval":false,"skillIds":[],"repositoryIds":[],"allowedTools":tools,
        "schedule":{"kind":"adaptive","rules":""},"notificationChannels":[],"notificationEvents":[]
    })).send().await.unwrap().error_for_status().unwrap();
    let project: Value = post(
        "projects",
        json!({"title":"Tool test","rootPath":gateway.directory,"nodeId":"gateway"}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let session: Value = post(
        "sessions",
        json!({"projectId":project["id"],"projectPath":gateway.directory}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    (client, token.to_owned(), session)
}

#[tokio::test]
async fn team_chat_tool_requires_consent_and_records_only_private_authority() {
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let token = token.as_str();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(token).json(&body);
    let get = |path: &str| client.get(url(path)).bearer_auth(token);
    let room: Value = post(
        "team-rooms",
        json!({"agentId":"worker","sourceSessionId":session["id"]}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let room_id = room["room"]["id"].as_str().unwrap();
    let endpoint = format!("team-rooms/{room_id}");
    for decision in ["reject", "approve"] {
        let pending=post("tools/execute",json!({"tool":"team.chat","sessionId":session["id"],"input":{
            "action":"send","roomId":room_id,"content":"Private fixture note.","recipientIds":[],"clientKey":"note-1"
        }})).send();
        let answer = async {
            let request = tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    let value: Value = get("consent/pending")
                        .send()
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    let requests = value["requests"].as_array().unwrap();
                    if !requests.is_empty() {
                        assert_eq!(requests.len(), 1);
                        break requests[0].clone();
                    }
                    tokio::time::sleep(Duration::from_millis(40)).await;
                }
            })
            .await
            .expect("expected an approval request for the team tool");
            assert_eq!(request["toolName"], "team.chat");
            assert_eq!(request["sessionId"], session["id"]);
            let before: Value = get(&endpoint)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(before["messages"], json!([]));
            post(
                &format!("consent/{}/{decision}", request["id"].as_str().unwrap()),
                json!({}),
            )
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        };
        let (response, ()) = tokio::join!(pending, answer);
        let result: Value = response
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result["ok"], decision == "approve", "{result}");
        if decision == "approve" {
            assert_eq!(
                result["data"]["message"]["sender"]["sourceSessionId"],
                session["id"]
            );
            assert_eq!(
                result["data"]["destinationLinks"][0]["href"],
                format!("/?panel=team-chats&teamRoom={room_id}")
            );
            assert_eq!(result["data"]["deliveries"], json!([]));
            assert!(!result.to_string().contains("handoffAuthority"));
        }
    }
    let room: Value = get(&endpoint)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(room["messages"].as_array().unwrap().len(), 1);
    assert_eq!(room["messages"][0]["content"], "Private fixture note.");
    assert!(!room.to_string().contains("handoffAuthority"));
    let db = rusqlite::Connection::open_with_flags(
        gateway.directory.join("gateway.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let stored: String = db
        .query_row(
            "SELECT data FROM team_room_messages WHERE room_id=?1",
            [room_id],
            |row| row.get(0),
        )
        .unwrap();
    let stored: Value = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        stored["handoffAuthority"]["consentSessionId"],
        session["id"]
    );
    assert_eq!(stored["handoffAuthority"]["runtimeMode"], "supervised");
}

fn is_notification_request(body: &Value) -> bool {
    body["stream"] == false
        && body["messages"][0]["role"] == "system"
        && body["messages"][0]["content"]
            == jait_gateway::services::chat_notification::CHAT_NOTIFICATION_DETAIL_PROMPT
}

async fn recorded_model() -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
    tokio::task::JoinHandle<()>,
) {
    let delta = json!({"choices":[{"delta":{"content":"Direct answer"},"finish_reason":"stop"}]});
    recorded_model_with_reply(delta).await
}

async fn recorded_model_with_reply(
    delta: Value,
) -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
    tokio::task::JoinHandle<()>,
) {
    let stream = format!("data: {delta}\n\ndata: [DONE]\n\n");
    let (captured, requests) = tokio::sync::mpsc::unbounded_channel();
    let endpoint = axum::Router::new().route("/v1/chat/completions",axum::routing::post(move |axum::Json(body):axum::Json<Value>| {
        let captured=captured.clone();
        let stream = stream.clone();
        async move {
            // A completed chat also requests a non-streaming phone summary.
            // Answer it independently so a duplicate chat turn still fails the test.
            if is_notification_request(&body) {
                assert!(body.get("tools").is_none());
                return ([("content-type","application/json")],json!({"choices":[{"message":{"role":"assistant","content":"Task completed."}}]}).to_string());
            }
            let _=captured.send(body);
            ([("content-type","text/event-stream")],stream)
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    (base, requests, model)
}

#[tokio::test]
async fn offline_node_history_import_preserves_old_rows_and_continues_the_chat() {
    let (base, mut requests, model) = recorded_model().await;
    let mut gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let path = gateway.directory.join("gateway.sqlite");
    let history = |mode: &str| {
        Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &gateway.directory)
            .env("JAIT_RUST_DB", &path)
            .arg(mode)
            .output()
            .unwrap()
    };
    // A runtime currently owns this database. Both operations must refuse.
    for mode in ["--check-node-history", "--import-node-history"] {
        assert!(!history(mode).status.success());
    }
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute(
            "INSERT INTO messages(id,session_id,role,content,created_at)
            VALUES('old-human',?1,'user','First request','2024-01-01T00:00:00Z'),
            ('old-card',?1,'assistant','Previous answer','2024-01-01T00:00:01Z'),
            ('old-notice',?1,'system','Display only notice','2024-01-01T00:00:02Z')",
            [id],
        )
        .unwrap();
        db.execute("UPDATE messages SET tool_calls=? WHERE id='old-card'",
            [json!([{"tool":"file.read","callId":"prior-call","args":{"path":"missing.txt"},"ok":true,"output":"historical tool response"}]).to_string()]).unwrap();
    }
    let report = |mode: &str| {
        let result = history(mode);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8(result.stdout).unwrap();
        assert!(!stdout.contains("First request"));
        serde_json::from_str::<Value>(&stdout).unwrap()
    };
    let check = report("--check-node-history");
    assert_eq!(check["messages"], 3);
    assert_eq!(check["applied"], false);
    assert_eq!(report("--import-node-history")["sessions"], 1);
    assert_eq!(report("--import-node-history")["alreadyNative"], 1);
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);
    let response = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"sessionId":id,"content":"Continue this chat."}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(response.contains("Direct answer"), "{response}");
    let captured = tokio::time::timeout(Duration::from_secs(5), requests.recv())
        .await
        .unwrap()
        .unwrap();
    let sent = captured["messages"].to_string();
    for text in [
        "First request",
        "Previous answer",
        "historical tool response",
        "Continue this chat.",
    ] {
        assert!(sent.contains(text), "missing {text}");
    }
    assert!(!sent.contains("Display only notice"));
    assert!(requests.try_recv().is_err());
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE session_id=?1 AND id IN ('old-human','old-card','old-notice')",[id],|r|r.get::<_,i64>(0)).unwrap(),3);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM messages WHERE session_id=?1 AND content='Direct answer'",
            [id],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    model.abort();
}

#[tokio::test]
async fn auto_provider_uses_only_owner_models_and_rejects_an_invented_choice() {
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let chat = |content: &str| {
        client.post(format!("{}/api/chat",gateway.base)).bearer_auth(&token)
        .json(&json!({"sessionId":session["id"],"content":content,"provider":"auto","mode":"ask","model":"ignore-stale-choice"}))
    };
    let refused = chat("No decision configuration").send().await.unwrap();
    assert_eq!(refused.status(), 400);
    let error = refused.json::<Value>().await.unwrap();
    assert_eq!(error["error"], "AUTO_SELECTION_FAILED");
    assert!(error["details"].as_str().unwrap().contains("System One"));
    let (capture, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let decisions = capture.clone();
    let app=Router::new()
        .route("/v1/models",get(||async{
            Json(json!({"data":(0..33).map(|id|json!({"id":format!("fixture-{id:02}"),"object":"model"})).collect::<Vec<_>>()}))
        }))
        .route("/decision/chat/completions",post(move |Json(body):Json<Value>|{
            let decisions=decisions.clone();
            async move {
                let prompt=body["messages"][1]["content"].as_str().unwrap();
                let choice=if prompt.starts_with("Out of range") {"injected-provider"}
                    else if prompt.contains("m31 = ") {"m0"} else {"m1"};
                let _=decisions.send(body);
                Json(json!({"choices":[{"message":{"content":{"answers":{"route":{"type":"choice","choice":choice}}}}}]}))
            }
        }))
        .route("/v1/chat/completions",post(move |Json(body):Json<Value>|{
            let capture=capture.clone();
            async move {
                if body["stream"]==false {
                    return ([("content-type","application/json")],json!({"choices":[{"message":{"content":"Answered."}}]}).to_string());
                }
                let _=capture.send(body);
                let frame=json!({"choices":[{"delta":{"content":"Routed answer"},"finish_reason":"stop"}]});
                ([("content-type","text/event-stream")],format!("data: {frame}\n\ndata: [DONE]\n\n"))
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let backends = json!([{"id":"local","name":"Fixture","type":"openai","baseUrl":format!("{base}/v1"),"apiKey":"private-test-token"}]);
    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"JAIT_BACKEND_INSTANCES":backends.to_string(),"SYSTEM_ONE_MODEL":"decision-fixture","SYSTEM_ONE_BASE_URL":format!("{base}/decision")}}))
        .send().await.unwrap().error_for_status().unwrap();
    let response = chat("Choose for this task").send().await.unwrap();
    let status = response.status();
    let answer = response.text().await.unwrap();
    assert_eq!(status, 200, "{answer}");
    assert!(answer.contains("Routed answer"), "{answer}");
    // TS parity (`auto-provider.ts` selectCandidate): one decision call over
    // the 16-entry shortlist, falling back to the best-ranked candidate when
    // the decision fails validation. The fixture answers m1 for any prompt
    // without an out-of-range marker, so the winner is the second-ranked
    // candidate (fixture-01 in catalog order).
    let decision = requests.try_recv().unwrap();
    assert_eq!(decision["model"], "decision-fixture");
    let text = decision["messages"][1]["content"].as_str().unwrap();
    assert!(text.starts_with("Choose for this task"));
    assert!(!text.contains("private-test-token") && !text.contains("ignore-stale-choice"));
    assert!(text.contains("m15 = ") && !text.contains("m16 = "));
    let winner = requests.try_recv().unwrap();
    assert_eq!(winner["model"], "fixture-01");
    assert!(requests.try_recv().is_err());
    // An invented choice fails validation; routing falls back to the
    // best-ranked candidate instead of failing the turn (TS `.catch` in
    // selectCandidate).
    let invented = chat("Out of range").send().await.unwrap();
    assert_eq!(invented.status(), 200);
    assert!(invented.text().await.unwrap().contains("Routed answer"));
    assert_eq!(requests.try_recv().unwrap()["model"], "decision-fixture");
    assert_eq!(requests.try_recv().unwrap()["model"], "fixture-00");
    assert!(requests.try_recv().is_err());
    server.abort();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn persona_read_uses_project_and_returns_only_requested_lines() {
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!(["read"])).await;
    std::fs::write(
        gateway.directory.join("notes.txt"),
        "not-selected\nproject-read-marker\nlast-line",
    )
    .unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let endpoint = axum::Router::new().route("/v1/chat/completions", axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
        let tx = tx.clone();
        async move {
            if body["stream"] == false {
                return ([("content-type", "application/json")],json!({"choices":[{"message":{"content":"Done"}}]}).to_string());
            }
            let event = if body["messages"].as_array().unwrap().iter().any(|m| m["role"]=="tool") {
                json!({"choices":[{"delta":{"content":"Read complete"},"finish_reason":"stop"}]})
            } else {
                let args = json!({"path":"notes.txt", "startLine":2, "endLine":2});
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"read1","type":"function","function":{"name":"read","arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]})
            };
            tx.send(body).unwrap();
            ([("content-type","text/event-stream")],format!("data: {event}\n\ndata: [DONE]\n\n"))
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let stream = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(&token)
        .json(
            &json!({"sessionId":session["id"],"content":"Read line two","personaAgentId":"worker"}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(stream.contains("Read complete"), "{stream}");
    let request = rx.try_recv().unwrap();
    assert_eq!(request["tools"].as_array().unwrap().len(), 1);
    assert_eq!(request["tools"][0]["function"]["name"], "read");
    let result = rx.try_recv().unwrap()["messages"].to_string();
    assert!(result.contains("project-read-marker"), "{result}");
    assert!(!result.contains("not-selected") && !result.contains("last-line"));
    server.abort();
}

#[tokio::test]
async fn selected_chat_persona_is_owned_scoped_inherited_and_detachable() {
    let (base, mut requests, model) = recorded_model().await;
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!(["file.read"])).await;
    let id = session["id"].as_str().unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    client.patch(url("auth/settings")).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let chat = |payload: Value| client.post(url("chat")).bearer_auth(&token).json(&payload);
    for (value, status, error) in [
        (json!(" "), 400, "VALIDATION_ERROR"),
        (json!(true), 400, "VALIDATION_ERROR"),
        (json!("missing"), 404, "NOT_FOUND"),
    ] {
        let response = chat(json!({"sessionId":id,"content":"Start","personaAgentId":value}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.json::<Value>().await.unwrap()["error"], error);
    }
    assert!(requests.try_recv().is_err());
    let set_paused = |paused: bool| {
        assert_eq!(db.execute("UPDATE persona_agents SET data=json_set(data,'$.paused',json(?1)) WHERE id='worker'",[paused.to_string()]).unwrap(),1);
    };
    set_paused(true);
    let response = chat(json!({"sessionId":id,"content":"Start","personaAgentId":"worker"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 409);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "AGENT_PAUSED"
    );
    assert!(requests.try_recv().is_err());
    set_paused(false);
    for (index,body) in [
        json!({"sessionId":id,"content":"First","personaAgentId":" worker ","provider":"unknown-provider","model":"unselected"}),
        json!({"sessionId":id,"content":"Second"}),
        json!({"sessionId":id,"content":"Third","personaAgentId":null}),
        json!({"sessionId":id,"content":"Fourth"}),
    ].into_iter().enumerate() {
        let response=chat(body).send().await.unwrap();
        let status=response.status();
        let stream=response.text().await.unwrap();
        assert_eq!(status,200,"{stream}");
        assert!(stream.contains("Direct answer"),"{stream}");
        assert!(!stream.contains("Review the assigned project"));
        let sent=tokio::time::timeout(Duration::from_secs(5),requests.recv()).await.unwrap().unwrap();
        assert_eq!(sent["model"],"fixture-model");
        let system=sent["messages"][0]["content"].as_str().unwrap();
        assert_eq!(system.contains("You are Keeper. Review the assigned project"),index<2);
        if index<2 {
            let names=sent["tools"].as_array().unwrap().iter().map(|tool|tool["function"]["name"].as_str().unwrap()).collect::<Vec<_>>();
            assert_eq!(names,["file_read"]);
        }
        let binding:Option<String>=db.query_row("SELECT json_extract(metadata,'$.chatPersonaAgentId') FROM sessions WHERE id=?1",[id],|row| row.get(0)).unwrap();
        assert_eq!(binding.as_deref(),(index<2).then_some("worker"));
    }
    let identities=db.prepare("SELECT json_extract(persona,'$.id') FROM messages WHERE session_id=?1 AND role='assistant' ORDER BY created_at,id").unwrap()
        .query_map([id],|row|row.get::<_,Option<String>>(0)).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
    assert_eq!(
        identities,
        vec![Some("worker".into()), Some("worker".into()), None, None]
    );
    let history = client
        .get(url(&format!("sessions/{id}/messages")))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(history.contains("Keeper"));
    assert!(!history.contains("Review the assigned project"));
    assert!(!history.contains("allowedTools"));
    assert!(!history.contains("handoffAuthority"));
    assert!(requests.try_recv().is_err());
    model.abort();
}

#[tokio::test]
async fn agent_outgoing_approval_tracks_the_stored_agent_and_never_batches() {
    let gateway = Gateway::start();
    let (client, token, _) = team_tools_fixture(&gateway, json!([])).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(&token).json(&body);
    let target = post("persona-agents/worker/chat", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session = target["sessionId"].as_str().unwrap();
    // A literal argument exercises the publication classifier without any
    // remote command, even if a future regression bypasses consent.
    let command = "printf '%s' 'git push fixture'";
    let pending = post(
        "tools/execute",
        json!({"sessionId":session,"tool":"terminal.run","input":{"command":command}}),
    )
    .send();
    let reject = async {
        let prompt = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let queue = client
                    .get(url("consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(first) = queue["requests"].get(0) {
                    break first.clone();
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .expect("agent publications require individual review");
        assert_eq!(prompt["sessionId"], session);
        assert_eq!(prompt["toolName"], "terminal.run");
        assert_eq!(prompt["individualApproval"], true, "{prompt}");
        assert_eq!(prompt["risk"], "high");
        assert_eq!(prompt["preview"]["command"], command);
        assert_eq!(prompt["canApproveForever"], true);
        let id = prompt["id"].as_str().unwrap();
        let batch = post(&format!("consent/{id}/approve-all"), json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(batch.status(), 409);
        assert_eq!(
            batch.json::<Value>().await.unwrap()["error"],
            "INDIVIDUAL_APPROVAL_REQUIRED"
        );
        let remaining = client
            .get(url("consent/pending"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(remaining["requests"][0]["id"], id);
        post(
            &format!("consent/{}/reject", prompt["id"].as_str().unwrap()),
            json!({}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    };
    let (response, ()) = tokio::join!(pending, reject);
    let result = response
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["data"]["consentRejected"], true, "{result}");
}

#[tokio::test]
async fn mcp_uses_interactive_services_and_rechecks_personal_chat_location() {
    let gateway = Gateway::start();
    let (client, token, project_chat) = team_tools_fixture(&gateway, json!([])).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(&token).json(&body);
    let call = |chat: &Value, name: &str, args: Value| {
        client.post(format!("{}/mcp",gateway.base)).bearer_auth(&token)
            .header("x-jait-session-id", chat["id"].as_str().unwrap())
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}))
    };
    let result = |rpc: Value| {
        assert_eq!(rpc["result"]["isError"], false, "{rpc}");
        serde_json::from_str::<Value>(rpc["result"]["content"][0]["text"].as_str().unwrap())
            .unwrap()
    };
    #[cfg(unix)]
    {
        let rpc = call(&project_chat, "browser_workflow_list", json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let rows = result(rpc);
        assert_eq!(rows["message"], "Saved browser workflows", "{rows}");
        assert_eq!(rows["data"], json!([]));
    }
    let pending = call(&project_chat, "team_chat", json!({"action":"list"})).send();
    let authorize = async {
        let request = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let pending = client
                    .get(url("consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(request) = pending["requests"].get(0) {
                    break request.clone();
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .expect("team.chat requires approval through MCP");
        assert_eq!(request["toolName"], "team.chat");
        assert_eq!(request["sessionId"], project_chat["id"]);
        post(
            &format!("consent/{}/approve", request["id"].as_str().unwrap()),
            json!({}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    };
    let (rpc, ()) = tokio::join!(pending, authorize);
    let rooms = result(
        rpc.unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
    );
    assert_eq!(rooms["data"]["rooms"], json!([]), "{rooms}");

    let chat = post("sessions", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(chat["projectId"].is_null());
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    for node in [json!("other-device"), json!(false), json!("gateway")] {
        let metadata = json!({"chat":{"nodeId":node}});
        assert_eq!(
            db.execute(
                "UPDATE sessions SET metadata=?1 WHERE id=?2",
                rusqlite::params![metadata.to_string(), chat["id"].as_str().unwrap()]
            )
            .unwrap(),
            1
        );
        let remote = node != "gateway";
        let response = post(
            "tools/execute",
            json!({"tool":"chat.attachment.list","sessionId":chat["id"],"input":{}}),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(response.status(), if remote { 503 } else { 200 });
        let rpc = call(&chat, "chat_attachment_list", json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(rpc["result"]["isError"], remote, "{rpc}");
        if remote {
            assert!(
                rpc.to_string()
                    .contains("Project execution authority is no longer available"),
                "{rpc}"
            );
            let denied = post(
                "chat",
                json!({"sessionId":chat["id"],"content":"must stay remote"}),
            )
            .send()
            .await
            .unwrap();
            assert_eq!(denied.status(), 503);
            assert_eq!(
                denied.json::<Value>().await.unwrap()["error"],
                "REMOTE_NODE_UNAVAILABLE"
            );
        }
    }
}

#[tokio::test]
async fn chat_uploads_reach_the_model_and_remain_scoped_to_the_originating_session() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let (base, mut requests, model) = recorded_model().await;
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    client.patch(url("auth/settings")).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    const PREFIX: usize = 256 * 1024;
    let bytes = format!("{}🍏 needle", "x".repeat(PREFIX)).into_bytes();
    let file =
        json!({"name":"../../report.CSV","mimeType":"text/csv","data":STANDARD.encode(&bytes)});
    let image =
        json!({"name":"test.png","mimeType":"image/png","data":"data:image/png;base64,AQID"});
    let post = |path: &str, v: Value| client.post(url(path)).bearer_auth(&token).json(&v);
    for outside in [
        json!({"sessionId":id,"content":"x".repeat(70000)}),
        json!({"sessionId":id,"content":"short","attachments":[file],"unknown":"x".repeat(70000)}),
        json!({"sessionId":id,"content":"short","displaySegments":[{"type":"text","data":"x".repeat(70000)}]}),
    ] {
        let error = post("chat", outside).send().await.unwrap();
        assert_eq!(error.status(), 413);
    }
    assert!(requests.try_recv().is_err());
    let response=post("chat",json!({
        "sessionId":id,"content":"Only describe my upload.","clientMessageId":"user-12345678",
        "attachments":[file,image],"displaySegments":[
            {"type":"text","text":"Only describe my upload."},
            {"type":"attachment","name":file["name"],"mimeType":file["mimeType"],"data":file["data"]}
        ]
    })).send().await.unwrap().error_for_status().unwrap().text().await.unwrap();
    assert!(response.contains("Direct answer"), "{response}");
    assert!(!response.contains(file["data"].as_str().unwrap()));
    let sent = tokio::time::timeout(Duration::from_secs(5), requests.recv())
        .await
        .unwrap()
        .unwrap();
    let parts = sent["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_array()
        .unwrap();
    assert_eq!(parts.len(), 3);
    assert!(
        parts[1]["text"]
            .as_str()
            .unwrap()
            .contains("chat.attachment.read")
    );
    assert!(!parts[1]["text"].as_str().unwrap().contains("needle"));
    assert_eq!(parts[2]["image_url"]["url"], image["data"]);
    let legacy = "\u{feff}Imported file";
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(2)).unwrap();
        let original = base64::engine::general_purpose::STANDARD_NO_PAD.encode(legacy.as_bytes());
        let segments = json!([{"type":"attachment","name":"original.txt","mimeType":"text/plain",
            "data":format!("data:text/plain;base64,{original}")}]);
        db.execute(
            "INSERT INTO messages(id,session_id,role,content,segments,created_at)
             VALUES('legacy-upload',?1,'user','',?2,'2020-01-01T00:00:00Z')",
            rusqlite::params![id, segments.to_string()],
        )
        .unwrap();
    }
    let tool = |session_id: &str, name: &str, input: Value| {
        post(
            "tools/execute",
            json!({"tool":name,"sessionId":session_id,"input":input}),
        )
    };
    let list = tool(id, "chat.attachment.list", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(list["ok"], true, "{list}");
    let files = list["data"]["attachments"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    assert_eq!(
        files[0],
        json!({"name":file["name"],"mimeType":"text/csv","messageId":"user-12345678","index":1})
    );
    assert_eq!(
        files[2],
        json!({"name":"original.txt","mimeType":"text/plain","messageId":"legacy-upload","index":0})
    );
    let imported_page: Value = tool(
        id,
        "chat.attachment.read",
        json!({"messageId":"legacy-upload","index":0}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(imported_page["data"]["content"], legacy);
    assert_eq!(imported_page["data"]["size"], legacy.encode_utf16().count());
    let invalid_page = tool(
        id,
        "chat.attachment.read",
        json!({"messageId":"missing-upload","index":0,"limit":1}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    assert_eq!(invalid_page["ok"], false);
    assert_eq!(
        invalid_page["message"],
        "Invalid attachment page or search bounds."
    );
    let key = json!({"messageId":"user-12345678","index":1});
    let mut args = key.clone();
    args["query"] = json!("needle");
    let page = tool(id, "chat.attachment.read", args.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(page["data"]["offset"], PREFIX + 3, "{page}");
    assert_eq!(page["data"]["content"], "needle");
    let rpc=client.post(format!("{}/mcp",gateway.base)).bearer_auth(&token).header("x-jait-session-id",id)
        .json(&json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"chat_attachment_read","arguments":args}}))
        .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
    assert_eq!(rpc["result"]["isError"], false, "{rpc}");
    assert!(rpc["result"]["content"].to_string().contains("needle"));
    let other = post(
        "sessions",
        json!({"projectId":session["projectId"],"projectPath":gateway.directory}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    let foreign = tool(
        other["id"].as_str().unwrap(),
        "chat.attachment.read",
        key.clone(),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    assert_eq!(foreign["ok"], false);
    assert!(!foreign.to_string().contains("needle"));
    let pending = tool(id, "chat.attachment.save", key).send();
    let authorize = async {
        let prompt = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let requests = client
                    .get(url("consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(p) = requests["requests"]
                    .as_array()
                    .and_then(|items| items.first())
                {
                    break p.clone();
                }
                tokio::time::sleep(Duration::from_millis(35)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(prompt["sessionId"], id);
        assert_eq!(prompt["toolName"], "chat.attachment.save");
        assert!(
            !gateway
                .directory
                .join(".jait/artifacts/chat-attachments")
                .exists()
        );
        post(
            &format!("consent/{}/approve", prompt["id"].as_str().unwrap()),
            json!({}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    };
    let (saved, ()) = tokio::join!(pending, authorize);
    let saved = saved
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(saved["ok"], true, "{saved}");
    let path = Path::new(saved["data"]["path"].as_str().unwrap());
    assert_eq!(
        path.parent(),
        Some(
            gateway
                .directory
                .join(".jait/artifacts/chat-attachments")
                .as_path()
        )
    );
    assert_eq!(path.extension().unwrap(), "CSV");
    assert!(
        std::fs::read(path).unwrap() == bytes,
        "saved file must equal the original"
    );
    assert!(!gateway.directory.join("report.CSV").exists());
    model.abort();
}

#[tokio::test]
async fn team_chat_solo_relay_uses_private_profile_session_and_only_permitted_tools() {
    let (base, mut requests, model) = recorded_model().await;
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!(["file.read"])).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    client.patch(url("auth/settings")).bearer_auth(&token).json(&json!({"api_keys":{"OPENAI_API_KEY":"test-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"})).send().await.unwrap().error_for_status().unwrap();
    let db = rusqlite::Connection::open_with_flags(
        gateway.directory.join("gateway.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let pending=client.post(url("tools/execute")).bearer_auth(&token).json(&json!({"tool":"team.chat","sessionId":session["id"],"input":{"action":"send","agentId":"worker","content":"Read the private note."}})).send();
    let authorize = async {
        let request = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let list: Value = client
                    .get(url("consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(item) = list["requests"].get(0) {
                    break item.clone();
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(request["toolName"], "team.chat");
        assert_eq!(request["sessionId"], session["id"]);
        assert_eq!(db.query_row("SELECT count(*) FROM sessions WHERE json_extract(metadata,'$.chatPersonaAgentId')='worker'",[],|row|row.get::<_,i64>(0)).unwrap(),0);
        client
            .post(url(&format!(
                "consent/{}/approve",
                request["id"].as_str().unwrap()
            )))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    };
    let (response, ()) = tokio::join!(pending, authorize);
    let result: Value = response
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let target = result["data"]["sessionId"].as_str().unwrap();
    assert_ne!(session["id"], target);
    assert_eq!(
        result["data"]["destinationLinks"][0]["href"],
        format!("/chat?sessionId={target}")
    );
    assert!(!result.to_string().contains("consentSessionId"));
    let sent = tokio::time::timeout(Duration::from_secs(10), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sent["model"], "fixture-model");
    assert!(
        sent["messages"]
            .to_string()
            .contains("Read the private note.")
    );
    let names = sent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["function"]["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(names, ["file_read"]);
    tokio::time::timeout(Duration::from_secs(8),async {
        while !db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE session_id=?1 AND role='assistant' AND content LIKE '%Direct answer%')",[target],|row|row.get::<_,bool>(0)).unwrap(){tokio::time::sleep(Duration::from_millis(25)).await;}
    }).await.expect("direct answer persisted in profile chat");
    for table in ["team_rooms", "agent_threads", "team_room_deliveries"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    assert!(requests.try_recv().is_err());
    model.abort();
}

#[tokio::test]
async fn user_notify_delivers_one_live_private_reply_per_agent_run() {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};

    let gateway = Gateway::start();
    let (client, token, source) = team_tools_fixture(&gateway, json!([])).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(&token).json(&body);
    let notify = |session: &Value, body: &str| {
        post(
            "tools/execute",
            json!({"sessionId":session,"tool":"user.notify","input":{"message":body,"completion":true}}),
        )
    };
    let read = |r: reqwest::RequestBuilder| async move {
        r.send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let snapshot = || async {
        tokio::time::timeout(Duration::from_secs(8), async {
            let ws_url = format!("{}/ws", gateway.base.replacen("http://", "ws://", 1));
            let mut request = ws_url.as_str().into_client_request().unwrap();
            request
                .headers_mut()
                .insert("Authorization", format!("Bearer {token}").parse().unwrap());
            let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
            socket
                .send(Message::Text(
                    json!({"type":"resource.subscribe","payload":{"resource":"root:/chat-notifications"}})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            while let Some(message) = socket.next().await {
                if let Message::Text(text) = message.unwrap() {
                    let event: Value = serde_json::from_str(&text).unwrap();
                    if event["type"] == "notification.snapshot" {
                        return event["payload"]["deliveries"].as_array().unwrap().clone();
                    }
                }
            }
            panic!("the socket closed before the notification snapshot");
        })
        .await
        .expect("notification snapshot timed out")
    };
    let ordinary = read(notify(&source["id"], "unbound")).await;
    assert_eq!(ordinary["ok"], false, "{ordinary}");
    let target = read(post("persona-agents/worker/chat", json!({}))).await;
    let target = &target["sessionId"];
    let session = target.as_str().unwrap();
    let here = read(notify(target, "already here")).await;
    assert_eq!(here["ok"], true, "{here}");
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let source_id = source["id"].as_str().unwrap();
    db.execute(
        "INSERT INTO agent_threads(id,user_id,session_id,persona_agent_id,title,provider_id,status,created_at,updated_at)
         SELECT 'notify',user_id,id,'worker','Fixture','jait','running','now','now' FROM sessions WHERE id=?1",
        [source_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO agent_thread_activities(id,thread_id,kind,summary,payload,created_at)
         VALUES('start','notify','message','first',json_object('role','user'),'fixture')",
        [],
    )
    .unwrap();
    let scope: String = db
        .query_row(
            "SELECT 'notifications:' || user_id FROM sessions WHERE id=?1",
            [source_id],
            |row| row.get(0),
        )
        .unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    // Newest first. The receipt just ahead of the oldest unread entry still occupies a slot.
    let seeded: Vec<_> = (0..256)
        .map(|age| {
            let id = format!("seeded:{age}");
            let mut delivery = json!({"id":id,"createdAt":now - age - 1});
            if age != 254 {
                delivery["notification"] = json!({"id":id,"title":"Earlier update"});
            }
            delivery
        })
        .collect();
    db.execute(
        "INSERT INTO session_state(session_id,key,value,updated_at)
         VALUES(?1,'notification.delivery',?2,datetime('now'))",
        [&scope, &serde_json::to_string(&seeded).unwrap()],
    )
    .unwrap();
    let stored_deliveries = || {
        let value: String = db
            .query_row(
                "SELECT value FROM session_state WHERE session_id=?1 AND key='notification.delivery'",
                [&scope],
                |row| row.get(0),
            )
            .unwrap();
        serde_json::from_str::<Vec<Value>>(&value).unwrap()
    };
    let mut stream = client
        .get(url(&format!("sessions/{session}/events")))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let result = read(notify(&source["id"], "The test report is ready.")).await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["data"]["id"], "thread-complete:notify:fixture");
    assert_eq!(
        result["data"]["destinationLinks"][0]["href"],
        format!("/chat?sessionId={session}")
    );
    let reply = tokio::time::timeout(Duration::from_secs(8), async {
        let mut bytes = Vec::new();
        loop {
            let chunk = stream
                .chunk()
                .await
                .unwrap()
                .expect("reply stream ended early");
            bytes.extend_from_slice(&chunk);
            assert!(bytes.len() < 64 * 1024);
            for line in String::from_utf8_lossy(&bytes).lines() {
                if let Some(data) = line.strip_prefix("data: ")
                    && let Ok(value) = serde_json::from_str::<Value>(data)
                    && value["type"] == "invited_reply"
                {
                    return value;
                }
            }
        }
    })
    .await
    .expect("live agent reply");
    assert_eq!(reply["persona"]["sourceThreadId"], "notify");
    assert_eq!(reply["content"], "The test report is ready.");
    let before_read = snapshot().await;
    let id = &result["data"]["id"];
    assert_eq!(before_read[0]["id"], *id);
    assert_eq!(before_read[0]["notification"]["body"], reply["content"]);
    assert_eq!(&before_read[1..], &seeded[..255]);
    assert_eq!(stored_deliveries(), before_read);
    let read_status = post("mobile/notifications/read", json!({"id":id}))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(read_status, reqwest::StatusCode::NO_CONTENT);

    let retry = read(notify(&source["id"], "A different retry.")).await;
    assert_eq!(retry["data"]["id"], result["data"]["id"]);
    let stored: (i64, String, String) = db
        .query_row(
            "SELECT count(*),max(content),max(created_at) FROM messages WHERE session_id=?1",
            [session],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(stored.0, 1);
    assert_eq!(stored.1, "The test report is ready.");
    assert_eq!(reply["createdAt"], stored.2);
}

async fn checkpoint_test_model(
    reject: impl Fn(&Value) -> Option<&'static str> + Send + Sync + 'static,
) -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<Value>,
    tokio::task::JoinHandle<()>,
) {
    use axum::http::StatusCode;

    let (captured, requests) = tokio::sync::mpsc::unbounded_channel();
    let reject = std::sync::Arc::new(reject);
    let endpoint = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let captured = captured.clone();
            let reject = reject.clone();
            async move {
                // A completed chat also requests a non-streaming phone summary.
                // Answer it independently so a duplicate chat turn still fails the test.
                if is_notification_request(&body) {
                    assert!(body.get("tools").is_none());
                    let reply = json!({"choices":[{"message":{"role":"assistant","content":"Task completed."}}]});
                    return (StatusCode::OK, [("content-type", "application/json")], reply.to_string());
                }
                let checkpoint = body["stream"] == false
                    && body["messages"][0]["content"].as_str().is_some_and(|text|
                        text.starts_with("You are a context compaction engine."));
                let error = reject(&body);
                let _ = captured.send(body);
                if let Some(message) = error {
                    let reply = json!({"error":{"message":message}});
                    return (StatusCode::BAD_REQUEST, [("content-type", "application/json")], reply.to_string());
                }
                if checkpoint {
                    let reply = json!({"choices":[{"message":{"content":"The first prompt supplied the checkpoint fixture."},"finish_reason":"stop"}]});
                    return (StatusCode::OK, [("content-type", "application/json")], reply.to_string());
                }
                let delta = json!({"choices":[{"delta":{"content":"Direct answer"},"finish_reason":"stop"}]});
                (StatusCode::OK, [("content-type", "text/event-stream")], format!("data: {delta}\n\ndata: [DONE]\n\n"))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
    (base, requests, model)
}

#[tokio::test]
async fn native_chat_replays_its_saved_checkpoint_after_restart() {
    let (base, mut requests, model) = checkpoint_test_model(|_| None).await;
    let mut gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let send = async |gateway_base: &str, content: &str| {
        let response = client
            .post(format!("{gateway_base}/api/chat"))
            .bearer_auth(&token)
            .json(&json!({"sessionId":id,"content":content}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(response.contains("Direct answer"), "{response}");
    };
    for input in ["Summarized request", "Keep this turn"] {
        send(&gateway.base, input).await;
        let request = tokio::time::timeout(Duration::from_secs(5), requests.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            request["messages"].as_array().unwrap().last().unwrap()["content"],
            input
        );
    }

    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let summary = "[conversation-summary]\nPreserved context from the first request.\n[/conversation-summary]";
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        assert_eq!(db.execute(
            "INSERT INTO chat_history_checkpoints(session_id,user_id,first_retained_id,source_prompt_id,summary)
             SELECT s.id,s.user_id,m.id,m.id,?2 FROM sessions s JOIN messages m ON m.session_id=s.id
             WHERE s.id=?1 AND m.role='user' AND m.content='Keep this turn'",
            rusqlite::params![id, json!({"summary": summary, "summarizedPrompts": 1}).to_string()],
        ).unwrap(), 1);
    }
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);
    send(&gateway.base, "Continue after a restart").await;
    let request = tokio::time::timeout(Duration::from_secs(5), requests.recv())
        .await
        .unwrap()
        .unwrap();
    let messages = request["messages"].as_array().unwrap();
    for (role, content) in [
        ("system", summary),
        ("user", "Keep this turn"),
        ("user", "Continue after a restart"),
    ] {
        assert!(
            messages
                .iter()
                .any(|message| message["role"] == role && message["content"] == content),
            "missing {content}"
        );
    }
    assert!(
        messages
            .iter()
            .all(|message| message["content"] != "Summarized request")
    );
    let transcript = client
        .get(format!("{}/api/sessions/{id}/messages", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(transcript.contains("Summarized request"));
    model.abort();
}

#[tokio::test]
async fn native_chat_generates_a_durable_checkpoint_and_replays_it_after_restart() {
    const OLD: &str = "First input to compact. ";
    const SOURCE: &str = "Keep the newest prompt exactly.";
    const RESTARTED: &str = "Continue after restarting the gateway.";
    const SUMMARY: &str = "[conversation-summary]\nThe first prompt supplied the checkpoint fixture.\n[/conversation-summary]";

    let (base, mut requests, model) = checkpoint_test_model(|_| None).await;
    let mut gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    client.patch(format!("{}/api/auth/settings", gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let send = async |gateway_base: &str, content: &str, model: &str| {
        let response = client
            .post(format!("{gateway_base}/api/chat"))
            .bearer_auth(&token)
            .json(&json!({"sessionId":id,"content":content,"model":model}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(response.contains("Direct answer"), "{response}");
    };
    let long = format!("{OLD}{}", "original conversation. ".repeat(1_200));
    send(&gateway.base, &long, "fixture-model").await;
    let initial = requests.try_recv().unwrap();
    assert_eq!(
        initial["messages"].as_array().unwrap().last().unwrap()["content"],
        long
    );

    // This model family has an 8k context window. The previous request fits
    // the original model and needs compaction for the smaller one.
    send(&gateway.base, SOURCE, "gpt-4-checkpoint-fixture").await;
    let checkpoint_request = requests.try_recv().unwrap();
    assert_eq!(checkpoint_request["stream"], false);
    assert_eq!(checkpoint_request["model"], "gpt-4-checkpoint-fixture");
    assert!(checkpoint_request.get("tools").is_none());
    let input = checkpoint_request["messages"][1]["content"]
        .as_str()
        .unwrap();
    assert!(input.contains(OLD));
    assert!(input.contains(SOURCE));

    let assert_replay = |request: Value, current: &str| {
        assert_eq!(request["stream"], true);
        let messages = request["messages"].as_array().unwrap();
        assert!(
            messages
                .iter()
                .any(|message| message["role"] == "system" && message["content"] == SUMMARY)
        );
        assert!(!messages.iter().any(|message| {
            message["content"]
                .as_str()
                .is_some_and(|text| text.starts_with(OLD))
        }));
        assert_eq!(messages.last().unwrap()["content"], current);
    };
    assert_replay(requests.try_recv().unwrap(), SOURCE);
    assert!(requests.try_recv().is_err());

    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let (first, source, saved): (String, String, String) = db
            .query_row(
                "SELECT m.content,p.content,c.summary FROM chat_history_checkpoints c
             JOIN sessions s ON s.id=c.session_id AND s.user_id=c.user_id
             JOIN messages m ON m.session_id=s.id AND m.id=c.first_retained_id AND m.role='user'
             JOIN messages p ON p.session_id=s.id AND p.id=c.source_prompt_id AND p.role='user'
             WHERE s.id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(first, SOURCE);
        assert_eq!(source, SOURCE);
        assert_eq!(
            serde_json::from_str::<Value>(&saved).unwrap(),
            json!({"summary":SUMMARY,"summarizedPrompts":1})
        );
    }
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);
    send(&gateway.base, RESTARTED, "fixture-model").await;
    assert_replay(requests.try_recv().unwrap(), RESTARTED);
    assert!(requests.try_recv().is_err());

    let transcript = client
        .get(format!("{}/api/sessions/{id}/messages", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(transcript.contains(&long));
    assert!(transcript.contains(SOURCE));
    assert!(transcript.contains(RESTARTED));
    assert!(!transcript.contains("The first prompt supplied the checkpoint fixture."));
    model.abort();
}

#[tokio::test]
async fn native_chat_reduces_rejected_model_context_without_changing_history() {
    const EARLIER: &str = "An earlier turn that must remain visible. ";
    const CURRENT: &str = "Keep the latest request in full.";
    fn includes_earlier(body: &Value) -> bool {
        body["messages"].as_array().unwrap().iter().any(|message| {
            message["content"]
                .as_str()
                .is_some_and(|text| text.starts_with(EARLIER))
        })
    }
    let (model_base, mut requests, model) = checkpoint_test_model(|body| {
        let last = body["messages"].as_array().unwrap().last().unwrap();
        (last["content"] == CURRENT && includes_earlier(body))
            .then_some("maximum context length is 4096")
    })
    .await;
    let gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    client.patch(format!("{}/api/auth/settings", gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":model_base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    let send = async |content: &str| {
        client
            .post(format!("{}/api/chat", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"sessionId":id,"content":content}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap()
    };
    let initial = format!("{EARLIER}{}", "previous output ".repeat(1_500));
    let response = send(&initial).await;
    assert!(response.contains("Direct answer"), "{response}");
    assert!(includes_earlier(&requests.try_recv().unwrap()));

    let response = send(CURRENT).await;
    assert!(
        response.contains("Retrying with a smaller request"),
        "{response}"
    );
    assert!(response.contains("Direct answer"), "{response}");
    assert!(includes_earlier(&requests.try_recv().unwrap()));
    let retry = requests.try_recv().unwrap();
    assert!(!includes_earlier(&retry));
    let admitted = retry["messages"].as_array().unwrap();
    assert_eq!(admitted.first().unwrap()["role"], "system");
    assert_eq!(admitted.last().unwrap()["content"], CURRENT);
    assert!(requests.try_recv().is_err());

    // The reported limit also applies to the next turn. Refuse an overlong
    // current prompt locally, instead of hiding it or sending another request.
    let response = send(&"overlong current prompt ".repeat(850)).await;
    assert!(
        response.contains("The request exceeds this model's available context"),
        "{response}"
    );
    assert!(requests.try_recv().is_err());
    let transcript = client
        .get(format!("{}/api/sessions/{id}/messages", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(transcript.contains(&initial));
    assert!(transcript.contains(CURRENT));
    model.abort();
}
