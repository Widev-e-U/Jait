//! Thread and persona-agent routes through the production binary.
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

    database.execute("INSERT INTO session_state VALUES (?1,'thread.personaSelfCheck','true','old'),(?1,'unrelated','true','old')",[thread_id]).unwrap();
    let escalation = client
        .patch(&thread_url)
        .bearer_auth(token)
        .json(&json!({"runtimeMode":"full-access"}))
        .send()
        .await
        .unwrap();
    assert_eq!(escalation.status(), 403);
    let deleted = client
        .delete(thread_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);
    let remaining:String=database.query_row("SELECT group_concat(key) FROM session_state WHERE session_id=?1 AND key IN ('thread.personaSelfCheck','unrelated')",[thread_id],|row|row.get(0)).unwrap();
    assert_eq!(remaining, "unrelated");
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
        .json(&json!({"title":"From team handoff", "providerId":"jait"}))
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
    assert_eq!(full_access().send().await.unwrap().status(), 200);
    db.execute(
        "UPDATE team_rooms SET user_id = (SELECT user_id FROM agent_threads WHERE id = ?1)",
        [thread_id],
    )
    .unwrap();
    assert_eq!(full_access().send().await.unwrap().status(), 403);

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
    assert_eq!(full_access().send().await.unwrap().status(), 403);
    db.execute(
        "UPDATE agent_threads SET provider_id = 'codex', execution_node_id = 'paired-node' WHERE id = ?1",
        [thread_id],
    )
    .unwrap();
    for (action, expected) in [
        (
            "start",
            "The provider cannot enforce this team handoff's tool limits.",
        ),
        (
            "send",
            "The active thread cannot enforce this team handoff's permissions.",
        ),
        (
            "steer",
            "The active thread cannot enforce this team handoff's permissions.",
        ),
    ] {
        let response = client
            .post(format!("{url}/{action}"))
            .bearer_auth(token)
            .json(&json!({"message":"Continue the team handoff."}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403, "{action}");
        assert_eq!(response.json::<Value>().await.unwrap()["error"], expected);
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
