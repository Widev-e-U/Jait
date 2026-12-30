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
