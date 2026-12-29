use futures_util::{SinkExt, StreamExt};
use jait_gateway::config::GatewayConfig;
use jait_gateway::runtime::application::{Application, ApplicationConfig};
use jait_gateway::services::input_requests::QuestionInput;
use serde_json::{Value, json};
use std::num::NonZeroUsize;
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[tokio::test]
async fn question_snapshot_keeps_internal_questions_out_of_an_accessible_session() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("question-snapshot-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&directory).unwrap();
    let directory = directory.canonicalize().unwrap();
    let mut app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        ApplicationConfig {
            database_path: directory.join("gateway.sqlite"),
            project_root: directory.clone(),
            jwt_secret: "offline-question-snapshot-fixture".into(),
            cors_origin: String::new(),
            auth_origin: None,
            auth_oidc: None,
            web_root: None,
            health: None,
        },
    )
    .await
    .unwrap();
    app.mount_websocket(
        jait_gateway::ws::WsHubConfig::default(),
        NonZeroUsize::new(8).unwrap(),
        Duration::from_secs(5),
    )
    .unwrap();
    let questions = app.user_questions();
    let address = app.local_addr().unwrap();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(app.serve(async move {
        let _ = stopped.await;
    }));

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let owner: Value = client
        .post(format!("http://{address}/api/auth/register"))
        .json(&json!({"username": "fixture-owner", "password": "synthetic-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let user = owner["user"]["id"].as_str().unwrap();
    let session: Value = client
        .post(format!("http://{address}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    let ask = |owner: Option<&str>| {
        questions.ask(QuestionInput {
            session_id: session_id.into(),
            user_id: owner.map(str::to_owned),
            ..Default::default()
        })
    };
    let owned = ask(Some(user));
    let mut internal = ask(None);
    let (mut socket, _) = connect_async(format!("ws://{address}/ws?token={token}"))
        .await
        .unwrap();
    socket
        .send(Message::Text(
            json!({"type": "resource.subscribe", "payload": {"resource": "root:/pending-questions"}})
                .to_string()
                .into(),
        ))
        .await
        .unwrap();

    let snapshot = tokio::time::timeout(Duration::from_secs(8), async {
        while let Some(message) = socket.next().await {
            if let Message::Text(text) = message.unwrap() {
                let frame: Value = serde_json::from_str(&text).unwrap();
                if frame["type"] == "user-question.pending-snapshot" {
                    return frame["payload"]["requests"].clone();
                }
            }
        }
        panic!("socket closed before pending-question snapshot");
    })
    .await
    .expect("pending-question snapshot timed out");
    assert_eq!(snapshot, json!([{"id": owned.id, "sessionId": session_id}]));
    assert!(matches!(
        internal.result.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));
    assert!(questions.cancel(&internal.id, None));
    assert_eq!(internal.result.await.unwrap(), None);

    drop(socket);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(8), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    std::fs::remove_dir_all(directory).unwrap();
}
