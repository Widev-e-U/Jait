#[path = "support/fixture.rs"]
mod fixture;
use reqwest::{Client, Method, header::CACHE_CONTROL};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn proposal_lists_are_private_and_head_cannot_create() {
    let gateway = fixture::Gateway::launch(
        "proposal-privacy",
        "isolated-proposal-privacy-secret",
        |_, command| {
            command.env("PATH", std::env::var_os("PATH").unwrap());
        },
    );
    let client = Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let post = |path: &str, token: &str, body: Value| {
        let mut req = client.post(format!("{}{path}", gateway.base)).json(&body);
        if !token.is_empty() {
            req = req.bearer_auth(token);
        }
        async move {
            req.send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let register = "/api/auth/register";
    let auth = post(
        register,
        "",
        json!({"username":"owner","password":"owner-pass-123"}),
    )
    .await;
    let owner = auth["access_token"].as_str().unwrap();
    let invite = post("/api/auth/invitations", owner, json!({})).await;
    let second = post(
        register,
        "",
        json!({"username":"other","password":"other-pass-123","invitation":invite["invitation"]}),
    )
    .await;
    let other = second["access_token"].as_str().unwrap();
    let repo = post(
        "/api/repos",
        owner,
        json!({"name":"private","localPath":gateway.directory}),
    )
    .await;
    let read = |method: Method, path: &str, token: &str, status: u16| {
        let mut req = client.request(method, format!("{}{path}", gateway.base));
        if !token.is_empty() {
            req = req.bearer_auth(token);
        }
        async move {
            let response = req.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
            response
        }
    };
    let id = repo["repo"]["id"].as_str().unwrap();
    let todos = format!("/api/repos/{id}/todos");
    let proposals = format!("/api/repos/{id}/proposals");
    let saved = post(&todos, owner, json!({"message":"saved"})).await;
    let saved_id = saved["todo"]["id"].as_str().unwrap();
    for path in [&todos, &proposals] {
        for method in [Method::GET, Method::HEAD] {
            read(method.clone(), path, "", 401).await;
            read(method, path, other, 404).await;
        }
        let head = read(Method::HEAD, path, owner, 200).await;
        assert!(head.bytes().await.unwrap().is_empty());
        let with_message = client
            .head(format!("{}{path}", gateway.base))
            .bearer_auth(owner)
            .json(&json!({"message":"must not persist"}))
            .send()
            .await
            .unwrap();
        assert_eq!(with_message.status(), 200);
        assert_eq!(with_message.headers()[CACHE_CONTROL], "no-store");
        assert!(with_message.bytes().await.unwrap().is_empty());
    }
    for (path, key) in [(&todos, "todos"), (&proposals, "proposals")] {
        let list = read(Method::GET, path, owner, 200)
            .await
            .json::<Value>()
            .await
            .unwrap();
        let rows = list[key].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], saved_id);
        assert_eq!(rows[0]["message"], "saved");
    }
}
