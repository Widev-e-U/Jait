use rusqlite::params;
use serde_json::json;
use std::{fs, path::Path, process::Command};

#[test]
fn offline_import_refuses_a_shutdown_checkpoint_for_another_turn() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("node-shutdown-checkpoint-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();
    let database = directory.join("gateway.sqlite");
    let db = jait_gateway::db::open_database(&database).unwrap();
    jait_gateway::db::migrate_database(&db).unwrap();
    db.execute(
        "INSERT INTO users(id,username,password_hash,created_at,updated_at)
         VALUES('fixture-owner','owner','fixture','old','old')",
        [],
    )
    .unwrap();

    for (session, checkpoint_turn) in [("matching", "matching"), ("stale", "older-turn")] {
        let marker = json!({
            "turnId": session, "startedAt": "2026-01-01T00:00:00Z",
            "provider": "jait", "model": "fixture-model", "mode": "agent",
            "responseStyle": "normal", "recoveryAttempts": 1,
        });
        let mut request = marker.clone();
        request["type"] = json!("request");
        request["authorUserId"] = json!("fixture-owner");
        request["content"] = json!("Finish the notes");

        db.execute(
            "INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
             VALUES(?,'fixture-owner','2026-01-01','2026-01-01','active')",
            [session],
        )
        .unwrap();
        db.execute(
            "INSERT INTO messages(id,session_id,role,content,created_at)
             VALUES(?,?,'user','Finish the notes','2026-01-01T00:00:00Z')",
            params![format!("prompt-{session}"), session],
        )
        .unwrap();
        db.execute(
            "INSERT INTO session_state(session_id,key,value,updated_at)
             VALUES(?,'chat.activeTurn',?,'2026-01-01')",
            params![session, marker.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
             VALUES(?1,1,'request',?2,1),(?1,2,'error','{}',2),(?1,3,'chat.shutdown',?3,3)",
            params![
                session,
                request.to_string(),
                json!({"type": "chat.shutdown", "turnId": checkpoint_turn}).to_string()
            ],
        )
        .unwrap();
    }

    for _ in 0..2 {
        let output = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_DB", &database)
            .arg("--import-node-history")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );

        let mut query = db
            .prepare("SELECT session_id,turn_id,attempts FROM rust_chat_recovery")
            .unwrap();
        let recovery: Vec<(String, String, i64)> = query
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(recovery, [("matching".into(), "node:matching".into(), 1)]);
        let marker: (String, String) = db
            .query_row(
                "SELECT session_id,json_extract(value,'$.turnId') FROM session_state
                 WHERE key='chat.activeTurn'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(marker, ("stale".into(), "stale".into()));
        let marker_count: i64 = db
            .query_row(
                "SELECT count(*) FROM session_state WHERE key='chat.activeTurn'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(marker_count, 1);
    }
    drop(db);
    fs::remove_dir_all(directory).unwrap();
}
