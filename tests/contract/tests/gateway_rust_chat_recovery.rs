//! Verify the native model transcript restored from a closed and reopened gateway database.
use jait_gateway::{
    db,
    routes::auth::AuthState,
    runtime::{chat_store::SqliteTurnStore, chat_turn::TurnEvent},
};
use rusqlite::params;
use serde_json::{Value, json};
use std::path::Path;

fn open(path: &Path) -> AuthState {
    let conn = db::open_database(path).unwrap();
    db::migrate_database(&conn).unwrap();
    conn.execute("INSERT OR IGNORE INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('chat','owner','2026-10-21T00:00:00Z','2026-10-21T00:00:00Z','active')", []).unwrap();
    AuthState::new(conn, "contract-test-secret-0123456789abcdef".to_owned()).unwrap()
}

#[tokio::test]
async fn model_history_restores_provider_results_and_marks_only_open_calls_unknown() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/gateway-rust/chat-recovery-contract")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("chat.sqlite");
    let auth = open(&path);
    auth.with_database(|conn| {
        let frames = [
            ("rust.chat.message", json!({"version":1,"event":{"type":"user","content":"Preserve the original task"}})),
            ("rust.chat.stream", json!({"type":"tool.start","sessionId":"chat","callId":"check","tool":"execute","args":{"command":"cargo test"}})),
            ("rust.chat.stream", json!({"type":"tool.result","sessionId":"chat","callId":"check","tool":"execute","ok":false,"message":"command failed","data":{"structuredContent":{"data":{"exitCode":1,"output":"assertion failed"}}}})),
            ("rust.chat.stream", json!({"type":"tool.start","sessionId":"chat","callId":"write","tool":"edit","args":{}})),
            ("rust.chat.stream", json!({"type":"tool.result","sessionId":"foreign","callId":"write","tool":"edit","ok":true,"message":"must not leak"})),
            ("rust.chat.message", json!({"version":1,"event":{"type":"user","content":"Keep the early correction"}})),
            ("rust.chat.stream", json!({"type":"tool.start","sessionId":"chat","callId":"check","tool":"execute","args":{"command":"cargo check"}})),
            ("rust.chat.stream", json!({"type":"tool.result","sessionId":"chat","callId":"check","tool":"execute","ok":true,"message":"ok","data":{"exitCode":0}})),
        ];
        for (index, (kind, frame)) in frames.into_iter().enumerate() {
            conn.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('chat',?1,?2,?3,0)", params![index as i64 + 1, kind, frame.to_string()])?;
        }
        Ok(())
    }).await.unwrap();
    auth.shutdown().await.unwrap();

    let auth = open(&path);
    let store = SqliteTurnStore::new(auth.clone(), "owner".into(), "chat".into()).unwrap();
    let history: Vec<Value> = store
        .load()
        .await
        .unwrap()
        .iter()
        .map(TurnEvent::to_message)
        .collect();
    assert_eq!(history[0]["content"], "Preserve the original task");
    assert_eq!(history[4]["content"], "Keep the early correction");
    for (assistant, tool) in [(1, 2), (1, 3), (5, 6)] {
        assert!(
            history[assistant]["tool_calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|call| call["id"] == history[tool]["tool_call_id"])
        );
    }
    assert_ne!(history[2]["tool_call_id"], history[6]["tool_call_id"]);
    let result = |index: usize| {
        serde_json::from_str::<Value>(history[index]["content"].as_str().unwrap()).unwrap()
    };
    assert_eq!(result(2)["message"], "assertion failed");
    assert_eq!(result(2)["data"]["exitCode"], 1);
    assert_eq!(result(3)["data"]["outcome"], "unknown");
    assert_eq!(result(6)["data"]["exitCode"], 0);
    assert!(
        !history
            .iter()
            .any(|message| message.to_string().contains("must not leak"))
    );
    auth.shutdown().await.unwrap();
}
