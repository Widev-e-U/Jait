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

const RESTORE_MEMORY: &str = "CREATE TRIGGER blocked AFTER DELETE ON memories BEGIN
    INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
    VALUES(OLD.id,'project','replacement','agent','private','chat','new','new'); END;";

#[test]
fn scoped_memory_forget_rejects_a_restored_id_and_retries() {
    let db = fixture();
    let mut before = rows(&db);
    db.execute_batch(RESTORE_MEMORY).unwrap();
    {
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
                "memory.forget",
                &json!({"id":"allowed"})
            )
            .is_err()
        );
    }
    assert_eq!(rows(&db), before);
    db.execute_batch("DROP TRIGGER blocked").unwrap();
    assert_eq!(
        run(&db, "session", "memory.forget", json!({"id":"allowed"})),
        true
    );
    before.retain(|(id, _, _)| id != "allowed");
    assert_eq!(rows(&db), before);
    assert_eq!(
        run(&db, "session", "memory.forget", json!({"id":"allowed"})),
        false
    );
}

#[test]
fn scoped_memory_preserves_distinct_project_audiences() {
    let db = fixture();
    db.execute(
        "UPDATE sessions SET shared_with_project=1 WHERE id='sibling'",
        [],
    )
    .unwrap();
    let save = |session: &str, content: &str| {
        run(
            &db,
            session,
            "memory.save",
            json!({"scope":"project","content":content}),
        )
    };
    let project = save("session", "marker permitted result");
    assert_ne!(project["id"], "allowed");
    let corrected = save("session", "marker permitted result private detail");
    assert_eq!(corrected["id"], project["id"]);
    assert_eq!(corrected["createdAt"], project["createdAt"]);
    let member_view = || {
        let tx = db.unchecked_transaction().unwrap();
        let other = SessionService::new(&tx)
            .get("private", Some("other"))
            .unwrap()
            .unwrap();
        execute(
            &tx,
            "other",
            &other,
            false,
            "memory.search",
            &json!({"query":"permitted","scope":"project"}),
        )
        .unwrap()
    };
    let visible = member_view();
    assert_eq!(visible.as_array().unwrap().len(), 1);
    assert_eq!(visible[0]["id"], "allowed");
    assert_eq!(visible[0]["source"]["id"], "sibling");
    assert_eq!(visible[0]["source"]["type"], "pre_compaction");
    assert_eq!(visible[0]["content"], "marker permitted result");
    assert!(!visible.to_string().contains("private detail"));
    let repeated = save("sibling", "marker permitted result");
    assert_ne!(repeated["id"], "allowed");
    assert_eq!(member_view().as_array().unwrap().len(), 2);
    let public = save("sibling", "shareable build convention");
    db.execute(
        "UPDATE memories SET expires_at='2999' WHERE id=?1",
        [public["id"].as_str().unwrap()],
    )
    .unwrap();
    assert!(
        run(&db, "session", "memory.forget", json!({"id":project["id"]}))
            .as_bool()
            .unwrap()
    );
    let saved = save("session", "shareable build convention");
    assert_ne!(saved["id"], public["id"]);
    let preserved: (String, String, String) = db
        .query_row(
            "SELECT source_id,content,expires_at FROM memories WHERE id=?1",
            [public["id"].as_str().unwrap()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        preserved,
        (
            "sibling".into(),
            "shareable build convention".into(),
            "2999".into()
        )
    );
}

#[test]
fn scoped_memory_shared_save_never_reuses_a_private_source() {
    let db = fixture();
    db.execute(
        "UPDATE sessions SET shared_with_project=1 WHERE id='sibling'",
        [],
    )
    .unwrap();
    let text = json!({"scope":"project","content":"agreed build setting for the current branch"});
    let private = run(&db, "session", "memory.save", text.clone());
    let shared = run(
        &db,
        "sibling",
        "memory.save",
        json!({"scope":"project","content":"agreed build setting for the current branch today"}),
    );
    assert_ne!(shared["id"], private["id"]);
    assert_eq!(shared["source"]["id"], "sibling");
    assert!(!shared.to_string().contains(private["id"].as_str().unwrap()));
    assert!(
        rows(&db)
            .iter()
            .any(|(id, source, _)| id == private["id"].as_str().unwrap() && source == "session")
    );
}

#[test]
fn scoped_memory_identical_preferences_preserve_sources_before_ranking() {
    let db = fixture();
    let pref = json!({"scope":"contact","content":"language preference"});
    let saved = run(&db, "personal", "memory.save", pref);
    assert_ne!(saved["id"], "pref");
    let key = saved["id"].as_str().unwrap();
    db.execute(
        "UPDATE memories SET updated_at='2025-01-01T00:00:00.000Z' WHERE id='pref'",
        [],
    )
    .unwrap();
    db.execute(
        "UPDATE memories SET updated_at='2026-01-01T00:00:00.000Z' WHERE id=?1",
        [key],
    )
    .unwrap();
    let search = || {
        run(
            &db,
            "session",
            "memory.search",
            json!({"query":"language","scope":"contact","limit":10}),
        )
    };
    let before = rows(&db);
    let first = search();
    assert_eq!(first.as_array().unwrap().len(), 1);
    assert_eq!(first[0]["id"], key);
    assert_eq!(rows(&db), before);
    db.execute(
        "UPDATE memories SET updated_at='2026-01-01T00:00:00.000Z' WHERE id='pref'",
        [],
    )
    .unwrap();
    assert_eq!(search()[0]["id"], key.min("pref"));
    db.execute(
        "UPDATE memories SET updated_at='2027-01-01T00:00:00.000Z' WHERE id='pref'",
        [],
    )
    .unwrap();
    assert_eq!(search()[0]["id"], "pref");
    assert_eq!(
        run(&db, "session", "memory.forget", json!({"id":"pref"})),
        true
    );
    assert_eq!(search()[0]["id"], key);
    assert_eq!(rows(&db).len(), before.len() - 1);
}

#[test]
fn scoped_memory_only_groups_compatible_preferences() {
    let db = fixture();
    db.execute_batch("UPDATE memories SET updated_at='2024-01-01T00:00:00.000Z' WHERE id='pref';
      INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at)
      VALUES ('repeat','contact','language preference','agent','personal','chat','07','2026-01-01T00:00:00.000Z',NULL),
             ('unique','contact','language instruction','agent','sibling','chat','08','2025-01-01T00:00:00.000Z',NULL),
             ('theirs','contact','language preference','agent','private','chat','09','2999',NULL);").unwrap();
    let search = |limit| {
        run(
            &db,
            "session",
            "memory.search",
            json!({"query":"language","scope":"contact","limit":limit}),
        )
    };
    assert_eq!(search(10).as_array().unwrap().len(), 2);
    let result = search(2);
    let ids = result
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&"unique"));
    assert!(ids.contains(&"repeat"));
    assert!(!ids.contains(&"theirs"));
    db.execute(
        "UPDATE memories SET expires_at='2999' WHERE id='repeat'",
        [],
    )
    .unwrap();
    assert_eq!(search(10).as_array().unwrap().len(), 3);
    db.execute(
        "UPDATE memories SET expires_at=NULL,content='Language preference' WHERE id='repeat'",
        [],
    )
    .unwrap();
    assert_eq!(search(10).as_array().unwrap().len(), 3);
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
    assert_eq!(skipped.message, "database operation failed");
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
    let stored = worker.run(|db| Ok(rows(db))).await.unwrap();
    for trigger in [
        RESTORE_MEMORY,
        "CREATE TRIGGER blocked AFTER DELETE ON memories BEGIN SELECT RAISE(FAIL,'private reason'); END;",
    ] {
        worker
            .run(move |db| {
                db.execute_batch(trigger)?;
                Ok(())
            })
            .await
            .unwrap();
        let failed = invoke("memory.forget", json!({"id":saved["id"]})).await;
        assert!(!failed.ok);
        assert_eq!(failed.message, "database operation failed");
        assert!(failed.data.is_none());
        assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), stored);
        worker
            .run(|db| {
                db.execute_batch("DROP TRIGGER blocked")?;
                Ok(())
            })
            .await
            .unwrap();
    }
    let deleted = invoke("memory.forget", json!({"id":saved["id"]})).await;
    assert!(deleted.ok, "{deleted:?}");
    assert_eq!(worker.run(|db| Ok(rows(db))).await.unwrap(), before);

    let duplicate = invoke(
        "memory.save",
        json!({"scope":"contact","content":"language preference"}),
    )
    .await;
    assert!(duplicate.ok, "{duplicate:?}");
    let duplicate = duplicate.data.unwrap();
    assert_ne!(duplicate["id"], "pref");
    assert_eq!(duplicate["source"]["id"], "session");
    let search = invoke(
        "memory.search",
        json!({"query":"language","scope":"contact"}),
    )
    .await;
    assert!(search.ok, "{search:?}");
    assert_eq!(
        search.data.unwrap()["memories"].as_array().unwrap().len(),
        1
    );
    let removed = invoke("memory.forget", json!({"id":duplicate["id"]})).await;
    assert!(removed.ok, "{removed:?}");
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

mod history {
    use super::*;
    use crate::runtime::chat_tools::{ProjectToolOptions, project_tools_with_terminals};
    use crate::security::{
        consent_executor::{
            ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext, ToolResult,
        },
        consent_manager::ConsentManager,
    };

    fn history_fixture() -> Connection {
        let db = fixture();
        db.execute_batch(r#"
            INSERT INTO messages(id,session_id,role,content,created_at,tool_calls) VALUES
                ('old','sibling','assistant','migration guide','2024','[{"callId":"attempt","output":"saved evidence"}]'),
                ('new','different','assistant','migration guide','2025',NULL),
                ('foreign','private','assistant','migration guide','2026',NULL),
                ('own','session','user','local notes','2024',NULL);
            INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,created_at,updated_at)
                VALUES ('outside','owner','sibling','Other chat','fixture','old','old');
            INSERT INTO agent_thread_activities(id,thread_id,kind,summary,created_at)
                VALUES ('outside-activity','outside','message','hidden evidence','old');
        "#).unwrap();
        db
    }

    fn exact() -> Value {
        json!({"chatId":"sibling","messageId":"old","callId":"attempt"})
    }

    fn history_tools(
        worker: &DatabaseWorker,
        session: &str,
        binding: Binding,
        restricted: bool,
    ) -> impl Fn(&'static str, Value) -> std::pin::Pin<Box<dyn std::future::Future<Output = ToolResult>>>
    {
        let allowed = std::collections::HashSet::from([
            "session.search".to_owned(),
            "chat.traces".to_owned(),
        ]);
        let (tools, executor) = project_tools_with_terminals(
            "owner",
            session,
            ConsentManager::default(),
            ProjectToolOptions {
                conversation_db: Some((worker.clone(), binding)),
                allowed_tools: restricted.then_some(&allowed),
                ..Default::default()
            },
        )
        .unwrap();
        for name in &allowed {
            assert!(tools.iter().any(|tool| tool.name == name.as_str()));
        }
        assert!(!tools.iter().any(|tool| tool.name == "memory.save"));
        let session = session.to_owned();
        move |name, input| {
            let executor = executor.clone();
            let ctx = ToolExecutionContext {
                user_id: "owner".into(),
                session_id: session.clone(),
                action_id: "history".into(),
                project_root: "/a".into(),
                origin: ExecutionOrigin::Agent,
                runtime_mode: RuntimeMode::FullAccess,
                cancellation: Default::default(),
                on_output: None,
                on_nested_event: None,
            };
            Box::pin(async move {
                tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    executor.execute(name, &input, &ctx, ExecuteOptions::default()),
                )
                .await
                .expect("history dispatch timed out")
                .unwrap()
            })
        }
    }

    fn denied(result: ToolResult) {
        assert!(!result.ok, "{result:?}");
        assert_eq!(result.message, "Could not read conversation history");
        assert!(result.data.is_none());
    }

    fn inconsistent_index() -> Connection {
        let db = history_fixture();
        // Simulate an outdated derived copy without changing the source records.
        db.execute_batch(r#"
            UPDATE messages_fts SET body='obsolete migration' WHERE message_id='old';
            UPDATE agent_thread_activities_fts SET body='obsolete activity' WHERE activity_id='outside-activity';
            INSERT INTO messages(id,session_id,role,content,created_at)
                VALUES ('misbound','session','user','misbound','2025');
            UPDATE messages_fts SET session_id='private' WHERE message_id='misbound';
            INSERT INTO agent_thread_activities(id,thread_id,kind,summary,payload,created_at) VALUES
                ('missing','outside','message','projection',NULL,'2021'),
                ('empty','outside','message','projection','','2022'),
                ('filled','outside','tool.result','projection','{"field":"searchable"}','2023'),
                ('wrong-thread','outside','message','misbound',NULL,'2024'),
                ('changed','outside','tool.result','projection','{"field":"current"}','2025');
            UPDATE agent_thread_activities_fts SET thread_id='elsewhere' WHERE activity_id='wrong-thread';
            UPDATE agent_thread_activities_fts SET body='projection {"field":"obsolete"}' WHERE activity_id='changed';
        "#).unwrap();
        db
    }

    #[tokio::test]
    async fn fresh_context_restricts_native_reads_until_a_saved_answer() {
        use crate::routes::auth::AuthState;
        use crate::runtime::{
            chat_store::SqliteTurnStore,
            chat_turn::{TurnEvent, TurnPersistence},
        };

        let db = history_fixture();
        db.execute_batch(
            "DELETE FROM messages WHERE id='own';
             INSERT INTO fresh_chat_contexts(session_id) VALUES('session');",
        )
        .unwrap();
        let sessions = SessionService::new(&db);
        let fresh = sessions.get("session", Some("owner")).unwrap().unwrap();
        let ordinary = sessions.get("sibling", Some("owner")).unwrap().unwrap();
        let auth = AuthState::new(db, "fresh-context-fixture".into()).unwrap();
        let worker = auth.worker();
        let history = history_tools(&worker, &fresh.id, Binding::local(&fresh), false);
        let other_history = history_tools(&worker, &ordinary.id, Binding::local(&ordinary), false);
        let memory = port(worker.clone(), Binding::local(&fresh));
        let ctx = json!({"userId":"owner","sessionId":fresh.id});
        let query = json!({"query":"migration"});
        let preference = json!({"query":"language"});
        let from_project = json!({"query":"marker"});
        let first = history("session.search", query.clone()).await;
        assert!(first.ok, "{first:?}");
        assert_eq!(first.data.unwrap()["results"], json!([]));
        denied(history("chat.traces", exact()).await);
        denied(
            history(
                "session.search",
                json!({"query":"migration","sessionId":"sibling"}),
            )
            .await,
        );
        assert_eq!(
            history(
                "session.search",
                json!({"query":"hidden","threadId":"outside","includeMessages":false})
            )
            .await
            .data
            .unwrap()["results"],
            json!([])
        );
        assert_eq!(
            memory("memory.search", &preference, &ctx).await.unwrap(),
            json!([])
        );
        assert_eq!(
            other_history("chat.traces", exact()).await.data.unwrap()["toolCall"]["output"],
            "saved evidence"
        );

        let store = SqliteTurnStore::new(auth.clone(), "owner".into(), fresh.id.clone()).unwrap();
        for terminal in [
            json!({"type":"error","message":"Provider unavailable"}),
            json!({"type":"done","cancelled":true}),
        ] {
            let turn = store.clone().with_turn();
            turn.append(TurnEvent::User {
                content: "Try the review".into(),
            })
            .await
            .unwrap();
            turn.append_stream_terminal(terminal).await.unwrap();
            assert_eq!(
                memory("memory.search", &preference, &ctx).await.unwrap(),
                json!([])
            );
            assert_eq!(
                memory("memory.search", &from_project, &ctx).await.unwrap(),
                json!([])
            );
            assert_eq!(
                history("session.search", query.clone()).await.data.unwrap()["results"],
                json!([])
            );
        }
        let foreign = json!({"userId":"other","sessionId":fresh.id});
        assert!(
            memory("memory.search", &preference, &foreign)
                .await
                .is_err()
        );
        assert_eq!(
            memory("memory.forget", &json!({"id":"pref"}), &ctx)
                .await
                .unwrap(),
            false
        );

        let success = store.with_turn();
        success
            .append(TurnEvent::User {
                content: "Check the result".into(),
            })
            .await
            .unwrap();
        success
            .append(TurnEvent::Assistant {
                content: "Verdict is teal".into(),
                thinking: String::new(),
                tool_calls: vec![],
            })
            .await
            .unwrap();
        success
            .append_stream_terminal(json!({"type":"done"}))
            .await
            .unwrap();
        let recalled = memory("memory.search", &preference, &ctx).await.unwrap();
        assert_eq!(recalled[0]["id"], "pref");
        assert_eq!(
            history("chat.traces", exact()).await.data.unwrap()["toolCall"]["output"],
            "saved evidence"
        );
        let persisted = other_history("session.search", json!({"query":"teal"})).await;
        assert_eq!(persisted.data.unwrap()["results"][0]["sessionId"], fresh.id);
        let resumed = history("session.search", json!({"query":"teal"})).await;
        assert_eq!(resumed.data.unwrap()["results"][0]["sessionId"], fresh.id);
        auth.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn isolated_context_hides_saved_sources_from_other_native_callers() {
        let db = history_fixture();
        let sessions = SessionService::new(&db);
        sessions.mark_context_isolated("session", "owner").unwrap();
        let isolated = sessions.get("session", Some("owner")).unwrap().unwrap();
        let ordinary = sessions.get("sibling", Some("owner")).unwrap().unwrap();
        db.execute_batch(r#"
            INSERT INTO messages(id,session_id,role,content,created_at,tool_calls) VALUES
                ('isolated','session','assistant','isolated malachite reply','2025','[{"callId":"private-attempt","output":"malachite tool evidence"}]');
            INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
                VALUES ('isolated-memory','contact','malachite memory','agent','session','chat','07','old');
            INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,created_at,updated_at)
                VALUES ('isolated-thread','owner','session','Private work','fixture','old','old');
            INSERT INTO agent_thread_activities(id,thread_id,kind,summary,created_at)
                VALUES ('isolated-activity','isolated-thread','message','malachite activity','old');
        "#).unwrap();
        let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
        let inside = history_tools(&worker, &isolated.id, Binding::local(&isolated), false);
        let outside = history_tools(&worker, &ordinary.id, Binding::local(&ordinary), false);
        let project_worker = history_tools(&worker, &ordinary.id, Binding::local(&ordinary), true);
        let source = json!({"chatId":"session","messageId":"isolated","callId":"private-attempt"});
        assert_eq!(
            inside("chat.traces", source.clone()).await.data.unwrap()["toolCall"]["output"],
            "malachite tool evidence"
        );
        let exact_denied = outside("chat.traces", source).await;
        assert!(!exact_denied.ok, "{exact_denied:?}");
        assert_eq!(exact_denied.data.unwrap()["found"], false);
        let thread_denied = outside("chat.traces", json!({"chatId":"isolated-thread"})).await;
        assert!(!thread_denied.ok, "{thread_denied:?}");
        assert_eq!(thread_denied.data.unwrap()["found"], false);
        for query in [
            json!({"query":"malachite"}),
            json!({"query":"malachite","sessionId":"session"}),
            json!({"query":"malachite","threadId":"isolated-thread","includeMessages":false}),
        ] {
            let result = outside("session.search", query).await;
            assert!(result.ok, "{result:?}");
            assert_eq!(result.data.unwrap()["results"], json!([]));
        }
        let worker_search = project_worker("session.search", json!({"query":"malachite"})).await;
        assert_eq!(worker_search.data.unwrap()["results"], json!([]));
        assert_eq!(
            inside(
                "session.search",
                json!({"query":"malachite","includeThreadActivities":false})
            )
            .await
            .data
            .unwrap()["results"][0]["id"],
            "isolated"
        );
        assert_eq!(
            inside("session.search", json!({"query":"migration"}))
                .await
                .data
                .unwrap()["results"],
            json!([])
        );

        let private_memory = port(worker.clone(), Binding::local(&isolated));
        let ordinary_memory = port(worker.clone(), Binding::local(&ordinary));
        let ordinary_caller = json!({"userId":"owner","sessionId":"sibling"});
        let private_caller = json!({"userId":"owner","sessionId":"session"});
        assert_eq!(
            ordinary_memory(
                "memory.search",
                &json!({"query":"malachite"}),
                &ordinary_caller
            )
            .await
            .unwrap(),
            json!([])
        );
        assert_eq!(
            private_memory(
                "memory.search",
                &json!({"query":"language"}),
                &private_caller
            )
            .await
            .unwrap(),
            json!([])
        );
        assert!(
            private_memory(
                "memory.save",
                &json!({"content":"malachite draft"}),
                &private_caller
            )
            .await
            .is_err()
        );
    }

    #[tokio::test]
    async fn native_history_search_requires_current_index_sources() {
        let db = inconsistent_index();
        let caller = SessionService::new(&db)
            .get("session", Some("owner"))
            .unwrap()
            .unwrap();
        let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
        let call = history_tools(&worker, "session", Binding::local(&caller), false);
        for query in [
            json!({"query":"obsolete"}),
            json!({"query":"misbound"}),
            json!({"query":"obsolete","sessionId":"sibling"}),
            json!({"query":"obsolete","threadId":"outside","includeMessages":false}),
        ] {
            let result = call("session.search", query).await;
            assert!(result.ok);
            assert!(!result.message.contains("obsolete"));
            assert!(!result.message.contains("misbound"));
            assert_eq!(result.data.unwrap()["results"], json!([]));
        }
        let current = call(
            "session.search",
            json!({"query":"migration","limit":1,"userId":"other"}),
        )
        .await;
        assert!(current.ok);
        assert!(current.message.contains("[migration]"));
        let data = current.data.unwrap();
        assert_eq!(data["results"][0]["id"], "new");
        assert_eq!(data["results"].as_array().unwrap().len(), 1);
        let activities = call(
            "session.search",
            json!({"query":"projection","threadId":"outside","includeMessages":false}),
        )
        .await;
        assert!(activities.ok);
        assert!(!activities.message.contains("obsolete"));
        let data = activities.data.unwrap();
        let mut ids = data["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        assert_eq!(ids, ["empty", "filled", "missing"]);
        let payload = call(
            "session.search",
            json!({"query":"searchable","includeMessages":false}),
        )
        .await;
        assert_eq!(payload.data.unwrap()["results"][0]["id"], "filled");
        assert_eq!(
            call("chat.traces", exact()).await.data.unwrap()["toolCall"]["output"],
            "saved evidence"
        );
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn native_history_registry_rechecks_the_origin_even_for_an_explicit_target() {
        let db = history_fixture();
        let caller = SessionService::new(&db)
            .get("session", Some("owner"))
            .unwrap()
            .unwrap();
        let personal = SessionService::new(&db)
            .get("personal", Some("owner"))
            .unwrap()
            .unwrap();
        let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
        let call = history_tools(&worker, "session", Binding::local(&caller), false);
        let unscoped = history_tools(&worker, "personal", Binding::local(&personal), false);
        let query = json!({"query":"migration guide","limit":1,"userId":"other"});
        let preferred = call("session.search", query.clone()).await;
        assert!(preferred.ok, "{preferred:?}");
        assert_eq!(preferred.data.unwrap()["results"][0]["id"], "old");
        let global = unscoped("session.search", query.clone()).await;
        assert_eq!(global.data.unwrap()["results"][0]["id"], "new");
        let recovered = call("chat.traces", exact()).await;
        assert!(recovered.ok, "{recovered:?}");
        assert_eq!(
            recovered.data.unwrap()["toolCall"]["output"],
            "saved evidence"
        );
        assert!(
            !call("chat.traces", json!({"chatId":"private","userId":"other"}))
                .await
                .ok
        );
        for change in [
            "UPDATE sessions SET project_path='/changed' WHERE id='session'",
            "UPDATE sessions SET project_path='/a',project_id='b' WHERE id='session'",
            "UPDATE sessions SET project_id='a' WHERE id='session'; UPDATE projects SET status='archived' WHERE id='a'",
            "UPDATE projects SET status='active',user_id='other' WHERE id='a'",
            "UPDATE projects SET user_id='owner' WHERE id='a'; UPDATE sessions SET status='archived' WHERE id='session'",
            "UPDATE sessions SET status='active',user_id='other' WHERE id='session'",
            "DELETE FROM sessions WHERE id='session'",
        ] {
            worker
                .run(move |db| {
                    db.execute_batch(change)?;
                    Ok(())
                })
                .await
                .unwrap();
            denied(call("session.search", query.clone()).await);
            denied(
                call(
                    "session.search",
                    json!({"sessionId":"sibling","query":"migration guide"}),
                )
                .await,
            );
            denied(call("chat.traces", exact()).await);
            denied(call("chat.traces", json!({"chatId":"sibling"})).await);
            assert!(unscoped("chat.traces", exact()).await.ok);
        }
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn native_history_restricted_worker_keeps_only_its_attached_chat() {
        let db = history_fixture();
        let caller = SessionService::new(&db)
            .get("session", Some("owner"))
            .unwrap()
            .unwrap();
        let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
        let call = history_tools(&worker, "session", Binding::local(&caller), true);
        let own = call("session.search", json!({"query":"notes"})).await;
        assert_eq!(own.data.unwrap()["results"][0]["id"], "own");
        assert!(call("chat.traces", json!({"chatId":"session"})).await.ok);
        assert!(!call("chat.traces", exact()).await.ok);
        assert!(
            !call(
                "session.search",
                json!({"query":"guide","sessionId":"sibling"})
            )
            .await
            .ok
        );
        let unrelated = call(
            "session.search",
            json!({"query":"hidden","threadId":"outside","includeMessages":false}),
        )
        .await;
        assert_eq!(unrelated.data.unwrap()["results"], json!([]));
        worker
            .run(|db| {
                db.execute(
                    "UPDATE sessions SET status='archived' WHERE id='session'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        denied(call("session.search", json!({"query":"notes"})).await);
        denied(call("chat.traces", json!({"chatId":"session"})).await);
        worker.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn native_history_paired_caller_cannot_reuse_a_revoked_grant() {
        let db = history_fixture();
        db.execute_batch("
            INSERT INTO nodes(node_id,user_id,first_seen_at,last_seen_at,created_at,updated_at)
                VALUES ('node','owner','old','old','old','old');
            INSERT INTO node_permissions(node_id,capability,granted,updated_at)
                VALUES ('node','agent',1,'old');
            UPDATE projects SET node_id='node' WHERE id='a';
            UPDATE sessions SET project_path='/a/first' WHERE id='session';
            INSERT INTO agent_threads(id,user_id,session_id,title,provider_id,provider_session_id,execution_node_id,status,created_at,updated_at)
                VALUES ('thread','owner','session','Work','codex','provider-session','node','running','old','old');
        ").unwrap();
        let scope = crate::runtime::tools_mount::paired_mcp_scope(
            &db,
            "owner",
            "thread",
            "session",
            "node",
            "provider-session",
        )
        .unwrap()
        .unwrap();
        let grant = crate::providers::paired_mcp::Grant {
            scope,
            revoked: Default::default(),
        };
        let binding = Binding::paired(&db, grant.clone()).unwrap().unwrap();
        let worker = DatabaseWorker::new(db, std::num::NonZeroU16::new(8).unwrap()).unwrap();
        let call = history_tools(&worker, "session", binding, false);
        let query = json!({"query":"migration guide"});
        assert!(call("session.search", query.clone()).await.ok);
        assert!(call("chat.traces", exact()).await.ok);
        let candidate = grant.clone();
        let fresh = worker
            .run(move |db| {
                db.execute(
                    "UPDATE sessions SET project_path='/a/second' WHERE id='session'",
                    [],
                )?;
                Ok(Binding::paired(db, candidate)?.unwrap())
            })
            .await
            .unwrap();
        denied(call("session.search", query.clone()).await);
        denied(call("chat.traces", exact()).await);
        let call = history_tools(&worker, "session", fresh, false);
        assert!(call("session.search", query.clone()).await.ok);
        assert!(call("chat.traces", exact()).await.ok);
        worker
            .run(|db| {
                db.execute(
                    "UPDATE node_permissions SET granted=0 WHERE node_id='node'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        denied(call("session.search", query.clone()).await);
        denied(call("chat.traces", exact()).await);
        worker
            .run(|db| {
                db.execute(
                    "UPDATE node_permissions SET granted=1 WHERE node_id='node'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        assert!(call("chat.traces", exact()).await.ok);
        grant.revoked.cancel();
        denied(call("session.search", query).await);
        denied(call("chat.traces", exact()).await);
        worker.shutdown().await.unwrap();
    }
}

#[test]
fn temporary_memory_search_uses_owner_and_project_scope_without_writing() {
    let db = fixture();
    db.execute_batch("
        INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at)
          VALUES ('language','contact','I prefer German for replies.','agent','personal','chat','07','old',NULL),
                 ('mixed','contact','Language preference: French. My trip is in June.','agent','personal','chat','08','old',NULL),
                 ('expired','contact','I prefer Spanish for replies.','agent','personal','chat','09','old','2000-01-01T00:00:00.000Z'),
                 ('foreign-language','contact','Language preference: Finnish','agent','shared','chat','10','old',NULL);
    ").unwrap();
    let mut temporary = SessionService::new(&db)
        .get("session", Some("owner"))
        .unwrap()
        .unwrap();
    temporary.id = "temporary-test".into();
    let before = rows(&db);
    let read = |query, language_only| {
        search_temporary(&db, "owner", &temporary, query, 10, None, language_only)
            .unwrap()
            .into_iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(read("marker exact", false), ["allowed"]);
    assert_eq!(read("trip", true), ["language"]);
    assert!(read("Spanish", false).is_empty());
    assert_eq!(rows(&db), before);
}
