//! Black-box check: a pending user question is listed, owner-scoped, answerable and cancellable over HTTP.
use jait_gateway::config::GatewayConfig;
use jait_gateway::runtime::application::{Application, ApplicationConfig};
use jait_gateway::services::input_requests::QuestionInput;
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn pending_questions_are_answered_and_cancelled_by_their_owner_only() {
    let dir = std::env::temp_dir().join(format!("jait-questions-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        ApplicationConfig {
            database_path: dir.join("gateway.sqlite"),
            project_root: dir.clone(),
            jwt_secret: "questions-secret".into(),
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
        std::num::NonZeroUsize::new(8).unwrap(),
        Duration::from_secs(5),
    )
    .unwrap();
    let questions = app.user_questions();
    let base = format!("http://{}", app.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        app.serve(async move {
            let _ = stopped.await;
        })
        .await
        .unwrap();
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let post = |path: String, token: String, body: serde_json::Value| {
        let client = client.clone();
        let base = base.clone();
        async move {
            client
                .post(format!("{base}{path}"))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };
    let register = |name: &'static str, invitation: Option<String>| {
        let client = client.clone();
        let base = base.clone();
        async move {
            let v: serde_json::Value = client
                .post(format!("{base}/api/auth/register"))
                .json(&serde_json::json!({"username":name,"password":"correct-horse-1","invitation":invitation}))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            (
                v["access_token"].as_str().unwrap().to_owned(),
                v["user"]["id"].as_str().unwrap().to_owned(),
            )
        }
    };
    let (alice, alice_id) = register("alice", None).await;
    let invite: serde_json::Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (bob, _) = register(
        "bob",
        Some(invite["invitation"].as_str().unwrap().to_owned()),
    )
    .await;

    let ask = |title: &str| {
        questions.ask(QuestionInput {
            session_id: "s1".into(),
            user_id: Some(alice_id.clone()),
            title: Some(title.into()),
            questions: vec![serde_json::json!({"id":"q1","question":"Which?"})],
            ..Default::default()
        })
    };
    let first = ask("first");
    let unowned = [None, Some(""), Some(" \t")].map(|owner| {
        (
            owner,
            questions.ask(QuestionInput {
                session_id: "s1".into(),
                user_id: owner.map(str::to_owned),
                title: Some("Internal question".into()),
                ..Default::default()
            }),
        )
    });
    let listed = |token: String, query: &'static str| {
        let client = client.clone();
        let base = base.clone();
        async move {
            client
                .get(format!("{base}/api/user-questions/requests{query}"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json::<serde_json::Value>()
                .await
                .unwrap()["requests"]
                .as_array()
                .unwrap()
                .iter()
                .map(|question| question["id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        }
    };
    for query in ["", "?sessionId=s1"] {
        assert_eq!(listed(alice.clone(), query).await, [first.id.clone()]);
        assert!(listed(bob.clone(), query).await.is_empty());
    }
    assert!(listed(alice.clone(), "?sessionId=s2").await.is_empty());

    for (owner, mut request) in unowned {
        for (operation, body) in [
            ("submit", json!({"answers":{"q1":{"selected":["a"]}}})),
            ("cancel", json!({})),
        ] {
            let response = post(
                format!("/api/user-questions/requests/{}/{operation}", request.id),
                alice.clone(),
                body,
            )
            .await;
            assert_eq!(response.status(), 409);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":"Question request already resolved"})
            );
        }
        assert!(matches!(
            request.result.try_recv(),
            Err(tokio::sync::oneshot::error::TryRecvError::Empty)
        ));
        assert!(questions.cancel(&request.id, owner));
        assert!(request.result.await.unwrap().is_none());
    }

    // Another user can neither answer nor cancel it.
    let submit = format!("/api/user-questions/requests/{}/submit", first.id);
    let body = serde_json::json!({"answers":{"q1":{"selected":["a"]}}});
    assert_eq!(
        post(submit.clone(), bob.clone(), body.clone())
            .await
            .status(),
        403
    );
    assert_eq!(
        post(
            format!("/api/user-questions/requests/{}/cancel", first.id),
            bob.clone(),
            serde_json::json!({})
        )
        .await
        .status(),
        403
    );
    assert_eq!(listed(alice.clone(), "").await, [first.id.clone()]);

    // The owner answers: the waiting agent receives the normalized answer.
    assert_eq!(
        post(submit.clone(), alice.clone(), body.clone())
            .await
            .status(),
        200
    );
    assert_eq!(
        post(
            submit,
            alice.clone(),
            json!({"answers":{"q1":{"selected":["late"]}}})
        )
        .await
        .status(),
        409,
        "already resolved"
    );
    let answer = first.result.await.unwrap().expect("answered");
    assert_eq!(
        answer["answers"]["q1"]["selected"],
        serde_json::json!(["a"])
    );
    assert!(listed(alice.clone(), "").await.is_empty());

    // Cancelling resolves the waiter with no answer.
    let second = ask("second");
    assert_eq!(
        post(
            format!("/api/user-questions/requests/{}/cancel", second.id),
            alice.clone(),
            serde_json::json!({})
        )
        .await
        .status(),
        200
    );
    assert!(second.result.await.unwrap().is_none());
    assert!(listed(alice.clone(), "").await.is_empty());

    let create_session = || async {
        let response = post("/api/sessions".into(), alice.clone(), json!({})).await;
        assert_eq!(response.status(), 201);
        response.json::<Value>().await.unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let session = create_session().await;
    let sibling = create_session().await;
    let request = questions.start_resumable(QuestionInput {
        session_id: session.clone(),
        user_id: Some(alice_id),
        requested_by: Some("user.ask".into()),
        questions: vec![json!({"id":"q1","header":"Choice","question":"Which?"})],
        ..Default::default()
    });
    let retrieve = |owner: &str, session: &str| {
        client
            .post(format!("{base}/mcp"))
            .bearer_auth(owner)
            .header("x-jait-session-id", session)
            .json(
                &json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{
                    "name":"user_ask", "arguments":{"requestId":request}
                }}),
            )
            .send()
    };
    assert_eq!(retrieve(&bob, &session).await.unwrap().status(), 404);
    let result: Value = retrieve(&alice, &sibling)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["result"]["isError"], true, "{result}");
    assert!(
        result.to_string().contains("Question request not found"),
        "{result}"
    );
    let blocked: Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&alice)
        .header("x-jait-session-id", &session)
        .json(
            &json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{
                "name":"file_list", "arguments":{"path":"."}
            }}),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(blocked["result"]["isError"], true, "{blocked}");
    let pending: Value =
        serde_json::from_str(blocked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        pending["data"],
        json!({"status":"pending", "requestId":request})
    );

    let submit = format!("/api/user-questions/requests/{request}/submit");
    assert_eq!(
        post(
            submit,
            alice.clone(),
            json!({"answers":{"q1":{"selected":["a"]}}})
        )
        .await
        .status(),
        200
    );
    let result: Value = retrieve(&alice, &session)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(result["result"]["isError"], false, "{result}");
    let answer: Value =
        serde_json::from_str(result["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(answer["data"]["answers"]["q1"]["selected"], json!(["a"]));

    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
