//! Complete opt-in executable composition against an owned HTTP model fixture.
use super::{
    application::{Application, ApplicationConfig},
    chat_config::ChatConfiguration,
};
use crate::config::GatewayConfig;
use axum::{
    Json, Router,
    extract::State,
    response::{IntoResponse, Response},
    routing::post,
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    future::IntoFuture,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::oneshot;

async fn model(
    State(requests): State<Arc<Mutex<Vec<Value>>>>,
    Json(body): Json<Value>,
) -> Response {
    // Completion notifications use a separate, non-streaming model request.
    if body["stream"] == false {
        return axum::Json(serde_json::json!({
            "choices": [{"message": {"content": "Completed the fixture task"}, "finish_reason": "stop"}],
        })).into_response();
    }
    let hold = body["messages"].as_array().unwrap().last().unwrap()["content"] == "hold";
    let mut seen = requests.lock().unwrap();
    let index = seen.len();
    seen.push(body);
    drop(seen);
    let text = if hold {
        "partial"
    } else if index == 0 {
        "Hello from configured model"
    } else {
        "Resumed from history"
    };
    let chunk = json!({"choices":[{"delta":{"content":text},"finish_reason":if hold {Value::Null}else{json!("stop")}}]});
    let frame = format!(
        "data: {chunk}\n\n{}",
        if hold { "" } else { "data: [DONE]\n\n" }
    );
    let body = if hold {
        axum::body::Body::from_stream(
            futures_util::stream::once(async move {
                Ok::<_, Infallible>(axum::body::Bytes::from(frame))
            })
            .chain(futures_util::stream::pending()),
        )
    } else {
        axum::body::Body::from(frame)
    };
    ([("content-type", "text/event-stream")], body).into_response()
}
async fn start(
    path: &Path,
    model_url: &str,
) -> (String, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let configuration = ChatConfiguration::from_lookup(|key| match key {
        "JAIT_RUST_CHAT" | "JAIT_RUST_APPLICATION" => Some("1".into()),
        "JAIT_RUST_CHAT_BASE_URL" => Some(model_url.into()),
        "JAIT_RUST_CHAT_MODEL" => Some("fixture".into()),
        _ => None,
    })
    .unwrap()
    .unwrap();
    let application = Application::bind_with_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        ApplicationConfig {
            database_path: path.join("application.sqlite"),
            project_root: path.into(),
            jwt_secret: "fixture-signing-secret".into(),
            cors_origin: String::new(),
            auth_origin: None,
            auth_oidc: None,
            web_root: None,
            health: None,
        },
        Some(configuration.factory()),
    )
    .await
    .unwrap();
    let base = format!("http://{}", application.local_addr().unwrap());
    let (send, receive) = oneshot::channel();
    let task = tokio::spawn(async move {
        application
            .serve(async {
                let _ = receive.await;
            })
            .await
            .unwrap();
    });
    (base, send, task)
}
#[tokio::test(flavor = "multi_thread")]
async fn client_message_id_is_persisted_deduplicated_and_ignored_when_malformed() {
    let work: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/gateway-rust/chat-client-message-id")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&work).unwrap();
    let work = work.canonicalize().unwrap();
    let skill_dir = work.join(".jait/skills/fixture-turn-context");
    std::fs::create_dir_all(&skill_dir).unwrap();
    std::fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: Fixture turn context\ndescription: Zebrafrost calibration fixture\n---\nprivate fixture guidance",
    ).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stub_origin = format!("http://{}", listener.local_addr().unwrap());
    let model_url = format!("{stub_origin}/v1");
    let ranking_base = "/decision";
    let ranking_entered = Arc::new(tokio::sync::Notify::new());
    let ranking_release = Arc::new(tokio::sync::Notify::new());
    let rank = {
        let entered = ranking_entered.clone();
        let release = ranking_release.clone();
        move |Json(body): Json<Value>| async move {
            let question = body["messages"][1]["content"].as_str().unwrap();
            assert!(question.contains("Fixture turn context: Zebrafrost calibration fixture"));
            if question.starts_with("zebrafrost revoke") {
                entered.notify_one();
                release.notified().await;
            }
            let answer = json!({"item0":{"type":"noul","noul":0.95}});
            Json(json!({"choices":[{"message":{"content":answer.to_string()}}]}))
        }
    };
    let (model_stop, model_stopped) = oneshot::channel();
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .route(&format!("{ranking_base}/chat/completions"), post(rank))
                .with_state(requests.clone()),
        )
        .with_graceful_shutdown(async {
            let _ = model_stopped.await;
        })
        .into_future(),
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (base, stop, app) = start(&work, &model_url).await;
    let registration: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"fixture-user","password":"fixture password"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"client ids"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let send = |body: Value| {
        client
            .post(format!("{base}/api/chat"))
            .bearer_auth(token)
            .json(&body)
            .send()
    };
    let first = send(json!({"sessionId":id,"content":"/fixture-turn-context hello","clientMessageId":"user-abcdefgh-1"}))
        .await
        .unwrap();
    assert_eq!(first.status(), 200);
    let first = first.text().await.unwrap();
    assert!(!first.contains("private fixture guidance"));
    let frames: Vec<Value> = first
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|payload| serde_json::from_str(payload).unwrap())
        .collect();
    let card_start = &frames[0];
    let card_result = &frames[1];
    assert_eq!(card_start["type"], "tool_start");
    assert_eq!(card_start["tool"], "skill");
    assert_eq!(card_start["args"], json!({"skills":"Fixture turn context"}));
    assert_eq!(card_result["type"], "tool_result");
    assert_eq!(card_result["call_id"], card_start["call_id"]);
    assert_eq!(
        card_result["data"],
        json!({
            "names":["Fixture turn context"],
            "skills":[{"id":"fixture-turn-context", "name":"Fixture turn context", "description":"Zebrafrost calibration fixture"}]
        })
    );
    assert_eq!(frames[2]["type"], "token");
    assert_eq!(frames.last().unwrap()["type"], "done");

    let mut replay = client
        .get(format!("{base}/api/sessions/{id}/events"))
        .header("Last-Event-ID", "0")
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), 200);
    let mut replay_bytes = Vec::new();
    let replay_cards = loop {
        replay_bytes.extend(replay.chunk().await.unwrap().expect("turn should replay"));
        let text = String::from_utf8_lossy(&replay_bytes);
        let replayed: Vec<Value> = text
            .split("\n\n")
            .filter_map(|frame| frame.lines().find_map(|line| line.strip_prefix("data: ")))
            .filter_map(|payload| serde_json::from_str(payload).ok())
            .collect();
        if replayed.iter().any(|frame| frame["type"] == "done") {
            assert!(!text.contains("private fixture guidance"));
            break replayed
                .into_iter()
                .filter(|frame| frame["tool"] == "skill")
                .collect::<Vec<_>>();
        }
    };
    drop(replay);
    let expected_cards: Vec<Value> = [card_start, card_result]
        .into_iter()
        .map(|frame| {
            let mut frame = frame.clone();
            frame["replay"] = json!(true);
            frame
        })
        .collect();
    assert_eq!(replay_cards, expected_cards);

    let duplicate =
        send(json!({"sessionId":id,"content":"again","clientMessageId":"user-abcdefgh-1"}))
            .await
            .unwrap();
    assert_eq!(duplicate.status(), 409);
    assert_eq!(
        duplicate.json::<Value>().await.unwrap()["error"],
        "MESSAGE_ID_ALREADY_EXISTS"
    );
    let disabled = client
        .patch(format!("{base}/api/skills/fixture-turn-context"))
        .bearer_auth(token)
        .json(&json!({"enabled": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(disabled.status(), 200);
    for malformed in [json!("bad"), json!("user-short"), json!(7)] {
        let ignored = send(
            json!({"sessionId":id,"content":"/fixture-turn-context","clientMessageId":malformed}),
        )
        .await
        .unwrap();
        assert_eq!(ignored.status(), 200);
        let stream = ignored.text().await.unwrap();
        assert!(stream.contains("\"type\":\"done\""));
        assert!(!stream.contains("tool_start"));
    }
    let messages: Value = client
        .get(format!("{base}/api/sessions/{id}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        messages["messages"][0]["clientMessageId"],
        "user-abcdefgh-1"
    );
    assert_eq!(messages["total"], 8);
    assert!(!messages.to_string().contains("private fixture guidance"));
    let first_reply = &messages["messages"][1];
    assert_eq!(first_reply["toolCalls"][0]["callId"], card_start["call_id"]);
    assert_eq!(first_reply["toolCalls"][0]["data"], card_result["data"]);
    assert_eq!(
        first_reply["segments"][0],
        json!({"type":"toolGroup","callIds":[card_start["call_id"]]})
    );
    {
        let seen = requests.lock().unwrap();
        assert_eq!(seen.len(), 4);
        let first = seen[0]["messages"].as_array().unwrap();
        let loaded = first
            .iter()
            .find(|message| {
                message["role"] == "system"
                    && message["content"]
                        .as_str()
                        .is_some_and(|text| text.contains("private fixture guidance"))
            })
            .unwrap();
        assert!(loaded["content"].as_str().unwrap().contains(&format!(
            "<skill id=\"fixture-turn-context\" baseDirectory=\"{}\">",
            skill_dir.display()
        )));
        assert!(
            seen[1..]
                .iter()
                .all(|body| !body.to_string().contains("private fixture guidance"))
        );
    }
    client
        .patch(format!("{base}/api/skills/fixture-turn-context"))
        .bearer_auth(token)
        .json(&json!({"enabled": true}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"SYSTEM_ONE_BASE_URL":format!("{stub_origin}{ranking_base}")}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let profile_url = format!("{base}/api/persona-agents/skill-fixture");
    let save_profile = |skill_ids: Value| {
        client
            .put(&profile_url)
            .bearer_auth(token)
            .json(&json!({
                "name":"Skill fixture", "persona":"Test skill permissions", "avatar":"Nova",
                "providerId":"jait", "usesAllSkills":false, "skillIds":skill_ids,
                "requiresApproval":false, "paused":false, "repositoryIds":[], "allowedTools":[],
                "schedule":{"kind":"adaptive", "rules":""},
                "notificationChannels":[], "notificationEvents":[],
            }))
            .send()
    };
    save_profile(json!(["fixture-turn-context"]))
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let profile_chat: Value = client
        .post(format!("{profile_url}/chat"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile_session = profile_chat["sessionId"].as_str().unwrap();
    let send_to_profile =
        |content: &str| send(json!({"sessionId":profile_session,"content":content}));
    let allowed = send_to_profile("zebrafrost")
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let allowed = allowed.text().await.unwrap();
    assert!(allowed.contains("\"type\":\"done\""));
    assert!(allowed.contains("tool_start"));
    let revoked = async {
        let response = send_to_profile("zebrafrost revoke")
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let stream = response.text().await.unwrap();
        assert!(
            stream.contains("\"type\":\"done\""),
            "revoked turn failed: {stream}"
        );
        assert!(!stream.contains("tool_start"));
    };
    let change_profile = async {
        tokio::time::timeout(Duration::from_secs(5), ranking_entered.notified())
            .await
            .unwrap();
        save_profile(json!([]))
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        ranking_release.notify_one();
    };
    tokio::join!(revoked, change_profile);
    let excluded = send_to_profile("/fixture-turn-context")
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let excluded = excluded.text().await.unwrap();
    assert!(excluded.contains("\"type\":\"done\""));
    assert!(!excluded.contains("tool_start"));
    // The first message selecting a restricted agent must not inherit the
    // previous chat's full skill access. Explicit detach restores it.
    for (agent, enabled) in [(json!("skill-fixture"), false), (Value::Null, true)] {
        let response =
            send(json!({"sessionId":id,"content":"/fixture-turn-context","personaAgentId":agent}))
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .text()
                .await
                .unwrap();
        assert!(response.contains("\"type\":\"done\""), "{response}");
        assert_eq!(response.contains("tool_start"), enabled, "{response}");
    }
    {
        let seen = requests.lock().unwrap();
        assert_eq!(seen.len(), 9);
        assert!(seen[8].to_string().contains("private fixture guidance"));
        assert!(seen.iter().all(|body| {
            !body
                .to_string()
                .contains(card_start["call_id"].as_str().unwrap())
        }));
        assert!(seen[4].to_string().contains("private fixture guidance"));
        assert!(
            seen[5..8]
                .iter()
                .all(|body| !body.to_string().contains("private fixture guidance"))
        );
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), app)
        .await
        .unwrap()
        .unwrap();
    let (restarted, stop, app) = start(&work, &model_url).await;
    let reopened: Value = client
        .get(format!("{restarted}/api/sessions/{id}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reopened["messages"][1], *first_reply);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), app)
        .await
        .unwrap()
        .unwrap();
    let _ = model_stop.send(());
    let _ = server.await;
}
#[tokio::test(flavor = "multi_thread")]
async fn configured_http_chat_restarts_with_ui_rows_and_shutdown_preserves_live_partial() {
    let work: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/gateway-rust/chat-http-application")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&work).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_url = format!("http://{}/v1", listener.local_addr().unwrap());
    let (model_stop, model_stopped) = oneshot::channel();
    let server = tokio::spawn(
        axum::serve(
            listener,
            Router::new()
                .route("/v1/chat/completions", post(model))
                .with_state(requests.clone()),
        )
        .with_graceful_shutdown(async {
            let _ = model_stopped.await;
        })
        .into_future(),
    );
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (base, stop, app) = start(&work, &model_url).await;
    let registration: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"fixture-user","password":"fixture password"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let invitation: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"other-user","password":"fixture password","invitation":invitation["invitation"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap();
    let foreign: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"foreign history"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let foreign_id = foreign["id"].as_str().unwrap();
    {
        let db = rusqlite::Connection::open(work.join("application.sqlite")).unwrap();
        db.execute(
            "INSERT INTO messages(id,session_id,role,content,created_at) VALUES(?1,?2,'user','old context','2026-10-21T00:00:00Z')",
            rusqlite::params!["user-abcdefgh", foreign_id],
        ).unwrap();
    }
    let rejected = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":foreign_id,"content":"continue"}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 503);
    assert_eq!(
        rejected.json::<Value>().await.unwrap()["error"],
        "CHAT_ADMISSION_UNAVAILABLE"
    );
    assert!(requests.lock().unwrap().is_empty());
    // The full journal plus the new request exceeds the provider budget.
    // The same chat must still accept the request and keep its original rows.
    let large_session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"large native history"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let large_id = large_session["id"].as_str().unwrap();
    {
        let mut db = rusqlite::Connection::open(work.join("application.sqlite")).unwrap();
        let tx = db.transaction().unwrap();
        for log_id in 1..=32 {
            let payload = json!({"version":1,"event":{"type":"user","content":"x".repeat(32_000)}})
                .to_string();
            tx.execute(
                "INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?1,?2,'rust.chat.message',?3,0)",
                rusqlite::params![large_id, log_id, payload],
            ).unwrap();
        }
        tx.execute(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<65536)
             INSERT INTO session_events(session_id,log_id,type,payload,created_at)
             SELECT ?1,32+i,'rust.chat.stream',?2,i FROM n",
            rusqlite::params![large_id, r#"{"type":"context_usage"}"#],
        )
        .unwrap();
        super::chat_projection::project_log(&tx, large_id).unwrap();
        tx.commit().unwrap();
    }
    let continued = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":large_id,"content":"y".repeat(25_000)}))
        .send()
        .await
        .unwrap();
    assert_eq!(continued.status(), 200);
    assert!(
        continued
            .text()
            .await
            .unwrap()
            .contains("\"type\":\"done\"")
    );
    {
        let seen = requests.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].to_string().len() < 1024 * 1024);
        let sent = seen[0]["messages"].as_array().unwrap();
        assert_eq!(sent.last().unwrap()["content"], "y".repeat(25_000));
        assert!(sent.iter().any(|message| {
            message["role"] == "system"
                && message["content"]
                    .as_str()
                    .is_some_and(|text| text.contains("omitted from model context"))
        }));
    }
    let persisted: Value = client
        .get(format!("{base}/api/sessions/{large_id}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["total"], 34);
    assert_eq!(persisted["messages"][0]["content"], "x".repeat(32_000));
    let accepted = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":large_id,"content":"small"}))
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status(), 200);
    assert!(accepted.text().await.unwrap().contains("\"type\":\"done\""));
    assert_eq!(requests.lock().unwrap().len(), 2);
    requests.lock().unwrap().clear();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"native workflow"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let answer = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":id,"content":"hello"}))
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    assert_eq!(answer.headers()["content-type"], "text/event-stream");
    let text = answer.text().await.unwrap();
    assert!(text.contains("Hello from configured model"));
    assert!(text.contains("\"type\":\"done\""));
    let messages: Value = client
        .get(format!("{base}/api/sessions/{id}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(messages["total"], 2);
    assert_eq!(
        messages["messages"][1]["content"],
        "Hello from configured model"
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), app)
        .await
        .unwrap()
        .unwrap();
    let (base, stop, app) = start(&work, &model_url).await;
    let restored: Value = client
        .get(format!("{base}/api/sessions/{id}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(restored["messages"], messages["messages"]);
    let text = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":id,"content":"again"}))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(text.contains("Resumed from history"));
    {
        let seen = requests.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0]["messages"].as_array().unwrap().len(), 2);
        assert_eq!(seen[1]["messages"].as_array().unwrap().len(), 4);
        assert_eq!(seen[1]["messages"][0]["role"], "system");
        assert!(seen[1].get("tools").is_none());
    }
    let mut live = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":id,"content":"hold"}))
        .send()
        .await
        .unwrap();
    let mut partial = String::new();
    while !partial.contains("partial") {
        partial.push_str(&String::from_utf8_lossy(
            &live.chunk().await.unwrap().unwrap(),
        ));
    }
    let streaming: Value = client
        .get(format!("{base}/api/sessions/streaming"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(streaming["sessionIds"], json!([id]));
    assert_eq!(
        client
            .get(format!("{base}/api/sessions/streaming"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let other_streaming: Value = client
        .get(format!("{base}/api/sessions/streaming"))
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(other_streaming["sessionIds"], json!([]));
    // Change status without ending the held turn, so the endpoint must filter
    // a still-live turn against the persisted session status.
    let db = rusqlite::Connection::open(work.join("application.sqlite")).unwrap();
    db.execute(
        "UPDATE sessions SET status = 'archived' WHERE id = ?1",
        [id],
    )
    .unwrap();
    let archived_streaming: Value = client
        .get(format!("{base}/api/sessions/streaming"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(archived_streaming["sessionIds"], json!([]));
    db.execute("UPDATE sessions SET status = 'active' WHERE id = ?1", [id])
        .unwrap();
    drop(db);
    stop.send(()).unwrap();
    let terminal = live.text().await.unwrap();
    assert!(terminal.contains("cancelled"));
    tokio::time::timeout(Duration::from_secs(10), app)
        .await
        .unwrap()
        .unwrap();
    let (base, stop, app) = start(&work, &model_url).await;
    let restored: Value = client
        .get(format!("{base}/api/sessions/{id}/messages"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Recovery may append another turn after startup. The saved conversation
    // must keep its original prefix regardless of when recovery completes.
    let recovered = restored["messages"].as_array().unwrap();
    let persisted_contents: Vec<_> = recovered
        .iter()
        .take(6)
        .map(|message| message["content"].as_str().unwrap())
        .collect();
    assert_eq!(
        persisted_contents,
        [
            "hello",
            "Hello from configured model",
            "again",
            "Resumed from history",
            "hold",
            "partial"
        ]
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), app)
        .await
        .unwrap()
        .unwrap();
    model_stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
