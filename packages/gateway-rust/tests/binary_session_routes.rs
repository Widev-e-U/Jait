//! Session sub-routes through the production binary.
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
        Self::start_with_env(&[])
    }

    fn start_with_env(env: &[(&str, &str)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-session-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        Self::start_in(directory, env)
    }

    fn start_in(directory: PathBuf, env: &[(&str, &str)]) -> Self {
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
            .envs(env.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut ready = Some(tx);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if ready.is_some()
                    && let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value["event"] == "gateway.ready"
                    && let Some(sender) = ready.take()
                {
                    let _ = sender.send(value["address"].as_str().unwrap_or("").to_owned());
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
async fn gateway_schedules_database_retention_using_host_policy() {
    let gateway = Gateway::start_with_env(&[
        ("JAIT_SEARCH_INDEX_CLEANUP_ENABLED", "false"),
        ("JAIT_RETENTION_STALE_SESSION_DAYS", "30"),
        ("JAIT_RETENTION_INITIAL_DELAY_MS", "25"),
        ("JAIT_RETENTION_INTERVAL_MS", "250"),
    ]);
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    db.execute_batch(
        "INSERT INTO sessions (id, created_at, last_active_at, viewed_at) VALUES
         ('stale', '2000-01-01', '2000-01-01', NULL),
         ('recently-viewed', '2000-01-01', '2000-01-01', '9999-01-01');",
    )
    .unwrap();
    let status = |session: &str| -> String {
        db.query_row(
            "SELECT status FROM sessions WHERE id = ?",
            [session],
            |row| row.get(0),
        )
        .unwrap()
    };
    let wait_for_archive = |session: &'static str| async move {
        tokio::time::timeout(Duration::from_secs(5), async {
            while status(session) != "archived" {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("retention did not archive session {session}"));
    };
    wait_for_archive("stale").await;

    db.execute(
        "INSERT INTO sessions (id, created_at, last_active_at)
         VALUES ('contended', '2000-01-01', '2000-01-01')",
        [],
    )
    .unwrap();
    let write_lock =
        rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
            .unwrap();
    tokio::time::sleep(Duration::from_millis(650)).await;
    assert_eq!(status("contended"), "active");
    write_lock.rollback().unwrap();

    wait_for_archive("contended").await;
    assert_eq!(status("recently-viewed"), "active");
}

#[cfg(unix)]
#[tokio::test]
async fn gateway_skips_disabled_retention_and_cancels_the_initial_delay_on_shutdown() {
    for (enabled, initial_delay) in [("false", "25"), ("true", "60000")] {
        let mut gateway = Gateway::start_with_env(&[
            ("JAIT_RETENTION_ENABLED", enabled),
            ("JAIT_SEARCH_INDEX_CLEANUP_ENABLED", "false"),
            ("JAIT_RETENTION_INITIAL_DELAY_MS", initial_delay),
            ("JAIT_RETENTION_INTERVAL_MS", "25"),
        ]);
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute_batch(
            "INSERT INTO sessions (id, created_at, last_active_at)
             VALUES ('stale', '2000-01-01', '2000-01-01');",
        )
        .unwrap();
        if enabled == "false" {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        // SAFETY: this test owns the child and has not reaped it.
        assert_eq!(
            unsafe { libc::kill(gateway.child.id() as i32, libc::SIGTERM) },
            0
        );
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(status) = gateway.child.try_wait().unwrap() {
                    assert!(status.success(), "gateway shutdown returned {status}");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("retention must not hold shutdown open until the scheduled time");
        let status: String = db
            .query_row(
                "SELECT status FROM sessions WHERE id = 'stale'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(status, "active");
    }
}

#[tokio::test]
async fn session_sub_routes_are_owned_through_the_binary() {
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
            let loop_read = method == reqwest::Method::GET && path.ends_with("/loop");
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            if path == "/api/sessions/agent-chats"
                || path == "/api/sessions/last-active"
                || path == "/api/sessions/streaming"
                || path == "/api/tools/sessions.list"
                || path == "/api/tools/sessions.status"
                || path.starts_with("/api/tools/sessions.status?")
                || (status == 200 && (path.ends_with("/runtime") || loop_read))
            {
                assert_eq!(
                    response.headers()[reqwest::header::CACHE_CONTROL],
                    "private, no-store"
                );
            }
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    let (_, s) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    let id = s["id"].as_str().unwrap().to_owned();
    let o = owner.clone();
    let x = other.clone();

    // Owner-scoped lookups.
    let (st, b) = call(M::GET, "/api/sessions/last-active".into(), o.clone(), None).await;
    assert_eq!(
        (st, b["session"]["id"].as_str()),
        (200, Some(id.as_str())),
        "{b}"
    );
    let (st, b) = call(M::GET, "/api/sessions/last-active".into(), x.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b, json!({"session":null}));
    let (st, b) = call(M::GET, "/api/sessions/streaming".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["sessionIds"], json!([]));
    let (st, b) = call(M::GET, "/api/tools/sessions.list".into(), o.clone(), None).await;
    assert!(st == 200 && b.to_string().contains(&id), "{b}");
    let (st, b) = call(M::GET, "/api/tools/sessions.list".into(), x.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert!(!b.to_string().contains(&id), "{b}");
    let status_path = format!("/api/tools/sessions.status?sessionId={id}");
    let (st, b) = call(M::GET, status_path.clone(), o.clone(), None).await;
    assert!(st == 200 && b["id"] == id.as_str(), "{b}");
    let list = "/api/tools/sessions.list";
    let status = "/api/tools/sessions.status";
    for (path, token, expected) in [
        (list, &o, 200),
        (list, &x, 200),
        (status_path.as_str(), &o, 200),
        (status_path.as_str(), &x, 404),
        (status, &o, 400),
    ] {
        let (st, body) = call(M::HEAD, path.into(), token.clone(), None).await;
        assert_eq!(st, expected, "{path}");
        assert_eq!(body, "", "{path}");
    }
    for path in [list, status_path.as_str()] {
        for method in [M::GET, M::HEAD] {
            let response = client
                .request(method.clone(), url(path))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 401);
            assert_eq!(
                response.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store"
            );
            if method == M::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            }
        }
    }
    let (st, _) = call(M::GET, status_path, x.clone(), None).await;
    assert_eq!(st, 404);
    let (st, _) = call(M::GET, "/api/tools/sessions.status".into(), o.clone(), None).await;
    assert_eq!(st, 400);

    let unread = "/api/sessions/unread-count";
    assert_eq!(client.get(url(unread)).send().await.unwrap().status(), 401);
    let check_count = |token: String, expected: u64| {
        let request = client.get(url(unread)).bearer_auth(token);
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(
                response.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store"
            );
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"count":expected})
            );
        }
    };
    check_count(o.clone(), 0).await;
    // Make the last view older than the existing activity without advancing the clock.
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE sessions SET viewed_at='2000-01-01T00:00:00.000Z' WHERE id=?1",
                [&id],
            )
            .unwrap(),
            1
        );
    }
    check_count(o.clone(), 1).await;
    check_count(x.clone(), 0).await;

    // Viewed and title generation.
    let (st, b) = call(
        M::POST,
        format!("/api/sessions/{id}/viewed"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    check_count(o.clone(), 0).await;
    let (st, _) = call(
        M::POST,
        format!("/api/sessions/{id}/viewed"),
        x.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::POST,
        format!("/api/sessions/{id}/viewed"),
        o.clone(),
        Some(json!({"lastActiveAt":"nope"})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = call(
        M::POST,
        format!("/api/sessions/{id}/generate-title"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);

    // Messages, runtime, plan, loop, cancel, steer, fork, approve.
    let (st, b) = call(
        M::GET,
        format!("/api/sessions/{id}/messages"),
        o.clone(),
        None,
    )
    .await;
    assert!(
        st == 200 && b["total"] == 0 && b["streaming"] == false,
        "{b}"
    );
    let (st, b) = call(
        M::GET,
        format!("/api/sessions/{id}/runtime"),
        o.clone(),
        None,
    )
    .await;
    assert!(st == 200 && b["running"] == false, "{b}");
    let (st, b) = call(M::GET, format!("/api/sessions/{id}/plan"), o.clone(), None).await;
    assert_eq!(st, 404, "{b}");
    let (st, b) = call(M::GET, format!("/api/sessions/{id}/loop"), o.clone(), None).await;
    assert!(st == 200 && b["loop"].is_null(), "{b}");
    assert_eq!(b["history"], json!([]));
    let (st, _) = call(
        M::POST,
        format!("/api/sessions/{id}/loop"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::POST,
        format!("/api/sessions/{id}/cancel"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 200 && b["cancelled"] == false, "{b}");
    let (st, b) = call(
        M::POST,
        "/api/chat/cancel".into(),
        o.clone(),
        Some(json!({"sessionId":id})),
    )
    .await;
    assert_eq!((st, b), (200, json!({"ok":true,"cancelled":false})));
    let (st, _) = call(
        M::POST,
        format!("/api/sessions/{id}/steer"),
        o.clone(),
        Some(json!({"message":"x"})),
    )
    .await;
    assert_eq!(st, 409);
    let (st, _) = call(
        M::POST,
        format!("/api/sessions/{id}/approve"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::POST,
        format!("/api/sessions/{id}/fork"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    assert_ne!(b["id"], id.as_str());
    assert_eq!(b["userId"], s["userId"]);

    // Every one of these must be invisible to another user.
    for (m, p, body) in [
        (M::GET, format!("/api/sessions/{id}/messages"), None),
        (M::GET, format!("/api/sessions/{id}/runtime"), None),
        (M::GET, format!("/api/sessions/{id}/plan"), None),
        (
            M::POST,
            format!("/api/sessions/{id}/plan/reject"),
            Some(json!({})),
        ),
        (M::GET, format!("/api/sessions/{id}/loop"), None),
        (M::POST, format!("/api/sessions/{id}/loop"), Some(json!({}))),
        (
            M::POST,
            format!("/api/sessions/{id}/cancel"),
            Some(json!({})),
        ),
        (
            M::POST,
            format!("/api/sessions/{id}/steer"),
            Some(json!({"message":"x"})),
        ),
        (M::POST, format!("/api/sessions/{id}/fork"), Some(json!({}))),
        (
            M::POST,
            "/api/chat/cancel".into(),
            Some(json!({"sessionId":id})),
        ),
        (M::GET, format!("/api/sessions/{id}/trajectory"), None),
        (M::GET, format!("/api/sessions/{id}/stream"), None),
        (M::GET, format!("/api/sessions/{id}/events"), None),
    ] {
        let (st, b) = call(m.clone(), p.clone(), x.clone(), body).await;
        assert_eq!(st, 404, "{m} {p} {b}");
    }

    // A check-bearing goal imported from Node can be paused but must not be
    // rewritten or accepted without evaluating its configured checks.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let user_id = s["userId"].as_str().unwrap();
    let loop_service =
        jait_gateway::services::chat_loops::ChatLoopService::new(&db, Default::default());
    // A user stop also pauses an active goal between turns. Another
    // account cannot pause it, and stopping twice has no extra effect.
    let alternate = b["id"].as_str().unwrap();
    loop_service
        .goal(
            alternate,
            Some(&json!("Check stopping")),
            Some(&json!(["no further turns"])),
            Some(user_id),
        )
        .unwrap();
    let cancel_path = format!("/api/sessions/{alternate}/cancel");
    let (st, _) = call(M::POST, cancel_path.clone(), x.clone(), Some(json!({}))).await;
    assert_eq!(st, 404);
    let read = || loop_service.get(alternate, Some(user_id)).unwrap().unwrap();
    assert_eq!(read().status, "running");
    let (st, stopped) = call(M::POST, cancel_path.clone(), o.clone(), Some(json!({}))).await;
    assert_eq!((st, stopped), (200, json!({"ok":true,"cancelled":false})));
    let paused = read();
    assert_eq!(paused.status, "paused");
    assert_eq!(
        call(M::POST, cancel_path, o.clone(), Some(json!({})))
            .await
            .0,
        200
    );
    assert_eq!(read().revision, paused.revision);

    // An entry on hold isn't runnable. This seeds state without asking the
    // live queue dispatcher to drain the fixture into an unconfigured model.
    let session_state = jait_gateway::services::json_state::SessionStateService::new(&db);
    for (held, expected) in [(true, "idle"), (false, "queued")] {
        session_state
            .set(
                alternate,
                &serde_json::Map::from_iter([(
                    "queued_messages".into(),
                    json!([{"id":"held-1","content":"check queue","held":held}]),
                )]),
            )
            .unwrap();
        let (st, runtime) = call(
            M::GET,
            format!("/api/sessions/{alternate}/runtime"),
            o.clone(),
            None,
        )
        .await;
        assert_eq!(
            (st, runtime),
            (
                200,
                json!({"running":false,"startedAt":null,"state":expected})
            )
        );
    }
    session_state
        .set(
            alternate,
            &serde_json::Map::from_iter([("queued_messages".into(), Value::Null)]),
        )
        .unwrap();

    let goal = loop_service
        .goal(
            &id,
            Some(&json!("verify the change")),
            Some(&json!(["tests pass"])),
            Some(user_id),
        )
        .unwrap();
    let mut checkpoint = json!({
        "revision": goal.revision, "outcome":"continue", "summary":"Progress",
        "nextMessage":"Keep working", "evidence":["a".repeat(2001)]
    });
    assert!(
        loop_service
            .prepare_review(&id, &checkpoint, Some(user_id))
            .is_err()
    );
    checkpoint["evidence"] = json!([]);
    let review = loop_service
        .prepare_review(&id, &checkpoint, Some(user_id))
        .unwrap();
    let original_goal_id: String = db
        .query_row(
            "SELECT json_extract(metadata, '$.loop.id') FROM sessions WHERE id=?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    // A replacement loaded at the same revision cannot inherit another goal's review.
    db.execute(
        "UPDATE sessions SET metadata=json_set(metadata, '$.loop.id', 'restored-goal') WHERE id=?1",
        [&id],
    )
    .unwrap();
    let error = loop_service.commit_review(review).unwrap_err();
    assert!(error.contains("Loop changed or is stopped"), "{error}");
    assert_eq!(
        loop_service
            .get(&id, Some(user_id))
            .unwrap()
            .unwrap()
            .revision,
        goal.revision
    );
    db.execute(
        "UPDATE sessions SET metadata=json_set(metadata, '$.loop.id', ?1) WHERE id=?2",
        rusqlite::params![original_goal_id, id],
    )
    .unwrap();
    let review = loop_service
        .prepare_review(&id, &checkpoint, Some(user_id))
        .unwrap();
    let checks = json!([
        {"id":"agent-1", "source":"agent", "command":"bun test"},
        {"id":"user-1", "source":"user", "command":"hidden-test-fixture", "hidden":true}
    ]);
    let guard = json!({"hash":"fixture", "fileCount":1});
    db.execute(
        "UPDATE sessions SET metadata=json_set(metadata,          '$.loop.checks',json(?1), '$.loop.guard',json(?2), '$.loop.workspaceRoot',?3) WHERE id=?4",
        rusqlite::params![checks.to_string(), guard.to_string(), gateway.directory.to_str(), id],
    )
    .unwrap();
    // Adding verification requirements at the same revision invalidates an in-flight review.
    let error = loop_service.commit_review(review).unwrap_err();
    assert!(error.contains("Loop changed or is stopped"), "{error}");
    assert!(!error.contains("hidden-test-fixture"));
    let completion = json!({
        "revision": goal.revision, "outcome":"complete", "summary":"Done", "evidence":["Claimed pass"]
    });
    let error = loop_service
        .prepare_review(&id, &completion, Some(user_id))
        .err()
        .expect("a check-bearing goal cannot be sent for model review yet");
    assert!(error.contains("requires verification checks"), "{error}");
    let error = loop_service
        .check_unmonitored(&id, &completion, Some(user_id))
        .unwrap_err();
    assert!(error.contains("requires verification checks"), "{error}");
    let error = loop_service
        .goal(
            &id,
            Some(&json!("replacement")),
            Some(&json!(["pass"])),
            Some(user_id),
        )
        .unwrap_err();
    assert!(
        error.contains("user-defined checks that have not passed"),
        "{error}"
    );
    let model_view = loop_service.get(&id, Some(user_id)).unwrap().unwrap();
    assert!(
        !serde_json::to_string(&model_view)
            .unwrap()
            .contains("hidden-test-fixture")
    );
    let loop_path = format!("/api/sessions/{id}/loop");
    let (st, b) = call(M::GET, loop_path.clone(), x.clone(), None).await;
    assert_eq!(st, 404, "{b}");
    assert!(!b.to_string().contains("hidden-test-fixture"));
    let (st, b) = call(M::GET, loop_path.clone(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["loop"]["checks"], checks);
    assert_eq!(b["loop"]["guard"], guard);
    assert_eq!(
        b["loop"]["workspaceRoot"].as_str(),
        gateway.directory.to_str()
    );
    let (st, b) = call(
        M::POST,
        loop_path.clone(),
        x,
        Some(json!({"action":"pause"})),
    )
    .await;
    assert_eq!(st, 404, "{b}");
    assert!(!b.to_string().contains("hidden-test-fixture"));
    let (st, b) = call(
        M::POST,
        loop_path.clone(),
        o.clone(),
        Some(json!({"action":"pause"})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["loop"]["status"], "paused");
    assert_eq!(b["loop"]["revision"].as_f64(), Some(goal.revision + 1.0));
    assert_eq!(b["loop"]["checks"], checks);
    assert_eq!(b["loop"]["guard"], guard);
    assert_eq!(
        b["loop"]["workspaceRoot"].as_str(),
        gateway.directory.to_str()
    );
    let (st, b) = call(M::POST, loop_path, o, Some(json!({"action":"resume"}))).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["loop"]["status"], "running");
    assert_eq!(b["loop"]["revision"].as_f64(), Some(goal.revision + 2.0));
    assert_eq!(b["loop"]["checks"], checks);
    assert_eq!(b["loop"]["guard"], guard);
    let model_view = loop_service.get(&id, Some(user_id)).unwrap().unwrap();
    assert!(
        !serde_json::to_string(&model_view)
            .unwrap()
            .contains("hidden-test-fixture")
    );
    let metadata: String = db
        .query_row("SELECT metadata FROM sessions WHERE id=?1", [&id], |row| {
            row.get(0)
        })
        .unwrap();
    let metadata: Value = serde_json::from_str(&metadata).unwrap();
    assert_eq!(metadata["loop"]["status"], "running");
    assert_eq!(metadata["loop"]["checks"], checks);
    assert_eq!(metadata["loop"]["guard"], guard);
    assert_eq!(
        metadata["loop"]["workspaceRoot"].as_str(),
        gateway.directory.to_str()
    );

    // A cached denial must never mask a later authorized snapshot.
    for (session, token, status) in [
        (id.as_str(), None, 401),
        (id.as_str(), Some(&other), 404),
        ("missing-session", Some(&owner), 404),
    ] {
        let mut request = client.get(url(&format!("/api/sessions/{session}/stream")));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let denied = request.send().await.unwrap();
        assert_eq!(denied.status(), status);
        assert_eq!(denied.headers()["cache-control"], "no-store");
        let body = denied.json::<Value>().await.unwrap();
        assert!(body.get("messages").is_none());
        assert!(body.get("snapshot").is_none());
    }

    // Event streams are SSE for the owner; read only the response head.
    for tail in ["stream", "events", "trajectory"] {
        let r = client
            .get(url(&format!("/api/sessions/{id}/{tail}")))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{tail}");
        let kind = r.headers()["content-type"].to_str().unwrap().to_owned();
        assert!(kind.starts_with("text/event-stream"), "{tail} {kind}");
    }

    // A corrupt approval ends replay at the last safe cursor.
    for (browser, field, replacement) in [
        (false, "requestId"),
        (false, "tool"),
        (true, "request_id"),
        (true, "call_id"),
        (true, "tool"),
    ]
    .into_iter()
    .flat_map(|(browser, field)| {
        [None, Some(json!(7)), Some(json!(" \t"))]
            .into_iter()
            .map(move |value| (browser, field, value))
    })
    .chain([(false, "args", None), (true, "args", None)])
    {
        let (status, session) = call(
            M::POST,
            "/api/sessions".into(),
            owner.clone(),
            Some(json!({})),
        )
        .await;
        assert_eq!(status, 201);
        let replay_id = session["id"].as_str().unwrap();
        let call_id = if browser { "original" } else { "approval-ok" };
        let valid = if browser {
            json!({"type":"approval_required","call_id":call_id,"request_id":"ok",
                "tool":"fixture","args":null})
        } else {
            json!({"type":"tool.approval-required","sessionId":replay_id,
                "tool":"fixture","args":null,"requestId":"ok"})
        };
        let mut invalid = valid.clone();
        invalid["marker"] = json!("private-marker");
        invalid["args"] = json!("private-marker");
        if let Some(value) = replacement {
            invalid[field] = value;
        } else {
            invalid.as_object_mut().unwrap().remove(field);
        }
        let later = json!({"type":"token","content":"later"});
        for (index, payload) in [valid, invalid, later].iter().enumerate() {
            db.execute(
                "INSERT INTO session_events(session_id, log_id, type, payload, created_at)
                 VALUES(?1, ?2, 'rust.chat.stream', ?3, 1700000000000)",
                rusqlite::params![replay_id, (index + 1) as i64, payload.to_string()],
            )
            .unwrap();
        }
        for route in ["events", "trajectory"] {
            let replay = |token: &str| {
                client
                    .get(url(&format!("/api/sessions/{replay_id}/{route}")))
                    .bearer_auth(token)
                    .header("last-event-id", "0")
                    .send()
            };
            let denied = replay(&other).await.unwrap();
            assert_eq!(denied.status(), 404);
            let body = denied.text().await.unwrap();
            assert!(!body.contains("fixture") && !body.contains("private-marker"));
            let response = replay(&owner).await.unwrap();
            assert_eq!(response.status(), 200);
            let body = response.text().await.unwrap();
            let (first, rest) = body.split_once("\n\n").unwrap();
            let data = first.strip_prefix("id: 1\ndata: ").unwrap();
            let frame: Value = serde_json::from_str(data).unwrap();
            let mut expected = json!({"type":"approval_required","call_id":call_id,"request_id":"ok",
                "tool":"fixture","args":null});
            if route == "trajectory" {
                assert!(frame["ts"].is_u64());
                assert_eq!(
                    frame,
                    json!({"type":"trajectory_event","log_id":1,"ts":frame["ts"],
                "replay":true,"payload":expected})
                );
            } else {
                expected["replay"] = json!(true);
                assert_eq!(frame, expected);
            }
            assert_eq!(rest, "data: {\"type\":\"replay_required\"}\n\n");
        }
    }

    let (status, foreign) = call(
        M::POST,
        "/api/sessions".into(),
        other.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 201);
    let now = s["createdAt"].as_str().unwrap();
    let foreign_id = foreign["id"].as_str().unwrap();
    let foreign_owner = foreign["userId"].as_str().unwrap();
    for (profile, owner, session) in [
        ("owned-profile", user_id, id.as_str()),
        ("foreign-profile", foreign_owner, id.as_str()),
        ("foreign-chat", user_id, foreign_id),
    ] {
        db.execute(
            "INSERT INTO persona_agents (id,user_id,data,updated_at) VALUES (?1,?2,?3,?4)",
            rusqlite::params![
                profile,
                owner,
                json!({"chatSessionId":session}).to_string(),
                now
            ],
        )
        .unwrap();
    }
    let reply = "Reply ".repeat(60);
    for (message, role, content) in [
        ("agent-01", "user", "Question"),
        ("agent-02", "assistant", reply.as_str()),
        ("agent-03", "tool", "Tool output"),
        ("agent-04", "assistant", " "),
    ] {
        db.execute(
            "INSERT INTO messages (id,session_id,role,content,created_at) VALUES (?1,?2,?3,?4,?5)",
            rusqlite::params![message, id, role, content, now],
        )
        .unwrap();
    }
    let agent_chats = "/api/sessions/agent-chats";
    let unauthenticated = client.get(url(agent_chats)).send().await.unwrap();
    assert_eq!(unauthenticated.status(), 401);
    assert_eq!(
        unauthenticated.headers()[reqwest::header::CACHE_CONTROL],
        "private, no-store"
    );
    let denied = client.head(url(agent_chats)).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert_eq!(
        denied.headers()[reqwest::header::CACHE_CONTROL],
        "private, no-store"
    );
    assert!(denied.bytes().await.unwrap().is_empty());
    for token in [&owner, &other] {
        let (status, body) = call(M::HEAD, agent_chats.into(), token.clone(), None).await;
        assert_eq!(status, 200);
        assert_eq!(body, "");
    }
    let (status, listed) = call(M::GET, agent_chats.into(), owner.clone(), None).await;
    assert_eq!(status, 200);
    assert_eq!(listed["sessions"].as_array().unwrap().len(), 1);
    let (status, current) = call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
    assert_eq!(status, 200);
    assert_eq!(
        listed["sessions"][0],
        json!({
            "id": id, "createdAt": current["createdAt"], "lastActiveAt": current["lastActiveAt"],
            "viewedAt": current["viewedAt"], "metadata": current["metadata"], "preview": "Reply ".repeat(40),
        })
    );
    let (status, listed) = call(M::GET, agent_chats.into(), other, None).await;
    assert_eq!((status, listed), (200, json!({"sessions":[]})));
    db.execute(
        "UPDATE sessions SET status = 'archived' WHERE id = ?1",
        [&id],
    )
    .unwrap();
    let (status, listed) = call(M::GET, agent_chats.into(), owner, None).await;
    assert_eq!((status, listed), (200, json!({"sessions":[]})));
}

#[tokio::test]
async fn fresh_chat_context_is_saved_and_enforced_through_the_binary() {
    let (prompts, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(request): axum::Json<Value>| {
            let prompts = prompts.clone();
            async move {
                prompts.send(request).unwrap();
                (
                    [("content-type", "text/event-stream")],
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"Teal verdict\"},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: [DONE]\n\n",
                    ),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let sessions = format!("{}/api/sessions", gateway.base);
    let registration: Value = client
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
    let token = registration["access_token"].as_str().unwrap();
    let settings = client.patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"test-key"}, "selected_model":"test-model"}))
        .send().await.unwrap();
    assert_eq!(settings.status(), 200);
    let create = |body: Value| client.post(&sessions).bearer_auth(token).json(&body).send();
    let denied = client
        .post(&sessions)
        .json(&json!({"contextMode":"fresh"}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 401);
    let unsupported = create(json!({"contextMode":"unsupported","name":"Invalid chat"}))
        .await
        .unwrap();
    assert_eq!(unsupported.status(), 400);
    let duplicate = client
        .post(&sessions)
        .bearer_auth(token)
        .header("Content-Type", "application/json")
        .body(r#"{"contextMode":"fresh","contextMode":"normal","name":"Invalid chat"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(duplicate.status(), 400);

    let ordinary: Value = create(json!({"name":"Earlier chat"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let fresh: Value = create(json!({"contextMode":"fresh","name":"Fresh review"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let marked: String = db
        .query_row("SELECT session_id FROM fresh_chat_contexts", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(fresh["id"], marked);
    let invalid_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE name='Invalid chat'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(invalid_count, 0);
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('earlier-message',?1,'user','Saffron decision','2026-01-01')",
        [ordinary["id"].as_str().unwrap()],
    )
    .unwrap();

    db.execute(
        "INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
         VALUES('earlier-memory','contact','Cinnabar preference','agent',?1,'chat','2026-01-01','2026-01-01')",
        [ordinary["id"].as_str().unwrap()],
    ).unwrap();

    let search = |chat: &Value, auth: &str, query: &str| {
        client
            .post(format!("{}/api/tools/execute", gateway.base))
            .bearer_auth(auth)
            .json(&json!({"tool":"session.search","sessionId":chat["id"],"input":{"query":query}}))
            .send()
    };
    let normal: Value = search(&ordinary, token, "Saffron")
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let limited: Value = search(&fresh, token, "Saffron")
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(normal["data"]["results"][0]["id"], "earlier-message");
    assert_eq!(limited["ok"], true, "{limited}");
    assert_eq!(limited["data"]["results"], json!([]));

    let held = "Earlier chat queued detail";
    client
        .patch(format!(
            "{sessions}/{}/state",
            ordinary["id"].as_str().unwrap()
        ))
        .bearer_auth(token)
        .json(&json!({"queued_messages":[{"id":"earlier-queued","content":held,"held":true}]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let status = || {
        client
            .post(format!("{}/api/tools/execute", gateway.base))
            .bearer_auth(token)
            .json(&json!({
                "tool":"chat.control",
                "sessionId":fresh["id"],
                "input":{"action":"status","sessionId":ordinary["id"]},
                "consentTimeoutMs":10000
            }))
    };
    let blocked: Value = status()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(blocked["ok"], false, "{blocked}");
    assert_eq!(
        blocked["message"],
        "A fresh chat can inspect other chats after its first completed answer."
    );
    assert!(blocked["data"].is_null());

    let response = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(token)
        .json(&json!({"sessionId":fresh["id"],"content":"Review the new notes."}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(response.contains("\"type\":\"done\""), "{response}");
    let sent = requests.try_recv().unwrap()["messages"].to_string();
    assert!(sent.contains("Review the new notes."));
    assert!(!sent.contains("Saffron decision"));
    assert!(!sent.contains("Cinnabar preference"));
    model_task.abort();

    let saved: Value = search(&ordinary, token, "Teal")
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["data"]["results"][0]["sessionId"], fresh["id"]);

    let call = tokio::spawn(status().send());
    let approval = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let pending: Value = client
                .get(format!("{}/api/consent/pending", gateway.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(request) = pending["requests"].as_array().unwrap().first() {
                break request.clone();
            }
            assert!(!call.is_finished(), "status finished before review");
            tokio::time::sleep(Duration::from_millis(32)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(approval["toolName"], "chat.control");
    assert_eq!(approval["sessionId"], fresh["id"]);
    assert_eq!(approval["individualApproval"], true);
    client
        .post(format!(
            "{}/api/consent/{}/approve",
            gateway.base,
            approval["id"].as_str().unwrap()
        ))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let reviewed: Value = call
        .await
        .unwrap()
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reviewed["ok"], true, "{reviewed}");
    assert_eq!(reviewed["data"]["queued"][0]["content"], held);

    let register = format!("{}/api/auth/register", gateway.base);
    let mut account = json!({"username":"other","password":"other-pass-123"});
    let uninvited = client.post(&register).json(&account).send().await.unwrap();
    assert_eq!(uninvited.status(), 403);
    let invite: Value = client
        .post(format!("{}/api/auth/invitations", gateway.base))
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
    account["invitation"] = invite["invitation"].clone();
    let other: Value = client
        .post(&register)
        .json(&account)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap();
    let foreign = search(&fresh, other_token, "Teal").await.unwrap();
    assert_eq!(foreign.status(), 404);
}

#[tokio::test]
async fn isolated_chat_context_stays_private_through_the_binary() {
    let (writer, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(request): axum::Json<Value>| {
            let writer = writer.clone();
            async move {
                writer.send(request).unwrap();
                (
                    [("content-type", "text/event-stream")],
                    concat!(
                        "data: {\"choices\":[{\"delta\":{\"content\":\"Malachite result\"},\"finish_reason\":\"stop\"}]}\n\n",
                        "data: [DONE]\n\n",
                    ),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start();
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
    client.patch(url("auth/settings")).bearer_auth(token)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"test-key"}, "selected_model":"fixture-first"}))
        .send().await.unwrap().error_for_status().unwrap();
    let post =
        |path: &str, body: Value| client.post(url(path)).bearer_auth(token).json(&body).send();
    let ordinary: Value = post(
        "sessions",
        json!({"name":"Earlier chat","projectPath":gateway.directory}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let project = ordinary["projectId"].as_str().unwrap();
    let ordinary_id = ordinary["id"].as_str().unwrap();
    let isolated: Value = post(
        "sessions",
        json!({"contextMode":"isolated","projectId":project}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let id = isolated["id"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert!(
        db.query_row(
            "SELECT isolated_context FROM sessions WHERE id=?1",
            [id],
            |row| row.get::<_, bool>(0)
        )
        .unwrap()
    );
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('earlier-isolation-test',?1,'user','Saffron decision','2026-01-01')",
        [ordinary_id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
         VALUES('earlier-isolation-memory','contact','Cinnabar preference','agent',?1,'chat','2026-01-01','2026-01-01')",
        [ordinary_id],
    ).unwrap();

    for (model, prompt, reopened) in [
        ("fixture-first", "Keep this private note.", false),
        ("fixture-reopen", "Review the same conversation.", true),
    ] {
        let response = post(
            "chat",
            json!({"sessionId":id,"content":prompt,"provider":"jait","model":model}),
        )
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
        assert!(response.contains("\"type\":\"done\""), "{response}");
        let sent = requests.try_recv().unwrap();
        let messages = sent["messages"].to_string();
        assert_eq!(sent["model"], model);
        assert!(messages.contains(prompt));
        assert_eq!(messages.contains("Malachite result"), reopened);
        assert!(!messages.contains("Saffron decision"));
        assert!(!messages.contains("Cinnabar preference"));
    }
    model_task.abort();

    let inspect = |source: &str, tool: &str, input: Value| {
        post(
            "tools/execute",
            json!({
                "tool":tool,"sessionId":source,"input":input,"consentTimeoutMs":2000
            }),
        )
    };
    let search: Value = inspect(
        ordinary_id,
        "session.search",
        json!({"query":"Malachite","sessionId":id}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(search["data"]["results"], json!([]));
    let trace: Value = inspect(ordinary_id, "chat.traces", json!({"chatId":id}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(trace["ok"], false, "{trace}");
    assert_eq!(trace["data"]["found"], false);
    let status: Value = inspect(
        ordinary_id,
        "chat.control",
        json!({"action":"status","sessionId":id}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(status["ok"], false, "{status}");
    assert!(status["data"].is_null());

    let session_url = url(&format!("sessions/{id}"));
    let owner_history = client
        .get(format!("{session_url}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(owner_history.contains("Malachite result"));
    let denied_share = client
        .patch(format!("{session_url}/share"))
        .bearer_auth(token)
        .json(&json!({"sharedWithProject":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied_share.status(), 404);
    let denied_fork = post(&format!("sessions/{id}/fork?kind=manual"), json!({}))
        .await
        .unwrap();
    assert_eq!(denied_fork.status(), 404);

    let invite: Value = post("auth/invitations", json!({}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let member: Value = client.post(url("auth/register"))
        .json(&json!({"username":"member","password":"member-pass-123","invitation":invite["invitation"]}))
        .send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let member_token = member["access_token"].as_str().unwrap();
    post(
        &format!("projects/{project}/members"),
        json!({"username":"member"}),
    )
    .await
    .unwrap()
    .error_for_status()
    .unwrap();
    let ordinary_share = client
        .patch(url(&format!("sessions/{ordinary_id}/share")))
        .bearer_auth(token)
        .json(&json!({"sharedWithProject":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(ordinary_share.status(), 200);
    let shared = client
        .get(url(&format!("sessions/{ordinary_id}/messages")))
        .bearer_auth(member_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(shared.contains("Saffron decision"));
    let denied = client
        .get(format!("{session_url}/messages"))
        .bearer_auth(member_token)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
}

#[tokio::test]
async fn temporary_chat_routes_keep_live_context_private_through_restart() {
    const SECRET: &str = "temporary-violet-record";
    const ANSWER: &str = "temporary-azure-reply";
    const PREFERENCE: &str = "For violet rail travel, I prefer a window seat.";
    const LANGUAGE: &str = "I prefer German for replies.";
    const MIXED: &str = "Language preference: French. My trip is in June.";
    const WRITE: &str = "temporary-forbidden-memory";

    let (writer, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(request): axum::Json<Value>| {
            let writer = writer.clone();
            async move {
                let messages = request["messages"].as_array().unwrap();
                let first = messages.last().is_some_and(|message| {
                    message["role"] == "user"
                        && message["content"].as_str().is_some_and(|prompt| prompt.contains(SECRET))
                });
                writer.send(request).unwrap();
                let choice = if first {
                    json!({"delta":{"tool_calls":[
                        {"index":0,"id":"temporary-read","type":"function",
                         "function":{"name":"memory_search","arguments":r#"{"query":"violet rail travel"}"#}},
                        {"index":1,"id":"temporary-write","type":"function",
                         "function":{"name":"memory_save","arguments":json!({"content":WRITE}).to_string()}}
                    ]},"finish_reason":"tool_calls"})
                } else {
                    json!({"delta":{"content":ANSWER},"finish_reason":"stop"})
                };
                ([("content-type", "text/event-stream")],
                 format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[choice]})))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });

    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let registration: Value = client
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
    let token = registration["access_token"].as_str().unwrap();
    let get = |path: &str| client.get(url(path)).bearer_auth(token);
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(token).json(&body);
    let settings = || client.patch(url("auth/settings")).bearer_auth(token);
    settings()
        .json(&json!({
            "api_keys":{
                "OPENAI_BASE_URL":model_base, "OPENAI_API_KEY":"test-key",
                "XAI_BASE_URL":model_base, "XAI_API_KEY":"test-key", "JAIT_CHAT_PROVIDER":"acp"
            },
            "selected_model":"fixture-first"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let ordinary: Value = post(
        "sessions",
        json!({"name":"Earlier chat","projectPath":gateway.directory}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json()
    .await
    .unwrap();
    let source = ordinary["id"].as_str().unwrap();
    let project = ordinary["projectId"].as_str().unwrap();
    let db_path = gateway.directory.join("gateway.sqlite");
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    for (id, content) in [
        ("travel", PREFERENCE),
        ("language", LANGUAGE),
        ("mixed", MIXED),
    ] {
        db.execute(
            "INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
             VALUES(?1,'contact',?2,'agent',?3,'chat','2026-01-01','2026-01-01')",
            rusqlite::params![id, content, source],
        ).unwrap();
    }

    let create = || {
        post(
            "sessions",
            json!({"contextMode":"temporary","projectId":project}),
        )
    };
    let created = create().send().await.unwrap();
    assert_eq!(created.status(), 201);
    assert_eq!(created.headers()["cache-control"], "private, no-store");
    let chat: Value = created.json().await.unwrap();
    let id = chat["id"].as_str().unwrap();
    assert_eq!(chat["retention"]["memory"], "read-only");
    assert!(
        chat["retention"]["gateway"]
            .as_str()
            .unwrap()
            .contains("restarts")
    );
    assert!(
        chat["retention"]["provider"]
            .as_str()
            .unwrap()
            .contains("separately")
    );
    let session = format!("sessions/{id}");

    let invite: Value = post("auth/invitations", json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign: Value = client
        .post(url("auth/register"))
        .json(&json!({
            "username":"other","password":"other-pass-123","invitation":invite["invitation"]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign_token = foreign["access_token"].as_str().unwrap();
    for path in [
        &session,
        &format!("{session}/messages"),
        &format!("{session}/events"),
    ] {
        assert_eq!(
            client
                .get(url(path))
                .bearer_auth(foreign_token)
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    assert_eq!(
        client
            .post(url("chat"))
            .bearer_auth(foreign_token)
            .json(&json!({"sessionId":id,"content":"foreign send"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(url(&session))
            .bearer_auth(foreign_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        post(
            "sessions",
            json!({"contextMode":"temporary","projectId":project,"nodeId":"paired"})
        )
        .send()
        .await
        .unwrap()
        .status(),
        400
    );

    let refusal = post(
        "chat",
        json!({"sessionId":id,"content":"Use the default CLI."}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(refusal.status(), 400);
    assert_eq!(
        refusal.json::<Value>().await.unwrap()["error"],
        "TEMPORARY_CHAT_PROVIDER_UNSUPPORTED"
    );
    assert!(requests.try_recv().is_err());

    let send = |content: &str| {
        post(
            "chat",
            json!({"sessionId":id,"content":content,"provider":"jait"}),
        )
    };
    let prompt = format!("Use my usual travel preferences for violet rail travel. {SECRET}");
    let response = send(&prompt)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        response.contains(ANSWER) && response.contains("\"type\":\"done\""),
        "{response}"
    );
    let first = requests.try_recv().unwrap();
    assert!(first["messages"].to_string().contains(PREFERENCE));
    let tools = first["tools"].to_string();
    assert!(tools.contains("memory_search"));
    assert!(!tools.contains("memory_save") && !tools.contains("chat_traces"));
    assert!(first.get("prompt_cache_key").is_none());
    let continuation = requests.try_recv().unwrap();
    let results = continuation["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(results.contains(PREFERENCE), "{results}");
    assert!(results.contains("Tool is not advertised"), "{results}");

    let snapshot = get(&format!("{session}/stream"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        snapshot.contains("\"type\":\"snapshot\"") && snapshot.contains(ANSWER),
        "{snapshot}"
    );
    let mut replay = get(&format!("{session}/events"))
        .header("Last-Event-ID", "0")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let mut replayed = Vec::new();
    while !String::from_utf8_lossy(&replayed).contains(ANSWER) {
        replayed.extend_from_slice(&replay.chunk().await.unwrap().expect("live replay frame"));
    }
    assert!(String::from_utf8_lossy(&replayed).contains("id: "));
    drop(replay);

    let restricted = post("chat", json!({
        "sessionId":id,"content":"Give me a second opinion using only this document.","provider":"jait",
        "attachments":[{"name":"only.txt","mimeType":"text/plain","data":"c3VwcGxpZWQtY29iYWx0"}]
    })).send().await.unwrap().error_for_status().unwrap().text().await.unwrap();
    assert!(restricted.contains("\"type\":\"done\""), "{restricted}");
    let provided = requests.try_recv().unwrap();
    let provided_messages = provided["messages"].to_string();
    assert!(provided_messages.contains("supplied-cobalt"));
    for excluded in [SECRET, PREFERENCE, LANGUAGE, MIXED] {
        assert!(!provided_messages.contains(excluded), "{excluded}");
    }
    assert!(!provided["tools"].to_string().contains("memory_search"));

    settings()
        .json(&json!({"jait_backend":"grok","selected_model":"grok-fixture"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let language_response = send("Use only my language preference to answer.")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        language_response.contains("\"type\":\"done\""),
        "{language_response}"
    );
    let language = requests.try_recv().unwrap();
    assert_eq!(language["model"], "grok-fixture");
    let language_messages = language["messages"].to_string();
    assert!(language_messages.contains(LANGUAGE), "{language_messages}");
    for excluded in [SECRET, PREFERENCE, MIXED, "supplied-cobalt"] {
        assert!(!language_messages.contains(excluded), "{excluded}");
    }

    for (tool, input) in [
        ("session.search", json!({"query":SECRET,"sessionId":id})),
        ("chat.traces", json!({"chatId":id})),
    ] {
        let response: Value = post(
            "tools/execute",
            json!({
                "tool":tool,"sessionId":source,"input":input,"consentTimeoutMs":2000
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
        if tool == "session.search" {
            assert_eq!(response["data"]["results"], json!([]), "{response}");
        } else {
            assert_eq!(response["ok"], false, "{response}");
            assert_eq!(response["data"]["found"], false, "{response}");
        }
    }
    assert_eq!(
        get(&format!("{session}/trajectory"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        post(&format!("{session}/fork?kind=manual"), json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(
        !get("sessions")
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
            .contains(id)
    );

    let verify_storage = |temporary: &str| {
        for (table, column) in [
            ("sessions", "id"),
            ("messages", "session_id"),
            ("session_events", "session_id"),
            ("session_state", "session_id"),
            ("rust_chat_turns", "session_id"),
            ("rust_chat_recovery", "session_id"),
            ("memories", "source_id"),
        ] {
            let count: i64 = db
                .query_row(
                    &format!("SELECT count(*) FROM {table} WHERE {column}=?1"),
                    [temporary],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        let count: i64 = db
            .query_row("SELECT count(*) FROM memories", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 3);
        for file in [
            db_path.clone(),
            gateway.directory.join("gateway.sqlite-wal"),
        ] {
            if file.exists() {
                let bytes = std::fs::read(file).unwrap();
                for marker in [SECRET, ANSWER, WRITE, "supplied-cobalt"] {
                    assert!(
                        !bytes
                            .windows(marker.len())
                            .any(|part| part == marker.as_bytes())
                    );
                }
            }
        }
    };
    verify_storage(id);
    assert_eq!(
        post(&format!("{session}/archive"), json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        get(&format!("{session}/messages"))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    verify_storage(id);

    let unclosed: Value = create()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let unclosed_id = unclosed["id"].as_str().unwrap();
    let second = post(
        "chat",
        json!({"sessionId":unclosed_id,"content":"Leave this chat open.","provider":"jait"}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .text()
    .await
    .unwrap();
    assert!(second.contains(ANSWER), "{second}");
    assert!(requests.try_recv().is_ok());
    verify_storage(unclosed_id);

    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let restarted = Gateway::start_in(gateway.directory.clone(), &[]);
    for session in [id, unclosed_id] {
        for suffix in ["", "/messages", "/events", "/trajectory"] {
            let result = client
                .get(format!("{}/api/sessions/{session}{suffix}", restarted.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(result.status(), 404, "{suffix}");
        }
        verify_storage(session);
    }
    assert!(
        requests.try_recv().is_err(),
        "temporary turns must not be resumed"
    );
    model_task.abort();
}

#[tokio::test]
async fn device_change_is_blocked_during_chat_through_the_binary() {
    use std::sync::Arc;
    use tokio::sync::Semaphore;

    let entered = Arc::new(Semaphore::new(0));
    let release = Arc::new(Semaphore::new(0));
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post({
            let entered = entered.clone();
            let release = release.clone();
            move || async move {
                entered.add_permits(1);
                release.acquire().await.unwrap().forget();
                (
                    [("content-type", "text/event-stream")],
                    "data: {\"choices\":[{\"delta\":{\"content\":\"done\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap().to_owned();
    let settings = client.patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"test-key"}, "selected_model":"test-model"}))
        .send().await.unwrap();
    assert_eq!(settings.status(), 200);
    let create = |client: reqwest::Client, base: String, token: String| async move {
        let session: Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        session["id"].as_str().unwrap().to_owned()
    };
    let session = create(client.clone(), gateway.base.clone(), token.clone()).await;
    let other = create(client.clone(), gateway.base.clone(), token.clone()).await;
    let chat = tokio::spawn({
        let client = client.clone();
        let base = gateway.base.clone();
        let token = token.clone();
        let session = session.clone();
        async move {
            client
                .post(format!("{base}/api/chat"))
                .bearer_auth(token)
                .json(&json!({"sessionId":session, "content":"hello"}))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    });
    tokio::time::timeout(Duration::from_secs(10), entered.acquire())
        .await
        .unwrap()
        .unwrap()
        .forget();
    let change = |id: &str| {
        client
            .patch(format!("{}/api/sessions/{id}", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"nodeId":"gateway"}))
            .send()
    };
    let busy = change(&session).await.unwrap();
    assert_eq!(busy.status(), 409);
    assert_eq!(busy.json::<Value>().await.unwrap()["error"], "CHAT_BUSY");
    assert_eq!(change(&other).await.unwrap().status(), 200);
    release.add_permits(1);
    let body = tokio::time::timeout(Duration::from_secs(10), chat)
        .await
        .unwrap()
        .unwrap();
    assert!(body.contains("\"type\":\"done\""), "{body}");
    assert_eq!(change(&session).await.unwrap().status(), 200);
    model_task.abort();
}

#[cfg(unix)]
#[path = "sessions/title.rs"]
mod title;

#[tokio::test]
async fn generate_title_uses_the_owners_provider_through_the_binary() {
    use axum::response::IntoResponse;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    };

    // An OpenAI-compatible model stands in for the owner's configured provider. It records
    // each request and can be switched to fail.
    let fail = Arc::new(AtomicBool::new(false));
    let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post({
            let fail = fail.clone();
            let seen = seen.clone();
            move |axum::Json(body): axum::Json<Value>| async move {
                let placeholder = body["messages"][1]["content"] == "Inspect missing titles";
                seen.lock().unwrap().push(body);
                if placeholder {
                    return axum::Json(json!({"choices":[{"message":{"role":"assistant","content":"Title: New Chat"},"finish_reason":"stop"}]})).into_response();
                }
                if fail.load(Ordering::SeqCst) {
                    return (
                        axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        axum::Json(json!({"error":"provider down"})),
                    )
                        .into_response();
                }
                axum::Json(json!({"choices":[{"message":{"role":"assistant","content":"Title: Release notes plan"},"finish_reason":"stop"}]}))
                    .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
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
    let owner = owner["access_token"].as_str().unwrap().to_owned();
    let settings = client
        .patch(url("/api/auth/settings"))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base, "OPENAI_API_KEY":"test-key"}, "selected_model":"test-model"}))
        .send()
        .await
        .unwrap();
    assert_eq!(settings.status(), 200);
    let invite: Value = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"owner-pass-123", "invitation":invite["invitation"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = other["access_token"].as_str().unwrap().to_owned();
    let create = |token: String| {
        let client = client.clone();
        let target = url("/api/sessions");
        async move {
            let session: Value = client
                .post(target)
                .bearer_auth(token)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            session["id"].as_str().unwrap().to_owned()
        }
    };
    let first = create(owner.clone()).await;
    let second = create(owner.clone()).await;
    let generate = |id: String, prompt: &'static str, token: String| {
        let client = client.clone();
        let target = url(&format!("/api/sessions/{id}/generate-title"));
        async move {
            let response = client
                .post(target)
                .bearer_auth(token)
                .json(&json!({"prompt": prompt}))
                .send()
                .await
                .unwrap();
            let status = response.status().as_u16();
            (
                status,
                response.json::<Value>().await.unwrap_or(Value::Null),
            )
        }
    };

    // The provider answers with a titled line; the route keeps the normalized title.
    let (status, body) = generate(
        first.clone(),
        "  Draft the release notes for version two  ",
        owner.clone(),
    )
    .await;
    assert!(
        status == 200
            && body["generated"] == true
            && body["session"]["name"] == "Release notes plan",
        "{body}"
    );
    let request = seen.lock().unwrap().last().cloned().unwrap();
    assert_eq!(request["max_tokens"], 512, "{request}");
    assert_eq!(request["temperature"], 0.2, "{request}");
    assert_eq!(
        request["messages"][0]["content"],
        "Reply with ONLY a short task title (3-8 words). No quotes, bullets, or commentary.",
        "{request}"
    );
    assert_eq!(
        request["messages"][1]["content"], "Draft the release notes for version two",
        "{request}"
    );

    // A named session keeps its name and makes no provider call.
    let calls = seen.lock().unwrap().len();
    let (status, body) = generate(first.clone(), "Another prompt", owner.clone()).await;
    assert!(
        status == 200
            && body["generated"] == false
            && body["session"]["name"] == "Release notes plan",
        "{body}"
    );
    assert_eq!(seen.lock().unwrap().len(), calls);

    // Another account cannot title the owner's session.
    let (status, _) = generate(second.clone(), "Prompt", other).await;
    assert_eq!(status, 404);

    // An automatic title must not be another placeholder.
    let placeholder = create(owner.clone()).await;
    let (_, reply) = generate(placeholder, "Inspect missing titles", owner.clone()).await;
    assert_eq!(reply["generated"], false, "{reply}");
    assert_eq!(reply["session"]["name"], "Inspect missing titles");

    // Recover a missed request without sending old history to the model.
    let recovery_id = create(owner.clone()).await;
    let recover = |name: &'static str| {
        client
            .patch(url(&format!("/api/sessions/{recovery_id}")))
            .bearer_auth(&owner)
            .json(&json!({"fallbackName":name}))
    };
    let before = seen.lock().unwrap().len();
    let recovered = recover("Review changes")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(recovered["name"], "Review changes");
    client
        .patch(url(&format!("/api/sessions/{recovery_id}")))
        .bearer_auth(&owner)
        .json(&json!({"name":"Session naming fixes"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let renamed = recover("Stale fallback")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(renamed["name"], "Session naming fixes");
    let (_, kept) = generate(recovery_id, "Stale request", owner.clone()).await;
    assert_eq!(kept["session"]["name"], "Session naming fixes");
    assert_eq!(seen.lock().unwrap().len(), before);

    // A provider failure keeps the name derived from the prompt.
    fail.store(true, Ordering::SeqCst);
    let (status, body) = generate(
        second.clone(),
        "Summarise the failing build logs",
        owner.clone(),
    )
    .await;
    assert!(
        status == 200
            && body["generated"] == false
            && body["session"]["name"] == "Summarise the failing build logs",
        "{body}"
    );
    model_task.abort();
}

#[tokio::test]
async fn preview_reads_are_owner_scoped_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = |name, invitation: Option<Value>| {
        let client = client.clone();
        let url = format!("{}/api/auth/register", gateway.base);
        async move {
            let mut body = json!({"username": name, "password": "preview-test-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(url).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("preview-owner", None).await;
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
    let other = register("preview-other", Some(invitation["invitation"].clone())).await;
    let session = client
        .post(format!("{}/api/sessions", gateway.base))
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
    let id = session["id"].as_str().unwrap();
    for (path, expected) in [
        ("session", json!({"session": null})),
        ("logs", json!({"logs": []})),
    ] {
        let url = format!("{}/api/preview/{path}/{id}", gateway.base);
        let unauthenticated = client.get(&url).send().await.unwrap();
        assert_eq!(unauthenticated.status(), 401, "{path}");
        let forbidden = client.get(&url).bearer_auth(&other).send().await.unwrap();
        assert_eq!(forbidden.status(), 404, "{path}");
        assert_eq!(
            forbidden.json::<Value>().await.unwrap(),
            json!({"error": "Session not found"})
        );
        let response = client.get(&url).bearer_auth(&owner).send().await.unwrap();
        let status = response.status();
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(status, 200, "{path}: {body}");
        assert_eq!(body, expected, "{path}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn preview_lifecycle_and_dev_proxy_work_through_the_binary() {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    let gateway = Gateway::start_with_env(&[("PATH", &path)]);
    preview_lifecycle(gateway, false).await;
}

#[cfg(unix)]
#[tokio::test]
async fn managed_preview_live_view_works_through_the_binary() {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    let fixture = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/fake-managed-preview-docker.py"
    );
    // Keep the database parent short enough for the platform's Unix socket limit.
    let artifact_root = std::env::var_os("JAIT_PREVIEW_TEST_ARTIFACTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.jait/artifacts"));
    let id = uuid::Uuid::new_v4().simple().to_string();
    let gateway_dir = artifact_root.join(format!("pv-{}", &id[..16]));
    // The gateway binds this socket itself; keep it inside the test
    // artifact directory so unprivileged runs do not need /run access.
    let socket_path = gateway_dir.join("f.sock");
    let socket_path = socket_path.to_string_lossy().into_owned();
    let gateway = Gateway::start_in(
        gateway_dir,
        &[
            ("PATH", &path),
            ("JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE", fixture),
            ("JAIT_RUST_PREVIEW_DOCKER_SOCKET", &socket_path),
        ],
    );
    preview_lifecycle(gateway, true).await;
}

#[cfg(unix)]
async fn preview_lifecycle(mut gateway: Gateway, managed: bool) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();

    // Register owner and another user.
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "preview-life-owner", "password": "preview-life-pass-123"}))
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
        .to_owned();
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
    let other = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({
            "username": "preview-life-other",
            "password": "preview-life-pass-123",
            "invitation": invitation["invitation"],
        }))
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
        .to_owned();

    // Create an active gateway project and session bound to it.
    let project_dir = gateway.directory.join("demo-app");
    std::fs::create_dir_all(&project_dir).unwrap();
    let project_path = project_dir.canonicalize().unwrap();
    let project = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "title": "Demo Preview App",
            "rootPath": project_path.to_string_lossy(),
            "nodeId": "gateway",
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap().to_owned();
    let session = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "projectId": project_id,
            "projectPath": project_path.to_string_lossy(),
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap().to_owned();

    // Pick a free loopback port.
    let free_port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();

    // Connect owner WebSocket to observe `preview.session` events.
    let ws_url = format!("{}/ws", gateway.base.replacen("http://", "ws://", 1));
    let mut ws_req = ws_url.into_client_request().unwrap();
    ws_req
        .headers_mut()
        .insert("Authorization", format!("Bearer {owner}").parse().unwrap());
    let (mut ws_stream, _) = tokio_tungstenite::connect_async(ws_req).await.unwrap();

    // Write a tiny Node HTTP server inside the project directory.
    std::fs::write(
        project_path.join("server.mjs"),
        r#"import http from "node:http";
import { existsSync } from "node:fs";
// A failed assertion can kill the gateway before preview.stop. Once the test
// directory is gone, release the listening socket and inherited build lock.
setInterval(() => {
  if (!existsSync(new URL(import.meta.url))) process.exit(0);
}, 500).unref();
const port = Number(process.env.PORT);
const server = http.createServer((req, res) => {
  res.writeHead(200, { "content-type": "text/plain" });
  res.end(`preview-ok:${req.url}`);
});
server.listen(port, "127.0.0.1", () => {
  console.log(`preview-server-ready:${port}`);
});
"#,
    )
    .unwrap();

    // Approve only the exact tool request under test.
    let approve_consent =
        |client: reqwest::Client, base: String, owner: String, tool: &'static str| async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            while tokio::time::Instant::now() < deadline {
                let pending = client
                    .get(format!("{base}/api/consent/pending"))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(items) = pending["requests"].as_array()
                    && let Some(req) = items
                        .iter()
                        .find(|item| item["toolName"].as_str() == Some(tool))
                {
                    let id = req["id"].as_str().unwrap();
                    let resp = client
                        .post(format!("{base}/api/consent/{id}/approve"))
                        .bearer_auth(&owner)
                        .json(&json!({}))
                        .send()
                        .await
                        .unwrap();
                    assert_eq!(resp.status(), 200);
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("no {tool} consent request appeared");
        };

    let startup_url = format!("http://127.0.0.1:{free_port}/fixture?startup=1");
    let start = |session_id: &str| {
        let target = managed.then(|| startup_url.clone());
        let owner = owner.clone();
        let base = gateway.base.clone();
        let client = client.clone();
        let session_id = session_id.to_owned();
        async move {
            let response = client
                .post(format!("{base}/api/preview/start"))
                .bearer_auth(&owner)
                .json(&json!({"sessionId": session_id, "command": "node server.mjs", "port": free_port, "target": target}))
                .send();
            let (response, ()) = tokio::join!(
                response,
                approve_consent(client.clone(), base.clone(), owner.clone(), "preview.start")
            );
            let response = response.unwrap();
            let status = response.status();
            let body: Value = response.json().await.unwrap();
            assert_eq!(status, 200, "start failed: {body}");
            body
        }
    };
    let started = start(&session_id).await;
    assert_eq!(started["session"]["status"], "ready", "{started}");
    assert_eq!(started["session"]["port"], free_port);
    assert_eq!(started["session"]["sharedWithAgent"], false);
    let viewer_grant = |token: &str, source: &str| {
        client
            .post(format!("{}/api/preview/access", gateway.base))
            .bearer_auth(token)
            .json(&json!({"source": source}))
            .send()
    };
    let open_viewer = async |session: &Value| {
        let remote = &session["remoteBrowser"];
        let handle = remote["novncPort"].as_u64().unwrap();
        assert!((65536..(1 << 53)).contains(&handle));
        let socket = format!("api/live-view/{handle}/websockify");
        let source = format!("/noVNC/vnc_lite.html?path={socket}");
        assert_eq!(session["url"], source);
        assert_eq!(remote["novncUrl"], source);
        assert!(remote["vncPort"].is_null());
        let denied = viewer_grant(&other, &source).await.unwrap();
        assert_eq!(denied.status(), 404);
        let grant = viewer_grant(&owner, &source)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let url = reqwest::Url::parse(grant["url"].as_str().unwrap()).unwrap();
        assert_eq!(url.path(), "/noVNC/vnc_lite.html");
        let socket = url.query_pairs().find(|(k, _)| k == "path").unwrap().1;
        assert!(socket.starts_with("preview/"));
        assert!(socket.ends_with(&format!("/live/{handle}/websockify")));
        let signed_ws = format!("{}/{socket}", gateway.base.replacen("http://", "ws://", 1));
        let (mut stream, _) = tokio_tungstenite::connect_async(&signed_ws).await.unwrap();
        let version = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        assert_eq!(&version[..], b"RFB 003.008\n");
        stream.send(Message::Binary(version)).await.unwrap();
        let security = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        assert_eq!(&security[..], &[1, 1]);
        (signed_ws, stream)
    };
    let mut viewer = None;
    let mut viewer_socket = None;
    if managed {
        let events = started["session"]["browserEvents"].as_array().unwrap();
        assert_eq!(events.len(), 4, "{events:?}");
        assert_eq!(events[0]["id"], 1);
        assert_eq!(events[0]["type"], "response");
        assert_eq!(events[0]["level"], "info");
        assert_eq!(events[0]["status"], 200);
        assert_eq!(events[0]["text"], "HTTP 200");
        assert_eq!(events[0]["method"], "GET");
        assert_eq!(events[0]["url"], startup_url);
        assert!(
            chrono::DateTime::parse_from_rfc3339(events[0]["timestamp"].as_str().unwrap()).is_ok()
        );
        assert_eq!(events[1]["id"], 2);
        assert_eq!(events[1]["type"], "requestfailed");
        assert_eq!(events[1]["level"], "error");
        assert_eq!(events[1]["text"], "net::ERR_ABORTED");
        assert_eq!(events[1]["method"], "POST");
        assert_eq!(
            events[1]["url"],
            format!("http://127.0.0.1:{free_port}/missing")
        );
        assert_eq!(events[2]["id"], 3);
        assert_eq!(events[2]["type"], "console");
        assert_eq!(events[2]["level"], "warning");
        assert_eq!(events[2]["text"], "preview warning 42");
        assert_eq!(events[3]["id"], 4);
        assert_eq!(events[3]["type"], "pageerror");
        assert_eq!(events[3]["level"], "error");
        assert_eq!(events[3]["text"], "fixture failed");
        let metrics = &started["session"]["metrics"];
        assert_eq!(metrics["url"], startup_url);
        assert_eq!(metrics["title"], "Startup page");
        assert_eq!(metrics["sampledAt"], started["session"]["updatedAt"]);
        let (signed_ws, stream) = open_viewer(&started["session"]).await;
        viewer = Some(signed_ws);
        viewer_socket = Some(stream);
    }

    // Verify `preview.session` WS event reached the owner.
    let mut saw_preview_ready = false;
    let ws_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < ws_deadline {
        let next = tokio::time::timeout(Duration::from_millis(300), ws_stream.next()).await;
        if let Ok(Some(Ok(Message::Text(text)))) = next
            && let Ok(event) = serde_json::from_str::<Value>(&text)
            && event["type"] == "preview.session"
            && event["payload"]["session"]["status"] == "ready"
        {
            if managed {
                assert_eq!(event["payload"]["session"]["metrics"]["url"], startup_url);
            }
            saw_preview_ready = true;
            break;
        }
    }
    assert!(saw_preview_ready, "expected preview.session ready WS event");

    if managed {
        let idle_marker = gateway.directory.join("idle-browser-events-drained");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !idle_marker.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the owned pipe must drain events before a socket subscribes");

        let subscription = Message::Text(
            json!({"type":"subscribe", "sessionId":session_id})
                .to_string()
                .into(),
        );
        let mut request = format!("{}/ws", gateway.base.replacen("http://", "ws://", 1))
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {other}").parse().unwrap());
        let (mut foreign, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        foreign.send(subscription.clone()).await.unwrap();
        let log = gateway.directory.join("metrics-requests");
        tokio::time::sleep(Duration::from_millis(3300)).await;
        assert!(
            !log.exists(),
            "unbound and foreign sockets must not trigger browser sampling"
        );

        ws_stream.send(subscription).await.unwrap();
        let metrics = tokio::time::timeout(Duration::from_secs(14), async {
            while let Some(message) = ws_stream.next().await {
                if let Message::Text(text) = message.unwrap() {
                    let event: Value = serde_json::from_str(&text).unwrap();
                    let session = &event["payload"]["session"];
                    if event["type"] == "preview.session" && session["metrics"].is_object() {
                        let metrics = &session["metrics"];
                        if metrics["url"] == startup_url {
                            // Subscription and process events may repeat the startup sample.
                            assert_eq!(metrics["title"], "Startup page");
                            continue;
                        }
                        assert_eq!(
                            session["browserEvents"],
                            started["session"]["browserEvents"]
                        );
                        assert_eq!(session["updatedAt"], metrics["sampledAt"]);
                        return metrics.clone();
                    }
                }
            }
            panic!("preview update socket closed");
        })
        .await
        .expect("browser URL update");
        let next_url = format!("http://127.0.0.1:{free_port}/next#history");
        assert_eq!(metrics["url"], next_url);
        assert_eq!(metrics["title"], "Next page");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "1\n2\n3\n4\n");
        ws_stream
            .send(Message::Text(r#"{"type":"subscribe"}"#.into()))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(3300)).await;
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "1\n2\n3\n4\n");
        // Drain the foreign socket's initial messages and rejected subscription.
        while let Ok(Some(message)) =
            tokio::time::timeout(Duration::from_millis(100), foreign.next()).await
        {
            if let Message::Text(text) = message.unwrap() {
                let event: Value = serde_json::from_str(&text).unwrap();
                assert_ne!(event["type"], "preview.session");
            }
        }
        let state: Value = client
            .get(format!("{}/api/preview/session/{session_id}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(state["session"]["metrics"]["url"], next_url);
        assert_eq!(
            state["session"]["browserEvents"],
            started["session"]["browserEvents"]
        );

        let screenshot_url = format!("{}/api/preview/screenshot/{session_id}", gateway.base);
        let capture = |token: &str| client.get(&screenshot_url).bearer_auth(token).send();
        assert_eq!(capture(&other).await.unwrap().status(), 404);
        let shot: Value = capture(&owner)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        use base64::Engine as _;
        let png = base64::engine::general_purpose::STANDARD
            .decode(
                shot["screenshot"]
                    .as_str()
                    .unwrap_or_else(|| panic!("no screenshot in response: {shot}")),
            )
            .unwrap();
        assert!(png.len() > 256 * 1024);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&png[16..24], &[0, 0, 1, 64, 0, 0, 1, 64]);

        let inspect_url = format!("{}/api/preview/inspect/{session_id}", gateway.base);
        let inspect = |token: &str, selector: &str| {
            let mut url = url::Url::parse(&inspect_url).unwrap();
            url.query_pairs_mut().append_pair("selector", selector);
            client.get(url).bearer_auth(token).send()
        };
        assert_eq!(inspect(&other, "#save-draft").await.unwrap().status(), 404);
        let inspected: Value = inspect(&owner, "#save-draft")
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let details = &inspected["inspect"];
        assert_eq!(details["status"], "ready");
        assert_eq!(
            details["browserEvents"],
            started["session"]["browserEvents"]
        );
        // The fake Target.getTargets metrics advertise a different URL from the committed frame.
        assert_eq!(details["metrics"]["url"], next_url);
        assert_eq!(details["page"]["url"], startup_url);
        assert_eq!(details["page"]["title"], "Fixture page");
        assert_eq!(details["target"]["found"], true);
        assert_eq!(details["target"]["selector"], "#save-draft");
        assert_eq!(details["screenshot"], shot["screenshot"]);
        assert_eq!(
            details["snapshot"],
            format!(
                "URL: {startup_url}\nTitle: Fixture page\nActive element: button - Save draft - #save-draft\nDialogs: (none)\n\nText:\nManage drafts"
            )
        );
        let page_attachments = gateway.directory.join("page-attachments");
        assert_eq!(
            std::fs::read_to_string(&page_attachments).unwrap(),
            "attached\n"
        );
        // Chromium can detach while the same target continues to be discoverable.
        std::fs::write(gateway.directory.join("detach-preview-target"), "").unwrap();
        let unmatched_selector = r#"[data-testid="missing draft"]"#;
        let missing: Value = inspect(&owner, unmatched_selector)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            missing["inspect"]["target"],
            json!({"selector": unmatched_selector, "found": false})
        );

        let share = |enabled: bool| {
            client
                .post(format!("{}/api/preview/share", gateway.base))
                .bearer_auth(&owner)
                .json(&json!({"sessionId":session_id,"sharedWithAgent":enabled}))
                .send()
        };
        let shared_state = |enabled| {
            let response = share(enabled);
            async move {
                let body: Value = response
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                assert_eq!(body["session"]["sharedWithAgent"], enabled);
                body["session"]["browserEvents"].clone()
            }
        };
        assert_eq!(
            shared_state(true).await,
            started["session"]["browserEvents"]
        );

        // Flip secret-safe mode while Chromium is capturing; its response must be discarded.
        let hold = gateway.directory.join("hold-screenshot");
        std::fs::write(&hold, "").unwrap();
        let marker = gateway.directory.join("screenshot-requested");
        let db_path = gateway.directory.join("gateway.sqlite");
        let secret_safe = |value: &str| {
            let db = rusqlite::Connection::open(&db_path).unwrap();
            db.execute("UPDATE sessions SET metadata = json_set(COALESCE(metadata, '{}'), '$.secretSafe', json(?1)) WHERE id = ?2", [value, &session_id]).unwrap();
        };
        let request = capture(&owner);
        tokio::pin!(request);
        tokio::select! {
            reply = &mut request => panic!("capture did not wait for fixture: {reply:?}"),
            () = async {
                tokio::time::timeout(Duration::from_secs(3), async {
                    while !marker.exists() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }).await.expect("Chromium capture began");
            } => {}
        }
        secret_safe("true");
        // Revoke while the worker is busy and before any events query can
        // clear its previously populated cache. The share reply must be private.
        assert_eq!(shared_state(false).await, json!([]));
        std::fs::remove_file(hold).unwrap();
        let suppressed: Value = request
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(suppressed, json!({"screenshot": null, "suppressed": true}));
        let suppressed: Value = capture(&owner)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(suppressed, json!({"screenshot": null, "suppressed": true}));
        let private_state: Value = client
            .get(format!("{}/api/preview/session/{session_id}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(private_state["session"]["browserEvents"], json!([]));
        let handle = started["session"]["remoteBrowser"]["novncPort"]
            .as_u64()
            .unwrap();
        let focus = |token: &str| {
            client
                .get(format!("{}/api/live-view/{handle}/focus", gateway.base))
                .bearer_auth(token)
                .send()
        };
        assert_eq!(focus(&other).await.unwrap().status(), 403);
        let suppressed = focus(&owner).await.unwrap().error_for_status().unwrap();
        assert_eq!(
            suppressed.json::<Value>().await.unwrap(),
            json!({"editing": false})
        );
        secret_safe("false");
        let editable = focus(&owner).await.unwrap().error_for_status().unwrap();
        assert_eq!(editable.headers()["cache-control"], "no-store");
        assert_eq!(
            editable.json::<Value>().await.unwrap(),
            json!({"editing": true})
        );

        let hold = gateway.directory.join("hold-inspection");
        std::fs::write(&hold, "").unwrap();
        let marker = gateway.directory.join("inspection-requested");
        let request = inspect(&owner, "#save-draft");
        tokio::pin!(request);
        tokio::select! {
            reply = &mut request => panic!("inspection did not wait for fixture: {reply:?}"),
            () = async {
                tokio::time::timeout(Duration::from_secs(5), async {
                    while !marker.exists() {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }).await.expect("Chromium inspection began");
            } => {}
        }
        secret_safe("true");
        std::fs::remove_file(hold).unwrap();
        let suppressed: Value = request
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(suppressed, json!({"inspect": null, "suppressed": true}));
        secret_safe("false");

        let agent_read = |name: &str, input: Value| {
            client
                .post(format!("{}/api/tools/execute", gateway.base))
                .bearer_auth(&owner)
                .json(&json!({"sessionId":session_id,"tool":name,"input":input}))
                .send()
        };
        let denied: Value = agent_read("browser.snapshot", json!({}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(denied["ok"], false, "{denied}");
        share(true).await.unwrap().error_for_status().unwrap();
        let snapshot: Value = agent_read("browser.snapshot", json!({"maxElements":1}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(snapshot["ok"], true, "{snapshot}");
        assert_eq!(snapshot["data"]["snapshot"], details["snapshot"]);
        assert_eq!(
            snapshot["data"]["interactiveElements"][0]["name"],
            "Save draft"
        );
        assert!(snapshot["data"].get("screenshot").is_none());
        let data = &snapshot["data"];
        assert_eq!(data["documentUrl"], startup_url);
        assert_eq!(data["documentTimeOrigin"], 12345);
        assert_eq!(data["scrollPosition"]["y"], 10);
        assert_eq!(data["visualContent"]["iframe"], true);
        assert_eq!(data["obstruction"]["dialogCount"], 0);
        assert_eq!(data["browserSession"]["sessionId"], session_id);
        assert_eq!(data["interactiveElements"].as_array().unwrap().len(), 1);
        for input in [
            json!({"browserId":"preview-other"}),
            json!({"maxElements":31}),
            json!({"selector":"#save-draft"}),
        ] {
            let denied: Value = agent_read("browser.snapshot", input)
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(denied["ok"], false, "{denied}");
            assert!(!denied.to_string().contains("Manage drafts"));
        }
        let found: Value = agent_read(
            "browser.inspect",
            json!({"selector":"#save-draft","browserId":snapshot["data"]["browserId"]}),
        )
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
        assert_eq!(found["data"]["target"]["found"], true, "{found}");
        assert_eq!(found["data"]["interactiveElements"][1]["name"], "Cancel");
        let opened: Value = agent_read("browser.open", json!({"selector":"#save-draft"}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(
            opened["data"]["target"], found["data"]["target"],
            "{opened}"
        );
        let approved = |name: &'static str, input: Value| {
            let request = agent_read(name, input);
            let consent =
                approve_consent(client.clone(), gateway.base.clone(), owner.clone(), name);
            async move {
                let (response, ()) = tokio::join!(request, consent);
                response
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap()
            }
        };
        let scrolled = approved("browser.scroll", json!({"x":0,"y":125})).await;
        assert_eq!(
            scrolled["data"]["actionResult"],
            json!({"x":0,"y":125}),
            "{scrolled}"
        );
        assert_eq!(scrolled["data"]["scrollPosition"]["y"], 125);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::PermissionsExt;
            let shot = approved(
                "browser.screenshot",
                json!({"browserId": data["browserId"]}),
            )
            .await;
            assert_eq!(shot["ok"], true, "{shot}");
            let saved = &shot["data"]["result"];
            assert_eq!(saved["path"], saved["capturePath"]);
            let file = PathBuf::from(saved["path"].as_str().unwrap());
            assert_eq!(file.parent().unwrap(), project_path.join(".jait/shots"));
            assert_eq!(std::fs::read(&file).unwrap(), png);
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o077,
                0
            );
            assert!(!shot.to_string().contains("iVBOR"));
            let custom = "captures/preview.png";
            let result = approved("browser.screenshot", json!({"path":custom})).await;
            assert_eq!(
                result["data"]["result"]["path"],
                json!(project_path.join(custom)),
                "{result}"
            );
            let alias = project_path.join("alias");
            std::os::unix::fs::symlink(&gateway.directory, &alias).unwrap();
            for path in [custom, "../escape.png", "alias/escape.png"] {
                let denied = approved("browser.screenshot", json!({"path":path})).await;
                assert_eq!(denied["ok"], false, "{denied}");
            }
            assert!(!gateway.directory.join("escape.png").exists());
            assert_eq!(std::fs::read(project_path.join(custom)).unwrap(), png);
            // Re-sharing while an approved screenshot is in progress must not
            // release pixels captured under the revoked grant to the filesystem.
            let marker = gateway.directory.join("screenshot-requested");
            std::fs::remove_file(&marker).unwrap();
            let hold = gateway.directory.join("hold-screenshot");
            std::fs::write(&hold, "").unwrap();
            let request = approved("browser.screenshot", json!({"path":"revoked.png"}));
            tokio::pin!(request);
            tokio::select! {
                reply = &mut request => panic!("screenshot returned before capture: {reply:?}"),
                () = async {
                    tokio::time::timeout(Duration::from_secs(5), async {
                        while !marker.exists() {tokio::time::sleep(Duration::from_millis(10)).await;}
                    }).await.expect("agent screenshot began");
                } => {}
            }
            for enabled in [false, true] {
                share(enabled).await.unwrap().error_for_status().unwrap();
            }
            std::fs::remove_file(&hold).unwrap();
            let result = request.await;
            assert_eq!(result["ok"], false, "{result}");
            assert!(!project_path.join("revoked.png").exists());
        }
        for input in [
            json!({"selector":"#save-draft", "timeoutMs":3000}),
            json!({"durationMs":10}),
        ] {
            let waited: Value = agent_read("browser.wait", input.clone())
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(waited["ok"], true, "{waited}");
            assert_eq!(waited["data"]["actionResult"], input);
            assert_eq!(waited["data"]["snapshot"], data["snapshot"]);
        }
        for input in [
            json!({}),
            json!({"selector":"#save-draft","durationMs":5}),
            json!({"durationMs":5001}),
            json!({"selector":"#hidden", "timeoutMs":220}),
        ] {
            let denied: Value = agent_read("browser.wait", input.clone())
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(denied["ok"], false, "{denied}");
            if input["selector"] == "#hidden" {
                assert!(
                    denied["message"].as_str().unwrap().contains("Timed out"),
                    "{denied}"
                );
            }
            assert!(!denied.to_string().contains("Manage drafts"));
        }
        secret_safe("true");
        #[cfg(target_os = "linux")]
        {
            let denied = approved("browser.screenshot", json!({"path":"private.png"})).await;
            assert_eq!(denied["ok"], false, "{denied}");
            assert!(!project_path.join("private.png").exists());
        }
        let denied: Value = agent_read("browser.inspect", json!({}))
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(denied["ok"], false);
        assert!(!denied.to_string().contains("Manage drafts"));
        for invalid in ["null", "1", r#""false""#] {
            secret_safe(invalid);
            let hidden: Value = inspect(&owner, "#save-draft")
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(hidden, json!({"inspect":null,"suppressed":true}));
            let hidden: Value = capture(&owner).await.unwrap().json().await.unwrap();
            assert_eq!(hidden, json!({"screenshot":null,"suppressed":true}));
            let hidden: Value = agent_read("browser.snapshot", json!({}))
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(hidden["ok"], false);
            assert!(!hidden.to_string().contains("Manage drafts"));
        }
        secret_safe("false");
        // A grant restored during an in-flight read cannot release the old capture.
        let hold = gateway.directory.join("hold-inspection");
        let marker = gateway.directory.join("inspection-requested");
        std::fs::remove_file(&marker).unwrap();
        std::fs::write(&hold, "").unwrap();
        let request = agent_read("browser.snapshot", json!({}));
        tokio::pin!(request);
        tokio::select! {
            reply=&mut request=>panic!("agent snapshot did not wait for fixture: {reply:?}"),
            ()=async {
                tokio::time::timeout(Duration::from_secs(5),async {
                    while !marker.exists(){tokio::time::sleep(Duration::from_millis(10)).await;}
                }).await.expect("agent snapshot began");
            }=>{}
        }
        // Toggling access must return without queuing a fresh events query
        // behind the held inspection, or the browser would reach its timeout.
        // The private session read above purged the pre-privacy events.
        // Restoring access must not resurrect them.
        for enabled in [false, true] {
            assert_eq!(shared_state(enabled).await, json!([]));
        }
        std::fs::remove_file(&hold).unwrap();
        let denied: Value = request.await.unwrap().json().await.unwrap();
        assert_eq!(denied["ok"], false, "{denied}");
        assert!(!denied.to_string().contains("Manage drafts"));
        share(false).await.unwrap().error_for_status().unwrap();

        // A tool approval cannot replace sharing, privacy or origin checks.
        let agent_target = format!("{startup_url}#agent");
        let agent_navigate = |url: &str| {
            approved(
                "browser.navigate",
                json!({"url": url, "browserId": data["browserId"]}),
            )
        };
        let denied = agent_navigate(&agent_target).await;
        assert_eq!(denied["ok"], false, "{denied}");
        share(true).await.unwrap().error_for_status().unwrap();
        let denied = agent_navigate("http://127.0.0.1:1/").await;
        assert_eq!(denied["ok"], false, "{denied}");
        secret_safe("true");
        let denied = agent_navigate(&agent_target).await;
        assert_eq!(denied["ok"], false, "{denied}");
        secret_safe("false");
        let marker = gateway.directory.join("agent-navigation");
        assert!(!marker.exists());
        let result = agent_navigate(&agent_target).await;
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["data"]["documentUrl"], agent_target);
        assert_eq!(result["data"]["browserId"], data["browserId"]);
        assert!(marker.exists());
        let open_target = format!("{startup_url}#open");
        let opened = approved(
            "browser.open",
            json!({"url":open_target,"selector":"#save-draft"}),
        )
        .await;
        assert_eq!(opened["data"]["documentUrl"], open_target, "{opened}");
        assert_eq!(opened["data"]["target"]["found"], true);
        share(false).await.unwrap().error_for_status().unwrap();

        let anchored = format!("{startup_url}#anchor");
        let navigate = |token: &str, url: &str| {
            client
                .post(format!("{}/api/preview/navigate", gateway.base))
                .bearer_auth(token)
                .json(&json!({"sessionId": session_id, "url": url}))
                .send()
        };
        assert_eq!(navigate(&other, &anchored).await.unwrap().status(), 404);
        assert_eq!(
            navigate(&owner, "http://127.0.0.1:1/")
                .await
                .unwrap()
                .status(),
            400
        );
        let navigated: Value = navigate(&owner, &anchored)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(navigated["session"]["metrics"]["url"], anchored);
        assert_eq!(
            navigated["session"]["remoteBrowser"],
            started["session"]["remoteBrowser"]
        );
        let reload = |token: &str| {
            client
                .post(format!("{}/api/preview/reload", gateway.base))
                .bearer_auth(token)
                .json(&json!({"sessionId": session_id}))
                .send()
        };
        assert_eq!(reload(&other).await.unwrap().status(), 404);
        let reloaded: Value = reload(&owner)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(reloaded["session"]["metrics"]["url"], anchored);
        assert_eq!(reloaded["session"]["metrics"]["title"], "Reloaded page");
        assert_eq!(
            reloaded["session"]["remoteBrowser"],
            started["session"]["remoteBrowser"]
        );

        let history = |token: &str, direction: &str| {
            client
                .post(format!("{}/api/preview/history", gateway.base))
                .bearer_auth(token)
                .json(&json!({"sessionId": session_id, "direction": direction}))
                .send()
        };
        assert_eq!(history(&other, "back").await.unwrap().status(), 404);
        let visible_anchor = format!("{startup_url}#visible");
        // Forward at the approved-origin boundary, then back past silent entries,
        // duplicates and a redirect. Another back at startup leaves about:blank unused.
        for (direction, expected) in [
            ("forward", anchored.as_str()),
            ("back", startup_url.as_str()),
            ("back", startup_url.as_str()),
            ("forward", visible_anchor.as_str()),
        ] {
            let response = history(&owner, direction).await.unwrap();
            let status = response.status();
            let body = response.text().await.unwrap();
            assert!(status.is_success(), "history {direction}: {status} {body}");
            let result: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(result["session"]["metrics"]["url"], expected);
            assert_eq!(
                result["session"]["remoteBrowser"],
                started["session"]["remoteBrowser"]
            );
        }

        let page_attachments = gateway.directory.join("page-attachments");
        assert_eq!(
            std::fs::read_to_string(&page_attachments).unwrap(),
            "attached\nattached\n"
        );
        let pending_marker = gateway.directory.join("history-command-pending");
        {
            let pending = history(&owner, "forward");
            tokio::pin!(pending);
            let entered_cdp = async {
                while !pending_marker.exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            tokio::select! {
                response = &mut pending => panic!("stalled history returned early: {response:?}"),
                entered = tokio::time::timeout(Duration::from_secs(3), entered_cdp) => {
                    entered.expect("history entered the CDP event wait");
                }
            }
        }
        let recovered: Value =
            tokio::time::timeout(Duration::from_secs(5), history(&owner, "back"))
                .await
                .expect("cancelled history released the browser control")
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
        assert_eq!(recovered["session"]["metrics"]["url"], startup_url);
        assert_eq!(
            std::fs::read_to_string(page_attachments).unwrap(),
            "attached\nattached\nattached\n"
        );
        assert_eq!(
            recovered["session"]["remoteBrowser"],
            started["session"]["remoteBrowser"]
        );
    }

    // GET /api/preview/session/:sessionId and /api/preview/logs/:sessionId
    let state_resp: Value = client
        .get(format!("{}/api/preview/session/{session_id}", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(state_resp["session"]["status"], "ready");

    let logs_resp: Value = client
        .get(format!("{}/api/preview/logs/{session_id}", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let log_texts: Vec<&str> = logs_resp["logs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["text"].as_str())
        .collect();
    assert!(
        log_texts
            .iter()
            .any(|line| line.contains(&format!("preview-server-ready:{free_port}"))),
        "expected startup log line, got: {log_texts:?}"
    );

    // POST /api/preview/share
    let share_resp: Value = client
        .post(format!("{}/api/preview/share", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"sessionId": session_id, "sharedWithAgent": true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(share_resp["session"]["sharedWithAgent"], true);

    // POST /api/preview/access + dev-proxy and token-proxy routes (root + nested path)
    let access: Value = client
        .post(format!("{}/api/preview/access", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"source": format!("/api/dev-proxy/{free_port}")}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let preview_url = reqwest::Url::parse(access["url"].as_str().unwrap()).unwrap();
    let preview_token = preview_url
        .path()
        .strip_prefix("/preview/")
        .and_then(|rest| rest.split('/').next())
        .unwrap();
    for (url, expected_body) in [
        (
            format!("{}/api/dev-proxy/{free_port}", gateway.base),
            "preview-ok:/",
        ),
        (
            format!("{}/api/dev-proxy/{free_port}/hello", gateway.base),
            "preview-ok:/hello",
        ),
        (
            format!("{}/preview/{preview_token}/proxy/{free_port}", gateway.base),
            "preview-ok:/",
        ),
        (
            format!(
                "{}/preview/{preview_token}/proxy/{free_port}/hello",
                gateway.base
            ),
            "preview-ok:/hello",
        ),
    ] {
        let resp = client.get(&url).bearer_auth(&owner).send().await.unwrap();
        assert_eq!(resp.status(), 200, "{url}");
        assert_eq!(resp.text().await.unwrap(), expected_body, "{url}");
    }
    // Another user is denied access to the owner's dev-proxy port.
    let other_proxy = client
        .get(format!("{}/api/dev-proxy/{free_port}", gateway.base))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert!(
        other_proxy.status() == 403 || other_proxy.status() == 404,
        "other user status: {}",
        other_proxy.status()
    );

    // A concurrent restart joins the same process, consent request, and viewer generation.
    let restart = || async {
        client
            .post(format!("{}/api/preview/restart", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"sessionId": session_id}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let (restart_resp, concurrent_restart, _) = tokio::join!(
        restart(),
        restart(),
        approve_consent(
            client.clone(),
            gateway.base.clone(),
            owner.clone(),
            "preview.start"
        )
    );
    assert_eq!(restart_resp, concurrent_restart);
    assert_eq!(restart_resp["session"]["status"], "ready");
    let restart_metrics = &restart_resp["session"]["metrics"];
    if managed {
        assert_eq!(restart_metrics["url"], startup_url);
        assert_eq!(restart_metrics["title"], "Startup page");
        assert_eq!(
            restart_metrics["sampledAt"],
            restart_resp["session"]["updatedAt"]
        );
    } else {
        assert!(restart_metrics.is_null());
    }
    if let Some(old) = viewer {
        assert_ne!(
            started["session"]["remoteBrowser"]["novncPort"],
            restart_resp["session"]["remoteBrowser"]["novncPort"]
        );
        assert!(matches!(tokio_tungstenite::connect_async(old).await,
            Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status() == 403));
        let mut stream = viewer_socket.unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .unwrap();
        assert!(!matches!(closed, Some(Ok(Message::Binary(_)))));
        let old_source = started["session"]["remoteBrowser"]["novncUrl"]
            .as_str()
            .unwrap();
        assert_eq!(
            viewer_grant(&owner, old_source).await.unwrap().status(),
            404
        );
        let (_, mut replacement) = open_viewer(&restart_resp["session"]).await;
        replacement.close(None).await.unwrap();
    }

    // POST /api/preview/stop unregisters the port and stops the preview.
    let stop_resp: Value = client
        .post(format!("{}/api/preview/stop", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"sessionId": session_id}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stop_resp["ok"], true);
    let after_stop = client
        .get(format!("{}/api/dev-proxy/{free_port}", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert!(
        after_stop.status() == 403 || after_stop.status() == 404,
        "after stop status: {}",
        after_stop.status()
    );
    if managed {
        let source = &restart_resp["session"]["remoteBrowser"]["novncUrl"];
        let removed = client
            .post(format!("{}/api/preview/access", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"source": source}))
            .send()
            .await
            .unwrap();
        assert_eq!(removed.status(), 404);
        let removal_count = || {
            std::fs::read_dir(&gateway.directory)
                .unwrap()
                .map(|entry| entry.unwrap())
                .filter(|entry| entry.file_name().to_string_lossy().starts_with("removed-"))
                .count()
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            while removal_count() != 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("both isolated containers should be reaped by exact ID");

        let archived_preview = start(&session_id).await;
        assert_eq!(archived_preview["session"]["status"], "ready");
        client
            .post(format!(
                "{}/api/sessions/{session_id}/archive",
                gateway.base
            ))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let archived_viewer = &archived_preview["session"]["remoteBrowser"]["novncUrl"];
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let viewer = client
                    .post(format!("{}/api/preview/access", gateway.base))
                    .bearer_auth(&owner)
                    .json(&json!({"source": archived_viewer}))
                    .send()
                    .await
                    .unwrap();
                let origin = client
                    .get(format!("{}/api/dev-proxy/{free_port}", gateway.base))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap();
                if viewer.status() == 404
                    && matches!(origin.status().as_u16(), 403 | 404)
                    && removal_count() == 3
                    && tokio::net::TcpStream::connect(("127.0.0.1", free_port))
                        .await
                        .is_err()
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("archiving must close the viewer, proxy registration and origin");

        let new_session: Value = client
            .post(format!("{}/api/sessions", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"projectId": project_id, "projectPath": project_path}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let active = start(new_session["id"].as_str().unwrap()).await;
        assert_eq!(active["session"]["status"], "ready");
        drop(ws_stream);
        // SAFETY: this test owns the child and has not reaped it.
        assert_eq!(
            unsafe { libc::kill(gateway.child.id() as i32, libc::SIGTERM) },
            0
        );
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                if let Some(status) = gateway.child.try_wait().unwrap() {
                    assert!(status.success(), "gateway shutdown returned {status}");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("gateway shutdown must await managed preview cleanup");
        assert_eq!(removal_count(), 4);
        assert!(
            tokio::net::TcpStream::connect(("127.0.0.1", free_port))
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn webhook_routes_require_secret_and_trigger_wake_and_agent_through_the_binary() {
    let gateway = Gateway::start_with_env(&[("HOOK_SECRET", "test-hook-secret-123")]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    for path in ["/hooks/wake", "/hooks/agent"] {
        let missing = client
            .post(format!("{}{path}", gateway.base))
            .json(&json!({"hello": "world"}))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 401, "{path} missing token");
        let wrong = client
            .post(format!("{}{path}", gateway.base))
            .header("x-hook-token", "wrong-secret")
            .json(&json!({"hello": "world"}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 401, "{path} wrong token");
    }

    let wake = client
        .post(format!("{}/hooks/wake", gateway.base))
        .header("x-hook-token", "test-hook-secret-123")
        .send()
        .await
        .unwrap();
    assert_eq!(wake.status(), 200);
    assert_eq!(wake.json::<Value>().await.unwrap(), json!({"ok": true}));

    let agent = client
        .post(format!("{}/hooks/agent", gateway.base))
        .header("x-hook-token", "test-hook-secret-123")
        .json(&json!({"event": "deploy", "ref": "main"}))
        .send()
        .await
        .unwrap();
    assert_eq!(agent.status(), 200);
    assert_eq!(
        agent.json::<Value>().await.unwrap(),
        json!({"ok": true, "result": {"accepted": true}})
    );
}

#[tokio::test]
async fn security_workbench_lifecycle_and_monitors_work_through_the_binary() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let send_nosniff = Arc::new(AtomicBool::new(false));
    let delay_response = Arc::new(AtomicBool::new(false));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target_port = listener.local_addr().unwrap().port();
    let server_flag = send_nosniff.clone();
    let server_delay = delay_response.clone();
    let server_task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let flag = server_flag.clone();
            let delay = server_delay.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf).await;
                if delay.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                }
                let extra = if flag.load(Ordering::SeqCst) {
                    "X-Content-Type-Options: nosniff\r\n"
                } else {
                    ""
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n{extra}Connection: close\r\n\r\nok"
                );
                let _ = socket.write_all(resp.as_bytes()).await;
            });
        }
    });

    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();

    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "sec-wb-owner", "password": "sec-wb-password-123"}))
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
        .to_owned();

    // GET /api/security/engines
    let engines: Value = client
        .get(format!("{}/api/security/engines", gateway.base))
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
        engines.as_array().is_some_and(|a| a.len() == 3),
        "{engines}"
    );

    // Authorize a bounded local scope for our loopback HTTP target.
    let expires_at = (chrono::Utc::now() + chrono::Duration::minutes(15))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let scope_resp = client
        .post(format!("{}/api/security/scopes", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "authorized": true,
            "targets": ["127.0.0.1"],
            "exclusions": [],
            "ports": [target_port],
            "methods": ["http"],
            "expiresAt": expires_at,
            "reason": "Local security workbench verification"
        }))
        .send()
        .await
        .unwrap();
    let scope_status = scope_resp.status();
    let scope_body: Value = scope_resp.json().await.unwrap();
    assert!(
        scope_status.is_success(),
        "scope creation failed ({scope_status}): {scope_body}"
    );
    let scope_id = scope_body["id"]
        .as_str()
        .or_else(|| scope_body["scope"]["id"].as_str())
        .unwrap()
        .to_owned();

    let run_check = |client: &reqwest::Client, base: &str, owner: &str, scope_id: &str| {
        let client = client.clone();
        let base = base.to_owned();
        let owner = owner.to_owned();
        let scope_id = scope_id.to_owned();
        async move {
            let started = client
                .post(format!("{base}/api/security/checks"))
                .bearer_auth(&owner)
                .json(&json!({
                    "scopeId": scope_id,
                    "profile": "http",
                    "target": "127.0.0.1",
                    "port": target_port,
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(started.status(), 202);
            let run: Value = started.json().await.unwrap();
            let id = run["id"].as_str().unwrap().to_owned();
            for _ in 0..80 {
                let current: Value = client
                    .get(format!("{base}/api/security/checks/{id}"))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if current["status"] != "running" {
                    return current;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            panic!("check {id} did not finish");
        }
    };

    // Run check 1 (issue present: missing X-Content-Type-Options).
    let run1 = run_check(&client, &gateway.base, &owner, &scope_id).await;
    assert_eq!(run1["status"], "completed", "{run1}");
    let finding_id = run1["findings"][0]["id"].as_str().unwrap().to_owned();

    // GET /api/security/findings/:id/plan
    let plan: Value = client
        .get(format!(
            "{}/api/security/findings/{finding_id}/plan",
            gateway.base
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(plan["recommendation"].as_str().is_some(), "{plan}");

    // POST /api/security/findings/:id/decision
    let decision: Value = client
        .post(format!(
            "{}/api/security/findings/{finding_id}/decision",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({"disposition": "accepted-risk"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(decision["disposition"], "accepted-risk", "{decision}");

    // Run check 2 + POST /api/security/comparisons
    let run2 = run_check(&client, &gateway.base, &owner, &scope_id).await;
    assert_eq!(run2["status"], "completed", "{run2}");
    let compare: Value = client
        .post(format!("{}/api/security/comparisons", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "beforeRunId": run1["id"],
            "afterRunId": run2["id"],
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(compare["comparable"], true, "{compare}");

    // Fix the server header and verify-absent via POST /api/security/findings/:id/verify.
    send_nosniff.store(true, Ordering::SeqCst);
    let verified: Value = client
        .post(format!(
            "{}/api/security/findings/{finding_id}/verify",
            gateway.base
        ))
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
    assert_eq!(verified["status"], "verified-absent", "{verified}");

    // POST /api/security/checks/:id/cancel on an in-flight slow check
    delay_response.store(true, Ordering::SeqCst);
    let slow_run: Value = client
        .post(format!("{}/api/security/checks", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "scopeId": scope_id,
            "profile": "http",
            "target": "127.0.0.1",
            "port": target_port,
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let slow_id = slow_run["id"].as_str().unwrap();
    let cancel_resp: Value = client
        .post(format!(
            "{}/api/security/checks/{slow_id}/cancel",
            gateway.base
        ))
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
    assert_eq!(cancel_resp["ok"], true);
    // Wait for cancelled run to settle before deleting.
    for _ in 0..40 {
        let current: Value = client
            .get(format!("{}/api/security/checks/{slow_id}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if current["status"] != "running" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // DELETE /api/security/checks/:id
    let deleted = client
        .delete(format!(
            "{}/api/security/checks/{}",
            gateway.base,
            run2["id"].as_str().unwrap()
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);

    // POST /api/security/monitors
    let monitor_resp = client
        .post(format!("{}/api/security/monitors", gateway.base))
        .bearer_auth(&owner)
        // Node `security.monitor.schedule`: minutes ∈ {15, 30, 60}, and the
        // network profile is authorized against an explicit in-scope target.
        .json(&json!({
            "scopeId": scope_id,
            "profile": "http",
            "target": "127.0.0.1",
            "port": target_port,
            "minutes": 60
        }))
        .send()
        .await
        .unwrap();
    let monitor_status = monitor_resp.status();
    let monitor: Value = monitor_resp.json().await.unwrap();
    assert!(
        monitor_status.is_success(),
        "monitor creation failed ({monitor_status}): {monitor}"
    );
    assert_eq!(monitor["scopeId"], scope_id, "{monitor}");
    assert!(monitor["expiresAt"].is_string(), "{monitor}");
    let job_id = monitor["jobId"]
        .as_str()
        .expect("monitor job id")
        .to_owned();
    let jobs: Value = client
        .get(format!("{}/api/jobs", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    // `/api/jobs` is the paginated `{items,total,page,size}` job list.
    let job = jobs["items"]
        .as_array()
        .and_then(|list| list.iter().find(|job| job["id"] == job_id.as_str()))
        .unwrap_or_else(|| panic!("scheduled monitor job missing: {jobs}"));
    assert_eq!(job["tool_name"], "security.monitor.tick", "{job}");
    assert_eq!(job["cron_expression"], "0 * * * *", "{job}");
    assert_eq!(job["enabled"], true, "{job}");
    assert_eq!(
        job["payload"]["args"]["monitorJobId"],
        job_id.as_str(),
        "{job}"
    );

    // An unsupported interval is rejected like Node.
    let bad = client
        .post(format!("{}/api/security/monitors", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "scopeId": scope_id,
            "profile": "http",
            "target": "127.0.0.1",
            "port": target_port,
            "minutes": 5
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);
    let bad: Value = bad.json().await.unwrap();
    assert_eq!(bad["error"], "Unsupported monitoring interval or profile");

    server_task.abort();
}

#[tokio::test]
async fn agent_control_halt_stops_running_work_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "halt-owner", "password": "halt-password-123"}))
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
        .to_owned();

    let halted: Value = client
        .post(format!("{}/api/agent-control/halt", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"reason": "Emergency maintenance"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(halted["state"]["halted"], true, "{halted}");
    assert_eq!(halted["state"]["reason"], "Emergency maintenance");
    assert!(halted["stopError"].is_null(), "{halted}");

    let resumed: Value = client
        .post(format!("{}/api/agent-control/resume", gateway.base))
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
    assert_eq!(resumed["state"]["halted"], false, "{resumed}");
}

#[tokio::test]
async fn plan_run_apply_and_cleanup_work_through_the_binary() {
    let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    let gateway = Gateway::start_with_env(&[("PATH", &path_env)]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "plan-apply-owner", "password": "plan-apply-pass-123"}))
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
        .to_owned();

    // Create a local Git repository inside the gateway's project directory.
    let repo_dir = gateway.directory.join("plan-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(&repo_dir)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init", "-b", "main"]);
    std::fs::write(repo_dir.join("README.md"), "base\n").unwrap();
    run_git(&["add", "README.md"]);
    run_git(&["commit", "-m", "init"]);

    // Register repository, create an approved plan, and seed a completed plan run with an integration branch.
    let repo: Value = client
        .post(format!("{}/api/repos", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "name": "plan-repo",
            "localPath": repo_dir.to_string_lossy(),
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo_id = repo["repo"]["id"]
        .as_str()
        .or_else(|| repo["repository"]["id"].as_str())
        .or_else(|| repo["id"].as_str())
        .unwrap()
        .to_owned();
    let plan: Value = client
        .post(format!("{}/api/repos/{repo_id}/plans", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "title": "Apply test plan",
            "tasks": [{"id": "t1", "title": "Task 1", "prompt": "Do task 1"}]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let plan_id = plan["plan"]["id"]
        .as_str()
        .or_else(|| plan["id"].as_str())
        .unwrap()
        .to_owned();

    // Seed a completed plan_run row in SQLite and create its integration branch.
    let run_id = "run-apply-test-1";
    let user_id: String = {
        let conn = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let uid: String = conn
            .query_row(
                "SELECT id FROM users WHERE username = 'plan-apply-owner'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        conn.execute(
            "INSERT INTO orchestration_runs (id, plan_id, user_id, repo_id, title, status, max_workers, definition, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, 'Apply test plan', 'completed', 1, '{\"tasks\":[]}', ?5, ?5)",
            rusqlite::params![run_id, plan_id, uid, repo_id, now],
        )
        .unwrap();
        uid
    };
    assert!(!user_id.is_empty());

    let branch = format!("jait/wf/{run_id}/integration");
    run_git(&["checkout", "-b", &branch]);
    std::fs::write(repo_dir.join("feature.txt"), "applied-feature\n").unwrap();
    run_git(&["add", "feature.txt"]);
    run_git(&["commit", "-m", "add feature"]);
    run_git(&["checkout", "main"]);

    // POST /api/plan-runs/:runId/apply merges the integration branch into main.
    let applied: Value = client
        .post(format!("{}/api/plan-runs/{run_id}/apply", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"cleanup": true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(applied["applied"]["merged"], true, "{applied}");
    assert!(repo_dir.join("feature.txt").exists());

    // POST /api/plan-runs/:runId/cleanup deletes the merged workflow branch.
    let cleanup: Value = client
        .post(format!("{}/api/plan-runs/{run_id}/cleanup", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"deleteMergedBranches": true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        cleanup["cleanup"]["deletedBranches"],
        json!([branch]),
        "{cleanup}"
    );
}

#[tokio::test]
async fn background_services_janitor_reaper_and_recovery_run_through_the_binary() {
    let gateway = Gateway::start_with_env(&[
        ("JAIT_DISK_JANITOR_ENABLED", "1"),
        ("JAIT_DISK_JANITOR_INITIAL_DELAY_MS", "50"),
        ("JAIT_DISK_JANITOR_INTERVAL_MS", "500"),
        ("JAIT_DEVTOOLS_CLEANUP_INTERVAL_MS", "50"),
        ("JAIT_TERMINAL_REAPER_INTERVAL_MS", "50"),
        ("JAIT_BG_SWEEP_INTERVAL_MS", "50"),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();

    // Verify gateway stays healthy while disk janitor, devtools cleanup, terminal/browser reapers,
    // orchestrator sweeps/heartbeat/standby, review sync, and startup recovery run cleanly.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let health = client
        .get(format!("{}/health", gateway.base))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), 200);
}

#[tokio::test]
async fn session_loop_checks_plan_and_retry_tool_work_through_the_binary() {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into());
    let gateway = Gateway::start_with_env(&[("PATH", &path)]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "chat-plan-owner", "password": "chat-plan-pass-123"}))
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
        .to_owned();
    let workspace = gateway.directory.join("loop-project");
    std::fs::create_dir_all(workspace.join("tests")).unwrap();
    std::fs::write(workspace.join("tests/original.txt"), b"baseline\n").unwrap();
    std::fs::write(workspace.join("jest.config.js"), b"configuration\n").unwrap();
    std::fs::write(workspace.join("README.md"), b"ordinary project content\n").unwrap();
    std::fs::create_dir(workspace.join(".aws")).unwrap();
    std::fs::write(workspace.join(".aws/test_denied.py"), b"denied fixture\n").unwrap();
    let external = gateway.directory.join("outside.txt");
    std::fs::write(&external, b"outside project\n").unwrap();
    std::os::unix::fs::symlink(&external, workspace.join("tests/external.txt")).unwrap();
    let project = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"title":"Loop test project", "nodeId":"gateway", "rootPath": workspace}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"projectId":project["id"], "projectPath":workspace}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let sid = session["id"].as_str().unwrap().to_owned();

    // Seed saved goalLoop, pendingPlan, and a persisted tool call on this owned session.
    {
        let conn = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let meta = json!({
            "loop": {
                "id": "loop-1",
                "goal": "Test goal",
                "criteria": ["Pass tests"],
                "milestones": ["Pass tests"],
                "completedMilestones": 0,
                "status": "paused",
                "revision": 1,
                "iteration": 1,
                "checkedIteration": 0,
                "summary": "",
                "nextMessage": "Continue",
                "evidence": [],
                "updatedAt": now,
            },
            "pendingPlan": {
                "id": "plan-pending-1",
                "title": "Refactor module",
                "status": "pending",
                "steps": ["Edit file", "Run tests"]
            }
        });
        conn.execute(
            "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
            rusqlite::params![meta.to_string(), &sid],
        )
        .unwrap();
        let calls =
            json!([{"id": "call-retry-1", "name": "file.read", "input": {"path": "README.md"}}]);
        conn.execute(
            "INSERT INTO messages (id, session_id, role, content, tool_calls, created_at)
             VALUES (?1, ?2, 'assistant', '', ?3, ?4)",
            rusqlite::params!["msg-retry-1", &sid, calls.to_string(), &now],
        )
        .unwrap();
    }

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
    let stranger = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({
            "username": "chat-plan-stranger",
            "password": "chat-plan-pass-123",
            "invitation": invitation["invitation"],
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let stranger_token = stranger["access_token"].as_str().unwrap();
    let checks_url = format!("{}/api/sessions/{sid}/loop/checks", gateway.base);
    let valid_checks = json!({"checks": [{"command": "bun run test", "hidden": true}]});
    let malformed_checks = json!({"checks": [{"hidden": true}]});
    for payload in [&valid_checks, &malformed_checks] {
        let denied = client
            .put(&checks_url)
            .bearer_auth(stranger_token)
            .json(payload)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
    }
    let malformed = client
        .put(&checks_url)
        .bearer_auth(&owner)
        .json(&malformed_checks)
        .send()
        .await
        .unwrap();
    assert_eq!(malformed.status(), 400);
    let conflict = client
        .put(&checks_url)
        .bearer_auth(&owner)
        .json(&valid_checks)
        .send()
        .await
        .unwrap();
    assert_eq!(conflict.status(), 409);
    assert_eq!(
        conflict.json::<Value>().await.unwrap(),
        json!({"error":"LOOP_CONFLICT","details":"This goal has no project directory for checks"})
    );
    let saved: Value = client
        .get(format!("{}/api/sessions/{sid}/loop", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["loop"]["revision"].as_f64(), Some(1.0));
    assert!(saved["loop"].get("checks").is_none());

    let agent_check = json!({"id":"agent-1", "source":"agent", "command":"bun run lint"});
    {
        let conn = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let metadata: String = conn
            .query_row(
                "SELECT metadata FROM sessions WHERE id = ?1",
                [&sid],
                |row| row.get(0),
            )
            .unwrap();
        let mut metadata: Value = serde_json::from_str(&metadata).unwrap();
        let goal = &mut metadata["loop"];
        goal["workspaceRoot"] = json!(workspace);
        goal["checks"] = json!([agent_check, {"id":"user-1", "source":"user", "command":"old"}]);
        goal["checkResults"] = json!({"passed": false});
        goal["completionRetry"] = json!({"paused":true});
        conn.execute(
            "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
            rusqlite::params![metadata.to_string(), &sid],
        )
        .unwrap();
    }

    for (check, detail) in [
        (
            json!({"command":" \n "}),
            "Too small: expected string to have >=1 characters",
        ),
        (
            json!({"command":"test", "criterion":0.5}),
            "Check 1 names an invalid criterion",
        ),
        (
            json!({"command":"test", "criterion":1}),
            "Check 1 names an invalid criterion",
        ),
        (
            json!({"command":"test", "timeoutSeconds":0}),
            "Too small: expected number to be >0",
        ),
    ] {
        let invalid = client
            .put(&checks_url)
            .bearer_auth(&owner)
            .json(&json!({"checks": [check]}))
            .send()
            .await
            .unwrap();
        assert_eq!(invalid.status(), 409);
        let body: Value = invalid.json().await.unwrap();
        assert_eq!(body["error"], "LOOP_CONFLICT");
        assert!(body["details"].as_str().unwrap().contains(detail), "{body}");
    }
    let configured: Value = client
        .put(&checks_url)
        .bearer_auth(&owner)
        .json(&json!({"checks": [{
            "id":"forged", "source":"agent", "command":"\u{feff} bun run test  ",
            "criterion":0.0, "hidden":true, "timeoutSeconds":60.0,
        }]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(configured["loop"]["revision"].as_f64(), Some(3.0));
    assert_eq!(
        configured["loop"]["checks"],
        json!([
            agent_check,
            {"id":"user-1", "source":"user", "command":"bun run test", "criterion":0,
             "hidden":true, "timeoutSeconds":60},
        ])
    );
    assert!(configured["loop"].get("checkResults").is_none());
    assert!(configured["loop"].get("completionRetry").is_none());
    let guard = &configured["loop"]["guard"];
    assert_eq!(guard["count"], 2);
    // Same digest as the TypeScript fallback capture of these two files.
    assert_eq!(
        guard["digest"],
        "047b6b7feae0e9536b70fe06cbf3c2051315768613a8300de634b1185bd2dbd6"
    );
    assert!(guard["takenAt"].as_str().is_some());
    assert!(guard.get("entries").is_none());
    let snapshot = std::fs::read_dir(gateway.directory.join("loop-guards"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(
        snapshot
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with(&format!("-{}.json", guard["digest"].as_str().unwrap(),))
    );
    let entries: Value = serde_json::from_slice(&std::fs::read(snapshot).unwrap()).unwrap();
    assert_eq!(entries.as_object().unwrap().len(), 2);
    assert!(entries["tests/original.txt"].as_str().is_some());
    assert!(entries["jest.config.js"].as_str().is_some());
    assert!(guard.get("baseCommit").is_none());

    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .current_dir(&workspace)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    std::fs::write(workspace.join(".gitignore"), b"tests/ignored.txt\n").unwrap();
    std::fs::write(workspace.join("tests/ignored.txt"), b"ignored fixture\n").unwrap();
    git(&[
        "add",
        "--",
        ".gitignore",
        "jest.config.js",
        "tests/original.txt",
        "tests/external.txt",
    ]);
    git(&[
        "-c",
        "user.name=Loop Fixture",
        "-c",
        "user.email=loop@example.test",
        "commit",
        "-qm",
        "Initial test fixture",
    ]);
    let head = git(&["rev-parse", "HEAD"]);
    std::fs::write(workspace.join("tests/original.txt"), b"new baseline\n").unwrap();
    let cleared: Value = client
        .put(&checks_url)
        .bearer_auth(&owner)
        .json(&json!({"checks": []}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["loop"]["revision"].as_f64(), Some(5.0));
    assert_eq!(cleared["loop"]["checks"], json!([agent_check]));
    assert_eq!(cleared["loop"]["milestones"], json!(["Pass tests"]));
    assert_eq!(cleared["loop"]["completedMilestones"], 0);
    assert_eq!(cleared["loop"]["guard"]["count"], 2);
    assert_eq!(cleared["loop"]["guard"]["baseCommit"], head);
    assert_ne!(cleared["loop"]["guard"]["digest"], guard["digest"]);
    let persisted: String = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite"))
        .unwrap()
        .query_row(
            "SELECT metadata FROM sessions WHERE id = ?1",
            [&sid],
            |row| row.get(0),
        )
        .unwrap();
    let persisted: Value = serde_json::from_str(&persisted).unwrap();
    assert_eq!(persisted["loop"]["checks"], cleared["loop"]["checks"]);
    assert!(persisted["loop"].get("completionRetry").is_none());

    let loop_url = format!("{}/api/sessions/{sid}/loop", gateway.base);
    for (action, status, revision) in [("resume", "running", 6.0), ("pause", "paused", 7.0)] {
        let updated: Value = client
            .post(&loop_url)
            .bearer_auth(&owner)
            .json(&json!({"action":action}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let current = &updated["loop"];
        assert_eq!(current["status"], status);
        assert_eq!(current["revision"].as_f64(), Some(revision));
        for field in [
            "checks",
            "guard",
            "milestones",
            "completedMilestones",
            "workspaceRoot",
        ] {
            assert_eq!(current[field], cleared["loop"][field]);
        }
        assert_eq!(current["checkedIteration"].as_f64(), Some(-1.0));
    }

    // Simulate a saved goal whose final check came from the owner.
    {
        let conn = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        conn.execute(
            "UPDATE sessions SET metadata = json_set(metadata, '$.loop.checks[0].source', 'user')
             WHERE id = ?1",
            [&sid],
        )
        .unwrap();
    }
    let unchecked: Value = client
        .put(&checks_url)
        .bearer_auth(&owner)
        .json(&json!({"checks": []}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(unchecked["loop"].get("checks").is_none());
    let resumed: Value = client
        .post(&loop_url)
        .bearer_auth(&owner)
        .json(&json!({"action": "resume"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["loop"]["status"], "running");
    assert!(resumed["loop"].get("checks").is_none());
    for field in [
        "guard",
        "milestones",
        "completedMilestones",
        "workspaceRoot",
    ] {
        assert_eq!(unchecked["loop"][field], cleared["loop"][field]);
        assert_eq!(resumed["loop"][field], cleared["loop"][field]);
    }

    // GET /api/sessions/:sessionId/plan
    let plan_url = format!("{}/api/sessions/{sid}/plan", gateway.base);
    let denied = client
        .get(&plan_url)
        .bearer_auth(stranger_token)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
    assert!(!denied.text().await.unwrap().contains("plan-pending-1"));
    let pending = client
        .get(&plan_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(pending.status(), 200);
    assert_eq!(pending.headers()["cache-control"], "private, no-store");
    let got_plan: Value = pending.json().await.unwrap();
    assert_eq!(got_plan["plan"]["id"], "plan-pending-1", "{got_plan}");

    // POST /api/sessions/:sessionId/plan/reject
    let rejected: Value = client
        .post(format!("{}/api/sessions/{sid}/plan/reject", gateway.base))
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
    assert_eq!(rejected["ok"], true);
    assert_eq!(rejected["plan"]["status"], "rejected");

    // Re-seed pendingPlan and test POST /api/sessions/:sessionId/plan/execute
    {
        let conn = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let meta = json!({
            "pendingPlan": {
                "id": "plan-pending-2",
                "title": "Ship fix",
                "status": "pending"
            }
        });
        conn.execute(
            "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
            rusqlite::params![meta.to_string(), &sid],
        )
        .unwrap();
    }
    let executed: Value = client
        .post(format!("{}/api/sessions/{sid}/plan/execute", gateway.base))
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
    assert_eq!(executed["ok"], true);
    assert_eq!(executed["plan"]["status"], "executing");

    // POST /api/sessions/:sessionId/retry-tool
    let retried: Value = client
        .post(format!("{}/api/sessions/{sid}/retry-tool", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"callId": "call-retry-1"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(retried["ok"], true);
    assert_eq!(retried["toolName"], "file.read");
}
