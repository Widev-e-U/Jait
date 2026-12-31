use jait_gateway::services::{llm_headers::LlmRequestConfig, opencode_go_fetch as go};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn go_translation_enforces_the_wire_byte_limit_before_transport() {
    let config = LlmRequestConfig::new(
        "sample".into(),
        "https://fixture.invalid".into(),
        Some("opencode-go".into()),
        Some("fixture".into()),
    );
    let body = r#"{"model":"gpt-x","messages":[{"role":"user","content":"é"}]}"#;
    assert_eq!(body.len(), 61);
    let request = go::Request {
        url: "https://fixture.invalid".into(),
        method: Some("POST".into()),
        headers: None,
        body: Some(body.into()),
        extensions: serde_json::Value::Null,
        cancelled: Default::default(),
    };
    let sent = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&sent);
    let fetch: go::Fetch = Arc::new(move |req| {
        captured.lock().unwrap().push(req.body.unwrap());
        Box::pin(async {
            Ok(go::Response {
                status: 409,
                headers: Default::default(),
                body: None,
            })
        })
    });
    let budget = |max_request_bytes| go::Budget {
        max_request_bytes,
        ..Default::default()
    };
    let over = go::fetch_jait_llm(&config, "gpt-x", request.clone(), &fetch, budget(102)).await;
    assert!(matches!(over, Err(go::GoError::Limit)));
    assert!(sent.lock().unwrap().is_empty());

    let exact = go::fetch_jait_llm(&config, "gpt-x", request, &fetch, budget(103)).await;
    assert!(matches!(exact, Ok(go::Response { status: 409, .. })));
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].len(), 103);
    let payload: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(payload["input"][0]["content"][0]["text"], "é");
    assert_eq!(payload["store"], false);
}
