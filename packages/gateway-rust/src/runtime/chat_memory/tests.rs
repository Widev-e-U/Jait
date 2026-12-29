use super::*;
use crate::services::sessions::SessionService;

fn fixture() -> Connection {
    let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
    crate::db::migrate_database(&db).unwrap();
    db.execute_batch("
        INSERT INTO users(id,username,password_hash,created_at,updated_at)
          VALUES ('owner','owner','fixture','old','old'),('other','other','fixture','old','old');
        INSERT INTO projects(id,user_id,title,root_path,created_at,last_active_at,status)
          VALUES ('a','owner','A','/a','old','old','active'),('b','owner','B','/b','old','old','active');
        INSERT INTO project_members(project_id,user_id,created_at) VALUES ('a','other','old');
        INSERT INTO sessions(id,user_id,project_id,project_path,status,shared_with_project,created_at,last_active_at)
          VALUES ('session','owner','a','/a','active',0,'old','old'),
                 ('sibling','owner','a','/a','active',0,'old','old'),
                 ('different','owner','b','/b','active',0,'old','old'),
                 ('shared','other','a','/a','active',1,'old','old'),
                 ('private','other','a','/a','active',0,'old','old'),
                 ('personal','owner',NULL,NULL,'active',0,'old','old'),
                 ('path','owner',NULL,'/work','active',0,'old','old'),
                 ('same','owner',NULL,'/work','active',0,'old','old');
        INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
          VALUES ('wrong','project','marker exact','agent','different','chat','01','old'),
                 ('private','project','marker exact','agent','private','chat','02','old'),
                 ('foreign','contact','marker exact','agent','shared','chat','03','old'),
                 ('allowed','project','marker permitted result','pre_compaction','sibling','chat','04','old'),
                 ('shared','project','build command','agent','shared','chat','05','old'),
                 ('pref','contact','language preference','agent','different','chat','06','old'),
                 ('missing','project','bound absent','agent','gone','chat','07','old'),
                 ('standalone','project','bound personal','agent','personal','chat','08','old'),
                 ('path','project','bound matched','agent','same','chat','09','old'),
                 ('import','project','bound import','agent','same','other','10','old'),
                 ('unknown','future','bound unknown','agent','same','chat','11','old');
    ").unwrap();
    db
}

fn run(db: &Connection, session_id: &str, op: &str, args: Value) -> Value {
    let tx = db.unchecked_transaction().unwrap();
    let session = SessionService::new(&tx)
        .get(session_id, Some("owner"))
        .unwrap()
        .unwrap();
    let result = execute(&tx, "owner", &session, false, op, &args).unwrap();
    tx.commit().unwrap();
    result
}

fn ids(db: &Connection, session: &str, query: &str) -> Vec<String> {
    run(
        db,
        session,
        "memory.search",
        json!({"query":query,"limit":1}),
    )
    .as_array()
    .unwrap()
    .iter()
    .map(|r| r["id"].as_str().unwrap().to_owned())
    .collect()
}

fn rows(db: &Connection) -> Vec<(String, String, String)> {
    db.prepare("SELECT id,source_id,content FROM memories ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn scoped_memory_filters_before_ranking_and_honors_sharing_revocation() {
    let db = fixture();
    assert_eq!(ids(&db, "session", "marker exact"), ["allowed"]);
    assert_eq!(ids(&db, "session", "language"), ["pref"]);
    assert_eq!(ids(&db, "session", "build"), ["shared"]);
    db.execute(
        "UPDATE sessions SET shared_with_project=0 WHERE id='shared'",
        [],
    )
    .unwrap();
    assert!(ids(&db, "session", "build").is_empty());
    db.execute_batch(
        "UPDATE sessions SET shared_with_project=1 WHERE id='shared'; DELETE FROM project_members;",
    )
    .unwrap();
    assert!(ids(&db, "session", "build").is_empty());
    assert_eq!(ids(&db, "personal", "bound"), ["standalone"]);
    assert_eq!(ids(&db, "path", "bound"), ["path"]);
    assert!(ids(&db, "path", "absent import unknown").is_empty());
    assert!(ids(&db, "session", "exact").is_empty());
}

#[test]
fn scoped_memory_writes_do_not_replace_or_delete_inaccessible_entries() {
    let db = fixture();
    let before = rows(&db);
    for id in [
        "wrong",
        "private",
        "foreign",
        "missing",
        "shared",
        "standalone",
        "import",
        "unknown",
        "absent",
    ] {
        assert_eq!(
            run(&db, "session", "memory.forget", json!({"id":id})),
            false
        );
    }
    assert_eq!(rows(&db), before);
    for text in ["marker exact", "build command"] {
        let saved = run(
            &db,
            "session",
            "memory.save",
            json!({"scope":"project","content":text,"source":{"id":"different"}}),
        );
        assert_eq!(saved["source"]["id"], "session");
        assert_eq!(rows(&db).len(), before.len() + 1);
        let updated = run(
            &db,
            "session",
            "memory.save",
            json!({"scope":"project","content":"new instructions"}),
        );
        assert_eq!(saved["id"], updated["id"]);
        assert_eq!(
            run(&db, "session", "memory.forget", json!({"id":saved["id"]})),
            true
        );
        assert_eq!(rows(&db), before);
    }
    let tx = db.unchecked_transaction().unwrap();
    let session = SessionService::new(&tx)
        .get("session", Some("owner"))
        .unwrap()
        .unwrap();
    assert!(
        execute(
            &tx,
            "owner",
            &session,
            false,
            "memory.save",
            &json!({"scope":"unknown","content":"invalid"})
        )
        .is_err()
    );
    assert_eq!(rows(&tx), before);
}

#[test]
fn scoped_memory_cleanup_leaves_foreign_and_unrelated_expired_entries_untouched() {
    let db = fixture();
    db.execute(
        "UPDATE memories SET expires_at='2001-01-01T00:00:00.000Z'",
        [],
    )
    .unwrap();
    let mut before = rows(&db);
    assert!(ids(&db, "session", "marker build language").is_empty());
    before.retain(|(id, _, _)| id != "allowed" && id != "pref");
    assert_eq!(rows(&db), before);
}

#[test]
fn scoped_memory_rejects_revoked_project_and_fails_closed_on_storage_error() {
    let db = fixture();
    let before = rows(&db);
    db.execute("UPDATE projects SET status='archived' WHERE id='a'", [])
        .unwrap();
    let tx = db.unchecked_transaction().unwrap();
    let session = SessionService::new(&tx)
        .get("session", Some("owner"))
        .unwrap()
        .unwrap();
    for op in ["memory.search", "memory.save", "memory.forget"] {
        assert!(
            execute(
                &tx,
                "owner",
                &session,
                false,
                op,
                &json!({"id":"allowed","query":"marker","content":"no"})
            )
            .is_err()
        );
    }
    tx.execute_batch("UPDATE projects SET status='active'; CREATE TRIGGER reject_forget BEFORE DELETE ON memories BEGIN SELECT RAISE(ABORT,'denied'); END;").unwrap();
    assert!(
        execute(
            &tx,
            "owner",
            &session,
            false,
            "memory.forget",
            &json!({"id":"allowed"})
        )
        .is_err()
    );
    assert_eq!(rows(&tx), before);
}

#[test]
fn scoped_memory_save_checks_the_persisted_row_and_rolls_back() {
    let db = fixture();
    let snapshot = || {
        db.prepare("SELECT id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at FROM memories ORDER BY id")
            .unwrap()
            .query_map([], entry)
            .unwrap()
            .map(|r| serde_json::to_value(r.unwrap()).unwrap())
            .collect::<Vec<_>>()
    };
    let rejected = |trigger: &str| {
        let before = snapshot();
        db.execute_batch(trigger).unwrap();
        {
            let tx = db.unchecked_transaction().unwrap();
            let session = SessionService::new(&tx)
                .get("session", Some("owner"))
                .unwrap()
                .unwrap();
            let result = execute(
                &tx,
                "owner",
                &session,
                false,
                "memory.save",
                &json!({"scope":"project","content":"revised instructions","expiresAt":"2999-01-01T00:00:00.000Z"}),
            );
            assert_eq!(result.unwrap_err().to_string(), "Memory save failed");
        }
        assert_eq!(snapshot(), before);
        db.execute_batch("DROP TRIGGER blocked").unwrap();
    };

    let original = snapshot();
    rejected("CREATE TRIGGER blocked BEFORE INSERT ON memories BEGIN SELECT RAISE(IGNORE); END;");
    rejected(
        "CREATE TRIGGER blocked AFTER INSERT ON memories BEGIN UPDATE memories SET source_id='private' WHERE id=NEW.id; END;",
    );
    let saved = run(
        &db,
        "session",
        "memory.save",
        json!({"scope":"project","content":"initial instructions","sourceId":"private"}),
    );
    assert_eq!(saved["source"]["id"], "session");
    assert_eq!(snapshot().len(), original.len() + 1);
    assert!(snapshot().contains(&saved));
    rejected("CREATE TRIGGER blocked BEFORE UPDATE ON memories BEGIN SELECT RAISE(IGNORE); END;");
    rejected(
        "CREATE TRIGGER blocked AFTER UPDATE ON memories BEGIN UPDATE memories SET expires_at=NULL WHERE id=NEW.id; END;",
    );
    rejected(
        "CREATE TRIGGER blocked AFTER UPDATE ON memories BEGIN SELECT RAISE(FAIL,'private database detail'); END;",
    );
    let corrected = run(
        &db,
        "session",
        "memory.save",
        json!({"scope":"project","content":"revised instructions","expiresAt":"2999-01-01T00:00:00.000Z"}),
    );
    assert_eq!(corrected["id"], saved["id"]);
    assert_eq!(corrected["createdAt"], saved["createdAt"]);
    assert_eq!(corrected["content"], "revised instructions");
    assert_eq!(corrected["expiresAt"], "2999-01-01T00:00:00.000Z");
    let mut records = snapshot();
    assert!(records.contains(&corrected));
    records.retain(|row| row["id"] != saved["id"]);
    assert_eq!(records, original);
}

// Mounted execution also checks that a prepared caller cannot keep using
// memory after a move, archive, removal or change of ownership.
#[tokio::test]
async fn scoped_memory_port_rechecks_the_caller_after_admission() {
    let db = fixture();
    let before = rows(&db);
    let session = SessionService::new(&db)
        .get("session", Some("owner"))
        .unwrap()
        .unwrap();
    let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
    let call = port(worker.clone(), Binding::local(&session));
    let context = json!({"sessionId":"session","userId":"owner"});
    for change in [
        "UPDATE sessions SET project_path='/changed' WHERE id='session'",
        "UPDATE sessions SET project_path='/a',project_id='b' WHERE id='session'",
        "UPDATE sessions SET project_id='a',status='archived' WHERE id='session'",
        "UPDATE sessions SET status='active',user_id='other' WHERE id='session'",
        "DELETE FROM sessions WHERE id='session'",
    ] {
        worker
            .run(move |db| {
                db.execute(change, [])?;
                Ok(())
            })
            .await
            .unwrap();
        for op in ["memory.search", "memory.save", "memory.forget"] {
            let args = json!({"query":"marker","id":"allowed","content":"unexpected"});
            assert!(call(op, &args, &context).await.is_err(), "{change} {op}");
        }
        assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), before);
    }
}

#[tokio::test]
async fn scoped_memory_registry_keeps_the_executing_source_and_denies_foreign_ids() {
    use crate::runtime::chat_tools::{ProjectToolOptions, project_tools_with_terminals};
    use crate::security::{
        consent_executor::{ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext},
        consent_manager::ConsentManager,
    };
    let db = fixture();
    let before = rows(&db);
    let session = SessionService::new(&db)
        .get("session", Some("owner"))
        .unwrap()
        .unwrap();
    let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
    let (tools, executor) = project_tools_with_terminals(
        "owner",
        "session",
        ConsentManager::default(),
        ProjectToolOptions {
            memory_db: Some((worker.clone(), Binding::local(&session))),
            ..Default::default()
        },
    )
    .unwrap();
    let ctx = ToolExecutionContext {
        user_id: "owner".into(),
        session_id: "session".into(),
        action_id: "test".into(),
        project_root: "/a".into(),
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::FullAccess,
        cancellation: Default::default(),
        on_output: None,
        on_nested_event: None,
    };
    let invoke = |name: &'static str, args: Value| {
        let executor = executor.clone();
        let ctx = &ctx;
        async move {
            tokio::time::timeout(
                std::time::Duration::from_secs(5),
                executor.execute(name, &args, ctx, ExecuteOptions::default()),
            )
            .await
            .expect("memory dispatch timed out")
            .unwrap()
        }
    };
    for name in ["memory.search", "memory.save", "memory.forget"] {
        assert!(tools.iter().any(|t| t.name == name));
    }
    let search = invoke(
        "memory.search",
        json!({"query":"marker exact","limit":1,"projectId":"b"}),
    )
    .await;
    assert!(search.ok, "{search:?}");
    assert_eq!(search.data.unwrap()["memories"][0]["id"], "allowed");
    assert!(!search.message.contains("marker exact"));
    let denied = invoke("memory.forget", json!({"id":"private"})).await;
    assert!(!denied.ok);
    assert_eq!(denied.message, "Memory private not found");
    worker
        .run(|db| {
            db.execute_batch(
                "CREATE TRIGGER blocked BEFORE INSERT ON memories BEGIN SELECT RAISE(IGNORE); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let skipped = invoke(
        "memory.save",
        json!({"scope":"project","content":"build command"}),
    )
    .await;
    assert!(!skipped.ok);
    assert_eq!(skipped.message, "Memory save failed");
    assert!(skipped.data.is_none());
    assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), before);
    worker
        .run(|db| {
            db.execute_batch("DROP TRIGGER blocked")?;
            Ok(())
        })
        .await
        .unwrap();
    let save = invoke(
        "memory.save",
        json!({"scope":"project","content":"build command","sourceId":"private"}),
    )
    .await;
    assert!(save.ok, "{save:?}");
    let saved = save.data.unwrap();
    assert_eq!(saved["source"]["id"], "session");
    assert_ne!(saved["id"], "shared");
    let deleted = invoke("memory.forget", json!({"id":saved["id"]})).await;
    assert!(deleted.ok, "{deleted:?}");
    assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), before);
}

#[tokio::test]
async fn scoped_memory_approval_does_not_follow_a_chat_to_another_project() {
    use crate::runtime::chat_tools::{ProjectToolOptions, project_tools_with_terminals};
    use crate::security::{
        consent_executor::{ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext},
        consent_manager::ConsentManager,
    };
    use std::time::Duration;
    let db = fixture();
    let before = rows(&db);
    let session = SessionService::new(&db)
        .get("session", Some("owner"))
        .unwrap()
        .unwrap();
    let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
    let consent = ConsentManager::default();
    let (_, mut changes) = consent.try_subscribe_pending_changes().unwrap();
    let (_, executor) = project_tools_with_terminals(
        "owner",
        "session",
        consent.clone(),
        ProjectToolOptions {
            memory_db: Some((worker.clone(), Binding::local(&session))),
            ..Default::default()
        },
    )
    .unwrap();
    let context = ToolExecutionContext {
        user_id: "owner".into(),
        session_id: "session".into(),
        action_id: "approve".into(),
        project_root: "/a".into(),
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::Guarded,
        cancellation: Default::default(),
        on_output: None,
        on_nested_event: None,
    };
    // This contact record is readable in both projects. A check of only the
    // target memory would still delete it after the active chat moved.
    let task = tokio::spawn(async move {
        executor
            .execute(
                "memory.forget",
                &json!({"id":"pref"}),
                &context,
                ExecuteOptions::default(),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), changes.recv())
        .await
        .unwrap()
        .unwrap();
    let pending = consent.list_pending(Some("session"));
    assert_eq!(pending.len(), 1);
    let request = pending[0].snapshot();
    assert_eq!(request.tool_name, "memory.forget");
    assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), before);
    worker
        .run(|db| {
            db.execute(
                "UPDATE sessions SET project_id='b',project_path='/b' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(consent.approve(&request.id, None, None).unwrap());
    let result = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(!result.ok);
    assert_eq!(result.message, "database operation failed");
    assert_eq!(consent.pending_count(), 0);
    assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), before);
}
