//! Project authority and transport integration, without binding a server.
use super::*;
use crate::{
    runtime::chat_tools::default_project_permissions,
    security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ExecutionOrigin, RuntimeMode, ToolTrust,
        },
        consent_manager::{ConsentManager, ConsentManagerOptions},
    },
    services::{
        background_command_monitor::BackgroundCommandMonitor,
        machines::{
            Health,
            tests::{db, enroll, input},
        },
        sessions::CreateSession,
    },
};
use futures_util::future::BoxFuture;
use std::{num::NonZeroU16, path::PathBuf};

struct Trust;
impl ToolTrust for Trust {
    fn level<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<f64, String>> {
        Box::pin(async { Ok(0.0) })
    }
    fn record_approval<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

fn setup() -> (Machines, Machine, ToolExecutionContext) {
    let db = db();
    let vault = UserSecretService::new("machine-runtime-fixture");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    db.execute(
        "UPDATE projects SET root_path=? WHERE id='one'",
        [root.to_str().unwrap()],
    )
    .unwrap();
    let session = SessionService::new(&db)
        .create(CreateSession {
            user_id: Some("a".into()),
            project_id: Some("one".into()),
            project_path: Some(root.to_str().unwrap().into()),
            ..Default::default()
        })
        .unwrap();
    let mut entry = enroll(json!({"kind":"gateway"}));
    entry["config"]["directory"] = json!(root);
    entry["config"]["policy"]["isolated"] = json!(false);
    entry["config"]["policy"]["tasks"] = json!([{"name":"smoke","command":"printf machine-ok"}]);
    entry["config"]["policy"]["diskMib"] = json!(4096);
    entry["config"]["policy"]["reserveDiskMib"] = json!(0);
    entry["config"]["policy"]["cpu"] = json!(1);
    entry["adminPassword"] = json!("fixture-never-reused");
    let mut m = store::save(&db, &vault, "a", input(entry), None).unwrap();
    m.doctor.health = Some(Health {
        cpu: 12,
        load_milli: 10,
        disk_mib: 80_000,
        free_percent: 45,
        platform: "linux".into(),
        memory_mib: 16000,
        ..Default::default()
    });
    m.doctor.checked_at = now();
    assert!(store::record_doctor(&db, "a", &m, now()).unwrap());
    let service = Machines::new(
        AuthState::new(db, "test-machine-runtime-signing-secret-for-routes".into()).unwrap(),
        vault,
        Weak::new(),
        BackgroundCommandMonitor::new(),
    );
    let ctx = ToolExecutionContext {
        user_id: "a".into(),
        session_id: session.id,
        action_id: "smoke-call".into(),
        project_root: root,
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::FullAccess,
        cancellation: ProcessCancellation::default(),
        on_nested_event: None,
        on_output: None,
    };
    (service, m, ctx)
}

fn executor(
    service: &Machines,
    ctx: &ToolExecutionContext,
    consent: ConsentManager,
) -> ConsentAwareExecutor {
    let mut executor = ConsentAwareExecutor::new(
        ConsentExecutorOptions {
            user_id: ctx.user_id.clone(),
            session_id: ctx.session_id.clone(),
            profile_name: None,
            session_approvals: HashSet::from(["machine.exec".into()]),
            permissions: default_project_permissions()
                .into_iter()
                .map(|p| (p.tool_name.clone(), p))
                .collect(),
            max_concurrent: NonZeroU16::MIN,
        },
        consent,
        Arc::new(Trust),
        Arc::new(|_, _, _, _| panic!("machine escaped reviewed dispatch")),
    )
    .with_machine_reviewer(Some(service.reviewer()));
    executor.set_effect_authority(Arc::new(|_| Box::pin(async { Ok(()) })));
    executor
}

#[cfg(unix)]
#[tokio::test]
async fn individual_machine_command_always_reasks_and_cannot_retarget_after_approval() {
    let (service, m, ctx) = setup();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let consent = ConsentManager::new(ConsentManagerOptions {
        on_request: Some(Arc::new(move |req| {
            tx.send(req.snapshot()).unwrap();
            Ok(())
        })),
        ..Default::default()
    });
    let executor = executor(&service, &ctx, consent.clone());
    let args = json!({"machineId":m.id,"command":"printf example"});
    let reject = async {
        let prompt = tokio::time::timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(prompt.tool_name, "machine.exec");
        assert_eq!(prompt.preview["machines"][0]["machineId"], m.id);
        assert_eq!(prompt.preview["machines"][0]["command"], "printf example");
        assert!(
            !serde_json::to_string(&prompt.preview)
                .unwrap()
                .contains("fixture-never-reused")
        );
        assert!(consent.reject(&prompt.id, None, None).unwrap());
    };
    let (denied, ()) = tokio::join!(
        executor.execute("machine.exec", &args, &ctx, Default::default()),
        reject
    );
    assert!(!denied.unwrap().ok);
    let review = service.reviewer()("machine.exec", &args, &ctx)
        .await
        .unwrap();
    let permit = crate::security::consent_executor::ToolDispatchPermit::new(
        Arc::new(Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap()),
        Some(Arc::new(|_| Box::pin(async { Ok(()) }))),
    );
    let altered = json!({"machineId":m.id,"command":"printf different"});
    assert!(
        !(review.effect)("machine.exec", &altered, &ctx, permit.clone())
            .await
            .unwrap()
            .ok
    );
    service
        .auth
        .with_database(move |db| store::revoke(db, "a", &m.id, &m.version, false))
        .await
        .unwrap();
    assert!(
        !(review.effect)("machine.exec", &args, &ctx, permit)
            .await
            .unwrap()
            .ok
    );
    let status = service
        .query("machine.list", &json!({}), &ctx)
        .await
        .unwrap();
    assert_eq!(status["data"]["jobs"], json!([]));
    let mut wrong = ctx.clone();
    wrong.user_id = "b".into();
    assert!(
        service
            .query("machine.list", &json!({}), &wrong)
            .await
            .is_err()
    );
    wrong = ctx.clone();
    wrong.project_root.push("different");
    assert!(
        service
            .query("machine.list", &json!({}), &wrong)
            .await
            .is_err()
    );
    wrong = ctx;
    wrong.origin = ExecutionOrigin::Workflow;
    assert!(
        service
            .query("machine.list", &json!({}), &wrong)
            .await
            .is_err()
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn account_restrictions_revoke_existing_pins_and_hide_project_machine_data() {
    let (service, m, ctx) = setup();
    let dispatch = service
        .dispatch("a", &m, "machine.run", Some(&ctx.session_id), None)
        .await
        .unwrap();
    assert!((dispatch.check)().await);
    for alias in ["execute", "jait.terminal", "terminal.run"] {
        service
            .auth
            .with_database(move |db| {
                crate::services::users::UserService::new(db).get_settings("a")?;
                db.execute(
                    "UPDATE user_settings SET disabled_tools=? WHERE user_id='a'",
                    [json!([alias]).to_string()],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        assert!(!(dispatch.check)().await);
        assert!(
            service
                .query("machine.list", &json!({}), &ctx)
                .await
                .is_err()
        );
        assert!(
            service.reviewer()("machine.run", &json!({"task":"smoke"}), &ctx)
                .await
                .is_err()
        );
    }
    let root = ctx.project_root.clone();
    service
        .auth
        .with_database(move |db| {
            db.execute(
                "UPDATE user_settings SET disabled_tools='[]' WHERE user_id='a'",
                [],
            )?;
            crate::security::project_source_restrictions::insert_fixture_source(
                db, "a", "one", &root,
            )?;
            Ok(())
        })
        .await
        .unwrap();
    assert!(!(dispatch.check)().await);
    assert!(
        service
            .query("machine.list", &json!({}), &ctx)
            .await
            .is_err()
    );
    assert!(
        service.reviewer()("machine.run", &json!({"task":"smoke"}), &ctx)
            .await
            .is_err()
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn changed_checkout_refuses_before_running_and_releases_capacity() {
    // SAFETY: geteuid has no pointer arguments or preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (service, mut m, ctx) = setup();
    m.doctor.health.as_mut().unwrap().revision = Some("f".repeat(40));
    let saved = service
        .auth
        .with_database(move |db| store::record_doctor(db, "a", &m, now()))
        .await
        .unwrap();
    assert!(saved);
    let req = json!({"task":"smoke", "revision":"F".repeat(40), "yieldTimeMs":30000});
    let result = tokio::time::timeout(
        Duration::from_secs(35),
        executor(&service, &ctx, ConsentManager::default()).execute(
            "machine.run",
            &req,
            &ctx,
            Default::default(),
        ),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!result.ok);
    assert!(
        result.message.contains("Checkout changed"),
        "{}",
        result.message
    );
    let status = service
        .query("machine.list", &json!({}), &ctx)
        .await
        .unwrap();
    assert_eq!(status["data"]["jobs"][0]["state"], "blocked");
    assert_eq!(status["data"]["machines"][0]["reserved"]["jobs"], 0);
    assert!(!status.to_string().contains("machine-ok"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn approved_gateway_job_executes_the_embedded_worker_and_returns_only_scoped_output() {
    // The production worker refuses root. Use the same restriction for this smoke test.
    // SAFETY: geteuid has no pointer arguments or preconditions.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let (service, m, ctx) = setup();
    let executor = executor(&service, &ctx, ConsentManager::default());
    let req = json!({"task":"smoke","yieldTimeMs":30000});
    let result = tokio::time::timeout(
        Duration::from_secs(35),
        executor.execute("machine.run", &req, &ctx, Default::default()),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(result.ok, "{}", result.message);
    let data = result.data.unwrap();
    assert_eq!(data["state"], "succeeded");
    assert_eq!(data["output"], "machine-ok");
    assert_eq!(data["cleaned"], true);
    let status = service
        .query("machine.list", &json!({}), &ctx)
        .await
        .unwrap();
    assert_eq!(status["data"]["jobs"][0]["state"], "succeeded");
    assert_eq!(status["data"]["machines"][0]["reserved"]["jobs"], 0);
    assert!(!status.to_string().contains("machine-ok"));
    service.check("a", m, None, false).await.unwrap();
    let data = service.overview("a".into(), None).await.unwrap();
    assert_eq!(data["machines"][0]["doctor"]["health"]["platform"], "linux");
    assert!(!data.to_string().contains("fixture-never-reused"));
}
