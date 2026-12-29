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
                .send_data(
                    &registration,
                    BTreeMap::new(),
                    Some("60s"),
                    false,
                    DispatchCheck::Registration
                )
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
            .send_data(
                &old,
                BTreeMap::new(),
                Some("60s"),
                false,
                DispatchCheck::Registration,
            )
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
    let event = test_clear();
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
            sink: Some(Arc::new(MobilePushAttentionSink(push.clone()))),
            spawn: Box::new(move |delivery| schedule.send(delivery).unwrap()),
        }),
    )
    .unwrap();
    let mut question = InputRequest {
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
    assert!(waits.snapshot().await.is_some());
    deliveries.try_recv().unwrap().await.unwrap();

    question.id = "settled".into();
    waits.question_requested(&question);
    assert!(waits.snapshot().await.is_some());
    let credential_gate = push.token.lock().await;
    let mut queued = deliveries.try_recv().unwrap();
    let capacity = push.sends.available_permits();
    // A held send permit confirms the raise has listed devices and reached the
    // credential wait. Settle the receipt before releasing that wait.
    tokio::select! {
        result = &mut queued => panic!("Raise finished before credentials were ready: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(3), async {
            while push.sends.available_permits() == capacity {
                tokio::task::yield_now().await;
            }
        }) => result.expect("raise did not reach the credential wait"),
    }
    waits.question_resolved(&question.id, true);
    waits.question_requested(&question);
    assert!(waits.snapshot().await.is_some());

    drop(credential_gate);
    queued.await.unwrap();
    assert_eq!(requests.lock().unwrap().len(), 2);
    deliveries.try_recv().unwrap().await.unwrap();
    assert!(matches!(
        deliveries.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));

    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 4);
    for (batch, kind, key) in [
        (&calls[..2], "attention.raised", "question:q"),
        (&calls[2..], "attention.cleared", "question:settled"),
    ] {
        let mut tokens = Vec::new();
        for call in batch {
            let message = &call["message"];
            tokens.push(message["token"].as_str().unwrap());
            assert_eq!(message["data"]["type"], kind);
            assert_eq!(message["data"]["key"], key);
        }
        tokens.sort_unstable();
        assert_eq!(tokens, ["phone", "watch"]);
    }
    let item: Value =
        serde_json::from_str(calls[0]["message"]["data"]["item"].as_str().unwrap()).unwrap();
    assert_eq!(item["link"], "/?session=session&question=q");
    assert_eq!(item["requestId"], "q");
    assert_eq!(calls[2]["message"]["data"]["reason"], "answered");
}

#[tokio::test]
async fn queued_attention_requires_an_unread_external_receipt_for_the_owner_and_a_live_expiry() {
    use crate::services::attention::AttentionSink;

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
    push.register("phone", "alice", "phone-token")
        .await
        .unwrap();
    push.register("other", "bob", "other-token").await.unwrap();

    let mut item = test_attention();
    let sink = MobilePushAttentionSink(push.clone());
    sink.raised(&item).unwrap().unwrap().await.unwrap();
    push.database
        .run(|db| {
            assert!(notification_delivery::track(db, "bob", "consent:fixture")?);
            Ok(())
        })
        .await
        .unwrap();
    sink.raised(&item).unwrap().unwrap().await.unwrap();
    push.database
        .run(|db| {
            assert!(notification_delivery::track(
                db,
                "alice",
                "consent:fixture"
            )?);
            Ok(())
        })
        .await
        .unwrap();
    item.data.expires_at = Some("1970-01-01T00:00:00.000Z".into());
    sink.raised(&item).unwrap().unwrap().await.unwrap();
    item.data.expires_at = Some("1970-01-01T00:00:10.000Z".into());

    let dismissed = sink.raised(&item).unwrap().unwrap();
    push.database
        .run(|db| {
            assert!(notification_delivery::read(db, "alice", "consent:fixture")?);
            Ok(())
        })
        .await
        .unwrap();
    dismissed.await.unwrap();
    assert!(requests.lock().unwrap().is_empty());

    // The explicit push test has no receipt in the ledger.
    push.send_attention(&item).await.unwrap();
    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["message"]["token"], "phone-token");
    assert_eq!(calls[0]["message"]["android"]["ttl"], "10s");
}

type Messages = Arc<std::sync::Mutex<Vec<Value>>>;

async fn chat_fixture() -> (MobilePushService, Messages, Map<String, Value>) {
    let calls = Messages::default();
    let captured = calls.clone();
    let push = service(Arc::new(move |request| {
        assert!(matches!(request.endpoint, PushEndpoint::Fcm { .. }));
        let body: Value = serde_json::from_str(&request.body).unwrap();
        captured.lock().unwrap().push(body["message"].clone());
        Box::pin(async {
            Ok(PushResponse {
                status: 200,
                body: json!({}),
            })
        })
    }));
    cached(&push).await;
    push.register("phone", "alice", "phone-token")
        .await
        .unwrap();
    push.register("other", "bob", "other-token").await.unwrap();
    push.database
        .run(|db| {
            db.execute_batch(
                "CREATE TABLE sessions(id TEXT PRIMARY KEY, user_id TEXT, status TEXT);
            INSERT INTO sessions VALUES('chat','alice','active');",
            )?;
            let state = json!({"id":"result","sessionId":"chat","replaceId":"chat-complete:chat",
            "read":false, "body":"private preview"});
            super::super::chat_notifications::ChatNotificationsService::new(Some(
                super::super::json_state::SessionStateService::new(db),
            ))
            .set("alice", &state)?;
            Ok(())
        })
        .await
        .unwrap();
    let payload = json!({"id":"result","sessionId":"chat","replaceId":"chat-complete:chat",
        "title":"Ready","body":"private preview","link":"/?session=chat"});
    (push, calls, payload.as_object().unwrap().clone())
}

// Stop after device selection and before the final database lookup.
async fn change_while_queued(
    push: &MobilePushService,
    send: impl Future<Output = Result<()>>,
    sql: &'static str,
) {
    with_credential_wait(push, send, async {
        push.database
            .run(move |db| {
                db.execute_batch(sql)?;
                Ok(())
            })
            .await
            .unwrap();
    })
    .await;
}

async fn with_credential_wait(
    push: &MobilePushService,
    send: impl Future<Output = Result<()>>,
    change: impl Future<Output = ()>,
) {
    let gate = push.token.lock().await;
    let capacity = push.sends.available_permits();
    tokio::pin!(send);
    tokio::select! {
        result = &mut send => panic!("send finished before credential wait: {result:?}"),
        result = tokio::time::timeout(Duration::from_secs(3), async {
            while push.sends.available_permits() == capacity {
                tokio::task::yield_now().await;
            }
        }) => result.expect("send did not reach credential wait"),
    }
    change.await;
    drop(gate);
    send.await.unwrap();
}

#[tokio::test]
async fn queued_chat_preserves_payload_and_read_sync_without_storing_preview() {
    let (push, calls, payload) = chat_fixture().await;
    push.send_saved_chat("alice", &payload).await.unwrap();
    change_while_queued(
        &push,
        push.send_saved_chat("alice", &payload),
        "UPDATE session_state SET value=json_set(value,'$.state.read',json('true'))",
    )
    .await;
    push.send_chat_notification_read("alice", "result", "chat", "chat-complete:chat")
        .await
        .unwrap();
    push.database
        .run(|db| {
            let raw: String =
                db.query_row("SELECT value FROM session_state", [], |row| row.get(0))?;
            assert!(!raw.contains("private preview"));
            assert_eq!(
                serde_json::from_str::<Value>(&raw).unwrap()["state"]["read"],
                true
            );
            Ok(())
        })
        .await
        .unwrap();
    let messages = calls.lock().unwrap();
    assert_eq!(messages.len(), 2);
    for message in messages.iter() {
        assert_eq!(message["token"], "phone-token");
        for key in ["id", "sessionId", "replaceId"] {
            assert_eq!(message["data"][key], payload[key]);
        }
    }
    assert_eq!(messages[0]["data"]["type"], "chat.completed");
    assert_eq!(messages[0]["data"]["link"], payload["link"]);
    assert_eq!(messages[0]["data"]["body"], payload["body"]);
    assert_eq!(messages[1]["data"]["type"], "chat.notification-read");
    assert!(messages[1]["data"].get("body").is_none());
}

#[tokio::test]
async fn queued_chat_requires_the_current_receipt_and_owner() {
    for sql in [
        "UPDATE sessions SET status='deleted'",
        "UPDATE sessions SET user_id='bob'",
        "DELETE FROM sessions",
        "UPDATE session_state SET value=json_set(value,'$.userId','bob')",
        "UPDATE session_state SET value=json_set(value,'$.state.id','newer')",
        "UPDATE session_state SET value=json_set(value,'$.state.replaceId','other')",
        "UPDATE session_state SET value=json_set(value,'$.state.sessionId','other')",
        "UPDATE session_state SET value=json_set(value,'$.state.read',0)",
        "UPDATE session_state SET value='invalid'",
        "DELETE FROM session_state",
        "DROP TABLE session_state",
    ] {
        let (push, calls, payload) = chat_fixture().await;
        change_while_queued(&push, push.send_saved_chat("alice", &payload), sql).await;
        assert!(calls.lock().unwrap().is_empty(), "{sql}");
        assert_eq!(push.list("alice").await.unwrap().len(), 1);
    }
    let (push, calls, mut payload) = chat_fixture().await;
    payload.insert("replaceId".into(), json!("other"));
    push.send_saved_chat("alice", &payload).await.unwrap();
    payload.remove("sessionId");
    assert!(push.send_saved_chat("alice", &payload).await.is_err());
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(
        push.send_chat_completed("alice", &payload).await.unwrap(),
        1
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn queued_chat_and_read_reject_changed_registrations() {
    for (sql, owner, token) in [
        (
            "UPDATE mobile_push_registrations SET enabled=0 WHERE device_id='phone'",
            "alice",
            None,
        ),
        (
            "DELETE FROM mobile_push_registrations WHERE device_id='phone'",
            "alice",
            None,
        ),
        (
            "UPDATE mobile_push_registrations SET user_id='bob' WHERE device_id='phone'",
            "bob",
            Some("phone-token"),
        ),
        (
            "UPDATE mobile_push_registrations SET token='new' WHERE device_id='phone'",
            "alice",
            Some("new"),
        ),
    ] {
        for read in [false, true] {
            let (push, calls, payload) = chat_fixture().await;
            let send = async {
                if read {
                    push.send_chat_notification_read(
                        "alice",
                        "result",
                        "chat",
                        "chat-complete:chat",
                    )
                    .await
                } else {
                    push.send_saved_chat("alice", &payload).await
                }
            };
            change_while_queued(&push, send, sql).await;
            assert!(calls.lock().unwrap().is_empty(), "{sql}, read={read}");
            let rows = push.list(owner).await.unwrap();
            let phone = rows.iter().find(|row| row.device_id == "phone");
            assert_eq!(phone.map(|row| row.token.as_str()), token);
        }
    }
}

#[tokio::test]
async fn queued_user_push_requires_the_exact_unread_owner_delivery() {
    let (push, calls, _) = chat_fixture().await;
    let notice = json!({"id":"thread-result","title":"Thread finished","body":"review",
        "synchronized":true,"link":"/threads?threadId=t"});
    let payload = notice.as_object().unwrap().clone();
    push.database
        .run(move |db| {
            assert!(notification_delivery::publish(
                db,
                "bob",
                "thread-result",
                &notice
            )?);
            Ok(())
        })
        .await
        .unwrap();
    push.send_saved_user_notification("alice", payload.clone())
        .await
        .unwrap();
    assert!(calls.lock().unwrap().is_empty());

    let saved = Value::Object(payload.clone());
    push.database
        .run(move |db| {
            assert!(notification_delivery::publish(
                db,
                "alice",
                "thread-result",
                &saved
            )?);
            Ok(())
        })
        .await
        .unwrap();
    push.send_saved_user_notification("alice", payload.clone())
        .await
        .unwrap();
    {
        let mut sent = calls.lock().unwrap();
        assert_eq!(sent.len(), 1);
        let message = sent.pop().unwrap();
        assert_eq!(message["token"], "phone-token");
        assert_eq!(message["data"]["synchronized"], "true");
        for key in ["id", "title", "body", "link"] {
            assert_eq!(message["data"][key], payload[key]);
        }
    }

    // A real read while credentials are unavailable keeps the delivery ID.
    let send = push.send_saved_user_notification("alice", payload.clone());
    with_credential_wait(&push, send, async {
        push.database
            .run(|db| {
                assert!(notification_delivery::read(db, "alice", "thread-result")?);
                Ok(())
            })
            .await
            .unwrap();
    })
    .await;
    assert!(calls.lock().unwrap().is_empty());
    push.database
        .run(move |db| {
            assert!(!notification_delivery::publish(
                db,
                "alice",
                "thread-result",
                &Value::Object(payload)
            )?);
            assert!(
                notification_delivery::visible(db, "alice")?[0]
                    .get("notification")
                    .is_none()
            );
            Ok(())
        })
        .await
        .unwrap();
    push.send_chat_notification_read("alice", "thread-result", "", "thread-result")
        .await
        .unwrap();
    assert_eq!(
        calls.lock().unwrap()[0]["data"]["type"],
        "chat.notification-read"
    );
}

#[tokio::test]
async fn queued_user_push_rejects_replaced_expired_or_unavailable_receipts() {
    for sql in [
        "UPDATE session_state SET value=json_set(value,'$[0].notification.body','changed') WHERE key='notification.delivery'",
        "UPDATE session_state SET value=json_set(value,'$[0].createdAt',0) WHERE key='notification.delivery'",
        "UPDATE session_state SET value=json_set(value,'$[0].external',json('true')) WHERE key='notification.delivery'",
        "DELETE FROM session_state WHERE key='notification.delivery'",
        "UPDATE mobile_push_registrations SET user_id='bob' WHERE device_id='phone'",
        "DROP TABLE session_state",
    ] {
        let (push, calls, _) = chat_fixture().await;
        let notice =
            json!({"id":"team","title":"Update","body":"briefing","link":"/chat?sessionId=s"});
        let payload = notice.as_object().unwrap().clone();
        push.database
            .run(move |db| {
                assert!(notification_delivery::publish(
                    db, "alice", "team", &notice
                )?);
                Ok(())
            })
            .await
            .unwrap();
        change_while_queued(
            &push,
            push.send_saved_user_notification("alice", payload),
            sql,
        )
        .await;
        assert!(calls.lock().unwrap().is_empty(), "{sql}");
    }
}

#[tokio::test]
async fn independent_alarm_and_raise_keep_payloads_without_receipts() {
    let (push, calls, _) = chat_fixture().await;
    assert_eq!(
        push.schedule_alarm("alice", "alarm", 1.0, "title", "body")
            .await
            .unwrap(),
        1
    );
    let item = test_attention();
    push.send_attention(&item).await.unwrap();
    let messages = calls.lock().unwrap();
    assert_eq!(messages.len(), 2);
    assert!(
        messages
            .iter()
            .all(|message| message["token"] == "phone-token")
    );
    assert_eq!(
        messages[0]["data"],
        json!({"type":"alarm.schedule","id":"alarm","at":"1","title":"title","body":"body"})
    );
    assert_eq!(messages[0]["android"]["ttl"], "86400s");
    assert_eq!(messages[1]["data"]["type"], "attention.raised");
    assert_eq!(
        messages[1]["data"]["item"],
        serde_json::to_string(&item).unwrap()
    );
    assert_eq!(messages[1]["android"]["ttl"], "10s");
}

#[tokio::test]
async fn independent_pushes_require_a_current_device_without_a_receipt() {
    for kind in ["alarm", "completion", "raise", "clear"] {
        let (push, calls, payload) = chat_fixture().await;
        let send = async {
            match kind {
                "alarm" => push
                    .schedule_alarm("alice", "alarm", 1.0, "title", "body")
                    .await
                    .map(|_| ()),
                "completion" => push
                    .send_chat_completed("alice", &payload)
                    .await
                    .map(|_| ()),
                "raise" => push.send_attention(&test_attention()).await,
                _ => {
                    let mut event = test_clear();
                    event.resolved_by = None;
                    push.send_attention_cleared(&event).await
                }
            }
        };
        change_while_queued(
            &push,
            send,
            "UPDATE mobile_push_registrations SET token='new' WHERE device_id='phone'",
        )
        .await;
        assert!(calls.lock().unwrap().is_empty(), "{kind}");
        assert_eq!(push.list("alice").await.unwrap()[0].token, "new");
    }
}

fn test_attention() -> AttentionItem {
    use super::super::attention::{AttentionData, AttentionKind};
    AttentionItem {
        key: "consent:fixture".into(),
        data: AttentionData {
            agent: Default::default(),
            kind: AttentionKind::Consent,
            request_id: "fixture".into(),
            session_id: "session".into(),
            title: "Review needed".into(),
            body: "A tool is waiting for approval".into(),
            urgent: true,
            actions: Vec::new(),
            link: "/?session=session&consent=fixture".into(),
            detail: None,
            expires_at: Some("1970-01-01T00:00:10.000Z".into()),
        },
        user_id: Some("alice".into()),
        created_at: "1970-01-01T00:00:00.000Z".into(),
    }
}

fn test_clear() -> AttentionCleared {
    AttentionCleared {
        key: "question:q".into(),
        kind: super::super::attention::AttentionKind::Question,
        request_id: "q".into(),
        session_id: "session".into(),
        user_id: Some("alice".into()),
        reason: super::super::attention::AttentionClearedReason::Answered,
        resolved_by: Some("phone".into()),
        cleared_at: "1970-01-01T00:00:00.000Z".into(),
    }
}
