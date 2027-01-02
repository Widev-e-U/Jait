//! Exercise strict sign-in parsing without starting a sign-in or accessing a real account.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use reqwest::{Client, header};
use serde_json::{Value, json};
use std::time::Duration;

#[tokio::test]
async fn teams_passkey_rejects_ambiguous_and_invalid_requests_before_lookup() {
    let gateway = Gateway::launch(
        "passkey-requests",
        "isolated-passkey-parser-secret",
        |_, _| {},
    );
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = format!("{}/api/messenger/bridge-reauth/teams/passkey", gateway.base);
    let account = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = account["access_token"].as_str().unwrap();
    let unsigned = client.post(&url).body("bad input").send().await.unwrap();
    assert_eq!(unsigned.status(), 401);

    let check = |body: String, status: u16| {
        let request = client
            .post(&url)
            .bearer_auth(token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.clone());
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status, "{body}");
            assert_eq!(
                response.headers()[header::CACHE_CONTROL],
                "no-store",
                "{body}"
            );
            let value = response.json::<Value>().await.unwrap();
            if status == 400 {
                assert_eq!(value, json!({"error":"Invalid Teams sign-in."}), "{body}");
            } else {
                assert_eq!(value, json!({"status":"closed"}), "{body}");
            }
        }
    };
    const TIME: &str = "2024-02-29T10:20:30.123Z";
    const ID: &str = "00000000-0000-4000-8000-000000000099";
    for timestamp in [
        TIME,
        "2024-02-29T10:20:30.123456789123Z",
        "0000-02-29T00:00:00Z",
    ] {
        check(json!({"startedAt": timestamp}).to_string(), 200).await;
    }
    for timestamp in [
        "2024-02-29T10:20Z",
        "2026-03-01T10:20:30+01:00",
        "2026-03-01T10:20:30+00:00",
        "2026-02-29T10:20:30Z",
        "2026-03-01T10:20:60Z",
        "2026-03-01T24:00:00Z",
        "2026-03-01t10:20:30z",
        "2026-03-01 10:20:30Z",
        "2026-03-01T10:20.9Z",
        "2026-03-01T10:20:01.Z",
        "2026-03-01T10:20:30Z\n",
        "2026-03-01T10:20:30",
    ] {
        check(json!({"startedAt":timestamp}).to_string(), 400).await;
    }
    for id in [
        ID,
        "00000000-0000-0000-0000-000000000000",
        "ffffffff-ffff-ffff-ffff-ffffffffffff",
        "00000000-0000-8000-B000-000000000099",
    ] {
        check(json!({"startedAt":TIME,"referenceId":id}).to_string(), 200).await;
    }
    for id in [
        "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
        "00000000-0000-9000-8000-000000000099",
        "00000000-0000-4000-0000-000000000099",
        "00000000000040008000000000000099",
        "{00000000-0000-4000-8000-000000000099}",
        "urn:uuid:00000000-0000-4000-8000-000000000099",
    ] {
        check(json!({"startedAt":TIME,"referenceId":id}).to_string(), 400).await;
    }
    for body in [
        json!({"startedAt":TIME,"referenceId":null}).to_string(),
        json!({"startedAt":TIME,"extra":true}).to_string(),
        json!({}).to_string(),
        json!([TIME]).to_string(),
        format!(r#"{{"startedAt":"invalid","startedAt":"{TIME}"}}"#),
        format!(r#"{{"startedAt":"{TIME}","referenceId":null,"referenceId":"{ID}"}}"#),
        format!(r#"{{"startedAt":"invalid","started\u0041t":"{TIME}"}}"#),
    ] {
        check(body, 400).await;
    }
}
