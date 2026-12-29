use super::*;
use crate::{
    db,
    routes::auth::AuthState,
    runtime::{
        chat_projection::require_native_history,
        chat_store::SqliteTurnStore,
        chat_turn::{TurnPersistence, validate_turn_history},
    },
};

fn fixture() -> Connection {
    let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    db.execute_batch(
        "INSERT INTO users(id,username,password_hash,created_at,updated_at)
        VALUES('u','owner','fixture','old','old'),('other','other','fixture','old','old');
        INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
        VALUES('s','u','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z','active');
        INSERT INTO messages(id,session_id,role,content,created_at) VALUES
        ('a','s','user','earlier','2025-01-01T00:00:00Z'),
        ('b','s','system','never send this notice','2025-01-01T00:00:01Z'),
        ('c','s','user','read the notes','2025-01-01T00:00:02Z'),
        ('d','s','assistant','saved answer','2025-01-01T00:00:03Z');",
    )
    .unwrap();
    db.execute("UPDATE messages SET tool_calls=?1,thinking='saved reasoning' WHERE id='d'",[json!([
        {"callId":"memory-card","tool":"memory.search","ok":true},
        {"callId":"child","parentCallId":"top","tool":"terminal","ok":true},
        {"callId":"top","tool":"file.read","args":{"path":"notes.txt"},"ok":true,"output":"historical content"},
        {"callId":"incomplete","tool":"terminal","status":"running","message":"not known to have succeeded","ok":true}
    ]).to_string()]).unwrap();
    db
}

fn replay(db: &Connection) -> Vec<Value> {
    let mut history = crate::runtime::chat_turn::TurnHistory::new(Vec::new());
    load(db, "u", "s", &mut history).unwrap();
    let messages = history
        .messages
        .iter()
        .map(TurnEvent::to_message)
        .collect::<Vec<_>>();
    validate_turn_history(&messages, 1024 * 1024).unwrap();
    messages
}

#[tokio::test]
async fn explicit_conversion_preserves_display_rows_and_replays_but_never_runs_tools() {
    let mut db = fixture();
    assert!(require_native_history(&db, "s").is_err());
    let report = run(&mut db, false).unwrap();
    assert_eq!(report["messages"], 4);
    assert!(!installed(&db).unwrap());
    assert_eq!(run(&mut db, true).unwrap()["sessions"], 1);
    require_native_history(&db, "s").unwrap();
    assert_eq!(run(&mut db, true).unwrap()["alreadyNative"], 1);
    let events = replay(&db);
    assert_eq!(events.len(), 6);
    assert_eq!(events[0]["content"], "earlier");
    assert_eq!(events[1]["role"], "user");
    assert_eq!(events[2]["tool_calls"][0]["function"]["name"], "file_read");
    assert_eq!(events[2]["tool_calls"].as_array().unwrap().len(), 2);
    assert_eq!(events[3]["tool_call_id"], "top");
    assert!(
        events[3]["content"]
            .as_str()
            .unwrap()
            .contains("historical content")
    );
    assert_eq!(events[4]["tool_call_id"], "incomplete");
    assert!(events[4]["content"].as_str().unwrap().contains("unknown"));
    assert_eq!(events[5]["reasoning_content"], "saved reasoning");
    assert!(!json!(events).to_string().contains("never send this notice"));
    let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
    let store = SqliteTurnStore::new(auth.clone(), "u".into(), "s".into()).unwrap();
    store
        .append(TurnEvent::User {
            content: "continue".into(),
        })
        .await
        .unwrap();
    let loaded = store.load().await.unwrap();
    assert_eq!(loaded.len(), 7);
    assert!(matches!(loaded.last(),Some(TurnEvent::User{content}) if content=="continue"));
    auth.with_database(|db|{
        let n:i64=db.query_row("SELECT count(*) FROM messages WHERE session_id='s'",[],|r|r.get(0))?;
        assert_eq!(n,5);
        let text:String=db.query_row("SELECT content FROM messages WHERE id='b'",[],|r|r.get(0))?;
        assert_eq!(text,"never send this notice");
        db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('unknown','s','user','foreign','2025-01-04T00:00:00Z')",[])?;
        Ok(())
    }).await.unwrap();
    assert!(store.load().await.is_err());
    auth.shutdown().await.unwrap();
}

#[tokio::test]
async fn imported_and_new_briefings_at_the_same_position_replay_once() {
    use crate::runtime::chat_projection::register_briefing;

    let mut db = fixture();
    db.execute_batch(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('old','s','assistant','old briefing','2025-01-01T00:00:04Z')",
    )
    .unwrap();
    run(&mut db, true).unwrap();
    db.execute_batch(
        "CREATE TABLE rust_chat_handoff(session_id TEXT PRIMARY KEY, owner_id TEXT, through_log INTEGER);
         INSERT INTO rust_chat_handoff VALUES('s','u',1);
         INSERT INTO session_events VALUES('s',1,'rust.chat.stream','{}',0);
         INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('new','s','assistant','new briefing','2025-01-01T00:00:05Z')",
    )
    .unwrap();
    register_briefing(&db, "s", "old").unwrap();
    register_briefing(&db, "s", "new").unwrap();
    let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
    let store = SqliteTurnStore::new(auth.clone(), "u".into(), "s".into()).unwrap();
    let history = store.load().await.unwrap();
    let briefings: Vec<_> = history
        .iter()
        .filter_map(|event| match event {
            TurnEvent::Assistant { content, .. } if content.ends_with("briefing") => {
                Some(content.as_str())
            }
            _ => None,
        })
        .collect();
    assert_eq!(briefings, ["old briefing", "new briefing"]);
    auth.shutdown().await.unwrap();
}

#[tokio::test]
async fn handoff_boundary_dedupes_settled_tool_result_already_replayed_from_imports() {
    let mut db = fixture();
    assert_eq!(run(&mut db, true).unwrap()["sessions"], 1);
    // Simulate the runtime handoff boundary plus the startup settle that
    // records an unknown-outcome result for the still-pending imported call
    // ('incomplete') as a native event after the boundary. History loading
    // replays that same result from the imported projection, so admitting a
    // new turn must not see the tool result twice.
    db.execute_batch(
        "CREATE TABLE rust_chat_handoff(session_id TEXT PRIMARY KEY, owner_id TEXT, through_log INTEGER NOT NULL);
         INSERT INTO rust_chat_handoff VALUES('s','u',1);
         INSERT INTO session_events VALUES('s',1,'rust.chat.stream','{\"type\":\"tool_start\",\"call_id\":\"incomplete\"}',0);",
    )
    .unwrap();
    let payload = json!({"version":1,"event":{"type":"tool","tool_call_id":"incomplete","name":"terminal","result":{"ok":false,"message":"unknown outcome"}}})
        .to_string();
    db.execute(
        "INSERT INTO session_events VALUES('s',2,'rust.chat.message',?1,0)",
        [payload.as_str()],
    )
    .unwrap();
    let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
    let store = SqliteTurnStore::new(auth.clone(), "u".into(), "s".into()).unwrap();
    let loaded = store.load().await.unwrap();
    let tool_results = loaded
        .iter()
        .filter(|event| {
            matches!(event, TurnEvent::Tool { tool_call_id, .. } if tool_call_id == "incomplete")
        })
        .count();
    assert_eq!(tool_results, 1);
    let messages = loaded.iter().map(TurnEvent::to_message).collect::<Vec<_>>();
    validate_turn_history(&messages, 1024 * 1024).unwrap();
    auth.shutdown().await.unwrap();
}

#[test]
fn rejects_mixed_or_reserved_ids_without_partially_claiming_other_chats() {
    let mut db = fixture();
    db.execute_batch(
        "INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
        VALUES('mixed','u','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z','active');
        INSERT INTO messages(id,session_id,role,content,created_at)
        VALUES('rust-chat:mixed:1:user','mixed','user','foreign','2025-01-01T00:00:00Z')",
    )
    .unwrap();
    assert_eq!(run(&mut db, false).unwrap()["conflicts"], 1);
    assert!(run(&mut db, true).is_err());
    assert!(!installed(&db).unwrap());
    db.execute_batch(
        "UPDATE messages SET id='new-foreign' WHERE session_id='mixed';
        INSERT INTO session_events VALUES('mixed',1,'rust.chat.message','{}',0)",
    )
    .unwrap();
    assert!(run(&mut db, true).is_err());
    assert!(!installed(&db).unwrap());
}

#[test]
fn owner_and_checkpoint_boundaries_cannot_cross_chats_or_be_serialized() {
    let mut db = fixture();
    let summary = "[conversation-summary]\nprior decisions\n[/conversation-summary]";
    let payload = json!({"summary":summary,"summarizedPrompts":1}).to_string();
    db.execute("INSERT INTO chat_history_checkpoints(session_id,user_id,first_retained_id,source_prompt_id,summary)
        VALUES('s','u','c','c',?)",[payload]).unwrap();
    run(&mut db, true).unwrap();
    let mut history = TurnHistory::new(Vec::new());
    load(&db, "u", "s", &mut history).unwrap();
    assert!(matches!(
        &history.messages[0],
        TurnEvent::HistoryCheckpoint { first_retained_id: Some(id), .. } if id == "c"
    ));
    let messages = replay(&db);
    assert_eq!(messages[0], json!({"role":"system","content":summary}));
    assert_eq!(messages[1]["content"], "read the notes");
    assert!(!json!(messages).to_string().contains("earlier"));
    assert!(
        serde_json::to_string(&TurnEvent::HistoryCheckpoint {
            content: summary.into(),
            first_retained_id: Some("c".into()),
        })
        .is_err()
    );
    assert!(
        serde_json::from_value::<TurnEvent>(json!({"type":"history_checkpoint","content":summary}))
            .is_err()
    );
    db.execute("UPDATE chat_history_checkpoints SET user_id='other'", [])
        .unwrap();
    assert_eq!(replay(&db)[0]["content"], "earlier");
    db.execute(
        "UPDATE chat_history_checkpoints SET user_id='u',source_prompt_id='a'",
        [],
    )
    .unwrap();
    assert_eq!(replay(&db)[0]["content"], "earlier");
    db.execute("UPDATE sessions SET user_id='other' WHERE id='s'", [])
        .unwrap();
    assert!(require_native_history(&db, "s").is_err());
    assert!(run(&mut db, true).is_err());
}

#[test]
fn checkpoint_summary_accepts_plain_text_and_rejects_corrupt_metadata() {
    let db = fixture();
    let plain = "[conversation-summary]\nprior decisions\n[/conversation-summary]";
    let insert = |summary: &str| {
        db.execute(
            "INSERT INTO chat_history_checkpoints(session_id,user_id,first_retained_id,source_prompt_id,summary)
             VALUES('s','u','c','c',?1)
             ON CONFLICT(session_id) DO UPDATE SET summary=excluded.summary",
            [summary],
        )
        .unwrap();
    };
    insert(plain);
    let parsed = checkpoint(&db, "u", "s", false).unwrap().unwrap();
    assert_eq!(parsed.summary, plain);
    assert_eq!(parsed.summarized_prompts, 0);
    insert(&json!({"summary": plain, "summarizedPrompts": 3}).to_string());
    let parsed = checkpoint(&db, "u", "s", false).unwrap().unwrap();
    assert_eq!(parsed.summary, plain);
    assert_eq!(parsed.summarized_prompts, 3);
    insert(&json!({"summary": plain, "summarizedPrompts": -1}).to_string());
    assert!(checkpoint(&db, "u", "s", false).unwrap().is_none());
    insert(&json!({"summary": plain, "summarizedPrompts": 1.0}).to_string());
    let parsed = checkpoint(&db, "u", "s", false).unwrap().unwrap();
    assert_eq!(parsed.summarized_prompts, 1);
    insert(&json!({"summary": plain, "summarizedPrompts": 9_007_199_254_740_992u64}).to_string());
    assert!(checkpoint(&db, "u", "s", false).unwrap().is_none());
    let cjk = format!(
        "[conversation-summary]\n{}\n[/conversation-summary]",
        "界".repeat(200_000)
    );
    assert!(cjk.len() > 384 * 1024);
    insert(&json!({"summary": cjk, "summarizedPrompts": 1}).to_string());
    assert_eq!(
        checkpoint(&db, "u", "s", false).unwrap().unwrap().summary,
        cjk
    );
    let overlong = format!(
        "[conversation-summary]\n{}\n[/conversation-summary]",
        "a".repeat(256_000)
    );
    insert(&json!({"summary": overlong, "summarizedPrompts": 1}).to_string());
    assert!(checkpoint(&db, "u", "s", false).unwrap().is_none());
    insert("[conversation-summary]\nunterminated");
    assert!(checkpoint(&db, "u", "s", false).unwrap().is_none());
}

#[test]
fn generated_checkpoint_survives_restart_for_native_continuation() {
    let directory = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/gateway-rust");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(format!(
        "chat-history-checkpoint-{}.sqlite",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    struct RemoveOnDrop<'a>(&'a std::path::Path);
    impl Drop for RemoveOnDrop<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
    let _cleanup = RemoveOnDrop(&path);
    {
        let db = db::open_database(&path).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users(id,username,password_hash,created_at,updated_at)
             VALUES('u','owner','fixture','old','old');
             INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
             VALUES('s','u','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z','active');
             INSERT INTO messages(id,session_id,role,content,created_at) VALUES
             ('a','s','user','old request','2025-01-01T00:00:00Z'),
             ('b','s','assistant','old answer','2025-01-01T00:00:01Z'),
             ('c','s','user','current request','2025-01-01T00:00:02Z');",
        )
        .unwrap();
        db.execute(
            "INSERT INTO chat_history_checkpoints(session_id,user_id,first_retained_id,source_prompt_id,summary)
             VALUES('s','u','c','c',?1)",
            [json!({
                "summary": "[conversation-summary]\nearlier exchange answered\n[/conversation-summary]",
                "summarizedPrompts": 1
            })
            .to_string()],
        )
        .unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    }
    let mut db = db::open_database(&path).unwrap();
    db::migrate_database(&db).unwrap();
    // Native load only replays registered history (chat_store enforces this
    // via require_native_history); register like the explicit conversion do.
    run(&mut db, true).unwrap();
    let mut history = crate::runtime::chat_turn::TurnHistory::new(Vec::new());
    load(&db, "u", "s", &mut history).unwrap();
    let messages = history
        .messages
        .iter()
        .map(TurnEvent::to_message)
        .collect::<Vec<_>>();
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[1]["content"], "current request");
    assert!(!json!(messages).to_string().contains("old request"));
    let _ = std::fs::remove_file(&path);
}

#[test]
fn bounded_replay_excludes_external_provider_cards_and_handles_long_histories() {
    let mut db = fixture();
    db.execute(
        "UPDATE messages SET context_flow=?1 WHERE id='d'",
        [json!({"provider":"acp","rounds":[]}).to_string()],
    )
    .unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<160)
        INSERT INTO messages(id,session_id,role,content,created_at)
        SELECT 'row-'||i,'s','user','extra','2024-01-01T00:00:00Z' FROM n",
    )
    .unwrap();
    assert_eq!(run(&mut db, true).unwrap()["messages"], 164);
    let messages = replay(&db);
    assert_eq!(messages.len(), 129);
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[128]["content"], "saved answer");
    assert!(!messages.iter().any(|m| m["role"] == "tool"));
}

#[test]
fn offline_refresh_accepts_node_additions_only_for_the_original_owner() {
    let mut db = fixture();
    run(&mut db, true).unwrap();
    db.execute_batch(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('later','s','user','later','2025-01-02T00:00:00Z');",
    )
    .unwrap();
    assert!(require_native_history(&db, "s").is_err());
    assert_eq!(run(&mut db, false).unwrap()["messages"], 1);
    assert!(require_native_history(&db, "s").is_err());
    assert_eq!(run(&mut db, true).unwrap()["messages"], 1);
    require_native_history(&db, "s").unwrap();
    assert_eq!(run(&mut db, true).unwrap()["messages"], 0);
    db.execute_batch(
        "INSERT INTO messages(id,session_id,role,content,created_at)
         VALUES('rust-chat:s:invalid','s','user','bad','2025-01-03T00:00:00Z')",
    )
    .unwrap();
    assert!(run(&mut db, true).is_err());
    db.execute_batch("DELETE FROM messages WHERE id='rust-chat:s:invalid'")
        .unwrap();
    db.execute_batch("UPDATE sessions SET user_id='other' WHERE id='s'")
        .unwrap();
    assert!(run(&mut db, true).is_err());
}

#[tokio::test]
async fn sealed_turn_precedes_node_reply_and_next_rust_turn_once() {
    let mut db = fixture();
    run(&mut db, true).unwrap();
    db.execute_batch("INSERT INTO session_events VALUES('s',1,'rust.chat.message','{}',0);
        INSERT INTO messages(id,session_id,role,content,created_at)
        VALUES('rust-chat:s:1:user','s','user','from rust','2025-01-03T00:00:00Z');
        CREATE TABLE rust_chat_handoff(session_id TEXT PRIMARY KEY, owner_id TEXT, through_log INTEGER);
        INSERT INTO rust_chat_handoff VALUES('s','u',1);
        INSERT INTO rust_chat_imports VALUES('s','u','rust-chat:s:1:user');
        INSERT INTO messages(id,session_id,role,content,created_at)
        VALUES('later','s','assistant','from node','2025-01-04T00:00:00Z');").unwrap();
    assert_eq!(run(&mut db, true).unwrap()["messages"], 1);
    let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
    let store = SqliteTurnStore::new(auth.clone(), "u".into(), "s".into()).unwrap();
    store
        .append(TurnEvent::User {
            content: "again".into(),
        })
        .await
        .unwrap();
    let loaded = store.load().await.unwrap();
    let text: Vec<_> = loaded
        .iter()
        .map(|event| event.to_message()["content"].clone())
        .collect();
    assert_eq!(
        &text[6..],
        &[json!("from rust"), json!("from node"), json!("again")]
    );
    auth.with_database(|db| {
        let count: i64 = db.query_row(
            "SELECT count(*) FROM messages WHERE session_id='s'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(count, 7);
        db.execute("UPDATE sessions SET user_id='other' WHERE id='s'", [])?;
        assert!(boundary(db, "s").is_err());
        Ok(())
    })
    .await
    .unwrap();
    auth.shutdown().await.unwrap();
}

#[test]
fn transfer_requires_an_unfinished_current_owner_request() {
    for case in [
        "crash",
        "done",
        "error",
        "foreign",
        "stale",
        "persona",
        "exhausted",
        "archived",
        "missing-model",
        "newer",
    ] {
        let mut db = fixture();
        let mut marker = json!({"turnId":"original","provider":"codex","model":"recorded","mode":"ask","responseStyle":"normal"});
        let mut request = marker.clone();
        request["type"] = json!("request");
        request["authorUserId"] = json!("u");
        match case {
            "foreign" => request["authorUserId"] = json!("other"),
            "stale" => marker["turnId"] = json!("stale"),
            "persona" => request["persona"] = json!({"id":"a"}),
            "exhausted" => marker["recoveryAttempts"] = json!(3),
            "archived" => {
                db.execute("UPDATE sessions SET status='archived'", [])
                    .unwrap();
            }
            "missing-model" => {
                marker["model"] = Value::Null;
                request["model"] = Value::Null;
            }
            "done" | "error" | "newer" => {
                db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',2,?,'{}',2)",[if case=="newer" {"request"} else {case}]).unwrap();
            }
            _ => {}
        }
        db.execute("INSERT INTO session_events(session_id,log_id,type,payload,created_at) VALUES('s',1,'request',?,1)",[request.to_string()]).unwrap();
        db.execute("INSERT INTO session_state(session_id,key,value,updated_at) VALUES('s','chat.activeTurn',?,'now')",[marker.to_string()]).unwrap();
        run(&mut db, true).unwrap();
        let candidates = crate::runtime::chat_store::list_restart_candidates(&db, None).unwrap();
        assert_eq!(candidates.len(), usize::from(case == "crash"), "{case}");
        if case == "crash" {
            let selection: Value = serde_json::from_str(&candidates[0].selection).unwrap();
            assert_eq!(selection["provider"], "codex");
            assert_eq!(selection["ask_mode"], true);
            assert_eq!(selection["supervised"], true);
        }
    }
}

#[tokio::test]
async fn imported_tool_reference_recovers_only_the_exact_retained_attempt() {
    use crate::tools::conversation::{ConversationScope, execute_mounted};

    let mut db = fixture();
    let failed = json!({
        "callId":"first-attempt",
        "tool":"file.read",
        "ok":false,
        "message":"The selected file did not exist",
        "output":"old output ".repeat(600),
    });
    let successful = json!({
        "callId":"second-attempt",
        "tool":"file.read",
        "ok":true,
        "output":"The file was available after the correction",
    });
    db.execute(
        "UPDATE messages SET tool_calls=? WHERE id='d'",
        [json!([failed, {"callId":"other-call","tool":"file.read","ok":true,"output":"unrelated"}]).to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO messages(id,session_id,role,content,created_at,tool_calls)
         VALUES('newest', 's', 'assistant', 'A newer reply', '2025-01-02T00:00:00Z', ?)",
        [json!([successful]).to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions(id,user_id,created_at,last_active_at,status)
         VALUES('other-chat','u','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z','active')",
        [],
    )
    .unwrap();
    run(&mut db, true).unwrap();
    let history = replay(&db);
    let imported = history
        .iter()
        .find(|event| event["tool_call_id"] == "first-attempt")
        .unwrap();
    let recovered: Value = serde_json::from_str(imported["content"].as_str().unwrap()).unwrap();
    let args = &recovered["data"]["trace"]["args"];
    assert_eq!(args["chatId"], "s");
    assert_eq!(args["messageId"], "d");
    assert_eq!(args["callId"], "first-attempt");

    let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
    let worker = auth.worker();
    let lookup = |input: Value, owner: &str, restricted: Option<&str>| {
        execute_mounted(
            &worker,
            "chat.traces".into(),
            input,
            owner.into(),
            match restricted {
                Some(chat) => ConversationScope::CurrentChat(chat.to_owned()),
                None => ConversationScope::OwnerHistory { current_chat: None },
            },
        )
    };
    let recent = lookup(json!({"chatId":"s","messageLimit":1}), "u", None)
        .await
        .unwrap()
        .data
        .unwrap();
    assert_eq!(recent["messages"].as_array().unwrap().len(), 1);
    assert_eq!(recent["messages"][0]["id"], "newest");
    let exact = lookup(args.clone(), "u", Some("s")).await.unwrap();
    assert_eq!(exact.ok, true);
    let exact = exact.data.unwrap();
    assert_eq!(exact["toolCall"], failed);
    assert_eq!(exact["messageId"], "d");
    assert!(exact.get("messages").is_none());
    assert!(exact.get("threads").is_none());
    let latest = lookup(
        json!({"chatId":"s","messageId":"newest","callId":"second-attempt"}),
        "u",
        None,
    )
    .await
    .unwrap();
    assert_eq!(latest.ok, true);
    assert_eq!(latest.data.unwrap()["toolCall"], successful);

    for (input, owner) in [
        (args.clone(), "other"),
        (
            json!({"chatId":"s","messageId":"d","callId":"second-attempt"}),
            "u",
        ),
        (
            json!({"chatId":"other-chat","messageId":"d","callId":"first-attempt"}),
            "u",
        ),
        (json!({"chatId":"s","messageId":"d"}), "u"),
    ] {
        let unavailable = lookup(input, owner, None).await.unwrap();
        assert_eq!(unavailable.ok, false);
        assert!(unavailable.data.unwrap().get("toolCall").is_none());
    }
    assert!(lookup(args.clone(), "u", Some("other-chat")).await.is_err());
    assert!(
        lookup(
            json!({"chatId":"s","messageId":null,"callId":null}),
            "u",
            None
        )
        .await
        .is_err()
    );
    auth.shutdown().await.unwrap();
}
