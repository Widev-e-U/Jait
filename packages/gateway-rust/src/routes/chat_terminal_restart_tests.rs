//! Exercise the gap between a committed terminal receipt and chat admission.
use super::*;

async fn terminal_wait_fixture() -> Fixture {
    let fixture = Fixture::new(false, 1, ChatLimits::default()).await;
    fixture
        .auth
        .with_database(|db| {
            SessionStateService::new(db).set(
                "session",
                &serde_json::Map::from_iter([
                    ("chat.provider".into(), json!("configured-provider")),
                    (
                        "chat.cliModels".into(),
                        json!({"configured-provider":"configured-model"}),
                    ),
                    ("chat.providerRuntimeMode".into(), json!("supervised")),
                ]),
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let turn = SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
        .unwrap()
        .with_turn()
        .with_recovery("{}".into(), 0, ProcessCancellation::default());
    turn.append(TurnEvent::User {
        content: "Check the deployment".into(),
    })
    .await
    .unwrap();
    turn.append_stream_terminal(json!({"type":"done"}))
        .await
        .unwrap();
    fixture
}

async fn settle_after_dispatch_shutdown(fixture: &Fixture, exit_code: Option<f64>) {
    use crate::services::background_command_monitor::{
        BackgroundCommandMonitor, Completion, ExternalOptions,
    };
    let monitor = BackgroundCommandMonitor::new();
    let mut ended = monitor.subscribe_watcher_ends();
    let stopped = ProcessCancellation::default();
    let dispatcher = terminal_dispatch::install(&fixture.routes, &monitor, stopped.clone());
    let (finish, completion) = oneshot::channel();
    assert!(monitor.track_chat_external(
        "owner".into(),
        ExternalOptions {
            session_id: "session".into(),
            terminal_id: "term-1".into(),
            command: "private command".into(),
            execution_id: Some("exec-1".into()),
            started_at: 0.0,
            should_notify: None,
            on_cancel: None,
            get_output: None,
        },
        Box::pin(async move { completion.await.map_err(|error| error.to_string()) }),
    ));
    // A redeploy closes the dispatcher before the terminal surfaces settle.
    stopped.cancel();
    dispatcher.await.unwrap();
    finish
        .send(Completion {
            exit_code,
            output: "private terminal output".into(),
            timed_out: false,
        })
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), ended.recv())
            .await
            .unwrap()
            .unwrap(),
        "session"
    );
    monitor.shutdown(Duration::from_secs(3)).await.unwrap();
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    fixture
        .auth
        .with_database(|db| {
            assert!(
                crate::runtime::chat_projection::read_terminal_output(
                    db, "owner", "session", "term-1", "exec-1"
                )?
                .is_some()
            );
            Ok(())
        })
        .await
        .unwrap();
}

async fn restart_terminal_chat(fixture: &Fixture) -> ChatRoutes {
    crate::runtime::execution_sessions::prepare(&fixture.auth, Arc::new(()))
        .await
        .unwrap();
    ChatRoutes::new(
        fixture.auth.clone(),
        fixture.factory.clone(),
        SessionTurnManager::new(NonZeroU16::new(4).unwrap()),
        fixture.routes.project_root.clone(),
    )
    .unwrap()
}

async fn sweep_terminal_chat(routes: &ChatRoutes) {
    tokio::time::timeout(Duration::from_secs(3), async {
        routes
            .recover_interrupted_chats(&ProcessCancellation::default())
            .await;
        while routes.turn_active("session") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn redeploy_recovers_terminal_receipt_after_waiting_turn_finished_once() {
    let fixture = terminal_wait_fixture().await;
    settle_after_dispatch_shutdown(&fixture, None).await;
    fixture.routes.shutdown().await.unwrap();
    let restarted = restart_terminal_chat(&fixture).await;
    sweep_terminal_chat(&restarted).await;
    assert_eq!(
        fixture.bodies().len(),
        1,
        "the saved result must resume its waiting chat"
    );
    sweep_terminal_chat(&restarted).await;
    restarted.shutdown().await.unwrap();
    let again = restart_terminal_chat(&fixture).await;
    sweep_terminal_chat(&again).await;
    let bodies = fixture.bodies();
    assert_eq!(bodies.len(), 1);
    let body = bodies[0].to_string();
    for required in [
        "Check the deployment",
        "term-1",
        "exec-1",
        "exit code unavailable",
        "verify",
    ] {
        assert!(body.contains(required), "missing {required} in {body}");
    }
    assert!(!body.contains("private command") && !body.contains("private terminal output"));
    let selection = fixture.factory.selections.lock().unwrap()[0].clone();
    assert_eq!(selection.provider.as_deref(), Some("configured-provider"));
    assert_eq!(selection.model.as_deref(), Some("configured-model"));
    assert_eq!(
        fixture
            .events()
            .await
            .iter()
            .filter(|e| matches!(e, TurnEvent::User { .. }))
            .count(),
        1
    );
    again.shutdown().await.unwrap();
    fixture.finish().await;
}

#[tokio::test]
async fn terminal_restart_respects_stop_new_requests_loops_ownership_and_retention() {
    for case in [
        "stop",
        "new request",
        "loop",
        "archived",
        "transferred",
        "expired",
        "missing selection",
        "cancelled",
    ] {
        let fixture = terminal_wait_fixture().await;
        if case == "cancelled" {
            let snapshot = crate::services::background_command_monitor::ExecutionSnapshot {
                terminal_id: "term-1".into(),
                execution_id: "exec-1".into(),
                status: "cancelled".into(),
                output: "".into(),
                exit_code: None,
                duration_ms: 10.0,
            };
            let receipt = crate::runtime::chat_projection::record_terminal_receipt(
                &fixture.auth,
                fixture.routes.events.clone(),
                "owner".into(),
                "session".into(),
                &snapshot,
                "Cancelled".into(),
                false,
            )
            .await
            .unwrap();
            assert!(matches!(
                receipt,
                crate::runtime::chat_projection::ReceiptWrite::Recorded { followup: None, .. }
            ));
        } else {
            settle_after_dispatch_shutdown(&fixture, Some(0.0)).await;
        }
        match case {
            "stop" => {
                fixture.post_json("/api/sessions/session/cancel", &json!({})).await.error_for_status().unwrap();
            }
            "new request" => {
                let newer = SqliteTurnStore::new(fixture.auth.clone(), "owner".into(), "session".into())
                    .unwrap().with_turn();
                newer.append(TurnEvent::User { content: "A new request".into() }).await.unwrap();
                newer.append_stream_terminal(json!({"type":"done"})).await.unwrap();
            }
            _ => fixture.auth.with_database(move |db| {
                match case {
                    "loop" => {
                        crate::services::chat_loops::ChatLoopService::new(db, Default::default()).goal(
                            "session", Some(&json!("Check a different task")), Some(&json!(["Check status"])), Some("owner"),
                        )?;
                    }
                    "archived" => { db.execute("UPDATE sessions SET status='archived' WHERE id='session'", [])?; }
                    "transferred" => { db.execute("UPDATE sessions SET user_id='other' WHERE id='session'", [])?; }
                    "expired" => { db.execute("DELETE FROM rust_chat_terminal_outputs WHERE session_id='session'", [])?; }
                    "missing selection" => { db.execute("DELETE FROM session_state WHERE session_id='session' AND key='chat.provider'", [])?; }
                    "cancelled" => {}
                    _ => unreachable!(),
                }
                Ok(())
            }).await.unwrap(),
        }
        let restarted = restart_terminal_chat(&fixture).await;
        sweep_terminal_chat(&restarted).await;
        assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0, "{case}");
        restarted.shutdown().await.unwrap();
        fixture.finish().await;
    }
}

#[tokio::test]
async fn terminal_restart_defers_busy_chats_and_retries_only_failed_admission() {
    let fixture = terminal_wait_fixture().await;
    settle_after_dispatch_shutdown(&fixture, Some(7.0)).await;
    let restarted = restart_terminal_chat(&fixture).await;
    let busy = restarted.admit("owner", "session", false).unwrap();
    let stopped = ProcessCancellation::default();
    for _ in 0..4 {
        restarted.recover_interrupted_chats(&stopped).await;
    }
    drop(busy);
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 0);
    let fail = Arc::new(TestPrepareGate {
        fail: true,
        ..Default::default()
    });
    fail.release.notify_one();
    *fixture.factory.next_prepare.lock().unwrap() = Some(fail);
    sweep_terminal_chat(&restarted).await;
    assert!(fixture.bodies().is_empty());
    sweep_terminal_chat(&restarted).await;
    sweep_terminal_chat(&restarted).await;
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 2);
    assert_eq!(fixture.bodies().len(), 1);
    assert!(
        fixture.bodies()[0]
            .to_string()
            .contains("failed (exit code 7)")
    );
    restarted.shutdown().await.unwrap();
    fixture.finish().await;
}

#[tokio::test]
async fn terminal_restart_stop_during_admission_withdraws_the_claim() {
    let fixture = terminal_wait_fixture().await;
    settle_after_dispatch_shutdown(&fixture, Some(0.0)).await;
    let restarted = restart_terminal_chat(&fixture).await;
    let gate = Arc::new(TestPrepareGate::default());
    *fixture.factory.next_prepare.lock().unwrap() = Some(gate.clone());
    let recovery = sweep_terminal_chat(&restarted);
    let stop = async {
        tokio::time::timeout(Duration::from_secs(2), gate.entered.notified())
            .await
            .unwrap();
        assert!(
            restarted
                .stop_owned_chat("owner", "session", None, None)
                .await
                .unwrap()
        );
        gate.release.notify_one();
    };
    tokio::join!(recovery, stop);
    restarted.shutdown().await.unwrap();
    let again = restart_terminal_chat(&fixture).await;
    sweep_terminal_chat(&again).await;
    assert_eq!(fixture.factory.calls.load(Ordering::SeqCst), 1);
    assert!(fixture.bodies().is_empty());
    again.shutdown().await.unwrap();
    fixture.finish().await;
}

#[tokio::test]
async fn terminal_restart_retries_are_bounded_across_processes() {
    let fixture = terminal_wait_fixture().await;
    settle_after_dispatch_shutdown(&fixture, Some(0.0)).await;
    for _ in 0..5 {
        let restarted = restart_terminal_chat(&fixture).await;
        let gate = Arc::new(TestPrepareGate {
            fail: true,
            ..Default::default()
        });
        gate.release.notify_one();
        *fixture.factory.next_prepare.lock().unwrap() = Some(gate);
        sweep_terminal_chat(&restarted).await;
        restarted.shutdown().await.unwrap();
    }
    assert_eq!(
        fixture.factory.calls.load(Ordering::SeqCst),
        crate::runtime::execution_sessions::MAX_RESTART_ATTEMPTS as usize
    );
    assert!(fixture.bodies().is_empty());
    fixture.finish().await;
}
