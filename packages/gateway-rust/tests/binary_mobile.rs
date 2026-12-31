//! Mobile device requests through the real gateway executable and isolated storage.
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch("mobile", "isolated-binary-mobile-test-secret", |_, _| {})
    }
}

#[tokio::test]
async fn mobile_device_flow_runs_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let response = client
        .get(url("/api/mobile/discovery"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let payload = response.json::<Value>().await.unwrap();
    assert_eq!(payload["name"], "jait-gateway");
    let base = reqwest::Url::parse(&gateway.base).unwrap();
    let host = base.host_str().unwrap();
    assert_eq!(payload["baseUrl"], format!("http://{host}"));
    assert_eq!(payload["wsUrl"], format!("ws://{host}/ws"));
    chrono::DateTime::parse_from_rfc3339(payload["discoveredAt"].as_str().unwrap()).unwrap();
    for denied in [false, true] {
        let mut request = client.head(url("/api/mobile/discovery"));
        if denied {
            request = request.header("origin", "https://untrusted.example");
        }
        let head = request.send().await.unwrap();
        assert_eq!(head.status(), if denied { 403 } else { 200 });
        assert_eq!(head.headers()["cache-control"], "private, no-store");
        assert!(head.bytes().await.unwrap().is_empty());
    }
    let forbidden = client
        .get(url("/api/mobile/discovery"))
        .header("origin", "https://untrusted.example")
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), 403);
    assert_eq!(forbidden.headers()["cache-control"], "private, no-store");
    assert_eq!(
        forbidden.json::<Value>().await.unwrap()["error"],
        "ORIGIN_FORBIDDEN"
    );

    let register = url("/api/mobile/devices/register");
    let unauthorized = client
        .post(&register)
        .json(&json!({"id":"intruder", "name":"Intruder", "platform":"mobile"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), 401);
    // Authentication precedes both payload parsing and push registration.
    assert_eq!(
        client
            .post(&register)
            .header("content-type", "application/json")
            .body("{")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(&register)
            .json(&json!({
                "id":"intruder-push", "name":"Intruder", "platform":"mobile",
                "pushToken":"untrusted"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let cookie = response
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let account = response.json::<Value>().await.unwrap();
    let token = account["access_token"].as_str().unwrap();
    let list_url = url("/api/mobile/devices");
    assert_eq!(
        client
            .get(&list_url)
            .header("cookie", &cookie)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(&list_url)
            .header("cookie", &cookie)
            .header("origin", "https://untrusted.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    // An invalid bearer token must not fall back to a valid session cookie.
    assert_eq!(
        client
            .get(&list_url)
            .header("cookie", &cookie)
            .bearer_auth("invalid")
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let invalid = client
        .post(&register)
        .bearer_auth(token)
        .json(&json!({"id":"phone"}))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    let response = client
        .post(&register)
        .bearer_auth(token)
        .json(&json!({
            "id":" phone ", "name":" My phone ", "platform":"mobile", "capabilities":["camera", 7]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let device = response.json::<Value>().await.unwrap()["device"].clone();
    assert_eq!(device["id"], "phone");
    assert_eq!(device["name"], "My phone");
    assert_eq!(device["capabilities"], json!(["camera", "7"]));
    assert!(device["lastSeenAt"].is_string());

    assert_eq!(client.get(&list_url).send().await.unwrap().status(), 401);
    let response = client
        .get(&list_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let devices = response.json::<Value>().await.unwrap();
    assert_eq!(devices["devices"].as_array().unwrap().len(), 1);
    assert_eq!(devices["devices"][0]["id"], "phone");

    let heartbeat = url("/api/mobile/devices/phone/heartbeat");
    assert_eq!(client.post(&heartbeat).send().await.unwrap().status(), 401);
    let response = client
        .post(&heartbeat)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["device"]["id"],
        "phone"
    );
    assert_eq!(
        client
            .post(url("/api/mobile/devices/missing/heartbeat"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
}
