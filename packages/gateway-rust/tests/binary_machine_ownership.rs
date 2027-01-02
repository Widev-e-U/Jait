//! One paused, local machine in a disposable gateway. No worker, network
//! connection, maintenance task or command is needed to exercise these routes.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use reqwest::{Client, RequestBuilder, header};
use serde_json::{Value, json};
use std::time::Duration;

async fn send(request: RequestBuilder, expected: u16) -> Value {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), expected, "{}", response.url());
    if response.url().path().starts_with("/api/machines") && expected != 401 {
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
    }
    response.json().await.unwrap()
}

async fn head(request: RequestBuilder, expected: u16) {
    let reply = request.send().await.unwrap();
    assert_eq!(reply.status(), expected, "{}", reply.url());
    if expected == 200 {
        assert_eq!(reply.headers()[header::CACHE_CONTROL], "private, no-store");
    }
    assert!(reply.bytes().await.unwrap().is_empty());
}

#[tokio::test]
async fn machine_enrollment_and_actions_require_owner_and_current_version() {
    let gateway = Gateway::launch("machine-owner", "isolated-machine-owner-secret", |_, _| {});
    let base = &gateway.base;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let machines = format!("{base}/api/machines");
    let actions = format!("{machines}/actions");
    send(client.get(&machines), 401).await;
    for url in [&machines, &actions] {
        send(client.post(url).json(&json!({})), 401).await;
    }

    let register = |body: Value| {
        send(
            client.post(format!("{base}/api/auth/register")).json(&body),
            200,
        )
    };
    let account = register(json!({"username":"owner","password":"owner-pass-123"})).await;
    let owner = account["access_token"].as_str().unwrap();
    let invitation = send(
        client
            .post(format!("{base}/api/auth/invitations"))
            .bearer_auth(owner)
            .json(&json!({})),
        200,
    )
    .await;
    let second = register(json!({
        "username":"other","password":"other-pass-123","invitation":invitation["invitation"]
    }))
    .await;
    let other = second["access_token"].as_str().unwrap();
    let list = |token: &str| send(client.get(&machines).bearer_auth(token), 200);
    let save = |token: &str, body: &Value| client.post(&machines).bearer_auth(token).json(body);
    let forget = |token: &str, machine: &Value| {
        client.post(&actions).bearer_auth(token).json(&json!({
            "action":"forget","id":machine["id"],"version":machine["version"]
        }))
    };

    // This is a label in the isolated database. The target stays disabled.
    let directory = "/isolated-machine-fixture";
    let project = send(
        client
            .post(format!("{base}/api/projects"))
            .bearer_auth(owner)
            .json(&json!({"title":"Machine fixture","rootPath":directory})),
        201,
    )
    .await;
    let mut entry = json!({"config":{
        "name":"Paused fixture","projectId":project["id"],"directory":directory,
        "target":{"kind":"gateway"},
        "policy":{"enabled":false,"slots":1,"reserveCpu":1,"reserveMemoryMib":512,
            "reserveDiskMib":1024,"cpu":1,"memoryMib":512,"diskMib":1024,
            "timeoutSeconds":120,"isolated":true,"allowCommands":false,"tasks":[]}
    }});
    assert_eq!(list(owner).await["machines"], json!([]));
    send(save(other, &entry), 409).await;
    let mut wrong_root = entry.clone();
    wrong_root["config"]["directory"] = json!("/other-fixture");
    send(save(owner, &wrong_root), 409).await;
    assert_eq!(list(owner).await["machines"], json!([]));

    // Axum routes HEAD to GET. Even valid JSON must never reach the writer.
    head(client.head(&machines).json(&entry), 401).await;
    head(client.head(&machines).bearer_auth(owner), 200).await;
    head(client.head(&machines).bearer_auth(owner).json(&entry), 200).await;
    assert_eq!(list(owner).await["machines"], json!([]));

    let initial = send(save(owner, &entry), 200).await;
    assert_eq!(initial["ok"], true);
    for field in ["id", "version"] {
        assert!(initial[field].as_str().is_some_and(|id| !id.is_empty()));
        entry[field] = initial[field].clone();
    }
    let listing = list(owner).await;
    let saved = listing["machines"].as_array().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["id"], initial["id"]);
    assert_eq!(saved[0]["version"], initial["version"]);
    assert_eq!(saved[0]["enabled"], false);
    assert_eq!(saved[0]["reason"], "Paused");
    assert_eq!(saved[0]["config"]["projectId"], project["id"]);
    assert_eq!(list(other).await["machines"], json!([]));
    entry["config"]["name"] = json!("Updated fixture");
    send(save(other, &entry), 409).await;
    send(forget(other, &initial), 404).await;
    assert_eq!(list(owner).await["machines"], listing["machines"]);

    head(client.head(&machines).bearer_auth(owner).json(&entry), 200).await;
    assert_eq!(list(owner).await["machines"], listing["machines"]);
    head(
        client.head(&actions).bearer_auth(owner).json(&json!({
            "action":"forget","id":initial["id"],"version":initial["version"]
        })),
        405,
    )
    .await;
    assert_eq!(list(owner).await["machines"], listing["machines"]);

    let updated = send(save(owner, &entry), 200).await;
    assert_eq!(updated["id"], initial["id"]);
    assert_ne!(updated["version"], initial["version"]);
    send(save(owner, &entry), 409).await;
    send(forget(owner, &initial), 404).await;
    send(forget(other, &updated), 404).await;
    let after = list(owner).await;
    assert_eq!(after["machines"][0]["version"], updated["version"]);
    assert_eq!(after["machines"][0]["name"], "Updated fixture");
    assert_eq!(after["machines"][0]["enabled"], false);
    assert_eq!(after["jobs"], json!([]));
    assert_eq!(send(forget(owner, &updated), 200).await, json!({"ok":true}));
    send(forget(owner, &updated), 404).await;
    assert_eq!(list(owner).await["machines"], json!([]));
}
