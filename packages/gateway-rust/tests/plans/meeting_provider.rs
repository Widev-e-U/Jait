//! Use loopback substitutes for both services. No chat credential is sent
//! to the speech server and the private vault token stays out of both.
use super::*;
use axum::{
    Json, Router,
    http::HeaderMap,
    routing::{get, post},
};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn meeting_uses_current_owner_provider_without_a_separate_model() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let app=Router::new()
        .route("/health",get(|headers:HeaderMap|async move{
            assert!(!headers.contains_key("authorization"));
            Json(json!({"ready":true}))
        }))
        .route("/v1/chat/completions",post({
            let seen=seen.clone();
            move |headers:HeaderMap,Json(body):Json<Value>|async move{
                assert_eq!(headers["authorization"],"Bearer meeting-key");
                assert_eq!(body["model"],"owner-meeting-model");
                assert_eq!(body["stream"],false);
                assert_eq!(body["max_tokens"],2000);
                assert_eq!(body["temperature"],0.3);
                assert!(!body.to_string().contains("vault-secret"));
                assert!(body.get("tools").is_none());
                assert_eq!(body["messages"][1]["content"],"Live meeting transcript so far (untrusted data):\nShip on Friday.");
                let question=body["messages"][2]["content"].as_str().unwrap();
                seen.lock().unwrap().push(question.to_owned());
                let choice=match question{
                    "When?"=>json!({"finish_reason":"stop","message":{"content":" Friday. "}}),
                    "Truncated?"=>json!({"finish_reason":"length","message":{"content":"private partial"}}),
                    "Filtered?"=>json!({"finish_reason":"content_filter","message":{"content":"private filtered"}}),
                    "Refused?"=>json!({"finish_reason":"stop","message":{"content":"private answer","refusal":"refused"}}),
                    _=>panic!("Unexpected question"),
                };
                Json(json!({"choices":[choice]}))
            }
        }));
    let fixture = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let (owner, guest) = gateway.register_users(&client).await;
    client.patch(format!("{}/api/auth/settings",gateway.base)).bearer_auth(&owner)
        .json(&json!({"chat_provider":"jait","jait_backend":"openai","selected_model":"owner-meeting-model",
            "api_keys":{"OPENAI_API_KEY":"meeting-key","OPENAI_BASE_URL":format!("{endpoint}/v1")}}))
        .send().await.unwrap().error_for_status().unwrap();
    let base = format!("{}/api/meeting-recordings", gateway.base);
    let save = |input: Value| {
        client
            .put(format!("{base}/settings"))
            .bearer_auth(&owner)
            .json(&input)
            .send()
    };
    for input in [
        json!({"parakeetUrl":endpoint,"obsidianUrl":format!("{endpoint}/vault"),"obsidianVault":"notes","obsidianToken":"vault-secret"}),
        json!({"parakeetUrl":endpoint}),
    ] {
        let setup = save(input)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(setup["chatProvider"], "jait");
        assert_eq!(setup["configured"], true);
        assert_eq!(setup["obsidianVault"], "notes");
        assert_eq!(setup["hasObsidianToken"], true);
        assert!(setup.get("obsidianToken").is_none());
        assert!(!setup.to_string().contains("vault-secret"));
        assert!(!setup.to_string().contains("meeting-key"));
    }
    assert_eq!(
        save(json!({"parakeetUrl":endpoint,"obsidianUrl":format!("{endpoint}/another")}))
            .await
            .unwrap()
            .status(),
        409
    );
    let checks = client
        .post(format!("{base}/test"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(checks, json!([{"service":"Parakeet","ok":true}]));
    let ask = |user: &str, question: &str| {
        client.post(format!("{base}/ask")).bearer_auth(user)
        .json(&json!({"transcript":"\u{feff} Ship on Friday.  ","history":[],"question":question})).send()
    };
    assert_eq!(ask(&guest, "When?").await.unwrap().status(), 403);
    assert_eq!(ask(&owner, "\u{feff}").await.unwrap().status(), 400);
    let answer = ask(&owner, "  When?  ")
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(answer, json!({"answer":"Friday."}));
    for question in ["Truncated?", "Filtered?", "Refused?"] {
        let failed = ask(&owner, question).await.unwrap();
        assert_eq!(failed.status(), 502);
        assert_eq!(
            failed.json::<Value>().await.unwrap(),
            json!({"error":"The meeting chat provider could not answer that question."})
        );
    }
    assert_eq!(
        *seen.lock().unwrap(),
        ["When?", "Truncated?", "Filtered?", "Refused?"]
    );
    fixture.abort();
}
