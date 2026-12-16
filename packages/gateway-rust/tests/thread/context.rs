//! Reject the request after a real tool read. The gateway may shrink the
//! model request, but must never repeat an already completed action.
use super::*;
use axum::response::{IntoResponse, Response};

const REQUEST: &str = "resize working context";
const ANSWER: &str = "Recovered with the original tool result.";

pub(super) fn reply(model: &Model, body: &Value) -> Option<Response> {
    let messages = body["messages"].as_array()?;
    let last = messages.last()?;
    let event = if last["role"] == "user" && last["content"] == REQUEST {
        tool_call_for(
            "read-context",
            "file_read",
            json!({"path":"thread-note.txt"}),
        )
    } else if last["role"] == "tool" && last["tool_call_id"] == "read-context" {
        let mut requests = model.requests.lock().unwrap();
        let rejected = requests.iter().any(|r| {
            r["messages"]
                .as_array()
                .and_then(|a| a.last())
                .is_some_and(|m| m["tool_call_id"] == "read-context")
        });
        if !rejected {
            requests.push(body.clone());
            return Some(
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    axum::Json(json!({
                        "error":{"message":"input is too long"}
                    })),
                )
                    .into_response(),
            );
        }
        text_event(ANSWER)
    } else {
        return None;
    };
    model.requests.lock().unwrap().push(body.clone());
    Some(
        (
            [("content-type", "text/event-stream")],
            format!("data: {event}\n\ndata: [DONE]\n\n"),
        )
            .into_response(),
    )
}

#[tokio::test]
async fn request_context_reduces_the_rejected_request_without_another_tool_execution() {
    let model = Model::default();
    let (base_url, model_task) = serve_model(model.clone()).await;
    let gateway = Gateway::start();
    let client = client();
    let base = &gateway.base;
    let owner = register(&client, base).await;
    configure_model(&client, base, &owner, &base_url).await;
    let session = new_chat_session(&client, base, &owner, &gateway.directory).await;
    let (status, events) = chat_send(&client, base, &owner, &session, REQUEST).await;
    assert_eq!(status, 200, "{events:?}");
    assert_eq!(
        events
            .iter()
            .filter(|v| v["type"] == "tool_start" && v["tool"] == "file.read")
            .count(),
        1,
        "{events:?}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|v| v["type"] == "tool_result" && v["tool"] == "file.read" && v["ok"] == true)
            .count(),
        1,
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .any(|v| v["type"] == "token" && v["content"] == ANSWER),
        "{events:?}"
    );
    wait_for_message(&client, base, &owner, &session, ANSWER).await;
    let requests = model.requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let count = |i: usize| requests[i]["tools"].as_array().map_or(0, Vec::len);
    assert!(count(1) > count(2));
    assert_eq!(requests[1]["messages"], requests[2]["messages"]);
    let messages = requests[2]["messages"].as_array().unwrap();
    assert_eq!(
        messages.iter().filter(|m| m["content"] == REQUEST).count(),
        1
    );
    let last = messages.last().unwrap();
    assert_eq!(last["tool_call_id"], "read-context");
    assert!(last["content"].as_str().unwrap().contains("original"));
    model_task.abort();
}
