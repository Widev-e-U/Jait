use super::*;

#[tokio::test]
async fn offline_node_history_import_rejects_an_invalid_sealed_envelope() {
    let mut gateway = Gateway::start();
    let (_, _, session) = team_tools_fixture(&gateway, json!([])).await;
    let id = session["id"].as_str().unwrap();
    gateway.child.kill().unwrap();
    gateway.child.wait().unwrap();

    let path = gateway.directory.join("gateway.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS rust_chat_handoff (
             session_id TEXT PRIMARY KEY, owner_id TEXT NOT NULL, through_log INTEGER NOT NULL
         );",
    )
    .unwrap();
    db.execute(
        "INSERT INTO rust_chat_handoff SELECT id,user_id,1 FROM sessions WHERE id=?",
        [id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('fixture-message',?,'user','preserved','2026-01-01T00:00:00Z')",
        [id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_events(session_id,log_id,type,payload,created_at)
         VALUES(?,1,'rust.chat.message','{}',1)",
        [id],
    )
    .unwrap();
    let invoke = |mode: &str| {
        Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &gateway.directory)
            .env("JAIT_RUST_DB", &path)
            .arg(mode)
            .output()
            .unwrap()
    };
    let imported_count = || {
        let exists: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='rust_chat_imports' AND type='table')",
            [], |row| row.get(0),
        ).unwrap();
        if exists {
            db.query_row(
                "SELECT count(*) FROM rust_chat_imports WHERE session_id=?",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
        } else {
            0
        }
    };
    for (kind, payload) in [
        ("rust.chat.message", "{"),
        ("rust.chat.message", "[]"),
        ("rust.chat.future", "{}"),
    ] {
        db.execute(
            "UPDATE session_events SET type=?,payload=? WHERE session_id=? AND log_id=1",
            [kind, payload, id],
        )
        .unwrap();
        for mode in ["--check-node-history", "--import-node-history"] {
            let output = invoke(mode);
            assert!(!output.status.success());
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains("Invalid gateway handoff boundary"),
                "{stderr}"
            );
            assert_eq!(imported_count(), 0);
        }
    }
    for kind in [
        "rust.chat.message",
        "rust.chat.stream",
        "rust.chat.terminal_receipt",
    ] {
        db.execute(
            "UPDATE session_events SET type=?,payload='{}' WHERE session_id=? AND log_id=1",
            [kind, id],
        )
        .unwrap();
        let output = invoke("--check-node-history");
        assert!(
            output.status.success(),
            "{kind}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(imported_count(), 0);
    }
    let output = invoke("--import-node-history");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(imported_count(), 1);
    let content: String = db
        .query_row(
            "SELECT content FROM messages WHERE session_id=? AND id='fixture-message'",
            [id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(content, "preserved");
}
