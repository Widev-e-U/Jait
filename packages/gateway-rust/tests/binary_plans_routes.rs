//! Plan routes through the production binary.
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
            .join("../../.jait/artifacts/binary-plans-routes-tests")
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
            .env("JWT_SECRET", "isolated-repos-secret")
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

    async fn register_users(&self, client: &reqwest::Client) -> (String, String) {
        let register = |name: &'static str, invitation: Option<Value>| {
            let client = client.clone();
            let target = format!("{}/api/auth/register", self.base);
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
            .post(format!("{}/api/auth/invitations", self.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let other = register("other", Some(invite["invitation"].clone())).await;
        (owner, other)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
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
async fn plan_routes_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let (owner, other) = gateway.register_users(&client).await;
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

    let dir = gateway.directory.to_string_lossy().to_string();

    let (st, _) = call(M::GET, "/api/plans/nope".into(), String::new(), None).await;
    assert_eq!(st, 401);

    let (st, b) = call(
        M::POST,
        "/api/repos".into(),
        owner.clone(),
        Some(json!({"name":"plan-repo","localPath":dir})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    let repo = b["repo"]["id"].as_str().unwrap().to_owned();
    let list_path = format!("/api/repos/{repo}/plans");
    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;

    // Another user cannot see or create plans in the owner's repo.
    let (st, _) = call(M::GET, list_path.clone(), other.clone(), None).await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::POST,
        list_path.clone(),
        other.clone(),
        Some(json!({"title":"x"})),
    )
    .await;
    assert_eq!(st, 404);

    let (st, b) = call(M::GET, list_path.clone(), owner.clone(), None).await;
    assert!(st == 200 && b["plans"] == json!([]), "{b}");
    let (st, b) = call(
        M::POST,
        list_path.clone(),
        owner.clone(),
        Some(json!({"title":"Roadmap","tasks":[{"id":"t1","title":"First","status":"proposed"}]})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    let id = b["plan"]["id"].as_str().unwrap().to_owned();
    assert_eq!(b["plan"]["title"], "Roadmap");
    let event = owner_ws
        .until("plan.created", Duration::from_secs(2))
        .await
        .expect("owner receives plan.created");
    assert_eq!(event["payload"]["plan"]["id"], id);
    assert!(
        other_ws
            .until("plan.created", Duration::from_millis(250))
            .await
            .is_none(),
        "other user received private plan event"
    );
    let (_, b) = call(M::GET, list_path.clone(), owner.clone(), None).await;
    assert_eq!(b["plans"].as_array().unwrap().len(), 1, "{b}");

    let plan_path = format!("/api/plans/{id}");
    let (st, b) = call(M::GET, plan_path.clone(), owner.clone(), None).await;
    assert!(st == 200 && b["plan"]["id"] == id.as_str(), "{b}");
    for (m, p, body) in [
        (M::GET, plan_path.clone(), None),
        (M::PATCH, plan_path.clone(), Some(json!({"title":"hijack"}))),
        (M::DELETE, plan_path.clone(), None),
        (M::POST, format!("{plan_path}/start"), Some(json!({}))),
        (
            M::POST,
            format!("{plan_path}/tasks/t1/start"),
            Some(json!({})),
        ),
    ] {
        let (st, b) = call(m.clone(), p.clone(), other.clone(), body).await;
        assert_eq!(st, 404, "{m} {p} {b}");
    }

    let (st, b) = call(
        M::PATCH,
        plan_path.clone(),
        owner.clone(),
        Some(json!({"title":"Renamed","status":"active"})),
    )
    .await;
    assert!(
        st == 200 && b["plan"]["title"] == "Renamed" && b["plan"]["status"] == "active",
        "{b}"
    );
    let event = owner_ws
        .until("plan.updated", Duration::from_secs(2))
        .await
        .expect("owner receives plan.updated");
    assert_eq!(event["payload"]["plan"]["title"], "Renamed");
    assert!(
        other_ws
            .until("plan.updated", Duration::from_millis(250))
            .await
            .is_none(),
        "other user received private plan event"
    );
    // Unknown statuses are ignored rather than stored.
    let (_, b) = call(
        M::PATCH,
        plan_path.clone(),
        owner.clone(),
        Some(json!({"status":"bogus"})),
    )
    .await;
    assert_eq!(b["plan"]["status"], "active", "{b}");

    // Starting with no approved tasks is rejected.
    let (st, _) = call(
        M::POST,
        format!("{plan_path}/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = call(
        M::POST,
        format!("{plan_path}/tasks/missing/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    // Starting a task approves it and returns the repo view.
    let (st, b) = call(
        M::POST,
        format!("{plan_path}/tasks/t1/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(
        st == 200 && b["task"]["id"] == "t1" && b["repo"]["id"] == repo.as_str(),
        "{b}"
    );
    let (_, b) = call(M::GET, plan_path.clone(), owner.clone(), None).await;
    assert_eq!(b["plan"]["tasks"][0]["status"], "approved", "{b}");
    let (st, b) = call(
        M::POST,
        format!("{plan_path}/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(
        st == 200 && b["tasks"].as_array().unwrap().len() == 1,
        "{b}"
    );

    // Delete: owner succeeds once.
    let (st, b) = call(M::DELETE, plan_path.clone(), owner.clone(), None).await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let event = owner_ws
        .until("plan.deleted", Duration::from_secs(2))
        .await
        .expect("owner receives plan.deleted");
    assert_eq!(event["payload"]["planId"], id);
    assert!(
        other_ws
            .until("plan.deleted", Duration::from_millis(250))
            .await
            .is_none(),
        "other user received private plan event"
    );
    let (st, _) = call(M::GET, plan_path, owner.clone(), None).await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn persisted_plan_runs_and_attempts_are_projected_for_the_owner() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username = 'owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let definition = json!({"order":["second","first"],"tasks":[
        {"id":"first","title":"First","dependsOn":["second"],"claims":{"reads":["notes.txt"],"writes":[],"protects":["notes.txt"]},"maxAttempts":2},
        {"id":"second","title":"Second","dependsOn":[],"claims":{"reads":[],"writes":["src"]},"maxAttempts":1}
    ]});
    db.execute("INSERT INTO orchestration_runs (id, plan_id, user_id, title, status, paused, max_workers, definition, created_at, updated_at) VALUES ('run', 'source-plan', ?1, 'Saved run', 'failed', 1, 3, ?2, '2026-01-01', '2026-01-02')", rusqlite::params![owner_id, definition.to_string()]).unwrap();
    db.execute("INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, result, updated_at) VALUES ('run', 'first', 'failed', 2, 'invalid json', '2026-01-02'), ('run', 'second', 'passed', 1, NULL, '2026-01-02')", []).unwrap();
    db.execute("INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, outcome, started_at) VALUES ('try-two', 'run', 'first', 2, 'failed', ?1, '2026-01-02'), ('try-one', 'run', 'first', 1, 'interrupted', NULL, '2026-01-01')", [r#"{"report":{"summary":"Attempt report"},"verification":[{"passed":false}]}"#]).unwrap();
    drop(db);

    let list = format!("{}/api/plan-runs", gateway.base);
    let run = format!("{list}/run");
    let attempts = format!("{run}/tasks/first/attempts");
    assert_eq!(client.get(&list).send().await.unwrap().status(), 401);
    let list_payload: Value = client
        .get(&list)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let payload: Value = client
        .get(&run)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let view = &payload["run"];
    assert_eq!(list_payload["runs"], json!([view]));
    assert_eq!(view["id"], "run");
    assert_eq!(view["planId"], "source-plan");
    assert_eq!(view["paused"], true);
    assert_eq!(view["workerSessionId"], "workflow:run");
    assert_eq!(view["pendingApprovals"], json!([]));
    assert_eq!(view["tasks"][0]["taskId"], "second");
    assert_eq!(view["tasks"][0]["resources"]["protects"], json!([]));
    assert_eq!(
        view["tasks"][1]["resources"]["protects"],
        json!(["notes.txt"])
    );
    assert!(view["tasks"][1]["result"].is_null());
    let history: Value = client
        .get(&attempts)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(history["attempts"][0]["id"], "try-one");
    assert_eq!(history["attempts"][1]["attemptNo"], 2);
    assert_eq!(
        history["attempts"][1]["result"],
        json!({"summary":"Attempt report"})
    );
    assert_eq!(
        history["attempts"][1]["verification"],
        json!([{"passed":false}])
    );
    let missing = client
        .get(format!("{run}/tasks/missing/attempts"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    assert_eq!(
        missing.json::<Value>().await.unwrap(),
        json!({"error":"task not found"})
    );
    let other_list: Value = client
        .get(&list)
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(other_list, json!({"runs":[]}));
    for endpoint in [run, attempts] {
        let denied = client
            .get(endpoint)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"error":"run not found"})
        );
    }
}

#[tokio::test]
async fn meeting_settings_and_live_preview_through_the_binary() {
    use axum::{
        Json, Router,
        body::Bytes,
        http::HeaderMap,
        response::Redirect,
        routing::{get, post},
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let local = format!("http://localhost:{}", addr.port());
    let mock = Router::new()
        .route("/health", get(|| async { Json(json!({"ready":true})) }))
        .route("/models", get(|| async { Json(json!({"data":[{"id":"configured-model"}]})) }))
        .route("/vault/Meetings/", get(|headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer fixture-token");
            axum::http::StatusCode::OK
        }))
        .route("/transcribe", post(|headers: HeaderMap, body: Bytes| async move {
            assert_eq!(headers["content-type"], "audio/wav");
            assert_eq!(body.as_ref(), b"abc");
            Json(json!({"segments":[{"start":0.5,"text":"  one\n two  "},{"start":1,"text":"  "}]}))
        }))
        .route("/redirect/health", get(|| async { Redirect::temporary("/health") }));
    let mock = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let base = format!("{}/api/meeting-recordings", gateway.base);
    let settings = format!("{base}/settings");
    let save = |input: Value| {
        client
            .put(&settings)
            .bearer_auth(&owner)
            .json(&input)
            .send()
    };
    let check = || {
        client
            .post(format!("{base}/test"))
            .bearer_auth(&owner)
            .send()
    };
    let preview = |input: Value| {
        client
            .post(format!("{base}/preview"))
            .bearer_auth(&owner)
            .json(&input)
            .send()
    };
    assert_eq!(client.get(&settings).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(&settings)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/preview"))
            .bearer_auth(&other)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let defaults: Value = client
        .get(&settings)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(defaults["nemotronModel"], "nemotron");
    assert_eq!(defaults["configured"], false);
    assert_eq!(check().await.unwrap().status(), 409);
    let mut input = json!({"parakeetUrl":local,"nemotronUrl":local,"nemotronModel":"configured-model","obsidianUrl":local,"obsidianVault":"fixture-vault","obsidianToken":"fixture-token"});
    for unsafe_url in [
        "https://example.com:449",
        "http://127.0.0.1",
        "http://[::ffff:8.8.8.8]:9000",
        "http://127.0.0.1:9000/?x=1",
        "http://name:pass@127.0.0.1:9000",
    ] {
        let mut invalid = input.clone();
        invalid["parakeetUrl"] = json!(unsafe_url);
        assert_eq!(save(invalid).await.unwrap().status(), 400);
    }
    let mut mapped = input.clone();
    mapped["parakeetUrl"] = json!("http://[::ffff:127.0.0.1]:9000");
    assert_eq!(save(mapped).await.unwrap().status(), 200);
    let configured: Value = save(input.clone())
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(configured["configured"], true);
    assert_eq!(configured["hasObsidianToken"], true);
    assert!(configured.get("obsidianToken").is_none());
    input.as_object_mut().unwrap().remove("obsidianToken");
    assert_eq!(save(input.clone()).await.unwrap().status(), 200);
    let persisted: Value = client
        .get(&settings)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(configured, persisted);
    let checks: Value = check()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        checks,
        json!([{"service":"Parakeet","ok":true},{"service":"Nemotron","ok":true},{"service":"Obsidian","ok":true}])
    );
    assert_eq!(
        preview(json!({"audio":"!!!!","mimeType":"audio/wav"}))
            .await
            .unwrap()
            .status(),
        400
    );
    let segments: Value = preview(json!({"audio":"YWJj","mimeType":"audio/wav"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(segments, json!([{"start":0.5,"text":"one two"}]));
    input["parakeetUrl"] = json!(format!("{local}/redirect"));
    assert_eq!(save(input.clone()).await.unwrap().status(), 200);
    let checks: Value = check()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(checks[0], json!({"service":"Parakeet","ok":false}));
    input["obsidianToken"] = json!("");
    let cleared: Value = save(input)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["configured"], false);
    assert_eq!(cleared["hasObsidianToken"], false);
    mock.abort();
}
