use super::*;

#[tokio::test]
async fn offline_node_history_import_resumes_shutdown_once() {
    let (base, mut requests, model) = recorded_model().await;
    let mut gateway = Gateway::start();
    let (client, token, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&token)
        .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":base},"selected_model":"fixture-model"}))
        .send().await.unwrap().error_for_status().unwrap();
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    let path = gateway.directory.join("gateway.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    let owner: String = db
        .query_row("SELECT user_id FROM sessions WHERE id=?", [id], |r| {
            r.get(0)
        })
        .unwrap();
    let marker = json!({"turnId":"old","startedAt":"2026-01-01T00:00:00Z","provider":"jait","model":"fixture-model","mode":"agent","responseStyle":"normal","recoveryAttempts":1});
    let mut event = marker.clone();
    event["type"] = json!("request");
    event["authorUserId"] = json!(owner);
    event["content"] = json!("Finish the notes");
    db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('prompt',?,'user','Finish the notes','2026-01-01T00:00:00Z')",[id]).unwrap();
    db.execute("INSERT INTO session_state(session_id,key,value,updated_at) VALUES(?,'chat.activeTurn',?,'now')",[id,&marker.to_string()]).unwrap();
    db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES(?1,1,'request',?2,1),(?1,2,'error','{}',2),(?1,3,'chat.shutdown',?3,3)", [id,&event.to_string(),&json!({"type":"chat.shutdown","turnId":"old"}).to_string()]).unwrap();
    let import = |mode: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &gateway.directory)
            .env("JAIT_RUST_DB", &path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let count = |sql: &str| db.query_row(sql, [id], |r| r.get::<_, i64>(0)).unwrap();
    let markers = "SELECT count(*) FROM session_state WHERE session_id=? AND key='chat.activeTurn'";
    import("--check-node-history");
    assert_eq!(count(markers), 1);
    import("--import-node-history");
    import("--import-node-history");
    assert_eq!(count(markers), 0);
    assert_eq!(
        count("SELECT attempts FROM rust_chat_recovery WHERE session_id=?"),
        1
    );
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);
    let captured = tokio::time::timeout(Duration::from_secs(8), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        captured["messages"]
            .to_string()
            .contains("Finish the notes")
    );
    assert_eq!(captured["model"], "fixture-model");
    tokio::time::timeout(Duration::from_secs(8), async {
        while count("SELECT count(*) FROM rust_chat_recovery WHERE session_id=?") != 0 {
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();
    (gateway.child, gateway.base) = Gateway::spawn(&gateway.directory, None);
    let history = client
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
    assert!(history.contains("Finish the notes") && history.contains("Direct answer"));
    assert!(!history.contains("chat.shutdown"));
    tokio::time::timeout(
        Duration::from_secs(10),
        check_reconnect(&client, &gateway.base, &token, id),
    )
    .await
    .expect("replay and subscription must both complete");
    let reply = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"sessionId":id,"content":"Next question"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(reply.contains("Direct answer"));
    assert!(
        requests.try_recv().unwrap()["messages"]
            .to_string()
            .contains("Next question")
    );
    assert!(requests.try_recv().is_err());
    model.abort();
}

async fn check_reconnect(client: &reqwest::Client, base: &str, token: &str, id: &str) {
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;

    // Start before the imported checkpoint. Require a real terminal event so
    // an empty replay cannot satisfy the privacy assertion.
    let mut replay = client
        .get(format!("{base}/api/sessions/{id}/events"))
        .header("Last-Event-ID", "0")
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let mut bytes = Vec::new();
    loop {
        bytes.extend_from_slice(&replay.chunk().await.unwrap().expect("replay ended early"));
        assert!(bytes.len() <= 256 * 1024);
        let text = String::from_utf8_lossy(&bytes);
        assert!(!text.contains("chat.shutdown"));
        if text.contains("\"type\":\"done\"") {
            break;
        }
    }
    drop(replay);

    let ws = base.replacen("http://", "ws://", 1);
    let (mut socket, _) = tokio_tungstenite::connect_async(format!("{ws}/ws?token={token}"))
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({"type":"subscribe","sessionId":id})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let mut subscribed = false;
    while let Some(message) = socket.next().await {
        let message = message.unwrap();
        if !message.is_text() && !message.is_binary() {
            continue;
        }
        let frame: Value = serde_json::from_slice(&message.into_data()).unwrap();
        assert!(!frame.to_string().contains("chat.shutdown"));
        if frame["sessionId"] != id {
            continue;
        }
        if frame["type"] == "session.created" && frame["payload"]["subscribed"] == true {
            subscribed = true;
        }
        if frame["type"] == "ui.full-state" {
            assert!(subscribed);
            return;
        }
    }
    panic!("socket closed before session hydration");
}
