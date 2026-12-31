//! Secret store and secret input routes through the production binary.
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch("secrets-routes", "isolated-repos-secret", |directory, _| {
            std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        })
    }
}
#[tokio::test]
async fn secrets_routes_through_the_binary() {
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
            let authenticated_list = method == M::GET
                && !token.is_empty()
                && matches!(
                    path.split('?').next(),
                    Some("/api/secrets" | "/api/secrets/requests")
                );
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            if authenticated_list {
                assert_eq!(status, 200);
                assert_eq!(response.headers()["cache-control"], "private, no-store");
            }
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
    let (st, _) = call(M::GET, "/api/secrets".into(), String::new(), None).await;
    assert_eq!(st, 401);

    let (st, b) = call(M::GET, "/api/secrets".into(), o.clone(), None).await;
    assert!(st == 200 && b["secrets"] == json!([]), "{st} {b}");
    let (st, _) = call(
        M::POST,
        "/api/secrets".into(),
        o.clone(),
        Some(json!({"type":"api"})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::POST,
        "/api/secrets".into(),
        o.clone(),
        Some(json!({"type":"api","key":"K","label":"My key","value":"hunter2-value"})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    let id = b["secret"]["id"].as_str().unwrap().to_owned();
    assert!(
        !b.to_string().contains("hunter2-value"),
        "secret value leaked: {b}"
    );

    let (_, b) = call(M::GET, "/api/secrets".into(), o.clone(), None).await;
    assert_eq!(b["secrets"].as_array().unwrap().len(), 1, "{b}");
    assert!(!b.to_string().contains("hunter2-value"), "{b}");
    let (_, b) = call(M::GET, "/api/secrets?type=other".into(), o.clone(), None).await;
    assert_eq!(b["secrets"], json!([]), "{b}");
    let (_, b) = call(M::GET, "/api/secrets".into(), x.clone(), None).await;
    assert_eq!(b["secrets"], json!([]), "{b}");

    let (st, _) = call(M::DELETE, format!("/api/secrets/{id}"), x.clone(), None).await;
    assert_eq!(st, 404);
    let (st, b) = call(M::DELETE, format!("/api/secrets/{id}"), o.clone(), None).await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let (st, _) = call(M::DELETE, format!("/api/secrets/{id}"), o.clone(), None).await;
    assert_eq!(st, 404);

    // Secret input requests.
    let (st, b) = call(M::GET, "/api/secrets/requests".into(), o.clone(), None).await;
    assert!(st == 200 && b["requests"] == json!([]), "{b}");
    // An absent prompt is hidden even for a missing answer. The matching
    // owner-only 400 case uses a real pending prompt in secret_input_requests.
    let (st, missing) = call(
        M::POST,
        "/api/secrets/requests/nope/submit".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    assert_eq!(missing, json!({"error":"Secret request not found"}));
    let (st, _) = call(
        M::POST,
        "/api/secrets/requests/nope/submit".into(),
        o.clone(),
        Some(json!({"value":"v"})),
    )
    .await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::POST,
        "/api/secrets/requests/nope/cancel".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
}
