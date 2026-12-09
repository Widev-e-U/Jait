//! Actual completion service payloads versus live TypeScript; no external transport.
#[path = "../src/internal_driver.rs"]
mod internal_driver;
use jait_gateway::{
    db::worker::DatabaseWorker,
    runtime::blocking::BlockingLane,
    services::mobile_push::{
        FirebaseServiceAccount, MobilePushService, PushEndpoint, PushResponse, PushTransport,
    },
};
use serde_json::{Value, json};
use std::{
    num::NonZeroU16,
    path::PathBuf,
    sync::{Arc, Mutex},
};

fn notification(extra: Value) -> Value {
    let mut value = json!({"id":"completion","title":"Ready","body":"Done"});
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    value
}

async fn compare(cases: Vec<Value>) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let expected = internal_driver::call(
        &root,
        &root.join(".jait/artifacts/gateway-rust/mobile-push/contracts"),
        json!({"version":1,"calls":[{"op":"nativemobilepush.payloads","cases":cases}]}),
        &|| false,
    )
    .unwrap();
    let expected = &expected[0];
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE mobile_push_registrations(device_id TEXT PRIMARY KEY,user_id TEXT NOT NULL,token TEXT NOT NULL UNIQUE,platform TEXT,enabled INTEGER,created_at TEXT,updated_at TEXT,last_seen_at TEXT);").unwrap();
    let database = DatabaseWorker::new(db, NonZeroU16::new(16).unwrap()).unwrap();
    let messages = Arc::new(Mutex::new(Vec::<Value>::new()));
    let captured = messages.clone();
    let transport: PushTransport = Arc::new(move |request| match request.endpoint {
        PushEndpoint::OAuth => Box::pin(async {
            Ok(PushResponse {
                status: 200,
                body: json!({"access_token":"fixture-token","expires_in":3600}),
            })
        }),
        PushEndpoint::Fcm { project_id } => {
            assert_eq!(project_id, "fixture");
            assert_eq!(request.bearer.as_deref(), Some("fixture-token"));
            let body: Value = serde_json::from_str(&request.body).unwrap();
            assert_eq!(body["message"]["token"], "owner-token");
            assert!(
                body["message"]["data"]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(Value::is_string)
            );
            captured.lock().unwrap().push(body);
            Box::pin(async {
                Ok(PushResponse {
                    status: 200,
                    body: json!({}),
                })
            })
        }
    });
    let service = MobilePushService::new(
        database.clone(),
        Some(FirebaseServiceAccount {
            project_id: "fixture".into(),
            client_email: "fixture@example.invalid".into(),
            private_key: expected["privateKey"].as_str().unwrap().into(),
        }),
        transport,
        Arc::new(|| 0),
        BlockingLane::new(NonZeroU16::new(1).unwrap()),
    );
    service
        .register("owner-phone", "owner", "owner-token")
        .await
        .unwrap();
    service
        .register("other-phone", "other", "other-token")
        .await
        .unwrap();
    for (case, expected) in cases.iter().zip(expected["results"].as_array().unwrap()) {
        assert_eq!(
            service
                .send_chat_completed("owner", case.as_object().unwrap())
                .await
                .unwrap(),
            1
        );
        let actual = std::mem::take(&mut *messages.lock().unwrap());
        assert_eq!(actual.len(), 1);
        assert_eq!(&actual[0], expected, "notification={case}");
    }
    database.shutdown().await.unwrap();
}

#[tokio::test]
async fn completion_context_and_flat_agent_identity_match_the_reference() {
    compare(vec![
        notification(json!({})),
        notification(json!({
            "link":"/chat?sessionId=s&projectId=p","replaceId":"chat-complete:s","sessionId":"s",
            "synchronized":true,"agentId":"agent-1","agentName":"Engineer",
            "agentRole":"Developer","agentAvatar":"Orbit"
        })),
        notification(json!({
            "synchronized":false,"agentId":"","agentName":"","agentRole":"","agentAvatar":"",
            "link":"","replaceId":"","sessionId":""
        })),
        notification(json!({
            "agentId":" agent-id ","agentName":"\u{4e2d}\u{1f980}",
            "agentRole":" ","agentAvatar":"Orbit"
        })),
    ])
    .await;
}

#[tokio::test]
async fn messenger_references_and_javascript_timestamp_strings_match_the_reference() {
    let mut cases = vec![notification(json!({
        "roomId":"!room:test","eventId":"$photo","imageAvailable":true,
        "groupSender":"Contact","groupSenderId":"@contact:test","timestamp":1234,
        "link":"/messenger?roomId=!room%3Atest"
    }))];
    for timestamp in [
        json!(0),
        json!(-0.0),
        json!(-123),
        json!(1.25),
        json!(1e-7),
        json!(1e21),
        json!(9007199254740993_u64),
    ] {
        cases.push(notification(json!({"timestamp":timestamp})));
    }
    cases.push(notification(json!({
        "roomId":"","eventId":"","imageAvailable":false,"groupSender":"","groupSenderId":""
    })));
    compare(cases).await;
}

#[tokio::test]
async fn omitted_optional_metadata_and_unknown_properties_do_not_leak_into_push_data() {
    compare(vec![
        notification(json!({
            "synchronized":null,"agentId":null,"agentName":null,"agentRole":null,"agentAvatar":null,
            "roomId":null,"eventId":null,"imageAvailable":null,"timestamp":null,
            "groupSender":null,"groupSenderId":null
        })),
        notification(json!({
            "synchronized":true,"imageAvailable":true,
            "attachment":{"url":"mxc://fixture/private","file":{"key":"fixture-only"}},
            "accessToken":"fixture-not-for-forwarding","includeToast":true,"kind":"completion",
            "arbitrary":"not part of the FCM payload"
        })),
        json!({"id":"","title":"","body":""}),
    ])
    .await;
}
