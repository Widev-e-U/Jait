//! Exercise the real relay, credentials, grant checks, dispatch and response
//! path with an in-process node. No socket listener or sudo process is needed.
use super::{RemoteOpKind, WsHub};
use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::AuthState,
    runtime::{machines::Machines, node_ws::ComposedNodes},
    security::consent_executor::{
        ExecutionOrigin, RuntimeMode, ToolDispatchPermit, ToolExecutionContext,
    },
    services::{
        background_command_monitor::BackgroundCommandMonitor,
        machines::{
            Maintenance, store,
            tests::{db, enroll, input},
        },
        node_credentials::NodeCredentialsService,
        node_state_manager::{CapabilityUpdate, NodePlatform, NodeRole, UpsertNodeInput},
        sessions::{CreateSession, SessionService},
        user_secrets::UserSecretService,
    },
    ws::{Login, WsHubConfig, WsNodeControl},
    ws_user_authority::WsUserAuthority,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};
use uuid::Uuid;

const CLIENT: &str = "test-machine-socket";

fn result(state: &str) -> Value {
    let health = json!({"platform":"linux","cpu":8,"loadMilli":1,"memoryMib":9000,"diskMib":50000,
        "freePercent":80,"tools":["git","cargo","systemctl"],"revision":"a".repeat(40),
        "serviceState":state,"strictLimits":false,"reclaimed":0});
    json!({"ok":true,"data":{"output":format!("JAIT_MACHINE_V1 {health}\n")}})
}

fn worker_args(frame: &Value) -> Value {
    assert_eq!(frame["type"], "tool.op-request");
    assert_eq!(frame["payload"]["tool"], "execute");
    assert!(!frame.to_string().contains("admin-fixture"));
    let cmd = frame["payload"]["args"]["command"].as_str().unwrap();
    let data = STANDARD.decode(cmd.rsplit_once(' ').unwrap().1).unwrap();
    serde_json::from_slice(&data).unwrap()
}

#[tokio::test]
async fn repeated_offline_checks_warn_only_the_owner_once_without_identifying_the_worker() {
    let db = db();
    let vault = UserSecretService::new("machine-alert-test");
    let entry = enroll(json!({"kind":"node","nodeId":"node-a"}));
    let pairing = store::Pairing {
        hash: "pinned".into(),
        connection_id: "offline".into(),
        windows: false,
        private_admin: false,
        renew: false,
    };
    let m = store::save(&db, &vault, "a", input(entry), Some(pairing)).unwrap();
    let auth = AuthState::new(db, "test-alert-auth-key".repeat(2)).unwrap();
    let hub = Arc::new(WsHub::new(WsHubConfig::default()));
    let subscribe = |user: &str| {
        let (tx, rx) = mpsc::channel(8);
        hub.register(user, "unknown", tx);
        hub.authenticate_client(
            user,
            crate::ws::WsIdentity {
                user_id: user.into(),
                session_id: None,
                expires_at: u64::MAX,
            },
        );
        rx
    };
    let mut owner = subscribe("a");
    let mut other = subscribe("b");
    let root = Arc::new(Mutex::new(Some(hub.clone())));
    let service = Machines::new(
        auth,
        vault,
        Arc::downgrade(&root),
        BackgroundCommandMonitor::new(),
    );
    for n in 1..=4 {
        assert!(service.check("a", m.clone(), None, true).await.is_err());
        let current = service.get("a", &m.id).await.unwrap();
        assert_eq!(current.doctor.failures, n);
        if n == 3 {
            let frame = owner.try_recv().unwrap().value;
            assert_eq!(frame["type"], "notification");
            assert_eq!(frame["payload"]["level"], "warning");
            assert_eq!(frame["payload"]["link"], "/network");
            let body = frame["payload"]["body"].as_str().unwrap();
            assert!(body.contains("Three health checks failed"));
            let raw = frame.to_string();
            for private in [
                m.id.as_str(),
                &m.config.name,
                &m.config.directory,
                current.doctor.issue.as_deref().unwrap(),
                "node-a",
            ] {
                assert!(!raw.contains(private));
            }
        }
        assert!(owner.try_recv().is_err() && other.try_recv().is_err());
    }
}

#[tokio::test]
async fn paired_machines_require_the_bound_socket_for_health_and_admin_input() {
    let db = db();
    db.execute("DELETE FROM node_credentials", []).unwrap();
    let token = NodeCredentialsService::new(Some(&db))
        .issue("node-a", "a")
        .unwrap()
        .unwrap();
    let session = SessionService::new(&db)
        .create(CreateSession {
            user_id: Some("a".into()),
            project_id: Some("one".into()),
            project_path: Some("/srv/repo".into()),
            ..Default::default()
        })
        .unwrap();
    let auth = AuthState::new(
        db,
        "test-node-auth-secret-with-at-least-thirty-two-bytes".into(),
    )
    .unwrap();
    let nodes = Arc::new(ComposedNodes::new(
        auth.worker(),
        tokio::runtime::Handle::current(),
        "test",
        NodePlatform::Linux,
    ));
    let authority = WsUserAuthority::new(auth.worker(), Duration::from_secs(3));
    let hub = Arc::new(WsHub::new(WsHubConfig {
        session_authority: Some(Arc::new(authority)),
        nodes: Some(nodes.clone()),
        ..Default::default()
    }));
    let (tx, mut rx) = mpsc::channel(16);
    let _disconnect = hub.register(CLIENT, "unknown", tx);
    assert!(matches!(hub.login(CLIENT,&token).await, Login::Admitted(owner) if owner=="a"));
    let registration = UpsertNodeInput {
        id: "node-a".into(),
        name: "Test".into(),
        client_id: CLIENT.into(),
        platform: NodePlatform::Linux,
        role: NodeRole::Remote,
        protocol_version: None,
        app_version: None,
        is_gateway: None,
        capabilities: Some(CapabilityUpdate {
            tools: Some(vec!["execute".into(), "terminal.machine-service".into()]),
            ..Default::default()
        }),
    };
    nodes.publish_paired(registration.clone(), None).unwrap();
    let root = Arc::new(Mutex::new(Some(hub.clone())));
    let vault = UserSecretService::new("test-machine-secret");
    let monitor = BackgroundCommandMonitor::new();
    let (settled, mut receipts) = mpsc::unbounded_channel();
    monitor.set_settlement_handler(Arc::new(move |receipt| {
        let _ = settled.send(receipt);
        Box::pin(async {})
    }));
    let service = Machines::new(
        auth.clone(),
        vault.clone(),
        Arc::downgrade(&root),
        monitor.clone(),
    );
    assert!(service.pairing("b", "node-a").is_none());
    let before = service.overview("a".into(), None).await.unwrap();
    let selected = before["nodes"][0]["connectionId"].as_str().unwrap();
    assert!(
        service
            .selected_pairing("a", "node-a", Some("stale"))
            .is_none()
    );
    assert!(
        service
            .selected_pairing("b", "node-a", Some(selected))
            .is_none()
    );
    let pairing = service
        .selected_pairing("a", "node-a", Some(selected))
        .unwrap();
    assert!(!before.to_string().contains(&pairing.hash));
    assert!(pairing.private_admin);
    let mut value = enroll(json!({"kind":"node","nodeId":"node-a"}));
    value["config"]["policy"]["service"] = json!("worker.service");
    value["config"]["policy"]["autoRecover"] = json!(true);
    value["adminPassword"] = json!("admin-fixture");
    let m = auth
        .with_database(move |db| store::save(db, &vault, "a", input(value), Some(pairing)))
        .await
        .unwrap();

    let check = tokio::spawn({
        let service = service.clone();
        let machine = m.clone();
        async move { service.check("a", machine, None, true).await }
    });
    for (i, response) in [result("failed"), json!({"ok":true}), result("active")]
        .into_iter()
        .enumerate()
    {
        let frame = timeout(Duration::from_secs(4), rx.recv())
            .await
            .unwrap()
            .unwrap()
            .value;
        let payload = &frame["payload"];
        assert_eq!(frame["type"], "tool.op-request");
        assert_eq!(payload["projectRoot"], "/srv/repo");
        let request = Uuid::parse_str(payload["requestId"].as_str().unwrap()).unwrap();
        assert!(hub.may_deliver_remote_op(CLIENT, request).await);
        if i == 1 {
            assert_eq!(payload["tool"], "terminal.machine-service");
            assert_eq!(
                payload["args"]["action"],
                json!({"operation":"restart","unit":"worker.service"})
            );
            assert!(payload["args"]["password"] == "admin-fixture");
            assert!(payload["args"].get("command").is_none());
        } else {
            assert_eq!(payload["tool"], "execute");
            assert!(!payload.to_string().contains("admin-fixture"));
            assert!(
                payload["args"]["command"]
                    .as_str()
                    .unwrap()
                    .starts_with("python3 -I -c")
            );
        }
        hub.receive_remote_op_response(
            CLIENT,
            RemoteOpKind::Tool,
            &json!({
                "requestId":request.to_string(),"result":response
            }),
        )
        .await;
    }
    check.await.unwrap().unwrap();
    let after = service.get("a", &m.id).await.unwrap();
    assert_eq!(after.doctor.restart_attempts, 1);
    assert_eq!(after.doctor.recovery.as_deref(), Some("Service recovered"));
    assert!(
        service
            .maintain(
                "a",
                after.clone(),
                Maintenance::Restart {
                    unit: "other.service".into()
                }
            )
            .await
            .is_err()
    );
    assert!(rx.try_recv().is_err());

    // Exercise a named task through the same scheduler, relay and watcher
    // used in chat. The node stays connected to acknowledge the stop.
    let ctx = ToolExecutionContext {
        user_id: "a".into(),
        session_id: session.id,
        action_id: "node-job-test".into(),
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::FullAccess,
        project_root: "/srv/repo".into(),
        cancellation: ProcessCancellation::default(),
        on_nested_event: None,
        on_output: None,
    };
    let args = json!({"task":"build","revision":"a".repeat(40),"yieldTimeMs":0});
    let review = service.reviewer()("machine.run", &args, &ctx)
        .await
        .unwrap();
    let permit = ToolDispatchPermit::new(
        Arc::new(
            Arc::new(tokio::sync::Semaphore::new(1))
                .try_acquire_owned()
                .unwrap(),
        ),
        Some(Arc::new(|_| Box::pin(async { Ok(()) }))),
    );
    let started = (review.effect)("machine.run", &args, &ctx, permit)
        .await
        .unwrap();
    assert!(started.ok, "{}", started.message);
    let status = started.data.unwrap();
    let job = status["jobId"].as_str().unwrap();
    assert_eq!(status["isBackground"], true);
    assert_eq!(status["executionId"], ctx.action_id);
    assert_eq!(monitor.chat_executions("a", &ctx.session_id).len(), 1);
    let task = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap()
        .value;
    let payload = worker_args(&task);
    assert_eq!(payload["job"], job);
    assert_eq!(payload["command"], "cargo build");
    assert_eq!(payload["budget"]["cpu"], 2);
    assert_eq!(payload["revision"], "a".repeat(40));
    let dispatched = Uuid::parse_str(task["payload"]["requestId"].as_str().unwrap()).unwrap();
    assert!(hub.may_deliver_remote_op(CLIENT, dispatched).await);
    assert!(!service.cancel("b".into(), job.into()).await);
    assert!(service.cancel("a".into(), job.into()).await);
    let cancel = timeout(Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(
        worker_args(&cancel),
        json!({"job":job,"signal":"stop","directory":"/srv/repo"})
    );
    let stop = Uuid::parse_str(cancel["payload"]["requestId"].as_str().unwrap()).unwrap();
    assert!(hub.may_deliver_remote_op(CLIENT, stop).await);
    for (request, body) in [
        (stop, json!({"signalled":true})),
        (
            dispatched,
            json!({"state":"cancelled","exitCode":-15,"output":"stopped","revision":"a".repeat(40),"truncated":false,"cleaned":true}),
        ),
    ] {
        hub.receive_remote_op_response(CLIENT,RemoteOpKind::Tool,&json!({
            "requestId":request.to_string(),"result":{"ok":true,"data":{"output":format!("JAIT_MACHINE_V1 {body}")}}
        })).await;
    }
    let receipt = timeout(Duration::from_secs(5), receipts.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.owner_id, "a");
    assert_eq!(receipt.snapshot.execution_id, ctx.action_id);
    let activity = service
        .overview("a".into(), Some("one".into()))
        .await
        .unwrap();
    assert_eq!(activity["jobs"][0]["state"], "cancelled");
    assert_eq!(activity["machines"][0]["reserved"]["jobs"], 0);
    assert!(!activity.to_string().contains("stopped"));

    // A replacement connection must never receive the pending action.
    let probe = tokio::spawn({
        let service = service.clone();
        async move { service.check("a", after, None, false).await }
    });
    let frame = timeout(Duration::from_secs(4), rx.recv())
        .await
        .unwrap()
        .unwrap()
        .value;
    let request = Uuid::parse_str(frame["payload"]["requestId"].as_str().unwrap()).unwrap();
    nodes.publish_paired(
        UpsertNodeInput {
            client_id: "replacement".into(),
            ..registration
        },
        None,
    );
    assert!(!hub.may_deliver_remote_op(CLIENT, request).await);
    assert!(probe.await.unwrap().is_err());
    let overview = service.overview("a".into(), None).await.unwrap();
    assert_eq!(overview["nodes"][0]["online"], false);
    assert!(overview["nodes"][0]["connectionId"].is_null());
    assert!(
        service
            .selected_pairing("a", "node-a", Some(selected))
            .is_none()
    );
    assert!(!overview.to_string().contains("admin-fixture"));
}
