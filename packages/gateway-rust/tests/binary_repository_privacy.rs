#[path = "support/fixture.rs"]
mod fixture;
use reqwest::{Client, Method, header::CACHE_CONTROL};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn repository_metadata_reads_are_private_and_head_is_read_only() {
    let gateway = fixture::Gateway::launch(
        "repository-privacy",
        "isolated-repository-privacy-secret",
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
    let list = "/api/repos";
    let id = repo["repo"]["id"].as_str().unwrap();
    let strategy = format!("/api/repos/{id}/strategy");
    client
        .put(format!("{}{strategy}", gateway.base))
        .bearer_auth(owner)
        .json(&json!({"strategy":"private roadmap"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let before = read(Method::GET, list, owner, 200)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(before["repos"].as_array().unwrap().len(), 1);
    assert_eq!(before["repos"][0]["id"], id);
    for method in [Method::GET, Method::HEAD] {
        for path in [list, strategy.as_str()] {
            read(method.clone(), path, "", 401).await;
        }
        read(method.clone(), &strategy, other, 404).await;
        let foreign = read(method.clone(), list, other, 200).await;
        if method == Method::GET {
            assert_eq!(foreign.json::<Value>().await.unwrap()["repos"], json!([]));
        }
    }
    for path in [list, strategy.as_str()] {
        assert!(
            read(Method::HEAD, path, owner, 200)
                .await
                .bytes()
                .await
                .unwrap()
                .is_empty()
        );
    }
    let saved = read(Method::GET, &strategy, owner, 200)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(saved["strategy"], "private roadmap");
    let after = read(Method::GET, list, owner, 200)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(after, before);
}
