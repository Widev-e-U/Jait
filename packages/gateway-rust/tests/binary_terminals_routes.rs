//! Terminal routes through the production binary.
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch(
            "terminals-routes",
            "isolated-repos-secret",
            |directory, _| {
                std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
            },
        )
    }
}
#[tokio::test]
async fn terminal_routes_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username":name, "password":"owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;
    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    let o = owner.clone();
    let x = other.clone();
    for (m, p) in [
        (M::GET, "/api/terminals"),
        (M::GET, "/api/terminals/shells"),
        (M::GET, "/api/surfaces"),
    ] {
        let (st, _) = call(m.clone(), p.into(), String::new(), None).await;
        assert_eq!(st, 401, "{m} {p}");
    }
    let (st, b) = call(M::GET, "/api/terminals".into(), o.clone(), None).await;
    assert!(st == 200 && b["terminals"] == json!([]), "{b}");
    let (st, b) = call(M::GET, "/api/terminals/shells".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert!(b["shells"].as_array().is_some_and(|a| !a.is_empty()), "{b}");
    let (st, b) = call(M::GET, "/api/surfaces".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["surfaces"], json!([]), "{b}");
    let (st, b) = call(M::GET, "/api/terminals/nope".into(), o.clone(), None).await;
    assert_eq!(st, 404, "{b}");
    let (st, b) = call(
        M::POST,
        "/api/terminals".into(),
        o.clone(),
        Some(json!({"cols":80,"rows":24})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    assert_eq!(b["type"], "terminal");
    let id = b["id"].as_str().unwrap().to_owned();

    let (st, b) = call(M::GET, format!("/api/terminals/{id}"), o.clone(), None).await;
    assert!(st == 200 && b["id"] == id.as_str(), "{b}");
    let (st, b) = call(M::GET, "/api/terminals".into(), o.clone(), None).await;
    assert!(st == 200 && b.to_string().contains(&id), "{b}");
    let (_, b) = call(M::GET, "/api/surfaces".into(), o.clone(), None).await;
    assert!(b.to_string().contains(&id), "{b}");

    let (st, b) = call(
        M::POST,
        format!("/api/terminals/{id}/execute"),
        o.clone(),
        Some(json!({"command":"echo binary-terminal-marker"})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    assert!(
        b["output"]
            .as_str()
            .unwrap()
            .contains("binary-terminal-marker"),
        "{b}"
    );
    assert_eq!(b["exitCode"], 0, "{b}");
    let (st, _) = call(
        M::POST,
        format!("/api/terminals/{id}/execute"),
        o.clone(),
        Some(json!({"command":"  "})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::POST,
        format!("/api/terminals/{id}/write"),
        o.clone(),
        Some(json!({"data":"true\n"})),
    )
    .await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let (st, b) = call(
        M::POST,
        format!("/api/terminals/{id}/resize"),
        o.clone(),
        Some(json!({"cols":100,"rows":30})),
    )
    .await;
    assert!(st == 200 && b["cols"] == 100 && b["rows"] == 30, "{b}");

    // Another user cannot see or drive it.
    let (_, b) = call(M::GET, "/api/terminals".into(), x.clone(), None).await;
    assert_eq!(b["terminals"], json!([]), "{b}");
    for (m, p, body) in [
        (M::GET, format!("/api/terminals/{id}"), None),
        (
            M::POST,
            format!("/api/terminals/{id}/write"),
            Some(json!({"data":"x"})),
        ),
        (
            M::POST,
            format!("/api/terminals/{id}/resize"),
            Some(json!({})),
        ),
        (
            M::POST,
            format!("/api/terminals/{id}/execute"),
            Some(json!({"command":"id"})),
        ),
        (M::DELETE, format!("/api/terminals/{id}"), None),
    ] {
        let (st, b) = call(m.clone(), p.clone(), x.clone(), body).await;
        assert_eq!(st, 404, "{m} {p} {b}");
    }

    let (st, b) = call(M::DELETE, format!("/api/terminals/{id}"), o.clone(), None).await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let (st, _) = call(M::GET, format!("/api/terminals/{id}"), o.clone(), None).await;
    assert_eq!(st, 404);
    let _ = &client;
}
