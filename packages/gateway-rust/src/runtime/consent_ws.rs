//! Delivers consent queue transitions to WebSocket clients.
//!
//! Events are scoped to currently authorized session owners. If the bounded
//! queue loses a transition, disconnect clients and re-establish the subscription
//! before releasing the snapshot ordering lock. Reconnecting clients reconcile
//! their pending state through the normal snapshot and HTTP refresh paths.
use crate::{
    security::consent_manager::{ConsentManager, ConsentQueueEvent},
    ws::WsHub,
};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::broadcast::error::RecvError;

pub fn spawn(consent: ConsentManager, hub: Arc<WsHub>) -> Result<(), &'static str> {
    // Subscribe before returning: a request can arrive before the spawned task
    // receives its first poll. The manager captures this snapshot and receiver
    // under the same queue lock, so later transitions are retained by `events`.
    let mut shutdown = hub.shutdown_receiver();
    if hub.is_stopped() {
        return Err("websocket hub stopped");
    }
    let (initial, mut events) = consent.try_subscribe_pending_changes()?;
    tokio::spawn(async move {
        let initial_order = hub.consent_order.lock().await;
        for identity in initial {
            if let Some(pending) = consent.get_request(&identity.id) {
                let request = pending.snapshot();
                if request.status == crate::security::consent_manager::ConsentStatus::Pending {
                    hub.broadcast_consent_to_owners(
                        &request.session_id,
                        "consent.required",
                        json!(request),
                    )
                    .await;
                }
            }
        }
        drop(initial_order);
        loop {
            loop {
                let event = tokio::select! {
                    _ = shutdown.recv() => return,
                    event = events.recv() => event,
                };
                let _order = hub.consent_order.lock().await;
                match event {
                    Ok(ConsentQueueEvent::Required(request)) => {
                        // A queued older request must not resurrect a request
                        // already resolved before a newer snapshot was sent.
                        if consent.get_request(&request.id).is_none() {
                            continue;
                        }
                        hub.broadcast_consent_to_owners(
                            &request.session_id,
                            "consent.required",
                            json!(request.as_ref()),
                        )
                        .await;
                    }
                    Ok(ConsentQueueEvent::Resolved {
                        session_id,
                        decision,
                    }) => {
                        hub.broadcast_consent_to_owners(
                            &session_id,
                            "consent.resolved",
                            json!(decision.as_ref()),
                        )
                        .await;
                    }
                    Ok(ConsentQueueEvent::FinalizationComplete) => {}
                    Ok(ConsentQueueEvent::SnapshotRequired) | Err(RecvError::Lagged(_)) => {
                        // A pending-only replay cannot remove decisions lost in the gap.
                        // Keep new snapshots behind this lock until a fresh receiver is
                        // installed, then clients can reconnect and reconcile safely.
                        hub.disconnect_for_reconciliation();
                        break;
                    }
                    Err(RecvError::Closed) => return,
                }
            }
            drop(events);
            // The previous lock guard was released by `break`, so reacquire it
            // before installing the receiver. Disconnect again to catch clients
            // admitted in that interval; their next snapshot waits for this lock.
            let _order = hub.consent_order.lock().await;
            hub.disconnect_for_reconciliation();
            loop {
                match consent.try_subscribe_pending_changes() {
                    Ok((_, receiver)) => {
                        events = receiver;
                        break;
                    }
                    Err(_) => tokio::select! {
                        _ = shutdown.recv() => return,
                        _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {},
                    },
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        security::{
            consent_manager::{ConsentRequestPolicy, RequestConsent},
            contracts::Risk,
            tool_permissions::{ConsentLevel, PolicySource},
        },
        ws::{
            OpCode, StaticTokenVerifier, WsAuthorizer, WsHubConfig, WsIdentity, read_frame,
            write_client_frame,
        },
    };
    use std::time::Duration;
    use tokio::io::{AsyncWriteExt, DuplexStream};

    struct SessionAuthority;
    impl WsAuthorizer for SessionAuthority {
        fn can_access_session(&self, user: &str, session: &str) -> Result<bool, String> {
            Ok(user == "owner" && session == "session")
        }
        fn can_access_resource(&self, _: &str, _: &str) -> Result<bool, String> {
            Ok(false)
        }
    }

    fn request(action: &str) -> RequestConsent {
        RequestConsent {
            action_id: action.into(),
            tool_name: "terminal.run".into(),
            summary: "approve".into(),
            preview: Default::default(),
            risk: Risk::High,
            policy: ConsentRequestPolicy {
                consent_level: ConsentLevel::Always,
                description: "fixture".into(),
                known_tool: true,
                source: PolicySource::Profile,
            },
            session_id: "session".into(),
            timeout_ms: None,
        }
    }

    async fn next(client: &mut DuplexStream) -> serde_json::Value {
        let frame = tokio::time::timeout(Duration::from_secs(3), read_frame(client, 1 << 20))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_slice(&frame.payload).unwrap()
    }

    #[tokio::test]
    async fn virtual_consent_events_and_reconnect_are_scoped_to_the_owner() {
        use crate::{db::worker::DatabaseWorker, ws_user_authority::WsUserAuthority};
        use std::num::NonZeroU16;

        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            r#"CREATE TABLE sessions (id TEXT PRIMARY KEY, user_id TEXT);
             INSERT INTO sessions VALUES ('origin', 'owner'), ('private', 'other');
             CREATE TABLE agent_threads (id TEXT PRIMARY KEY, user_id TEXT);
             CREATE TABLE automation_repositories (id TEXT PRIMARY KEY, user_id TEXT);
             INSERT INTO automation_repositories VALUES ('repo', 'owner');
             CREATE TABLE orchestration_runs (id TEXT PRIMARY KEY, user_id TEXT, definition TEXT);
             INSERT INTO orchestration_runs VALUES
                 ('run', 'owner', '{"originSessionId":"origin"}'),
                 ('other-origin', 'owner', '{"originSessionId":"private"}');"#,
        )
        .unwrap();
        let db = DatabaseWorker::new(db, NonZeroU16::new(1).unwrap()).unwrap();
        let authority = Arc::new(WsUserAuthority::new(db.clone(), Duration::from_secs(1)));
        let identity = |user: &str| WsIdentity {
            user_id: user.into(),
            session_id: None,
            expires_at: u64::MAX,
        };
        let consent = ConsentManager::default();
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(
                StaticTokenVerifier::new()
                    .with_token("owner-token", identity("owner"))
                    .with_token("other-token", identity("other")),
            ),
            authorizer: Some(Arc::new(SessionAuthority)),
            session_authority: Some(authority),
            pending_consents: Some(consent.clone()),
            ..Default::default()
        }));
        async fn connect(hub: &Arc<WsHub>, token: &str) -> DuplexStream {
            let (server, mut client) = tokio::io::duplex(1 << 16);
            let (hub, token) = (hub.clone(), token.to_owned());
            tokio::spawn(async move { hub.serve_upgraded(server, Some(token)).await });
            assert_eq!(next(&mut client).await["type"], "session.created");
            client
        }
        async fn snapshot(client: &mut DuplexStream) -> serde_json::Value {
            write_client_frame(
                client,
                OpCode::Text,
                br#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-consents"}}"#,
                [1, 2, 3, 4],
            )
            .await
            .unwrap();
            let frame = next(client).await;
            assert_eq!(frame["type"], "consent.pending-snapshot", "{frame}");
            frame["payload"]["requests"].clone()
        }

        let mut owner = connect(&hub, "owner-token").await;
        let mut other = connect(&hub, "other-token").await;
        spawn(consent.clone(), hub.clone()).unwrap();
        let pending = consent
            .request_consent(RequestConsent {
                session_id: "workflow:run".into(),
                ..request("workflow")
            })
            .unwrap();
        let required = next(&mut owner).await;
        assert_eq!(required["type"], "consent.required");
        assert_eq!(required["sessionId"], "workflow:run");
        assert_eq!(required["payload"]["id"], pending.id);
        assert_eq!(required["payload"]["originSessionId"], "origin");
        let attention = |_: &str| {
            json!({
                "type": "attention.raised", "sessionId": "workflow:run", "payload": {"kind": "consent"},
            })
        };
        assert_eq!(hub.broadcast_attention(None, "workflow:run", &attention), 0);
        assert_eq!(
            hub.broadcast_attention(Some("owner"), "workflow:run", &attention),
            1
        );
        assert_eq!(next(&mut owner).await["type"], "attention.raised");
        assert_eq!(snapshot(&mut other).await, json!([]));
        drop(owner);
        let mut owner = connect(&hub, "owner-token").await;
        assert_eq!(snapshot(&mut owner).await, json!([required["payload"]]));
        write_client_frame(
            &mut owner,
            OpCode::Text,
            br#"{"type":"subscribe","sessionId":"workflow:run"}"#,
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
        assert_eq!(
            next(&mut owner).await["payload"]["code"],
            "SESSION_FORBIDDEN"
        );

        assert!(consent.approve(&pending.id, None, None).unwrap());
        let resolved = next(&mut owner).await;
        assert_eq!(resolved["type"], "consent.resolved");
        assert_eq!(resolved["payload"]["requestId"], pending.id);
        assert_eq!(snapshot(&mut other).await, json!([]));
        assert_eq!(snapshot(&mut owner).await, json!([]));

        const REPOSITORY_SESSION: &str =
            "repository-generation:owner:repo:00000000-0000-4000-8000-000000000001";
        let repository = consent
            .request_individual_consent(RequestConsent {
                session_id: REPOSITORY_SESSION.into(),
                ..request("repository generation")
            })
            .unwrap();
        let required = next(&mut owner).await;
        assert_eq!(required["type"], "consent.required");
        assert_eq!(required["sessionId"], REPOSITORY_SESSION);
        assert_eq!(required["payload"]["id"], repository.id);
        assert_eq!(required["payload"]["individualApproval"], true);
        assert!(required["payload"].get("originSessionId").is_none());
        let attention = |_: &str| {
            json!({
                "type": "attention.raised",
                "sessionId": REPOSITORY_SESSION,
                "payload": {"kind": "consent", "requestId": repository.id},
            })
        };
        assert_eq!(
            hub.broadcast_attention(Some("owner"), REPOSITORY_SESSION, &attention),
            1
        );
        assert_eq!(next(&mut owner).await["type"], "attention.raised");
        assert_eq!(snapshot(&mut other).await, json!([]));
        drop(owner);
        let mut owner = connect(&hub, "owner-token").await;
        assert_eq!(snapshot(&mut owner).await, json!([required["payload"]]));
        db.run(|db| {
            db.execute(
                "UPDATE automation_repositories SET user_id = 'other' WHERE id = 'repo'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        hub.broadcast_attention(Some("owner"), REPOSITORY_SESSION, &attention);
        assert_eq!(snapshot(&mut owner).await, json!([]));
        assert_eq!(snapshot(&mut other).await, json!([]));

        consent
            .request_consent(RequestConsent {
                session_id: "workflow:other-origin".into(),
                ..request("foreign origin")
            })
            .unwrap();
        let required = next(&mut owner).await;
        assert_eq!(required["type"], "consent.required");
        assert!(required["payload"].get("originSessionId").is_none());
        hub.stop();
    }

    #[tokio::test]
    async fn startup_fails_when_subscription_capacity_is_exhausted() {
        let consent = ConsentManager::default();
        let receivers: Vec<_> = (0..128)
            .map(|_| consent.try_subscribe_pending_changes().unwrap().1)
            .collect();
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        assert_eq!(
            spawn(consent.clone(), hub.clone()),
            Err("consent subscriber limit reached")
        );
        drop(receivers);
        assert_eq!(spawn(consent, hub.clone()), Ok(()));
        hub.stop();
    }

    #[tokio::test]
    async fn startup_rejects_stopped_hub() {
        let hub = Arc::new(WsHub::new(WsHubConfig::default()));
        hub.stop();
        assert_eq!(
            spawn(ConsentManager::default(), hub),
            Err("websocket hub stopped")
        );
    }

    #[tokio::test]
    async fn failed_or_abandoned_finalization_disconnects_and_keeps_recovery_closed() {
        use crate::security::consent_manager::{ConsentManagerOptions, DecisionVia};

        for abandoned in [false, true] {
            let consent = ConsentManager::new(ConsentManagerOptions {
                on_decision: (!abandoned).then(|| Arc::new(|_| Err("observer failed".into())) as _),
                ..Default::default()
            });
            let verifier = StaticTokenVerifier::new().with_token(
                "fixture",
                WsIdentity {
                    user_id: "owner".into(),
                    session_id: None,
                    expires_at: u64::MAX,
                },
            );
            let hub = Arc::new(WsHub::new(WsHubConfig {
                token_verifier: Arc::new(verifier),
                authorizer: Some(Arc::new(SessionAuthority)),
                pending_consents: Some(consent.clone()),
                ..Default::default()
            }));
            let (server, mut client) = tokio::io::duplex(1 << 16);
            let task_hub = hub.clone();
            let connection = tokio::spawn(async move {
                task_hub
                    .serve_upgraded(server, Some("fixture".into()))
                    .await
            });
            assert_eq!(next(&mut client).await["type"], "session.created");
            spawn(consent.clone(), hub.clone()).unwrap();
            let pending = consent.request_consent(request("failure")).unwrap();
            assert_eq!(next(&mut client).await["type"], "consent.required");
            if abandoned {
                let claim = consent
                    .claim_for_session(
                        &pending.id,
                        "session",
                        false,
                        DecisionVia::Click,
                        None,
                        consent.prepare_decision_time().unwrap(),
                    )
                    .unwrap()
                    .unwrap();
                drop(claim);
            } else {
                assert!(consent.approve(&pending.id, None, None).is_err());
            }
            tokio::time::timeout(Duration::from_secs(3), connection)
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert!(consent.pending_snapshot().is_err());
            assert!(consent.try_subscribe_pending_changes().is_err());
            hub.stop();
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn lag_disconnects_clients_and_reconnect_reconciles_then_receives_events() {
        let consent = ConsentManager::default();
        let verifier = StaticTokenVerifier::new().with_token(
            "fixture",
            WsIdentity {
                user_id: "owner".into(),
                session_id: None,
                expires_at: u64::MAX,
            },
        );
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(verifier),
            authorizer: Some(Arc::new(SessionAuthority)),
            pending_consents: Some(consent.clone()),
            ..Default::default()
        }));
        let (server, mut old_client) = tokio::io::duplex(1 << 16);
        let task_hub = hub.clone();
        let old_connection = tokio::spawn(async move {
            task_hub
                .serve_upgraded(server, Some("fixture".into()))
                .await
        });
        assert_eq!(next(&mut old_client).await["type"], "session.created");
        spawn(consent.clone(), hub.clone()).unwrap();
        // Overflow the 64-event queue before this single-thread runtime polls it.
        for n in 0..70 {
            let pending = consent
                .request_consent(request(&format!("lag-{n}")))
                .unwrap();
            assert!(consent.approve(&pending.id, None, None).unwrap());
        }
        tokio::time::timeout(Duration::from_secs(3), old_connection)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let (server, mut client) = tokio::io::duplex(1 << 16);
        let task_hub = hub.clone();
        let connection = tokio::spawn(async move {
            task_hub
                .serve_upgraded(server, Some("fixture".into()))
                .await
        });
        assert_eq!(next(&mut client).await["type"], "session.created");
        write_client_frame(
            &mut client,
            OpCode::Text,
            br#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-consents"}}"#,
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
        let snapshot = next(&mut client).await;
        assert_eq!(snapshot["type"], "consent.pending-snapshot");
        assert!(
            snapshot["payload"]["requests"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let pending = consent.request_consent(request("after-lag")).unwrap();
        let required = next(&mut client).await;
        assert_eq!(required["type"], "consent.required");
        assert_eq!(required["payload"]["id"], pending.id);
        hub.stop();
        client.shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), connection)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn unbound_owner_receives_events_but_foreign_user_does_not() {
        let consent = ConsentManager::default();
        let verifier = StaticTokenVerifier::new()
            .with_token(
                "owner",
                WsIdentity {
                    user_id: "owner".into(),
                    session_id: None,
                    expires_at: u64::MAX,
                },
            )
            .with_token(
                "foreign",
                WsIdentity {
                    user_id: "foreign".into(),
                    session_id: None,
                    expires_at: u64::MAX,
                },
            );
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(verifier),
            authorizer: Some(Arc::new(SessionAuthority)),
            ..Default::default()
        }));
        let (owner_server, mut owner) = tokio::io::duplex(1 << 16);
        let task_hub = hub.clone();
        let owner_task = tokio::spawn(async move {
            task_hub
                .serve_upgraded(owner_server, Some("owner".into()))
                .await
        });
        let (foreign_server, mut foreign) = tokio::io::duplex(1 << 16);
        let task_hub = hub.clone();
        let foreign_task = tokio::spawn(async move {
            task_hub
                .serve_upgraded(foreign_server, Some("foreign".into()))
                .await
        });
        assert_eq!(next(&mut owner).await["type"], "session.created");
        assert_eq!(next(&mut foreign).await["type"], "session.created");
        spawn(consent.clone(), hub.clone()).unwrap();
        let pending = consent.request_consent(request("background")).unwrap();
        let required = next(&mut owner).await;
        assert_eq!(required["type"], "consent.required");
        assert_eq!(required["payload"]["id"], pending.id);
        assert!(consent.approve(&pending.id, None, None).unwrap());
        assert_eq!(next(&mut owner).await["type"], "consent.resolved");
        assert!(
            tokio::time::timeout(
                Duration::from_millis(100),
                read_frame(&mut foreign, 1 << 20)
            )
            .await
            .is_err()
        );
        hub.stop();
        owner.shutdown().await.unwrap();
        foreign.shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(3), owner_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(3), foreign_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn queued_resolved_request_cannot_reappear_after_snapshot() {
        let consent = ConsentManager::default();
        let verifier = StaticTokenVerifier::new().with_token(
            "fixture",
            WsIdentity {
                user_id: "owner".into(),
                session_id: Some("session".into()),
                expires_at: u64::MAX,
            },
        );
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(verifier),
            authorizer: Some(Arc::new(SessionAuthority)),
            pending_consents: Some(consent.clone()),
            ..Default::default()
        }));
        let (server, mut client) = tokio::io::duplex(1 << 16);
        let task_hub = hub.clone();
        let connection = tokio::spawn(async move {
            task_hub
                .serve_upgraded(server, Some("fixture".into()))
                .await
        });
        assert_eq!(next(&mut client).await["type"], "session.created");
        write_client_frame(
            &mut client,
            OpCode::Text,
            br#"{"type":"subscribe","sessionId":"session"}"#,
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
        assert_eq!(next(&mut client).await["payload"]["subscribed"], true);
        spawn(consent.clone(), hub.clone()).unwrap();
        // This runtime cannot poll the bridge between request and resolution.
        let request = consent.request_consent(request("queued")).unwrap();
        assert!(consent.approve(&request.id, None, None).unwrap());
        write_client_frame(
            &mut client,
            OpCode::Text,
            br#"{"type":"resource.subscribe","payload":{"resource":"root:/pending-consents"}}"#,
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
        let first = next(&mut client).await;
        let second = next(&mut client).await;
        let kinds = [
            first["type"].as_str().unwrap(),
            second["type"].as_str().unwrap(),
        ];
        assert!(kinds.contains(&"consent.resolved"));
        assert!(kinds.contains(&"consent.pending-snapshot"));
        let snapshot = if first["type"] == "consent.pending-snapshot" {
            first
        } else {
            second
        };
        assert!(
            snapshot["payload"]["requests"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        hub.stop();
        client.shutdown().await.unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(3), connection)
            .await
            .unwrap();
    }

    #[tokio::test(flavor = "current_thread")]
    async fn startup_replays_pending_and_captures_transition_before_first_poll() {
        let verifier = StaticTokenVerifier::new().with_token(
            "fixture",
            WsIdentity {
                user_id: "owner".into(),
                session_id: Some("session".into()),
                expires_at: u64::MAX,
            },
        );
        let hub = Arc::new(WsHub::new(WsHubConfig {
            token_verifier: Arc::new(verifier),
            authorizer: Some(Arc::new(SessionAuthority)),
            ..Default::default()
        }));
        let (server, mut client) = tokio::io::duplex(1 << 16);
        let task_hub = hub.clone();
        let connection = tokio::spawn(async move {
            task_hub
                .serve_upgraded(server, Some("fixture".into()))
                .await
        });
        assert_eq!(next(&mut client).await["type"], "session.created");
        write_client_frame(
            &mut client,
            OpCode::Text,
            br#"{"type":"subscribe","sessionId":"session"}"#,
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
        assert_eq!(next(&mut client).await["payload"]["subscribed"], true);
        let consent = ConsentManager::default();
        let old = consent.request_consent(request("before-start")).unwrap();
        spawn(consent.clone(), hub.clone()).unwrap();
        // The single-thread runtime cannot poll the bridge between these calls.
        let new = consent.request_consent(request("after-start")).unwrap();
        let first = next(&mut client).await;
        let second = next(&mut client).await;
        assert_eq!(first["type"], "consent.required");
        assert_eq!(first["payload"]["id"], old.id);
        assert_eq!(second["type"], "consent.required");
        assert_eq!(second["payload"]["id"], new.id);
        hub.stop();
        client.shutdown().await.unwrap();
        let _ = tokio::time::timeout(Duration::from_secs(3), connection)
            .await
            .unwrap();
    }
}
