use super::{ProjectToolOptions, project_tools_with_terminals};
use crate::{
    db::worker::DatabaseWorker,
    security::{
        consent_executor::{
            ConsentAwareExecutor, ExecuteOptions, ExecutionOrigin, RuntimeMode,
            ToolExecutionContext,
        },
        consent_manager::{ConsentManager, ConsentManagerOptions},
    },
    services::users::{UserService, UserSettingsPatch},
};
use serde_json::json;
use std::{num::NonZeroU16, path::PathBuf, sync::Arc, time::Duration};

fn owner_policy() -> (DatabaseWorker, String, String) {
    let db = rusqlite::Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let users = UserService::new(&db);
    let owner = users.create_user_with_hash("owner", "fixture").unwrap().id;
    let other = users.create_user_with_hash("other", "fixture").unwrap().id;
    (
        DatabaseWorker::new(db, NonZeroU16::MIN).unwrap(),
        owner,
        other,
    )
}

async fn set_disabled(database: &DatabaseWorker, user: &str, tools: &[&str]) {
    let user = user.to_owned();
    let tools = tools.iter().copied().map(str::to_owned).collect();
    database
        .run(move |db| {
            UserService::new(db).update_settings(
                &user,
                UserSettingsPatch {
                    disabled_tools: Some(tools),
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .await
        .unwrap();
}

struct Fixture {
    project: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("account-tool-policy-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&project).unwrap();
        let project = project.canonicalize().unwrap();
        std::fs::write(project.join("seed.md"), "fixture\n").unwrap();
        Self { project }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.project);
    }
}

fn context(root: &Fixture, owner: &str) -> ToolExecutionContext {
    ToolExecutionContext {
        user_id: owner.into(),
        session_id: "session".into(),
        action_id: uuid::Uuid::new_v4().to_string(),
        project_root: root.project.clone(),
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::Guarded,
        cancellation: Default::default(),
        on_output: None,
        on_nested_event: None,
    }
}

fn mount(
    database: &DatabaseWorker,
    context: &ToolExecutionContext,
    consent: ConsentManager,
) -> Arc<ConsentAwareExecutor> {
    let (_, executor) = project_tools_with_terminals(
        &context.user_id,
        &context.session_id,
        consent,
        ProjectToolOptions {
            account_tool_db: Some(database.clone()),
            persona_read: true,
            ..Default::default()
        },
    )
    .unwrap();
    executor
}

#[tokio::test]
async fn account_tool_restrictions_stop_an_approved_batch_step() {
    let (database, owner, _) = owner_policy();
    let root = Fixture::new();
    let ctx = context(&root, &owner);
    let (requests, mut pending) = tokio::sync::mpsc::unbounded_channel();
    let consent = ConsentManager::new(ConsentManagerOptions {
        on_request: Some(Arc::new(move |request| {
            requests.send(request.snapshot()).unwrap();
            Ok(())
        })),
        ..Default::default()
    });
    let executor = mount(&database, &ctx, consent.clone());
    let input = json!({"steps":[
        {"tool":"file.read","input":{"path":"seed.md"}},
        {"tool":"file.write","input":{"path":"new.md","content":"reviewed"}},
        {"tool":"file.read","input":{"path":"new.md"}}
    ]});
    let approve = async {
        let request = tokio::time::timeout(Duration::from_secs(5), pending.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(request.tool_name, "file.write");
        set_disabled(&database, &owner, &["file.write"]).await;
        assert!(consent.approve(&request.id, None, None).unwrap());
    };
    let (result, ()) = tokio::join!(
        executor.execute("file.batch", &input, &ctx, Default::default()),
        approve
    );
    let result = result.unwrap();
    assert!(!result.ok);
    let data = result.data.unwrap();
    let steps = data["results"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["result"]["ok"], true);
    assert_eq!(
        steps[1]["result"]["message"],
        "Tool is disabled in user settings"
    );
    assert!(!root.project.join("new.md").exists());
    assert_eq!(consent.pending_count(), 0);
}

#[tokio::test]
async fn account_tool_restrictions_recheck_project_authority_after_the_policy_read() {
    use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
    use std::sync::atomic::{AtomicBool, Ordering};

    const REVOKED: &str = "Project execution authority is no longer available";

    let (database, owner, _) = owner_policy();
    let root = Fixture::new();
    let mut ctx = context(&root, &owner);
    ctx.runtime_mode = RuntimeMode::FullAccess;
    let mut executor = mount(&database, &ctx, ConsentManager::default());
    let authority_checked = Arc::new(AtomicBool::new(false));
    let authority_revoked = Arc::new(AtomicBool::new(false));
    Arc::get_mut(&mut executor)
        .unwrap()
        .set_effect_authority(Arc::new({
            let checked = authority_checked.clone();
            let revoked = authority_revoked.clone();
            move |_| {
                let result = if revoked.load(Ordering::SeqCst) {
                    Err(REVOKED.to_owned())
                } else {
                    checked.store(true, Ordering::SeqCst);
                    Ok(())
                };
                Box::pin(std::future::ready(result))
            }
        }));

    let permitted = executor
        .execute(
            "file.write",
            &json!({"path":"permitted.md","content":"permitted"}),
            &ctx,
            Default::default(),
        )
        .await
        .unwrap();
    assert!(permitted.ok, "{}", permitted.message);
    assert_eq!(
        std::fs::read_to_string(root.project.join("permitted.md")).unwrap(),
        "permitted"
    );

    authority_checked.store(false, Ordering::SeqCst);
    let revoked = authority_revoked.clone();
    database
        .run_mut(move |db| {
            // Revoke during the policy query that follows project authorization.
            db.authorizer(Some(move |ctx: AuthContext<'_>| {
                if matches!(
                    ctx.action,
                    AuthAction::Read {
                        table_name: "user_settings",
                        column_name: "disabled_tools",
                    }
                ) && authority_checked.load(Ordering::SeqCst)
                {
                    revoked.store(true, Ordering::SeqCst);
                }
                Authorization::Allow
            }))?;
            Ok(())
        })
        .await
        .unwrap();

    let denied = executor
        .execute(
            "file.write",
            &json!({"path":"denied.md","content":"denied"}),
            &ctx,
            Default::default(),
        )
        .await
        .unwrap();
    assert!(authority_revoked.load(Ordering::SeqCst));
    assert!(!denied.ok);
    assert_eq!(denied.message, REVOKED);
    assert!(!root.project.join("denied.md").exists());
}

#[tokio::test]
async fn account_tool_restrictions_follow_the_owner_and_apply_to_held_and_scheduled_calls() {
    let (database, owner, other) = owner_policy();
    let root = Fixture::new();
    let mut ctx = context(&root, &owner);
    let file = json!({"path":"seed.md"});
    let executor = mount(&database, &ctx, ConsentManager::default());
    ctx.runtime_mode = RuntimeMode::FullAccess;
    let enabled = executor
        .execute("read", &file, &ctx, Default::default())
        .await
        .unwrap();
    assert!(enabled.ok, "{}", enabled.message);

    set_disabled(&database, &owner, &["file.read"]).await;
    set_disabled(&database, &other, &[]).await;
    for (name, origin) in [
        ("read", ExecutionOrigin::Agent),
        ("file.read", ExecutionOrigin::Scheduler),
    ] {
        ctx.origin = origin;
        let result = executor
            .execute(
                name,
                &file,
                &ctx,
                ExecuteOptions {
                    scheduler_approved: true,
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert!(!result.ok);
        assert_eq!(result.message, "Tool is disabled in user settings");
    }
    let enabled = executor
        .execute(
            "file.stat",
            &file,
            &ctx,
            ExecuteOptions {
                scheduler_approved: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(enabled.ok, "{}", enabled.message);

    ctx.origin = ExecutionOrigin::Mcp;
    ctx.session_id = "provider-turn".into();
    let provider_executor = mount(&database, &ctx, ConsentManager::default());
    let persisted = provider_executor
        .execute("file.read", &file, &ctx, Default::default())
        .await
        .unwrap();
    assert_eq!(persisted.message, "Tool is disabled in user settings");

    set_disabled(&database, &owner, &[]).await;
    ctx.origin = ExecutionOrigin::Agent;
    ctx.session_id = "next-session".into();
    let next = mount(&database, &ctx, ConsentManager::default());
    let restored = next
        .execute("file.read", &file, &ctx, Default::default())
        .await
        .unwrap();
    assert!(restored.ok, "{}", restored.message);
}

#[tokio::test]
async fn account_tool_restrictions_refuse_dispatch_when_settings_cannot_be_read() {
    let database = DatabaseWorker::new(
        rusqlite::Connection::open_in_memory().unwrap(),
        NonZeroU16::MIN,
    )
    .unwrap();
    let root = Fixture::new();
    let ctx = context(&root, "owner");
    let executor = mount(&database, &ctx, ConsentManager::default());
    let result = executor
        .execute(
            "file.stat",
            &json!({"path":"seed.md"}),
            &ctx,
            Default::default(),
        )
        .await
        .unwrap();
    assert!(!result.ok);
    assert_eq!(result.message, "Could not verify account tool settings");
    assert!(result.data.is_none());
}

#[tokio::test]
async fn account_tool_restrictions_preserve_invalid_policy_until_explicit_repair() {
    use rusqlite::types::Value as StoredValue;

    let (database, owner, _) = owner_policy();
    let root = Fixture::new();
    let ctx = context(&root, &owner);
    let executor = mount(&database, &ctx, ConsentManager::default());
    let file = json!({"path":"seed.md"});
    let dispatch = || executor.execute("file.stat", &file, &ctx, Default::default());

    let legacy = dispatch().await.unwrap();
    assert!(legacy.ok, "{}", legacy.message);

    for invalid in [
        StoredValue::Text("{broken".into()),
        StoredValue::Text("null".into()),
        StoredValue::Text(r#"["file.write",false]"#.into()),
        StoredValue::Blob(vec![0xff]),
    ] {
        let user = owner.clone();
        let stored = invalid.clone();
        database
            .run(move |db| {
                db.execute(
                    "UPDATE user_settings SET disabled_tools=?1 WHERE user_id=?2",
                    rusqlite::params![stored, user],
                )?;
                Ok(())
            })
            .await
            .unwrap();

        let denied = dispatch().await.unwrap();
        assert!(!denied.ok);
        assert_eq!(denied.message, "Could not verify account tool settings");
        assert!(denied.data.is_none());

        let user = owner.clone();
        let still_stored: StoredValue = database
            .run(move |db| {
                let settings = UserService::new(db).update_settings(
                    &user,
                    UserSettingsPatch {
                        theme: Some("dark".into()),
                        ..Default::default()
                    },
                )?;
                assert_eq!(settings.theme, "dark");
                Ok(db.query_row(
                    "SELECT disabled_tools FROM user_settings WHERE user_id=?",
                    [&user],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(still_stored, invalid);
        assert_eq!(
            dispatch().await.unwrap().message,
            "Could not verify account tool settings"
        );
    }

    set_disabled(&database, &owner, &[]).await;
    let repaired = dispatch().await.unwrap();
    assert!(repaired.ok, "{}", repaired.message);
}

#[cfg(target_os = "linux")]
mod project_source_restrictions {
    use super::*;
    use crate::security::project_source_restrictions::{
        RESTRICTED, UNVERIFIED, insert_fixture_source,
    };
    use std::path::Path;

    async fn save_fixture_rule(database: &DatabaseWorker, owner: &str, path: &Path) {
        let path = path.to_owned();
        let owner = owner.to_owned();
        database
            .run(move |db| Ok(insert_fixture_source(db, &owner, "fixture-project", &path)?))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn named_source_restrictions_stop_edits_that_read_checkpoints() {
        let (database, owner, _) = owner_policy();
        let root = Fixture::new();
        let untouched = root.project.join("untouched.md");
        let checkpointed = root.project.join("seed.md");
        let neighbor = root.project.join("neighbor.md");
        std::fs::write(&untouched, "private fixture").unwrap();
        std::fs::write(&neighbor, "allowed fixture").unwrap();
        let mut ctx = context(&root, &owner);
        let (requests, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                requests.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let (_, executor) = project_tools_with_terminals(
            &ctx.user_id,
            &ctx.session_id,
            consent.clone(),
            ProjectToolOptions {
                account_tool_db: Some(database.clone()),
                file_backups: Some(crate::routes::project::Backups::default()),
                ..Default::default()
            },
        )
        .unwrap();
        ctx.runtime_mode = RuntimeMode::FullAccess;
        let first = executor
            .execute(
                "file.write",
                &json!({"path":"seed.md","content":"first checkpoint"}),
                &ctx,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(first.ok, "{}", first.message);

        ctx.runtime_mode = RuntimeMode::Guarded;
        let input = json!({"steps":[
            {"tool":"file.patch","input":{"path":"untouched.md","search":"fixture","replace":"changed"}}
        ]});
        let approve = async {
            let request = tokio::time::timeout(Duration::from_secs(5), pending.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(request.tool_name, "file.patch");
            save_fixture_rule(&database, &owner, &untouched).await;
            save_fixture_rule(&database, &owner, &checkpointed).await;
            assert!(consent.approve(&request.id, None, None).unwrap());
        };
        let (result, ()) = tokio::join!(
            executor.execute("file.batch", &input, &ctx, Default::default()),
            approve
        );
        let result = result.unwrap();
        assert!(!result.ok, "{}", result.message);
        let data = result.data.unwrap();
        let steps = data["results"].as_array().unwrap();
        assert_eq!(steps.len(), 1);
        let denial = steps[0]["result"]["message"].as_str().unwrap();
        assert!(denial.contains(RESTRICTED), "{denial}");
        assert_eq!(consent.pending_count(), 0);

        ctx.runtime_mode = RuntimeMode::FullAccess;
        for (path, original) in [
            ("untouched.md", "private fixture"),
            ("seed.md", "first checkpoint"),
        ] {
            let denied = executor
                .execute(
                    "file.write",
                    &json!({"path":path,"content":"replacement"}),
                    &ctx,
                    Default::default(),
                )
                .await
                .unwrap();
            assert!(
                !denied.ok && denied.message.contains(RESTRICTED),
                "{denied:?}"
            );
            assert_eq!(
                std::fs::read_to_string(root.project.join(path)).unwrap(),
                original
            );
        }

        let allowed = executor
            .execute(
                "file.patch",
                &json!({"path":"neighbor.md","search":"fixture","replace":"patch"}),
                &ctx,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(allowed.ok, "{}", allowed.message);
        assert_eq!(std::fs::read_to_string(&neighbor).unwrap(), "allowed patch");
        let second = executor
            .execute(
                "file.write",
                &json!({"path":"neighbor.md","content":"allowed update"}),
                &ctx,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(second.ok, "{}", second.message);
        assert_eq!(
            std::fs::read_to_string(&neighbor).unwrap(),
            "allowed update"
        );
    }

    #[tokio::test]
    async fn named_source_restrictions_follow_the_owner_and_opened_source() {
        let (database, owner, other) = owner_policy();
        let root = Fixture::new();
        let seed = root.project.join("seed.md");
        std::fs::write(root.project.join("neighbor.md"), "allowed neighbor\n").unwrap();
        save_fixture_rule(&database, &owner, &seed).await;
        set_disabled(&database, &owner, &[]).await;

        let mut ctx = context(&root, &owner);
        ctx.runtime_mode = RuntimeMode::FullAccess;
        let executor = mount(&database, &ctx, ConsentManager::default());
        for (tool, path) in [
            ("file.read", "./seed.md"),
            ("file.stat", "seed.md"),
            ("read", seed.to_str().unwrap()),
        ] {
            let result = executor
                .execute(tool, &json!({"path":path}), &ctx, Default::default())
                .await
                .unwrap();
            assert!(!result.ok, "{tool}: {}", result.message);
            assert!(result.message.contains(RESTRICTED), "{}", result.message);
            assert_eq!(
                result.data,
                Some(json!({"pageLinks": [{"pageId": "chat", "title": "Chat", "href": "/"}]})),
                "{tool} must return only the standard navigation link for a denied read"
            );
        }

        // The restricted source keeps its identity when the entry is renamed.
        std::fs::rename(&seed, root.project.join("renamed.md")).unwrap();
        let attempted = executor
            .execute(
                "read",
                &json!({"path":"renamed.md"}),
                &ctx,
                Default::default(),
            )
            .await
            .unwrap();
        assert!(!attempted.ok && attempted.message.contains(RESTRICTED));
        let listed = executor
            .execute("file.list", &json!({"path":"."}), &ctx, Default::default())
            .await
            .unwrap();
        assert!(listed.ok, "{}", listed.message);
        let entries = listed.data.unwrap().to_string();
        assert!(!entries.contains("renamed.md"));
        assert!(entries.contains("neighbor.md"));

        for (caller, path) in [(&owner, "neighbor.md"), (&other, "renamed.md")] {
            let ctx = context(&root, caller);
            let fresh_executor = mount(&database, &ctx, ConsentManager::default());
            let result = fresh_executor
                .execute("file.read", &json!({"path":path}), &ctx, Default::default())
                .await
                .unwrap();
            assert!(result.ok, "{}", result.message);
        }
    }

    #[tokio::test]
    async fn named_source_restrictions_filter_mounted_search() {
        let (database, owner, _) = owner_policy();
        let root = Fixture::new();
        let directory = root.project.join("private");
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("needle-secret.md"), "needle hidden text").unwrap();
        std::fs::hard_link(
            directory.join("needle-secret.md"),
            root.project.join("needle-elsewhere.md"),
        )
        .unwrap();
        let allowed = root.project.join("needle-public.md");
        std::fs::write(&allowed, "needle public text").unwrap();

        let ctx = context(&root, &owner);
        let executor = mount(&database, &ctx, ConsentManager::default());
        let search = |input| {
            let ctx = &ctx;
            let executor = &executor;
            async move {
                executor
                    .execute("search", &input, ctx, Default::default())
                    .await
                    .unwrap()
            }
        };
        let before = search(json!({"pattern": "needle", "mode": "files"})).await;
        assert!(before.ok, "{}", before.message);
        assert!(
            before
                .data
                .unwrap()
                .to_string()
                .contains("needle-secret.md")
        );
        save_fixture_rule(&database, &owner, &directory).await;

        let files = search(json!({"pattern": "needle", "mode": "files"})).await;
        assert!(files.ok, "{}", files.message);
        assert_eq!(files.data.unwrap()["files"], json!([allowed]));

        let content = search(json!({"pattern": "needle", "mode": "content"})).await;
        assert!(content.ok, "{}", content.message);
        assert_eq!(
            content.data.unwrap()["matches"],
            json!([{"file": allowed, "line": 1, "content": "needle public text"}])
        );

        let denied = search(json!({"pattern": "needle", "path": "private/needle-secret.md"})).await;
        assert!(!denied.ok, "{}", denied.message);
    }

    #[tokio::test]
    async fn named_source_restrictions_check_a_queued_batch_and_scheduled_read() {
        let (database, owner, _) = owner_policy();
        let root = Fixture::new();
        let mut ctx = context(&root, &owner);
        let folder = root.project.join("private");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("hidden.md"), "private fixture\n").unwrap();
        let (requests, mut pending) = tokio::sync::mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                requests.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let executor = mount(&database, &ctx, consent.clone());
        let input = json!({"steps":[
            {"tool":"file.write","input":{"path":"allowed.md","content":"reviewed"}},
            {"tool":"file.read","input":{"path":"private/hidden.md"}},
            {"tool":"file.read","input":{"path":"allowed.md"}}
        ]});
        let approve = async {
            let request = tokio::time::timeout(Duration::from_secs(5), pending.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(request.tool_name, "file.write");
            save_fixture_rule(&database, &owner, &folder).await;
            assert!(consent.approve(&request.id, None, None).unwrap());
        };
        let (result, ()) = tokio::join!(
            executor.execute("file.batch", &input, &ctx, Default::default()),
            approve,
        );
        let result = result.unwrap();
        assert!(!result.ok, "{}", result.message);
        let data = result.data.unwrap();
        let steps = data["results"].as_array().unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["result"]["ok"], true);
        let denial = steps[1]["result"]["message"].as_str().unwrap();
        assert!(denial.contains(RESTRICTED), "{denial}");

        ctx.origin = ExecutionOrigin::Scheduler;
        let scheduled = ExecuteOptions {
            scheduler_approved: true,
            ..Default::default()
        };
        for (path, allowed) in [("private/hidden.md", false), ("allowed.md", true)] {
            let reply = executor
                .execute("file.read", &json!({"path":path}), &ctx, scheduled)
                .await
                .unwrap();
            assert_eq!(reply.ok, allowed, "{}", reply.message);
        }

        // A new project view rooted inside the restricted directory still
        // reaches the same source. The tool arguments cannot grant access.
        let mut child = ctx.clone();
        child.project_root = folder.clone();
        child.session_id = "child-project".into();
        let child_executor = mount(&database, &child, ConsentManager::default());
        let result = child_executor
            .execute("file.read", &json!({"path":"hidden.md"}), &child, scheduled)
            .await
            .unwrap();
        assert!(!result.ok && result.message.contains(RESTRICTED));

        std::fs::rename(&folder, root.project.join("moved")).unwrap();
        let unresolved = executor
            .execute(
                "file.read",
                &json!({"path":"moved/hidden.md"}),
                &ctx,
                scheduled,
            )
            .await
            .unwrap();
        assert!(!unresolved.ok && unresolved.message.contains(UNVERIFIED));
    }

    #[tokio::test]
    async fn named_source_restrictions_gate_queued_one_shot_terminals() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::atomic::{AtomicBool, Ordering};

        let (database, owner, other) = owner_policy();
        let root = Fixture::new();
        let mut ctx = context(&root, &owner);
        ctx.origin = ExecutionOrigin::Scheduler;
        let mut executor = mount(&database, &ctx, ConsentManager::default());
        let policy_read = Arc::new(AtomicBool::new(false));
        let rule_saved = Arc::new(AtomicBool::new(false));

        // Save the rule while the registry rechecks authority after loading
        // an empty rule set. The process dispatch must read the live rule.
        Arc::get_mut(&mut executor)
            .unwrap()
            .set_effect_authority(Arc::new({
                let database = database.clone();
                let source = root.project.join("seed.md");
                let owner = owner.clone();
                let policy_read = policy_read.clone();
                let rule_saved = rule_saved.clone();
                move |_| {
                    let database = database.clone();
                    let source = source.clone();
                    let owner = owner.clone();
                    let save = policy_read.load(Ordering::SeqCst)
                        && !rule_saved.swap(true, Ordering::SeqCst);
                    Box::pin(async move {
                        if save {
                            save_fixture_rule(&database, &owner, &source).await;
                        }
                        Ok(())
                    })
                }
            }));
        database
            .run_mut(move |db| {
                db.authorizer(Some(move |ctx: AuthContext<'_>| {
                    if matches!(
                        ctx.action,
                        AuthAction::Read {
                            table_name: "project_source_restrictions",
                            ..
                        }
                    ) {
                        policy_read.store(true, Ordering::SeqCst);
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .await
            .unwrap();

        let approved = ExecuteOptions {
            scheduler_approved: true,
            ..Default::default()
        };
        let command = json!({"command": "touch terminal-marker"});
        for (input, expected_data) in [
            (
                command.clone(),
                Some(json!({"pageLinks": [{"pageId": "chat", "title": "Chat", "href": "/"}]})),
            ),
            (
                json!({"command": "touch terminal-marker", "sandbox": true}),
                None,
            ),
        ] {
            let denied = executor
                .execute("terminal.run", &input, &ctx, approved)
                .await
                .unwrap();
            assert!(!denied.ok, "{denied:?}");
            assert_eq!(denied.message, RESTRICTED);
            assert_eq!(denied.data, expected_data, "{input}");
            assert!(!root.project.join("terminal-marker").exists());
        }
        assert!(rule_saved.load(Ordering::SeqCst));

        let mut independent = context(&root, &other);
        independent.origin = ExecutionOrigin::Scheduler;
        let allowed = mount(&database, &independent, ConsentManager::default())
            .execute("terminal.run", &command, &independent, approved)
            .await
            .unwrap();
        assert!(allowed.ok, "{allowed:?}");
        assert!(root.project.join("terminal-marker").is_file());
    }

    #[tokio::test]
    async fn named_source_restrictions_recheck_authority_after_loading_rules() {
        use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
        use std::sync::atomic::{AtomicBool, Ordering};

        let (database, owner, _) = owner_policy();
        let root = Fixture::new();
        let ctx = context(&root, &owner);
        let mut executor = mount(&database, &ctx, ConsentManager::default());
        let revoked = Arc::new(AtomicBool::new(false));
        Arc::get_mut(&mut executor)
            .unwrap()
            .set_effect_authority(Arc::new({
                let revoked = revoked.clone();
                move |_| {
                    let result = if revoked.load(Ordering::SeqCst) {
                        Err("Project access revoked".to_owned())
                    } else {
                        Ok(())
                    };
                    Box::pin(std::future::ready(result))
                }
            }));
        let input = json!({"path":"seed.md"});
        let read = || executor.execute("file.read", &input, &ctx, Default::default());
        assert!(read().await.unwrap().ok);
        database
            .run_mut(move |db| {
                db.authorizer(Some(move |ctx: AuthContext<'_>| {
                    if matches!(
                        ctx.action,
                        AuthAction::Read {
                            table_name: "project_source_restrictions",
                            ..
                        }
                    ) {
                        revoked.store(true, Ordering::SeqCst);
                    }
                    Authorization::Allow
                }))?;
                Ok(())
            })
            .await
            .unwrap();
        let denied = read().await.unwrap();
        assert!(!denied.ok);
        assert_eq!(denied.message, "Project access revoked");
        assert!(denied.data.is_none());
    }
}
