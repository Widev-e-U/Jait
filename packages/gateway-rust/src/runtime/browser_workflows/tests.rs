use super::*;
use crate::security::{
    consent_executor::RuntimeMode,
    consent_manager::{ConsentManager, ConsentManagerOptions},
};
use rusqlite::Connection;
use std::num::NonZeroU16;

pub(super) fn fixture() -> (Connection, ToolExecutionContext, Value) {
    let db = Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let ctx = ToolExecutionContext {
        user_id: "owner".into(),
        session_id: "chat".into(),
        action_id: "workflow".into(),
        project_root: "/repo".into(),
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::Guarded,
        cancellation: ProcessCancellation::default(),
        on_output: None,
        on_nested_event: None,
    };
    let definition=definition::parse(json!({"formatVersion":1,"name":"Smoke","inputs":[{"name":"title","description":"Title"}],"steps":[
        {"action":"open","url":"https://example.test/","label":"Start"},
        {"action":"checkpoint","message":"Review {{title}}","label":"Review {{title}}"},
        {"action":"snapshot","label":"Finish"}]})).unwrap();
    (db, ctx, definition)
}

#[tokio::test]
async fn advisory_model_is_bound_only_on_the_selected_turn_clone() {
    use crate::services::{jait_llm::ResolvedJaitLlmConfig, jait_models::JaitBackend};
    let (db, ctx, _) = fixture();
    let workflows = Workflows::new(DatabaseWorker::new(db, NonZeroU16::MIN).unwrap());
    let mut native = workflows.clone();
    let selected = ResolvedJaitLlmConfig {
        backend: JaitBackend::OpenAi,
        openai_base_url: "https://example.test/v1".into(),
        openai_api_key: String::new(),
        openai_model: "selected-for-this-turn".into(),
        context_window: 8192.,
        num_ctx: None,
    };
    native.bind_jait_turn_model(&ctx.user_id, &ctx.session_id, selected);
    assert!(workflows.model_for(&ctx).is_none());
    assert_eq!(
        native.model_for(&ctx).unwrap().openai_model,
        "selected-for-this-turn"
    );
    let mut other = ctx.clone();
    other.user_id = "other".into();
    assert!(native.model_for(&other).is_none());
    other = ctx.clone();
    other.session_id = "other".into();
    assert!(native.model_for(&other).is_none());
    workflows.db.shutdown().await.unwrap();
}

#[test]
fn revision_and_owner_are_compared_at_both_publication_points() {
    let (db, ctx, def) = fixture();
    let scope = owner(&ctx).unwrap();
    let original = scope.save(&db, None, None, &def).unwrap().unwrap();
    assert_eq!(original.revision, 1);
    let id = Some(original.id.as_str());
    let mut other = scope.clone();
    other.user = "other".into();
    let mut elsewhere = scope.clone();
    elsewhere.root = "/other".into();
    let initial = Run::new(&original, &ctx.session_id);
    for wrong in [&other, &elsewhere] {
        assert!(wrong.workflows(&db, id).unwrap().is_empty());
        assert!(wrong.save(&db, id, Some(1), &def).unwrap().is_none());
        assert!(!wrong.start(&db, &initial).unwrap());
    }
    let edited = scope.save(&db, id, Some(1), &def).unwrap().unwrap();
    assert_eq!(edited.revision, 2);
    assert!(!scope.start(&db, &initial).unwrap());
    assert!(scope.save(&db, id, Some(1), &def).unwrap().is_none());
    let run = Run::new(&edited, &ctx.session_id);
    assert!(scope.start(&db, &run).unwrap());
    for wrong in [&other, &elsewhere] {
        assert!(wrong.runs(&db, Some(&run.id)).unwrap().is_empty());
        assert!(!wrong.persist(&db, &run).unwrap());
    }
}

#[test]
fn restart_interrupts_only_inflight_steps_and_preserves_template_and_cursor() {
    let (mut db, ctx, def) = fixture();
    let scope = owner(&ctx).unwrap();
    let workflow = scope.save(&db, None, None, &def).unwrap().unwrap();
    let mut run = Run::new(&workflow, &ctx.session_id);
    assert!(scope.start(&db, &run).unwrap());
    let resolved =
        definition::resolve(&workflow.definition, &json!({"title":"do not persist"})).unwrap();
    assert_eq!(resolved[1]["label"], "Review do not persist");
    run.steps[0]["status"] = json!("succeeded");
    run.next_step = 1;
    run.status = "waiting_for_user".into();
    run.steps[1]["status"] = json!(run.status);
    assert!(scope.persist(&db, &run).unwrap());
    let mut finished = Run::new(&workflow, &ctx.session_id);
    assert!(scope.start(&db, &finished).unwrap());
    finished.status = "cancelled".into();
    assert!(scope.persist(&db, &finished).unwrap());

    let mut edited_definition = def.clone();
    edited_definition["steps"][1]["label"] = json!("Review the new revision");
    let edited = scope
        .save(
            &db,
            Some(&workflow.id),
            Some(workflow.revision),
            &edited_definition,
        )
        .unwrap()
        .unwrap();
    assert_eq!(edited.revision, workflow.revision + 1);

    recover(&mut db, "restart").unwrap();
    recover(&mut db, "again").unwrap();
    assert!(!scope.persist(&db, &run).unwrap());
    let restored = scope.runs(&db, Some(&run.id)).unwrap().pop().unwrap();
    assert_eq!(restored.updated_at, "restart");
    assert_eq!(restored.status, "interrupted");
    assert_eq!(restored.next_step, 1);
    assert_eq!(restored.steps[0]["status"], "succeeded");
    assert_eq!(restored.steps[1]["status"], "interrupted");
    assert_eq!(restored.steps[2]["status"], "pending");
    assert_eq!(restored.steps[1]["label"], "Review {{title}}");
    let restored = json!(restored);
    assert_eq!(restored["revision"], workflow.revision);
    assert!(!restored.to_string().contains("do not persist"));
    let stored_definition: String = db
        .query_row(
            "SELECT definition FROM browser_workflow_runs WHERE id=?1",
            [&run.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&stored_definition).unwrap(),
        workflow.definition
    );
    assert_eq!(
        scope.runs(&db, Some(&finished.id)).unwrap()[0].status,
        "cancelled"
    );
}

#[tokio::test]
async fn only_the_owner_in_the_same_project_can_cancel_a_live_run() {
    let (db, ctx, def) = fixture();
    let scope = owner(&ctx).unwrap();
    let workflow = scope.save(&db, None, None, &def).unwrap().unwrap();
    let run = Run::new(&workflow, &ctx.session_id);
    assert!(scope.start(&db, &run).unwrap());
    let tools = Workflows::new(DatabaseWorker::new(db, NonZeroU16::MIN).unwrap());
    let lease = tools.acquire(&run.id, &ctx.session_id).unwrap();
    assert!(tools.acquire("second", &ctx.session_id).is_err());
    let arg = json!({"runId":run.id});
    for (user, root) in [("other", "/repo"), ("owner", "/elsewhere")] {
        let mut wrong = ctx.clone();
        wrong.user_id = user.into();
        wrong.project_root = root.into();
        assert_eq!(
            tools.execute("browser.workflow.cancel", &arg, &wrong).await["ok"],
            false
        );
        assert!(!lease.cancel.is_cancelled());
    }
    assert_eq!(
        tools.execute("browser.workflow.cancel", &arg, &ctx).await["ok"],
        true
    );
    assert!(lease.cancel.is_cancelled());
    drop(lease);
    assert!(tools.acquire("next", &ctx.session_id).is_ok());
    tools.db.shutdown().await.unwrap();
}

// Even with approve-all enabled, a workflow cannot inherit approval to navigate.
fn workflow_consent(session_id: String) -> (ConsentManager, impl std::future::Future<Output = ()>) {
    let (send, mut pending) = tokio::sync::mpsc::unbounded_channel();
    let consent = ConsentManager::new(ConsentManagerOptions {
        default_timeout_ms: 5_000.0,
        on_request: Some(Arc::new(move |request| {
            send.send(request.snapshot()).unwrap();
            Ok(())
        })),
        ..Default::default()
    });
    consent.enable_approve_all_for_session(&session_id).unwrap();
    (consent.clone(), async move {
        let request = tokio::time::timeout(Duration::from_secs(3), pending.recv())
            .await
            .expect("navigation must ask for approval")
            .unwrap();
        assert_eq!(request.session_id, session_id);
        assert_eq!(request.tool_name, "browser.open");
        assert_eq!(request.preview["url"], "https://example.test/");
        assert_eq!(request.individual_approval, Some(true));
        assert_ne!(request.can_approve_forever, Some(true));
        assert!(consent.batch_candidates(&session_id).is_empty());
        assert!(consent.approve(&request.id, None, None).unwrap());
    })
}

#[tokio::test]
async fn scheduled_job_approval_stops_at_the_workflow_boundary() {
    use crate::{
        runtime::{browser_tools::BrowserTools, chat_tools::default_project_permissions},
        security::{
            consent_executor::{ConsentExecutorOptions, ExecuteOptions},
            trust_worker::TrustWorker,
        },
        services::browser_profiles::BrowserProfiles,
    };
    let (db, mut ctx, _) = fixture();
    let scope = owner(&ctx).unwrap();
    let definition = definition::parse(json!({"formatVersion":1,"name":"Read the page","steps":[
        {"action":"open","url":"https://example.test/","label":"Open"},
        {"action":"snapshot","label":"Read"}]}))
    .unwrap();
    let saved = scope.save(&db, None, None, &definition).unwrap().unwrap();
    let input = json!({"id":saved.id,"expectedRevision":saved.revision});
    let db = DatabaseWorker::new(db, NonZeroU16::MIN).unwrap();
    let browsers = BrowserTools::new(BrowserProfiles::new(&ctx.project_root), db.clone());
    let (consent, approve_navigation) = workflow_consent(ctx.session_id.clone());
    let effects = Arc::new(Mutex::new(Vec::new()));
    let observed = effects.clone();
    let executor = ConsentAwareExecutor::new(
        ConsentExecutorOptions {
            user_id: ctx.user_id.clone(),
            session_id: ctx.session_id.clone(),
            permissions: default_project_permissions()
                .into_iter()
                .map(|p| (p.tool_name.clone(), p))
                .collect(),
            session_approvals: Default::default(),
            profile_name: None,
            max_concurrent: NonZeroU16::MIN,
        },
        consent,
        Arc::new(TrustWorker::from_worker(db.clone())),
        Arc::new(move |name, _, _, _| {
            observed.lock().unwrap().push(name.to_owned());
            Box::pin(async { Ok(ToolResult::message(true, "Fixture page")) })
        }),
    )
    .with_browser_operation(Some(browsers.operation()));
    ctx.origin = ExecutionOrigin::Scheduler;
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    ctx.on_nested_event = Some(Arc::new(move |event| sink.lock().unwrap().push(event)));
    let tool = "browser.workflow.run";
    let unreviewed = executor
        .execute(tool, &input, &ctx, Default::default())
        .await
        .unwrap();
    assert_eq!(unreviewed, ToolResult::schedule_review_required());
    let history = Workflows::new(db.clone());
    let list = history
        .execute("browser.workflow.runs", &json!({}), &ctx)
        .await;
    assert_eq!(list["data"], json!([]));
    let reviewed = ExecuteOptions {
        scheduler_approved: true,
        ..Default::default()
    };
    let result = executor
        .execute(tool, &input, &ctx, reviewed)
        .await
        .unwrap();
    assert!(!result.ok);
    assert!(effects.lock().unwrap().is_empty());
    let run = result.data.unwrap();
    let stored = history
        .execute("browser.workflow.runs", &json!({"runId":run["id"]}), &ctx)
        .await;
    let stored = &stored["data"];
    assert_eq!(stored["status"], "failed");
    assert_eq!(stored["sessionId"], ctx.session_id.as_str());
    assert_eq!(stored["workflowId"], saved.id.as_str());
    assert_eq!(stored["revision"], saved.revision);
    assert_eq!(stored["nextStep"], 0);
    assert_eq!(
        stored["steps"],
        json!([{"label":"Open","status":"failed"},{"label":"Read","status":"pending"}])
    );
    {
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], "tool_start");
        assert_eq!(events[0]["tool"], "browser.open");
        assert_eq!(events[1]["type"], "tool_result");
        assert_eq!(events[1]["call_id"], events[0]["call_id"]);
        assert_eq!(events[1]["ok"], false);
        // Approving the job again cannot authorize an interactive URL step.
        assert_eq!(
            events[1]["message"],
            "This action requires interactive approval and cannot run as a scheduled job."
        );
        assert!(events[1].get("data").is_none());
    }
    ctx.origin = ExecutionOrigin::Agent;
    let (interactive, ()) = tokio::join!(
        executor.execute(tool, &input, &ctx, Default::default()),
        approve_navigation,
    );
    let interactive = interactive.unwrap();
    assert!(interactive.ok, "{}", interactive.message);
    assert_eq!(
        *effects.lock().unwrap(),
        ["browser.open", "browser.snapshot"]
    );
    db.shutdown().await.unwrap();
}

#[test]
fn published_schema_accepts_numeric_version_and_preserves_template_fields() {
    use crate::tools::validate::{ToolInput, validate_tool_input};
    let (_, _, def) = fixture();
    let value = json!({"definition":def});
    let mut input = ToolInput::new(&value);
    let save = definitions()
        .into_iter()
        .find(|def| def["name"] == "browser.workflow.save")
        .unwrap();
    let check = validate_tool_input(&save["parameters"], &mut input).unwrap();
    assert!(check.valid, "{:?}", check.errors);
    assert_eq!(input.value(), value);
    let mut future = value["definition"].clone();
    future["formatVersion"] = json!(2);
    assert!(definition::parse(future).is_err());
}

#[test]
fn browser_steps_preserve_background_and_restricted_origins() {
    use ExecutionOrigin::*;
    let (_, mut parent, _) = fixture();
    for (origin, expected) in [
        (Scheduler, Scheduler),
        (Workflow, Workflow),
        (McpAccount, McpAccount),
        (PairedUpload, PairedUpload),
        (AcpTerminal, AcpTerminal),
        (Agent, InteractiveBrowser),
        (Mcp, InteractiveBrowser),
        (User, InteractiveBrowser),
        (InteractiveBrowser, InteractiveBrowser),
    ] {
        parent.origin = origin;
        let child = step_context(&parent, ProcessCancellation::default());
        assert_eq!(child.origin, expected);
        assert_eq!(child.session_id, parent.session_id);
        assert_eq!(child.user_id, parent.user_id);
        assert_eq!(child.project_root, parent.project_root);
    }
}

#[tokio::test]
async fn nested_error_preserves_progress_and_hides_typed_input() {
    use crate::{
        runtime::chat_tools::default_project_permissions,
        security::{consent_executor::ConsentExecutorOptions, trust_worker::TrustWorker},
    };
    const TYPED: &str = "fixture-resolved-value";
    const ERROR: &str = "fixture-private-driver-error";
    let (db, mut ctx, _) = fixture();
    let scope = owner(&ctx).unwrap();
    let definition = definition::parse(json!({
        "formatVersion":1,"name":"Input failure","inputs":[{"name":"value","description":"Sample"}],
        "steps":[
            {"action":"open","url":"https://example.test/","label":"Open"},
            {"action":"type","selector":"#field","text":"{{value}}","label":"Enter {{value}}"},
            {"action":"snapshot","label":"Read"}
        ]
    }))
    .unwrap();
    let saved = scope.save(&db, None, None, &definition).unwrap().unwrap();
    let db = DatabaseWorker::new(db, NonZeroU16::MIN).unwrap();
    let workflows = Workflows::new(db.clone());
    let (consent, approve_navigation) = workflow_consent(ctx.session_id.clone());
    let effects = Arc::new(Mutex::new(Vec::new()));
    let observed = effects.clone();
    let executor = ConsentAwareExecutor::new(
        ConsentExecutorOptions {
            user_id: ctx.user_id.clone(),
            session_id: ctx.session_id.clone(),
            permissions: default_project_permissions()
                .into_iter()
                .map(|p| (p.tool_name.clone(), p))
                .collect(),
            session_approvals: Default::default(),
            profile_name: None,
            max_concurrent: NonZeroU16::MIN,
        },
        consent,
        Arc::new(TrustWorker::from_worker(db.clone())),
        Arc::new(move |name, args, _, _| {
            observed.lock().unwrap().push(name.to_owned());
            Box::pin(async move {
                match name {
                    "browser.open" => Ok(ToolResult::message(true, "Opened")),
                    "browser.type" => {
                        assert_eq!(args["text"], TYPED);
                        Err(ERROR.to_owned())
                    }
                    _ => panic!("Unexpected workflow action {name}"),
                }
            })
        }),
    );
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    ctx.on_nested_event = Some(Arc::new(move |event| sink.lock().unwrap().push(event)));
    let output = Arc::new(Mutex::new(String::new()));
    let chunks = output.clone();
    ctx.on_output = Some(Arc::new(move |chunk| {
        chunks.lock().unwrap().push_str(&chunk)
    }));
    let input = json!({"id":saved.id,"expectedRevision":saved.revision,"values":{"value":TYPED}});
    let (result, ()) = tokio::join!(workflows.run(&executor, &input, &ctx), approve_navigation);
    assert!(!result.ok);
    assert_eq!(*effects.lock().unwrap(), ["browser.open", "browser.type"]);
    let run = result.data.as_ref().unwrap();
    let stored = workflows
        .execute("browser.workflow.runs", &json!({"runId":run["id"]}), &ctx)
        .await;
    assert_eq!(stored["ok"], true);
    for record in [run, &stored["data"]] {
        assert_eq!(record["status"], "failed");
        assert_eq!(record["nextStep"], 1);
        assert_eq!(
            record["steps"],
            json!([
                {"label":"Open","status":"succeeded"},
                {"label":"Enter {{value}}","status":"failed"},
                {"label":"Read","status":"pending"}
            ])
        );
    }
    {
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0]["type"], "tool_start");
        assert_eq!(events[0]["tool"], "browser.open");
        assert_eq!(events[1]["type"], "tool_result");
        assert_eq!(events[1]["call_id"], events[0]["call_id"]);
        assert_eq!(events[2]["type"], "tool_start");
        assert_eq!(events[2]["tool"], "browser.type");
        assert_eq!(events[2]["args"]["text"], "[provided text]");
        assert_eq!(events[3]["type"], "tool_result");
        assert_eq!(events[3]["tool"], "browser.type");
        assert_eq!(events[3]["call_id"], events[2]["call_id"]);
        assert_eq!(events[3]["ok"], false);
        assert_eq!(events[3]["message"], "Browser action unavailable");
        assert!(events[3].get("data").is_none());
        let visible = json!([
            result.message,
            run,
            stored,
            &*events,
            &*output.lock().unwrap()
        ])
        .to_string();
        for private in [TYPED, ERROR] {
            assert!(!visible.contains(private));
        }
    }
    assert!(workflows.acquire("after-error", &ctx.session_id).is_ok());
    db.shutdown().await.unwrap();
}
