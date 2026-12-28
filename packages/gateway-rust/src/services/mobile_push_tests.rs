use super::*;
use std::num::NonZeroU16;
fn database() -> DatabaseWorker {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    connection.execute_batch("CREATE TABLE mobile_push_registrations(device_id TEXT PRIMARY KEY,user_id TEXT NOT NULL,token TEXT NOT NULL UNIQUE,platform TEXT,enabled INTEGER,created_at TEXT,updated_at TEXT,last_seen_at TEXT);").unwrap();
    connection
        .execute_batch(
            "CREATE TABLE session_state(session_id TEXT NOT NULL, key TEXT NOT NULL,
             value TEXT, updated_at TEXT NOT NULL, PRIMARY KEY(session_id, key));",
        )
        .unwrap();
    DatabaseWorker::new(connection, NonZeroU16::new(16).unwrap()).unwrap()
}
fn service(transport: PushTransport) -> MobilePushService {
    MobilePushService::new(
        database(),
        Some(FirebaseServiceAccount {
            project_id: "fixture".into(),
            client_email: "fixture@example.test".into(),
            private_key: "unused test key".into(),
        }),
        transport,
        Arc::new(|| 0),
        BlockingLane::new(NonZeroU16::new(1).unwrap()),
    )
}
async fn cached(service: &MobilePushService) {
    *service.token.lock().await = Some(AccessToken {
        value: "fixture-token".into(),
        expires_at: 1_000_000,
    });
}
#[tokio::test]
async fn registration_is_owner_scoped_and_token_move_is_atomic() {
    let service = service(Arc::new(|_| {
        Box::pin(async { panic!("unexpected network effect") })
    }));
    service.register("phone", "alice", "old").await.unwrap();
    assert!(!service.unregister("phone", "bob").await.unwrap());
    assert!(service.list("bob").await.unwrap().is_empty());
    service.register("watch", "alice", "old").await.unwrap();
    let rows = service.list("alice").await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].device_id, "watch");
    assert!(service.unregister("watch", "alice").await.unwrap());
}
fn fcm_error(code: &str) -> Value {
    json!({"error":{"details":[{
        "@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError",
        "errorCode":code
    }]}})
}
#[test]
fn response_body_keeps_only_the_confirmed_retirement_signal() {
    let mut dirty = fcm_error("UNREGISTERED");
    dirty["error"]["message"] = json!("provider-only diagnostic");
    dirty["error"]["details"][0]["token"] = json!("stale-token");
    assert_eq!(
        decode_response_body(404, &serde_json::to_vec(&dirty).unwrap()).unwrap(),
        fcm_error("UNREGISTERED")
    );
    let mut unrelated = fcm_error("UNREGISTERED");
    unrelated["error"]["details"][0]["@type"] = json!("not-the-fcm-error-type");
    for (status, body) in [
        (404, serde_json::to_vec(&unrelated).unwrap()),
        (404, b"not-json".to_vec()),
        (400, serde_json::to_vec(&dirty).unwrap()),
    ] {
        assert_eq!(decode_response_body(status, &body).unwrap(), Value::Null);
    }
}
#[tokio::test]
async fn delivery_retires_only_confirmed_unregistered_tokens() {
    let service = service(Arc::new(|request| {
        assert!(matches!(request.endpoint, PushEndpoint::Fcm { .. }));
        let body: Value = serde_json::from_str(&request.body).unwrap();
        let response = match body["message"]["token"].as_str().unwrap() {
            "invalid" => PushResponse {
                status: 400,
                body: fcm_error("UNREGISTERED"),
            },
            "generic" => PushResponse {
                status: 404,
                body: json!({"error":{"message":"Not found"}}),
            },
            "other" => PushResponse {
                status: 404,
                body: fcm_error("INVALID_ARGUMENT"),
            },
            "stale" => PushResponse {
                status: 404,
                body: fcm_error("UNREGISTERED"),
            },
            token => panic!("unexpected fixture token: {token}"),
        };
        Box::pin(async move { Ok(response) })
    }));
    cached(&service).await;
    for token in ["invalid", "generic", "other", "stale"] {
        let registration = service.register(token, "alice", token).await.unwrap();
        assert!(
            service
                .send_data(&registration, BTreeMap::new(), Some("60s"), false)
                .await
                .is_err()
        );
    }
    let mut remaining: Vec<_> = service
        .list("alice")
        .await
        .unwrap()
        .into_iter()
        .map(|row| row.token)
        .collect();
    remaining.sort_unstable();
    assert_eq!(remaining, ["generic", "invalid", "other"]);
}
#[tokio::test]
async fn stale_delivery_failure_cannot_delete_rotated_registration() {
    let entered = Arc::new(tokio::sync::Notify::new());
    let released = Arc::new(tokio::sync::Notify::new());
    let start = entered.clone();
    let finish = released.clone();
    let transport: PushTransport = Arc::new(move |request| {
        assert!(matches!(request.endpoint, PushEndpoint::Fcm { .. }));
        let start = start.clone();
        let finish = finish.clone();
        Box::pin(async move {
            start.notify_one();
            finish.notified().await;
            Ok(PushResponse {
                status: 404,
                body: fcm_error("UNREGISTERED"),
            })
        })
    });
    let service = Arc::new(service(transport));
    cached(&service).await;
    let old = service.register("phone", "alice", "old").await.unwrap();
    let pending = service.clone();
    let delivery = tokio::spawn(async move {
        pending
            .send_data(&old, BTreeMap::new(), Some("60s"), false)
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    service.register("phone", "alice", "new").await.unwrap();
    released.notify_one();
    assert!(delivery.await.unwrap().is_err());
    let rows = service.list("alice").await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].token, "new");
}
#[tokio::test]
async fn revoked_attention_excludes_resolving_device_and_preserves_payload() {
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = requests.clone();
    let service = service(Arc::new(move |request| {
        captured
            .lock()
            .unwrap()
            .push(serde_json::from_str::<Value>(&request.body).unwrap());
        Box::pin(async {
            Ok(PushResponse {
                status: 200,
                body: json!({}),
            })
        })
    }));
    cached(&service).await;
    service
        .register("phone", "alice", "phone-token")
        .await
        .unwrap();
    service
        .register("watch", "alice", "watch-token")
        .await
        .unwrap();
    service
        .register("other", "bob", "other-token")
        .await
        .unwrap();
    let event = AttentionCleared {
        key: "question:q".into(),
        kind: super::super::attention::AttentionKind::Question,
        request_id: "q".into(),
        session_id: "session".into(),
        user_id: Some("alice".into()),
        reason: super::super::attention::AttentionClearedReason::Answered,
        resolved_by: Some("phone".into()),
        cleared_at: "1970-01-01T00:00:00.000Z".into(),
    };
    service.send_attention_cleared(&event).await.unwrap();
    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["message"]["token"], "watch-token");
    assert_eq!(calls[0]["message"]["data"]["type"], "attention.cleared");
    assert_eq!(calls[0]["message"]["data"]["reason"], "answered");
    assert_eq!(calls[0]["message"]["android"]["ttl"], "60s");
}

#[tokio::test]
async fn session_waits_deliver_owner_pushes_and_suppress_read_raises() {
    use crate::runtime::session_waits_host::{AttentionHost, HubAttention, SessionWaits};
    use crate::services::input_requests::InputRequest;

    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = requests.clone();
    let push = Arc::new(service(Arc::new(move |request| {
        assert!(matches!(request.endpoint, PushEndpoint::Fcm { .. }));
        captured
            .lock()
            .unwrap()
            .push(serde_json::from_str::<Value>(&request.body).unwrap());
        Box::pin(async {
            Ok(PushResponse {
                status: 200,
                body: json!({}),
            })
        })
    })));
    cached(&push).await;
    for (device, owner) in [("phone", "alice"), ("watch", "alice"), ("other", "bob")] {
        push.register(device, owner, device).await.unwrap();
    }

    let (schedule, mut deliveries) = tokio::sync::mpsc::unbounded_channel();
    let waits = SessionWaits::spawn(
        Arc::new(|_, _| {}),
        Some(AttentionHost {
            transport: Box::new(HubAttention {
                hub: std::sync::Weak::new(),
                database: push.database.clone(),
                runtime: tokio::runtime::Handle::current(),
            }),
            sink: Some(Arc::new(MobilePushAttentionSink(push))),
            spawn: Box::new(move |delivery| schedule.send(delivery).unwrap()),
        }),
    )
    .unwrap();
    let question = InputRequest {
        id: "q".into(),
        session_id: "session".into(),
        user_id: Some("alice".into()),
        requested_by: None,
        title: "Input needed".into(),
        created_at: "1970-01-01T00:00:00.000Z".into(),
        expires_at: None,
        status: "pending".into(),
        details: serde_json::Map::new(),
    };
    waits.question_requested(&question);
    waits.question_resolved(&question.id, true);
    waits.question_requested(&question);
    // The snapshot is queued after all three transitions on the registry thread.
    assert!(waits.snapshot().await.is_some());
    for _ in 0..2 {
        deliveries.try_recv().unwrap().await.unwrap();
    }
    assert!(matches!(
        deliveries.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));

    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 4);
    for (batch, kind) in calls
        .as_chunks::<2>()
        .0
        .iter()
        .zip(["attention.raised", "attention.cleared"])
    {
        let mut tokens = Vec::new();
        for call in batch {
            let message = &call["message"];
            tokens.push(message["token"].as_str().unwrap());
            assert_eq!(message["data"]["type"], kind);
            assert_eq!(message["data"]["key"], "question:q");
        }
        tokens.sort_unstable();
        assert_eq!(tokens, ["phone", "watch"]);
    }
    assert_eq!(calls[2]["message"]["data"]["reason"], "answered");
}
