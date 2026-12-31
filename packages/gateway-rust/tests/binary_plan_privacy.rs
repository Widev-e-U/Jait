#[path = "support/fixture.rs"]
mod fixture;
use reqwest::{Client, Method, header::CACHE_CONTROL};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn repository_plan_reads_forbid_storage_for_owners_and_denials() {
    let gateway = fixture::Gateway::launch(
        "plan-privacy",
        "isolated-plan-privacy-secret",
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
    let list = format!("/api/repos/{}/plans", repo["repo"]["id"].as_str().unwrap());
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
    let empty = read(Method::GET, &list, owner, 200)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(empty["plans"], json!([]));
    let created = post(&list, owner, json!({"title":"Roadmap"})).await;
    let id = created["plan"]["id"].as_str().unwrap();
    let detail = format!("/api/plans/{id}");
    for path in [&list, &detail] {
        let data = read(Method::GET, path, owner, 200)
            .await
            .json::<Value>()
            .await
            .unwrap();
        let plan = if path == &list {
            &data["plans"][0]
        } else {
            &data["plan"]
        };
        assert_eq!(plan["id"], id);
        assert_eq!(plan["title"], "Roadmap");
        read(Method::GET, path, other, 404).await;
        read(Method::GET, path, "", 401).await;
        read(Method::HEAD, path, other, 404).await;
        read(Method::HEAD, path, "", 401).await;
        assert!(
            read(Method::HEAD, path, owner, 200)
                .await
                .bytes()
                .await
                .unwrap()
                .is_empty()
        );
    }
    let after = read(Method::GET, &list, owner, 200)
        .await
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(after["plans"], json!([created["plan"]]));
}
