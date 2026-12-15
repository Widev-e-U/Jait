use super::*;
use crate::security::consent_executor::RuntimeMode;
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
    };
    let definition=definition::parse(json!({"formatVersion":1,"name":"Smoke","inputs":[{"name":"title","description":"Title"}],"steps":[
        {"action":"open","url":"https://example.test/","label":"Start"},
        {"action":"checkpoint","message":"Review {{title}}","label":"Review {{title}}"},
        {"action":"snapshot","label":"Finish"}]})).unwrap();
    (db, ctx, definition)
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
    assert!(!json!(restored).to_string().contains("do not persist"));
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
