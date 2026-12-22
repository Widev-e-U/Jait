//! Persisted chat-session routes through the production binary: message context snapshots,
//! sub-agent bodies, restart-from truncation and the provider pre-warm hint. Rows are seeded
//! straight into the gateway's SQLite file, the way a finished turn leaves them.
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
            .join("../../.jait/artifacts/binary-chat-session-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let (child, base) = Self::launch(&directory);
        Self {
            child,
            directory,
            base,
        }
    }

    fn launch(directory: &std::path::Path) -> (Child, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-chat-session-secret")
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

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = Self::launch(&self.directory);
    }

    /// A second connection to the gateway's database, for seeding and inspecting rows.
    fn db(&self) -> rusqlite::Connection {
        let db = rusqlite::Connection::open(self.directory.join("gateway.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(10)).unwrap();
        db
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap()
}

async fn call(
    client: &reqwest::Client,
    base: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let mut request = client.request(method.parse().unwrap(), format!("{base}{path}"));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if !body.is_null() {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or_default())
}

/// The gateway owner and an invited second account that must never reach the owner's sessions.
async fn owner_and_intruder(client: &reqwest::Client, base: &str) -> (String, String) {
    let registered = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username": "chat-owner", "password": "correct-horse-1"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner = registered["access_token"]
        .as_str()
        .unwrap_or_else(|| panic!("no owner token: {registered}"))
        .to_owned();
    let (_, invite) = call(
        client,
        base,
        Some(&owner),
        "POST",
        "/api/auth/invitations",
        json!({}),
    )
    .await;
    let other = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "chat-intruder",
            "password": "correct-horse-2",
            "invitation": invite["invitation"],
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let intruder = other["access_token"]
        .as_str()
        .unwrap_or_else(|| panic!("no intruder token: {other}"))
        .to_owned();
    (owner, intruder)
}

async fn new_session(client: &reqwest::Client, base: &str, token: &str) -> String {
    let (status, created) = call(
        client,
        base,
        Some(token),
        "POST",
        "/api/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    created["id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn chat_stream_preserves_provider_http_status_and_redacts_credentials() {
    use axum::http::{
        StatusCode,
        header::{CONTENT_TYPE, RETRY_AFTER},
    };
    use axum::response::IntoResponse;

    const PROVIDER_TEXT: &str = "private provider diagnostic";
    const PROVIDER_KEY: &str = "fixture-provider-key";
    let model = axum::Router::new().route(
        "/{case}/v1/chat/completions",
        axum::routing::post(
            |axum::extract::Path(case): axum::extract::Path<String>| async move {
                if case == "free-usage-stream" {
                    let frame = json!({
                        "error":{
                            "type":"FreeUsageLimitError",
                            "message":format!("{PROVIDER_TEXT}: {PROVIDER_KEY}")
                        }
                    });
                    return (
                        [(CONTENT_TYPE, "text/event-stream")],
                        format!("data: {frame}\n\n"),
                    )
                        .into_response();
                }
                let (status, error) = match case.as_str() {
                    "free-usage" => (
                        StatusCode::TOO_MANY_REQUESTS,
                        json!({"type":"FreeUsageLimitError","message":PROVIDER_TEXT}),
                    ),
                    "throttle" => (
                        StatusCode::TOO_MANY_REQUESTS,
                        json!({"message":format!("Try again in 2s ({PROVIDER_KEY})")}),
                    ),
                    _ => (
                        StatusCode::from_u16(case.parse().unwrap()).unwrap(),
                        json!({"message":PROVIDER_TEXT}),
                    ),
                };
                (status, [(RETRY_AFTER, "0")], axum::Json(json!({"error":error})))
                    .into_response()
            },
        ),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_address = listener.local_addr().unwrap();
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start();
    let client = client();
    let (owner, _) = owner_and_intruder(&client, &gateway.base).await;

    for (case, status, message, retries) in [
        (
            "401",
            Some(401),
            "Your API key is invalid or expired. Please check your settings.",
            0,
        ),
        (
            "403",
            Some(403),
            "Access denied by the model provider. Please check your API key permissions.",
            0,
        ),
        ("500", Some(500), "Chat turn could not complete", 0),
        (
            "free-usage",
            Some(429),
            "The provider's free usage limit has been reached.",
            0,
        ),
        (
            "free-usage-stream",
            None,
            "The provider's free usage limit has been reached.",
            0,
        ),
        ("throttle", Some(429), "Chat turn could not complete", 5),
    ] {
        let (settings_status, _) = call(
            &client,
            &gateway.base,
            Some(&owner),
            "PATCH",
            "/api/auth/settings",
            json!({
                "api_keys":{
                    "OPENAI_BASE_URL":format!("http://{model_address}/{case}/v1"),
                    "OPENAI_API_KEY":PROVIDER_KEY,
                },
                "selected_model":"fixture-model",
            }),
        )
        .await;
        assert_eq!(settings_status, 200);
        let session = new_session(&client, &gateway.base, &owner).await;
        let response = client
            .post(format!("{}/api/chat", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"sessionId":session,"content":"Test provider rejection"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let stream = response.text().await.unwrap();
        assert!(!stream.contains(PROVIDER_TEXT), "{case}");
        assert!(!stream.contains(PROVIDER_KEY), "{case}");
        let mut events = stream
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|payload| serde_json::from_str::<Value>(payload).unwrap())
            .filter(|event| matches!(event["type"].as_str(), Some("provider_retry" | "error")));
        for attempt in 1..=retries {
            let notice = events.next().unwrap();
            assert_eq!(notice["type"], "provider_retry");
            assert_eq!(notice["attempt"], attempt);
            assert_eq!(notice["maxAttempts"], 5);
            assert_eq!(notice["reason"], "rate_limit");
            assert_eq!(notice["delayMs"], 0);
        }
        let mut expected = json!({"type":"error","message":message});
        if let Some(status) = status {
            expected["status"] = json!(status);
        }
        assert_eq!(events.next(), Some(expected), "{case}");
        assert_eq!(events.next(), None, "{case}");
    }
    model_task.abort();
}

#[tokio::test]
async fn message_context_and_sub_agent_bodies_are_read_from_persisted_rows() {
    let gateway = Gateway::start();
    let (client, base) = (client(), gateway.base.clone());
    for path in [
        "/api/sessions/s/messages/0/context-flow",
        "/api/sessions/s/sub-agents/a",
    ] {
        let (status, _) = call(&client, &base, None, "GET", path, Value::Null).await;
        assert_eq!(status, 401, "{path}");
    }
    let (owner, intruder) = owner_and_intruder(&client, &base).await;
    let session = new_session(&client, &base, &owner).await;
    let flow = json!({"rounds": [{"n": 1}]}).to_string();
    let db = gateway.db();
    for (id, role, content, flow, at) in [
        ("m1", "user", "hi", None::<&str>, "2030-01-01T00:00:01Z"),
        ("m2", "assistant", "", None, "2030-01-01T00:00:02Z"),
        (
            "m3",
            "assistant",
            "hello",
            Some(flow.as_str()),
            "2030-01-01T00:00:03Z",
        ),
    ] {
        db.execute(
            "INSERT INTO messages(id, session_id, role, content, context_flow, created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            rusqlite::params![id, session, role, content, flow, at],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO sub_agent_history(sub_agent_id, session_id, message_id, rounds, duration_ms, content, created_at) VALUES('sa1', ?1, 'm3', 2, 40, '\"done\"', '2030-01-01T00:00:04Z')",
        [&session],
    )
    .unwrap();

    let flow_path = |index: &str| format!("/api/sessions/{session}/messages/{index}/context-flow");
    // A message with no snapshot answers null, not an error.
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &flow_path("0"),
        Value::Null,
    )
    .await;
    assert_eq!(
        (status, &body["contextFlow"]),
        (200, &Value::Null),
        "{body}"
    );
    // The empty assistant placeholder is not visible, so the index that follows it is "hello".
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &flow_path("1"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["contextFlow"]["rounds"][0]["n"], 1);
    for (index, expected) in [("2", 404), ("-1", 400), ("abc", 400)] {
        let (status, body) = call(
            &client,
            &base,
            Some(&owner),
            "GET",
            &flow_path(index),
            Value::Null,
        )
        .await;
        assert_eq!(status, expected, "index {index}: {body}");
    }
    let (status, body) = call(
        &client,
        &base,
        Some(&intruder),
        "GET",
        &flow_path("1"),
        Value::Null,
    )
    .await;
    assert_eq!(
        status, 404,
        "another account must not read the snapshot: {body}"
    );
    assert!(body.get("contextFlow").is_none(), "{body}");

    let sub = |id: &str| format!("/api/sessions/{session}/sub-agents/{id}");
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &sub("sa1"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["subAgent"]["subAgentId"], "sa1");
    assert_eq!(body["subAgent"]["content"], "done");
    assert_eq!(body["subAgent"]["rounds"], 2);
    assert_eq!(body["subAgent"]["durationMs"], 40);
    assert_eq!(body["subAgent"]["messageId"], "m3");
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &sub("nope"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 404);
    let (status, body) = call(
        &client,
        &base,
        Some(&intruder),
        "GET",
        &sub("sa1"),
        Value::Null,
    )
    .await;
    assert_eq!(
        status, 404,
        "another account must not read the sub-agent: {body}"
    );
    assert!(body.get("subAgent").is_none(), "{body}");
}

#[tokio::test]
async fn restart_from_deletes_the_edited_message_and_everything_after_it() {
    let gateway = Gateway::start();
    let (client, base) = (client(), gateway.base.clone());
    let (status, _) = call(
        &client,
        &base,
        None,
        "POST",
        "/api/sessions/s/restart-from",
        json!({}),
    )
    .await;
    assert_eq!(status, 401);
    let (owner, intruder) = owner_and_intruder(&client, &base).await;
    let session = new_session(&client, &base, &owner).await;
    let db = gateway.db();
    for (id, role, content, at) in [
        ("r1", "user", "first", "2030-01-01T00:00:01Z"),
        ("r2", "assistant", "answer one", "2030-01-01T00:00:02Z"),
        ("r3", "user", "second", "2030-01-01T00:00:03Z"),
        ("r4", "assistant", "answer two", "2030-01-01T00:00:04Z"),
    ] {
        db.execute(
            "INSERT INTO messages(id, session_id, role, content, created_at) VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![id, session, role, content, at],
        )
        .unwrap();
    }
    let remaining = || -> Vec<String> {
        let mut statement = db
            .prepare("SELECT id FROM messages WHERE session_id = ?1 ORDER BY created_at, id")
            .unwrap();
        statement
            .query_map([&session], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let path = format!("/api/sessions/{session}/restart-from");
    let restart = |token: &str, body: Value| {
        let (client, base, path, token) =
            (client.clone(), base.clone(), path.clone(), token.to_owned());
        async move { call(&client, &base, Some(&token), "POST", &path, body).await }
    };

    let (status, body) = restart(&owner, json!({})).await;
    assert_eq!(
        status, 400,
        "a restart names the message it starts from: {body}"
    );
    let (status, body) = restart(&intruder, json!({"messageIndex": 2})).await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(
        remaining(),
        ["r1", "r2", "r3", "r4"],
        "another account must not delete"
    );
    let (status, _) = restart(&owner, json!({"messageIndex": 9})).await;
    assert_eq!(status, 404);
    let (status, body) = restart(
        &owner,
        json!({"messageIndex": 2, "expectedContent": "stale"}),
    )
    .await;
    assert_eq!(
        status, 409,
        "an edit of a changed message is refused: {body}"
    );
    assert_eq!(
        remaining(),
        ["r1", "r2", "r3", "r4"],
        "a refused restart deletes nothing"
    );

    // Index 3 is an assistant row, so the restart falls back to the user message before it.
    let (status, body) = restart(
        &owner,
        json!({"messageIndex": 3, "expectedContent": "second"}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["streaming"], false);
    assert_eq!(body["messages"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(remaining(), ["r1", "r2"]);

    // Counting from the end reaches the same fallback and clears the rest.
    let (status, body) = restart(&owner, json!({"messageFromEnd": 0})).await;
    assert_eq!(status, 200, "{body}");
    assert!(remaining().is_empty());
}

#[tokio::test]
async fn prewarm_reports_that_no_provider_session_is_warmed() {
    let gateway = Gateway::start();
    let (client, base) = (client(), gateway.base.clone());
    let (status, _) = call(
        &client,
        &base,
        None,
        "POST",
        "/api/chat/prewarm",
        json!({"sessionId": "s"}),
    )
    .await;
    assert_eq!(status, 401);
    let (owner, intruder) = owner_and_intruder(&client, &base).await;
    let session = new_session(&client, &base, &owner).await;
    let prewarm = |token: &str, body: Value| {
        let (client, base, token) = (client.clone(), base.clone(), token.to_owned());
        async move {
            call(
                &client,
                &base,
                Some(&token),
                "POST",
                "/api/chat/prewarm",
                body,
            )
            .await
        }
    };

    let (status, body) = prewarm(&owner, json!({})).await;
    assert_eq!(status, 400, "{body}");
    // The built-in provider has no CLI session to warm.
    let (status, body) = prewarm(&owner, json!({"sessionId": session, "provider": "jait"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "skipped");
    assert_eq!(body["reason"], "not-a-cli-provider");
    // This gateway starts provider sessions per turn, so a CLI provider is acknowledged but not warmed.
    let (status, body) = prewarm(&owner, json!({"sessionId": session, "provider": "codex"})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["status"], "skipped");
    // Neither an unknown session nor another account's session is acknowledged.
    let (status, _) = prewarm(&owner, json!({"sessionId": "nope", "provider": "codex"})).await;
    assert_eq!(status, 404);
    let (status, body) = prewarm(
        &intruder,
        json!({"sessionId": session, "provider": "codex"}),
    )
    .await;
    assert_eq!(status, 404, "{body}");
}

#[tokio::test]
async fn chat_usage_reports_owner_history_from_retained_context_flow() {
    let mut gateway = Gateway::start();
    let (client, base) = (client(), gateway.base.clone());
    let usage = "/api/chat/usage";
    assert_eq!(
        call(&client, &base, None, "GET", usage, Value::Null)
            .await
            .0,
        401
    );
    let (owner, intruder) = owner_and_intruder(&client, &base).await;
    let session = new_session(&client, &base, &owner).await;
    let intruder_session = new_session(&client, &base, &intruder).await;
    let day = (chrono::Utc::now().date_naive() - chrono::Days::new(1)).to_string();
    let timestamp = format!("{day}T12:00:00.000Z");
    let db = gateway.db();
    let priced = json!({"provider":" A ", "model":"p", "usageSummary":{"totalTokens":32,"cost":{"amount":0.125,"currency":"USD","basis":"configured-rates"}}, "rounds":[{"metrics":{"totalTokens":999}}]});
    let older = json!({"rounds": [
        {"metrics": {"promptTokens": "0x0b", "completionTokens": [7], "tokenUsageEstimated": "false"}},
        {"metrics": {"promptTokens": true, "completionTokens": "0b100", "tokenUsageEstimated": ""}},
        {"metrics": {"totalTokens": 2, "tokenUsageEstimated": []}},
        {"metrics": {"promptTokens": [true], "completionTokens": 900}},
        {"metrics": {"totalTokens": "999", "promptTokens": 400, "completionTokens": 500}},
        {"metrics": {"totalTokens": 9_007_199_254_740_992_u64}},
        {},
    ]});
    for (id, session, role, flow, at) in [
        (
            "priced",
            &session,
            "assistant",
            priced.to_string(),
            timestamp.as_str(),
        ),
        (
            "older",
            &session,
            "assistant",
            older.to_string(),
            timestamp.as_str(),
        ),
        (
            "invalid",
            &session,
            "assistant",
            "not JSON".into(),
            timestamp.as_str(),
        ),
        (
            "user",
            &session,
            "user",
            priced.to_string(),
            timestamp.as_str(),
        ),
        (
            "other",
            &intruder_session,
            "assistant",
            older.to_string(),
            timestamp.as_str(),
        ),
        (
            "future",
            &session,
            "assistant",
            priced.to_string(),
            "2999-01-01T00:00:00.000Z",
        ),
    ] {
        db.execute(
            "INSERT INTO messages(id, session_id, role, content, context_flow, created_at) VALUES(?1,?2,?3,'fixture',?4,?5)",
            rusqlite::params![id, session, role, flow, at],
        ).unwrap();
    }
    // A restart must import historical rows even when no trigger queued them.
    db.execute("DELETE FROM chat_usage_pending", []).unwrap();
    db.execute(
        "UPDATE chat_usage_refresh SET refreshed_at=NULL,before_id=NULL",
        [],
    )
    .unwrap();
    gateway.restart();
    let base = gateway.base.clone();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, data) =
                call(&client, &base, Some(&owner), "GET", usage, Value::Null).await;
            assert_eq!(status, 200, "{data}");
            if data["refreshedAt"].is_string() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("startup usage refresh");
    let result = client
        .get(format!("{base}{usage}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 200);
    assert_eq!(result.headers()["cache-control"], "private, no-store");
    let month: Value = result.json().await.unwrap();
    let buckets = month["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 30);
    let bucket = buckets.iter().find(|bucket| bucket["date"] == day).unwrap();
    assert_eq!(bucket["reportedTokens"].as_f64(), Some(37.0));
    assert_eq!(bucket["estimatedTokens"].as_f64(), Some(20.0));
    assert_eq!(month["trackedReplies"], 2);
    assert_eq!(month["providers"], json!(["A", "Unknown"]));
    let (status, week) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &format!("{usage}?period=week&end={day}&provider=A&model=p"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(week["buckets"].as_array().unwrap().len(), 7);
    assert_eq!(week["buckets"][6]["date"], day);
    assert_eq!(week["trackedReplies"], 1);
    assert_eq!(week["models"], json!(["p"]));
    assert_eq!(week["providers"], month["providers"]);
    let (status, quarter) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &format!("{usage}?period=quarter&model=missing"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(quarter["buckets"].as_array().unwrap().len(), 90);
    assert_eq!(quarter["trackedReplies"], 0);
    for (query, err) in [
        ("end=2025-02-29", "INVALID_END_DATE"),
        ("end=2999-01-01", "INVALID_END_DATE"),
        ("model=a&model=b", "INVALID_FILTER"),
    ] {
        assert_eq!(
            call(
                &client,
                &base,
                Some(&owner),
                "GET",
                &format!("{usage}?{query}"),
                Value::Null
            )
            .await,
            (400, json!({"error":err}))
        );
    }
    assert_eq!(
        month["costs"],
        json!([{"currency":"USD","amount":0.125,"replies":1}])
    );

    let (status, year) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &format!("{usage}?period=year"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200);
    let buckets = year["buckets"].as_array().unwrap();
    assert_eq!(buckets.len(), 12);
    let bucket = buckets
        .iter()
        .find(|bucket| bucket["date"] == format!("{}-01", &day[..7]))
        .unwrap();
    assert_eq!(bucket["reportedTokens"].as_f64(), Some(37.0));
    assert_eq!(bucket["estimatedTokens"].as_f64(), Some(20.0));
    let (status, other) = call(&client, &base, Some(&intruder), "GET", usage, Value::Null).await;
    assert_eq!(status, 200);
    let other_bucket = other["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|bucket| bucket["date"] == day)
        .unwrap();
    assert_eq!(other_bucket["reportedTokens"].as_f64(), Some(5.0));
    assert_eq!(other_bucket["estimatedTokens"].as_f64(), Some(20.0));
    assert_eq!(other["trackedReplies"], 1);
    assert_eq!(other["costs"], json!([]));
    assert_eq!(
        call(
            &client,
            &base,
            Some(&owner),
            "GET",
            &format!("{usage}?period=day"),
            Value::Null
        )
        .await,
        (400, json!({"error":"INVALID_PERIOD"}))
    );
    db.execute(
        "UPDATE messages SET context_flow='{}' WHERE id='priced'",
        [],
    )
    .unwrap();
    db.execute("DELETE FROM messages WHERE id='older'", [])
        .unwrap();
    let (_, invalidated) = call(&client, &base, Some(&owner), "GET", usage, Value::Null).await;
    assert_eq!(invalidated["trackedReplies"], 0);
    db.execute(
        "UPDATE messages SET context_flow=?1 WHERE id='priced'",
        [priced.to_string()],
    )
    .unwrap();
    gateway.restart();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let (status, data) = call(
                &client,
                &gateway.base,
                Some(&owner),
                "GET",
                usage,
                Value::Null,
            )
            .await;
            assert_eq!(status, 200, "{data}");
            if data["trackedReplies"] == 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("refresh queued edit on restart");
}

#[tokio::test]
async fn chat_transcript_summary_and_owner_tool_details_through_the_binary() {
    let gateway = Gateway::start();
    let client = client();
    let (owner, intruder) = owner_and_intruder(&client, &gateway.base).await;
    let session = new_session(&client, &gateway.base, &owner).await;
    let other_session = new_session(&client, &gateway.base, &owner).await;
    let full_output = "α".repeat(12_000);
    let output_arg = "argument".repeat(1500);
    let large_text = "A".repeat(540_000);
    {
        let db = gateway.db();
        let seed = |id: &str, role: &str, content: &str, calls: Value, time: &str| {
            db.execute(
                "INSERT INTO messages(id, session_id, role, content, tool_calls, created_at)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                rusqlite::params![id, session, role, content, calls.to_string(), time],
            )
            .unwrap();
        };
        seed(
            "user-sent-prompt",
            "user",
            "Inspect the output",
            json!([]),
            "2030-01-01T00:00:01Z",
        );
        seed(
            "stored-output",
            "assistant",
            &large_text,
            json!([
                {
                    "callId":"wide-result", "tool":"terminal.run", "status":"complete",
                    "args":{"reason":output_arg}, "output":full_output,
                    "data":{"executionId":"retained-execution", "privateBody":full_output},
                },
                {
                    "callId":"inline-image", "tool":"file.read", "status":"complete",
                    "args":{"path":"artifact.png"}, "output":full_output,
                }
            ]),
            "2030-01-01T00:00:02Z",
        );
        seed(
            "later-message",
            "assistant",
            &large_text,
            json!([]),
            "2030-01-01T00:00:03Z",
        );
    }

    let summary_media_type =
        "application/json, application/vnd.jait.chat-history-summary+json; q=1";
    let messages = format!("{}/api/sessions/{session}/messages", gateway.base);
    let get = |url: String| {
        client
            .get(url)
            .bearer_auth(&owner)
            .header("Accept", summary_media_type)
    };
    let tail = get(messages.clone())
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(tail.headers()["cache-control"], "private, no-store");
    let tail: Value = tail.json().await.unwrap();
    assert_eq!(tail["messages"].as_array().unwrap().len(), 1);
    assert_eq!(tail["messages"][0]["id"], format!("{session}-2"));
    assert_eq!(tail["total"], 3);
    assert_eq!(tail["hasMore"], true);
    let earlier: Value = get(format!("{messages}?before=2"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(earlier["hasMore"], false);
    assert_eq!(earlier["messages"][0]["id"], format!("{session}-0"));
    let assistant = &earlier["messages"][1];
    assert_eq!(assistant["historyRowId"], "stored-output");
    assert_eq!(assistant["toolCalls"][0]["detailsDeferred"], true);
    assert!(assistant["toolCalls"][0]["output"].as_str().unwrap().len() <= 2_048);
    assert!(
        assistant["toolCalls"][0]["args"]["reason"]
            .as_str()
            .unwrap()
            .len()
            <= 2_048
    );
    assert_eq!(
        assistant["toolCalls"][0]["data"]["executionId"],
        "retained-execution"
    );
    assert!(
        assistant["toolCalls"][0]["data"]
            .get("privateBody")
            .is_none()
    );
    assert_eq!(assistant["toolCalls"][1]["output"], full_output);

    let anchored: Value = get(format!("{messages}?start=1&limit=1"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(anchored["start"], 1);
    assert_eq!(anchored["end"], 2);
    assert_eq!(anchored["messages"][0], *assistant);
    let index: Value = get(format!("{messages}?view=prompt-index"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        index,
        json!({"prompts":[{
            "id":format!("{session}-0"), "index":0, "clientMessageId":"user-sent-prompt",
            "preview":"Inspect the output",
        }]})
    );

    let detail_url = format!("{messages}/stored-output/tool-call?callId=wide-result");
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
    assert_eq!(detail["toolCall"]["output"], full_output);
    assert_eq!(detail["toolCall"]["args"]["reason"], output_arg);
    assert_eq!(detail["toolCall"]["data"]["privateBody"], full_output);

    let legacy: Value = client
        .get(&messages)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(legacy["messages"][1].get("historyRowId").is_none());
    assert_eq!(legacy["messages"][1]["toolCalls"][0], detail["toolCall"]);
    assert_eq!(client.get(&detail_url).send().await.unwrap().status(), 401);
    for (url, token) in [
        (detail_url, &intruder),
        (
            format!("{messages}/stored-output/tool-call?callId=missing"),
            &owner,
        ),
        (
            format!(
                "{}/api/sessions/{other_session}/messages/stored-output/tool-call?callId=wide-result",
                gateway.base
            ),
            &owner,
        ),
    ] {
        assert_eq!(
            client
                .get(url)
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
}

#[path = "chat/recovery.rs"]
mod recovery;

#[path = "chat/conversation.rs"]
mod conversation;

#[tokio::test]
async fn selected_provider_stream_closes_on_chat_cancel() {
    use futures_util::{StreamExt, stream};
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let model = axum::Router::new().route("/v1/chat/completions", axum::routing::post(move |axum::Json(body): axum::Json<Value>| async move {
        let (held, closed) = tokio::sync::oneshot::channel::<()>();
        tx.send((body, closed)).await.unwrap();
        let first = stream::once(async { Ok::<_, std::convert::Infallible>("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"provider-fragment\"}}]}\n\n") });
        let stall = stream::once(async move {
            let _held = held;
            std::future::pending().await
        });
        ([("content-type", "text/event-stream")], axum::body::Body::from_stream(first.chain(stall)))
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start();
    let client = client();
    let base = &gateway.base;
    let (owner, _) = owner_and_intruder(&client, base).await;
    let (status, _) = call(&client, base, Some(&owner), "PATCH", "/api/auth/settings", json!({
        "api_keys":{"OPENAI_BASE_URL":format!("http://{address}/v1"),"OPENAI_API_KEY":"test-key"},
        "selected_model":"fixture-model"
    })).await;
    assert_eq!(status, 200);
    let session = new_session(&client, base, &owner).await;
    let mut response = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&owner)
        .json(&json!({"sessionId":session,"content":"Stream until stopped"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        let (body, closed) = rx.recv().await.unwrap();
        assert_eq!(body["model"], "fixture-model");
        assert_eq!(body["stream"], true);
        let mut bytes = Vec::new();
        while !String::from_utf8_lossy(&bytes).contains("provider-fragment") {
            bytes.extend_from_slice(
                &response
                    .chunk()
                    .await
                    .unwrap()
                    .expect("missing provider delta"),
            );
        }
        let (status, result) = call(
            &client,
            base,
            Some(&owner),
            "POST",
            "/api/chat/cancel",
            json!({"sessionId":session}),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(result["cancelled"], true);
        closed.await.expect_err("provider stream should be dropped");
    })
    .await
    .expect("stream or cancellation stalled");
    task.abort();
}
