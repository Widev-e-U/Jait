use super::*;
use futures_util::StreamExt;
use std::sync::Arc;

async fn read_until(mut response: reqwest::Response, marker: &str) -> String {
    assert_eq!(response.status(), 200);
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.unwrap() {
        bytes.extend(chunk);
        let text = String::from_utf8_lossy(&bytes);
        if text.contains(marker) {
            return text.into_owned();
        }
    }
    panic!("missing {marker}: {}", String::from_utf8_lossy(&bytes));
}

#[tokio::test]
async fn disconnected_turn_replays_and_survives_restart_once() {
    let release = Arc::new(tokio::sync::Notify::new());
    let gate = release.clone();
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move || {
            let gate = gate.clone();
            async move {
                let chunks = futures_util::stream::iter(["alpha", "omega"]).then(move |part| {
                    let gate = gate.clone();
                    async move {
                        let last = part == "omega";
                        if last {
                            gate.notified().await;
                        }
                        let reason = last.then_some("stop");
                        let chunk =
                            json!({"choices":[{"delta":{"content":part},"finish_reason":reason}]});
                        Ok::<_, std::convert::Infallible>(format!(
                            "data: {chunk}\n\n{}",
                            if last { "data: [DONE]\n\n" } else { "" }
                        ))
                    }
                });
                (
                    [("content-type", "text/event-stream")],
                    axum::body::Body::from_stream(chunks),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let mut gateway = Gateway::start();
    let client = client();
    let (owner, _) = owner_and_intruder(&client, &gateway.base).await;
    let settings = json!({
        "api_keys": {
            "OPENAI_BASE_URL": format!("http://{address}/v1"),
            "OPENAI_API_KEY": "test-key"
        },
        "selected_model": "fixture-model"
    });
    let (status, _) = call(
        &client,
        &gateway.base,
        Some(&owner),
        "PATCH",
        "/api/auth/settings",
        settings,
    )
    .await;
    assert_eq!(status, 200);
    let id = new_session(&client, &gateway.base, &owner).await;
    let send = |base: &str| {
        client
            .post(format!("{base}/api/chat"))
            .bearer_auth(&owner)
            .json(
                &json!({"sessionId":id,"content":"recover me","clientMessageId":"user-abcdefgh-1"}),
            )
    };
    // Drop the HTTP body before the model can finish.
    read_until(send(&gateway.base).send().await.unwrap(), "alpha").await;
    release.notify_one();
    let replay = client
        .get(format!("{}/api/sessions/{id}/events", gateway.base))
        .header("Last-Event-ID", "0")
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    let text = read_until(replay, "\"type\":\"done\"").await;
    let frames: Vec<Value> = text
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|payload| serde_json::from_str(payload).unwrap())
        .collect();
    let answer: String = frames
        .iter()
        .filter(|frame| frame["type"] == "token")
        .map(|frame| frame["content"].as_str().unwrap())
        .collect();
    assert_eq!(answer, "alphaomega", "{text}");
    gateway.restart();
    let (status, history) = call(
        &client,
        &gateway.base,
        Some(&owner),
        "GET",
        &format!("/api/sessions/{id}/messages"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(history["streaming"], false);
    assert_eq!(history["total"], 2);
    let mut saved_messages: Vec<_> = history["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| {
            (
                message["role"].as_str().unwrap(),
                message["content"].as_str().unwrap(),
            )
        })
        .collect();
    saved_messages.sort_unstable();
    assert_eq!(
        saved_messages,
        [("assistant", "alphaomega"), ("user", "recover me")]
    );

    let retry = send(&gateway.base).send().await.unwrap();
    assert_eq!(retry.status(), 409);
    assert_eq!(
        retry.json::<Value>().await.unwrap()["error"],
        "MESSAGE_ID_ALREADY_EXISTS"
    );
    let db = gateway.db();
    let mut stmt = db
        .prepare("SELECT role, content FROM messages WHERE session_id=?1 ORDER BY role")
        .unwrap();
    let rows = stmt
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(
        rows,
        [
            ("assistant".into(), "alphaomega".into()),
            ("user".into(), "recover me".into())
        ]
    );
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn graceful_redeploy_resumes_active_chats_without_restarting_stopped_chat() {
    active_chats_resume(true).await;
}

#[tokio::test]
async fn abrupt_restart_resumes_active_chats() {
    active_chats_resume(false).await;
}

async fn active_chats_resume(graceful: bool) {
    const CHATS: usize = 4;
    const WAIT: Duration = Duration::from_secs(8);
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let gate = release.clone();
    let (capture, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let capture = capture.clone();
            let gate = gate.clone();
            async move {
                if body["stream"] != true {
                    return (
                        [("content-type", "application/json")],
                        axum::body::Body::from(
                            json!({"choices":[{"message":{"content":"Review complete."}}]})
                                .to_string(),
                        ),
                    );
                }
                let recovering = body["messages"]
                    .to_string()
                    .contains("gateway process terminated during the previous turn");
                capture.send(body).unwrap();
                let stream = futures_util::stream::iter([false, true]).then(move |last| {
                    let gate = gate.clone();
                    async move {
                        if last {
                            if recovering {
                                gate.acquire().await.unwrap().forget();
                            } else {
                                std::future::pending::<()>().await;
                            }
                        }
                        let token = match (recovering, last) {
                            (true, false) => "Continued ",
                            (true, true) => "answer.",
                            (false, _) => "partial",
                        };
                        let chunk = json!({"choices":[{
                            "delta":{"content":token},"finish_reason":last.then_some("stop")
                        }]});
                        Ok::<_, std::convert::Infallible>(format!(
                            "data: {chunk}\n\n{}",
                            if last { "data: [DONE]\n\n" } else { "" }
                        ))
                    }
                });
                (
                    [("content-type", "text/event-stream")],
                    axum::body::Body::from_stream(stream),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let model = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let mut gateway = Gateway::start();
    let client = client();
    let (owner, intruder) = owner_and_intruder(&client, &gateway.base).await;
    let (status, settings) = call(
        &client,
        &gateway.base,
        Some(&owner),
        "PATCH",
        "/api/auth/settings",
        json!({
            "api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":format!("http://{address}/v1")},
            "selected_model":"fixture-model",
        }),
    )
    .await;
    assert_eq!(status, 200, "{settings}");

    let mut sessions = Vec::new();
    for index in 0..=CHATS {
        let session = new_session(&client, &gateway.base, &owner).await;
        let prompt = format!("Finish fixture task #{index}.");
        let response = client
            .post(format!("{}/api/chat", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({"sessionId":session,"content":prompt,"model":"fixture-model"}))
            .send()
            .await
            .unwrap();
        read_until(response, "partial").await;
        assert!(
            requests.try_recv().unwrap()["messages"]
                .to_string()
                .contains(&prompt)
        );
        sessions.push((session, prompt));
    }

    let (stopped, _) = sessions.pop().unwrap();
    let stop_path = format!("/api/sessions/{stopped}/cancel");
    let retry_exists = || {
        gateway
            .db()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM rust_chat_recovery WHERE session_id=?1)",
                [&stopped],
                |row| row.get::<_, bool>(0),
            )
            .unwrap()
    };
    let (status, response) = call(
        &client,
        &gateway.base,
        Some(&intruder),
        "POST",
        &stop_path,
        json!({}),
    )
    .await;
    assert_eq!(status, 404, "{response}");
    assert!(retry_exists(), "the denied stop must preserve the retry");

    let (status, response) = call(
        &client,
        &gateway.base,
        Some(&owner),
        "POST",
        &stop_path,
        json!({}),
    )
    .await;
    assert_eq!(status, 200, "{response}");
    assert_eq!(response["cancelled"], true);
    assert!(
        !retry_exists(),
        "the acknowledged stop must remove the retry"
    );

    #[cfg(unix)]
    if graceful {
        // SAFETY: the fixture owns this child and has not reaped it.
        assert_eq!(
            unsafe { libc::kill(gateway.child.id() as i32, libc::SIGTERM) },
            0
        );
        tokio::time::timeout(WAIT, async {
            loop {
                if let Some(status) = gateway.child.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("graceful gateway shutdown");
    }
    if !graceful {
        // Crash after the stop response without waiting for a terminal frame.
        gateway.child.kill().unwrap();
        gateway.child.wait().unwrap();
    }

    let restarted = std::time::Instant::now();
    (gateway.child, gateway.base) = Gateway::launch(&gateway.directory);
    let recovered = tokio::time::timeout(WAIT, async {
        let mut recovered = std::collections::BTreeSet::new();
        for _ in 0..CHATS {
            let request = requests.recv().await.unwrap();
            let history = request["messages"].to_string();
            assert!(
                history.contains("gateway process terminated during the previous turn"),
                "{history}"
            );
            assert_eq!(request["model"], "fixture-model");
            let (session, _) = sessions
                .iter()
                .find(|(_, prompt)| history.contains(prompt))
                .expect("recovery must retain the original task");
            assert!(
                recovered.insert(session),
                "duplicate recovery for {session}"
            );
        }
        recovered
    })
    .await
    .expect("all chats reach the provider while the recovered responses are still held");
    eprintln!(
        "Rust restart to {CHATS} recovered provider requests: {:?}",
        restarted.elapsed()
    );
    assert_eq!(recovered.len(), CHATS);
    release.add_permits(CHATS);

    tokio::time::timeout(WAIT, async {
        loop {
            let (pending, completed, stopped_turns): (i64, i64, i64) = gateway
                .db()
                .query_row(
                    "SELECT (SELECT COUNT(*) FROM rust_chat_recovery), \
                 (SELECT COUNT(*) FROM rust_chat_turns WHERE state='finished' AND session_id!=?1), \
                 (SELECT COUNT(*) FROM rust_chat_turns WHERE session_id=?1)",
                    [&stopped],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .unwrap();
            assert_eq!(
                stopped_turns, 1,
                "an explicitly stopped chat must stay stopped"
            );
            if pending == 0 && completed == CHATS as i64 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("all continuations committed their terminal state");
    for (session, prompt) in &sessions {
        let (status, transcript) = call(
            &client,
            &gateway.base,
            Some(&owner),
            "GET",
            &format!("/api/sessions/{session}/messages"),
            Value::Null,
        )
        .await;
        assert_eq!(status, 200, "{transcript}");
        let messages = transcript["messages"].as_array().unwrap();
        assert_eq!(
            messages
                .iter()
                .filter(|message| message["role"] == "user" && message["content"] == *prompt)
                .count(),
            1,
            "{transcript}"
        );
        assert!(
            messages.iter().any(|message| message["role"] == "assistant"
                && message["content"] == "Continued answer."),
            "{transcript}"
        );
    }
    assert!(requests.try_recv().is_err());
    model.abort();
}
