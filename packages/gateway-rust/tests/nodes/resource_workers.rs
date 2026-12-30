use super::{Gateway, node_ws_connect, node_ws_read, node_ws_send};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn resource_worker_list_requires_current_paired_owner() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let base = &gateway.base;
    let register = |body: Value| client.post(format!("{base}/api/auth/register")).json(&body);
    let owner = register(json!({"username":"owner","password":"fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let invite = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register(
        json!({"username":"other","password":"fixture-password","invitation":invite["invitation"]}),
    )
    .send()
    .await
    .unwrap()
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    let other = other["access_token"].as_str().unwrap();
    let owner_session = create_session(&client, &gateway, owner).await;
    let other_session = create_session(&client, &gateway, other).await;

    let mut issuer = node_ws_connect(base, Some(owner)).await;
    assert_eq!(
        node_ws_read(&mut issuer).await["payload"]["authenticated"],
        true
    );
    let hello = json!({"type":"node.hello","payload":{
        "id":"worker-pc","name":"Fixture PC","role":"desktop","platform":"windows",
        "capabilities":{"tools":["resource.worker","resource.worker.sharing"]}
    }});
    let mut enroll = hello.clone();
    enroll["payload"]["pairCredential"] = json!(true);
    node_ws_send(&mut issuer, enroll).await;
    let paired = node_ws_read(&mut issuer).await;
    assert_eq!(paired["type"], "node.credential");
    let credential = paired["payload"]["credential"].as_str().unwrap();
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([])
    );

    let mut desktop = node_ws_connect(base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut desktop).await["payload"]["authenticated"],
        true
    );
    node_ws_send(&mut desktop, hello.clone()).await;
    register_filesystem(&mut desktop).await;
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([{"id":"worker-pc","name":"Fixture PC","sharing":true,"terminalGranted":false}])
    );
    assert_eq!(
        approved_list(&client, base, other, &other_session).await["data"]["nodes"],
        json!([])
    );

    // Observe the owner's update before listing so a delayed hello cannot pass.
    let mut observer = node_ws_connect(base, Some(owner)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["payload"]["authenticated"],
        true
    );
    let mut disabled = hello.clone();
    disabled["payload"]["capabilities"]["tools"] = json!(["resource.worker"]);
    node_ws_send(&mut desktop, disabled).await;
    wait_for_sharing(&mut observer, false).await;
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([{"id":"worker-pc","name":"Fixture PC","sharing":false,"terminalGranted":false}])
    );

    // A replacement desktop can be a terminal target without registering files or workers.
    let mut ordinary = node_ws_connect(base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut ordinary).await["payload"]["authenticated"],
        true
    );
    let mut plain = hello.clone();
    plain["payload"]["capabilities"]["tools"] = json!(["terminal.run"]);
    node_ws_send(&mut ordinary, plain).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = node_ws_read(&mut observer).await;
            if frame["type"] == "node.updated"
                && frame["payload"]["id"] == "worker-pc"
                && frame["payload"]["capabilities"]["tools"] == json!(["terminal.run"])
            {
                break;
            }
        }
    })
    .await
    .expect("ordinary desktop registered");
    let targets = desktops(&client, base, owner, &owner_session).await;
    assert_eq!(targets.as_array().unwrap().len(), 1);
    assert_eq!(targets[0]["nodeId"], "worker-pc");
    assert_eq!(targets[0]["platform"], "windows");
    assert_eq!(targets[0]["terminalGranted"], false);
    assert_eq!(targets[0]["available"], false);
    assert_eq!(
        desktops(&client, base, other, &other_session).await,
        json!([])
    );
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([])
    );

    // The old socket is still open. Its file registration cannot carry over.
    let mut replacement = node_ws_connect(base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut replacement).await["payload"]["authenticated"],
        true
    );
    node_ws_send(&mut replacement, hello).await;
    wait_for_sharing(&mut observer, true).await;
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([])
    );
    register_filesystem(&mut replacement).await;
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([{"id":"worker-pc","name":"Fixture PC","sharing":true,"terminalGranted":false}])
    );
    assert_eq!(
        approved_list(&client, base, other, &other_session).await["data"]["nodes"],
        json!([])
    );

    // Remove only the saved credential so the read can encounter the stale live entry.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "DELETE FROM node_credentials WHERE node_id = ?1",
            ["worker-pc"]
        )
        .unwrap(),
        1
    );
    drop(db);
    assert_eq!(
        desktops(&client, base, owner, &owner_session).await,
        json!([])
    );
    assert_eq!(
        approved_list(&client, base, owner, &owner_session).await["data"]["nodes"],
        json!([])
    );
}

async fn desktops(client: &reqwest::Client, base: &str, token: &str, session: &str) -> Value {
    let result = client
        .post(format!("{base}/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"computer.targets","sessionId":session,"input":{}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    result["data"]["targets"].clone()
}

async fn create_session(client: &reqwest::Client, gateway: &Gateway, token: &str) -> String {
    let project = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title":"Resource Worker","rootPath":gateway.directory,"nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let session = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(token)
        .json(&json!({"projectId":project["id"],"projectPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    session["id"].as_str().unwrap().to_owned()
}

async fn approved_list(client: &reqwest::Client, base: &str, token: &str, session: &str) -> Value {
    let request = client
        .post(format!("{base}/api/tools/execute"))
        .bearer_auth(token)
        .json(&json!({"tool":"resource.worker","sessionId":session,"input":{"action":"list"}}));
    let response = tokio::spawn(async move { request.send().await.unwrap() });
    let approval = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let pending = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(id) = pending["requests"][0]["id"].as_str() {
                break id.to_owned();
            }
            assert!(!response.is_finished(), "list completed without consent");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("one-time list approval");
    client
        .post(format!("{base}/api/consent/{approval}/approve"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let result = response
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(result["ok"], true, "{result}");
    result
}

async fn wait_for_sharing(observer: &mut tokio::net::TcpStream, sharing: bool) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = node_ws_read(observer).await;
            assert_ne!(frame["type"], "resource.worker-changed");
            if frame["type"] == "node.updated" && frame["payload"]["id"] == "worker-pc" {
                let tools = frame["payload"]["capabilities"]["tools"]
                    .as_array()
                    .unwrap();
                assert!(tools.contains(&json!("resource.worker")));
                assert_eq!(tools.contains(&json!("resource.worker.sharing")), sharing);
                break;
            }
        }
    })
    .await
    .expect("owner received the worker update");
}

async fn register_filesystem(desktop: &mut tokio::net::TcpStream) {
    node_ws_send(
        desktop,
        json!({"type":"fs.register-node","payload":{
            "id":"worker-pc","name":"Fixture PC","platform":"windows","confirmRegistration":true
        }}),
    )
    .await;
    let response = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = node_ws_read(desktop).await;
            if frame["type"] == "node.registration" {
                break frame;
            }
        }
    })
    .await
    .expect("filesystem registration reply");
    assert_eq!(response["payload"]["ok"], true);
}
