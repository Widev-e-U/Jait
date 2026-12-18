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
