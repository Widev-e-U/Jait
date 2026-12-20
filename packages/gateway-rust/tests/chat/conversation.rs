//! Browser-facing chat flows with completed turns from a local model fixture.
use super::{Gateway, call, client, new_session, owner_and_intruder};
use serde_json::{Value, json};
use std::{collections::VecDeque, sync::Mutex, time::Duration};
use tokio::{sync::mpsc, task::JoinHandle};

struct Conversation {
    gateway: Gateway,
    client: reqwest::Client,
    owner: String,
    other: String,
    requests: mpsc::UnboundedReceiver<Value>,
    model: JoinHandle<()>,
}

impl Conversation {
    async fn start(answers: &[&'static str]) -> Self {
        let (captured, requests) = mpsc::unbounded_channel();
        let answers = std::sync::Arc::new(Mutex::new(VecDeque::from(answers.to_vec())));
        let endpoint = axum::Router::new().route(
            "/v1/chat/completions",
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                let captured = captured.clone();
                let answers = answers.clone();
                async move {
                    // Chat completion notifications use a separate non-streaming request.
                    if body["stream"] != true {
                        return (
                            [("content-type", "application/json")],
                            json!({"choices":[{"message":{"role":"assistant","content":"Review complete."}}]}).to_string(),
                        );
                    }
                    captured.send(body).unwrap();
                    let answer = answers.lock().unwrap().pop_front().expect("unexpected chat turn");
                    let delta = json!({"choices":[{
                        "index":0,"delta":{"content":answer},"finish_reason":"stop",
                    }]});
                    (
                        [("content-type", "text/event-stream")],
                        format!("data: {delta}\n\ndata: [DONE]\n\n"),
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let model = tokio::spawn(async move { axum::serve(listener, endpoint).await.unwrap() });
        let gateway = Gateway::start();
        let client = client();
        let (owner, other) = owner_and_intruder(&client, &gateway.base).await;
        let (status, settings) = call(
            &client,
            &gateway.base,
            Some(&owner),
            "PATCH",
            "/api/auth/settings",
            json!({
                "api_keys": {"OPENAI_API_KEY":"fixture-key", "OPENAI_BASE_URL":format!("http://{address}/v1")},
                "selected_model":"fixture-model",
            }),
        )
        .await;
        assert_eq!(status, 200, "{settings}");
        Self {
            gateway,
            client,
            owner,
            other,
            requests,
            model,
        }
    }

    async fn new_session(&self) -> String {
        new_session(&self.client, &self.gateway.base, &self.owner).await
    }

    async fn request(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        call(
            &self.client,
            &self.gateway.base,
            Some(&self.owner),
            method,
            path,
            body,
        )
        .await
    }

    async fn history(&self, session: &str, query: &str) -> Value {
        let (status, body) = self
            .request(
                "GET",
                &format!("/api/sessions/{session}/messages{query}"),
                Value::Null,
            )
            .await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn send(&mut self, session: &str, id: &str, prompt: &str, answer: &str) -> Value {
        let response = self
            .client
            .post(format!("{}/api/chat", self.gateway.base))
            .bearer_auth(&self.owner)
            .json(&json!({"sessionId":session,"clientMessageId":id,"content":prompt}))
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let stream = response.text().await.unwrap();
        assert_eq!(status, 200, "{stream}");
        assert!(
            stream.contains(answer),
            "the answer must stream to the client: {stream}"
        );
        let events: Vec<Value> = stream
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .map(|event| serde_json::from_str(event).unwrap())
            .collect();
        assert!(
            events.iter().any(|event| event["type"] == "done"),
            "{stream}"
        );
        assert!(
            !events.iter().any(|event| event["type"] == "error"),
            "{stream}"
        );
        let request = tokio::time::timeout(Duration::from_secs(5), self.requests.recv())
            .await
            .expect("chat did not reach the model")
            .unwrap();
        assert_eq!(request["model"], "fixture-model");
        // The gateway delivers the terminal event just before releasing the turn.
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (status, streaming) = self
                    .request("GET", "/api/sessions/streaming", Value::Null)
                    .await;
                assert_eq!(status, 200, "{streaming}");
                let sessions = streaming["sessionIds"].as_array().unwrap();
                if !sessions.iter().any(|id| id == session) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("completed chat still appears as active");
        request
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.model.abort();
    }
}

fn dialogue(body: &Value) -> Vec<(&str, &str)> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| {
            let role = message["role"].as_str().unwrap();
            matches!(role, "user" | "assistant")
                .then(|| (role, message["content"].as_str().unwrap()))
        })
        .collect()
}

#[tokio::test]
async fn saved_conversation_continues_after_gateway_restart() {
    let first = "The café review is on Thursday.";
    let reply = "I recorded Thursday.";
    let follow_up = "What day did I say?";
    let reminder = "You said Thursday.";
    let mut chat = Conversation::start(&[reply, reminder]).await;
    let session = chat.new_session().await;
    let request = chat.send(&session, "user-review-first", first, reply).await;
    assert_eq!(dialogue(&request), [("user", first)]);
    let before = chat.history(&session, "").await;
    assert_eq!(dialogue(&before), [("user", first), ("assistant", reply)]);
    assert_eq!(
        before["messages"][0]["clientMessageId"],
        "user-review-first"
    );

    chat.gateway.restart();
    let reopened = chat.history(&session, "").await;
    assert_eq!(reopened["messages"], before["messages"]);
    assert_eq!(reopened["streaming"], false);

    let request = chat
        .send(&session, "user-review-followup", follow_up, reminder)
        .await;
    assert_eq!(
        dialogue(&request),
        [("user", first), ("assistant", reply), ("user", follow_up)]
    );
    assert_eq!(
        dialogue(&chat.history(&session, "").await),
        [
            ("user", first),
            ("assistant", reply),
            ("user", follow_up),
            ("assistant", reminder)
        ]
    );
}

#[tokio::test]
async fn stale_prompt_edit_preserves_the_saved_turn_and_follow_up_context() {
    let first = "Make a review checklist.";
    let checklist = "Start by checking the date.";
    let original = "Set the date to Monday.";
    let saved = "I wrote down Monday.";
    let follow_up = "Which date is in the checklist?";
    let reply = "The checklist says Monday.";
    let mut chat = Conversation::start(&[checklist, saved, reply]).await;
    let session = chat.new_session().await;
    chat.send(&session, "user-checklist-start", first, checklist)
        .await;
    chat.send(&session, "user-checklist-date", original, saved)
        .await;
    let before = chat.history(&session, "").await;
    let path = format!("/api/sessions/{session}/restart-from");
    let id = &before["messages"][2]["id"];

    let (status, body) = chat
        .request(
            "POST",
            &path,
            json!({"messageId":id,"expectedContent":"A stale edit"}),
        )
        .await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(body["error"], "CONFLICT");
    assert_eq!(
        chat.history(&session, "").await["messages"],
        before["messages"]
    );

    let request = chat
        .send(&session, "user-checklist-follow-up", follow_up, reply)
        .await;
    assert_eq!(
        dialogue(&request),
        [
            ("user", first),
            ("assistant", checklist),
            ("user", original),
            ("assistant", saved),
            ("user", follow_up),
        ]
    );
    assert_eq!(
        dialogue(&chat.history(&session, "").await),
        [
            ("user", first),
            ("assistant", checklist),
            ("user", original),
            ("assistant", saved),
            ("user", follow_up),
            ("assistant", reply),
        ]
    );
}

#[tokio::test]
#[ignore = "restart-from still replays the discarded turn from saved chat events"]
async fn accepted_prompt_edit_replaces_the_turn_in_history_and_provider_context() {
    let first = "Make a review checklist.";
    let checklist = "Start by checking the date.";
    let original = "Set the date to Monday.";
    let discarded = "I wrote down Monday.";
    let corrected = "Set the date to Tuesday instead.";
    let reply = "The checklist now says Tuesday.";
    let mut chat = Conversation::start(&[checklist, discarded, reply]).await;
    let session = chat.new_session().await;
    chat.send(&session, "user-checklist-start", first, checklist)
        .await;
    chat.send(&session, "user-checklist-date", original, discarded)
        .await;
    let before = chat.history(&session, "").await;
    let id = before["messages"][2]["id"].as_str().unwrap();
    let (status, truncated) = chat
        .request(
            "POST",
            &format!("/api/sessions/{session}/restart-from"),
            json!({"messageId":id,"expectedContent":original}),
        )
        .await;
    assert_eq!(status, 200, "{truncated}");
    let retained = [("user", first), ("assistant", checklist)];
    assert_eq!(dialogue(&truncated), retained);
    assert_eq!(dialogue(&chat.history(&session, "").await), retained);

    let request = chat
        .send(&session, "user-checklist-edited", corrected, reply)
        .await;
    assert_eq!(
        dialogue(&request),
        [
            ("user", first),
            ("assistant", checklist),
            ("user", corrected)
        ]
    );
    assert_eq!(
        dialogue(&chat.history(&session, "").await),
        [
            ("user", first),
            ("assistant", checklist),
            ("user", corrected),
            ("assistant", reply),
        ]
    );
}

#[tokio::test]
async fn transcript_pages_and_prompt_jumps_keep_their_positions_when_new_turns_arrive() {
    let turns = [
        (
            "user-itinerary-first",
            "Start the itinerary in Zürich.",
            "Zürich is first.",
        ),
        (
            "user-itinerary-train",
            "Add a train to Basel.",
            "Basel is next.",
        ),
        (
            "user-itinerary-final",
            "Add the return journey.",
            "The trip ends in Zürich.",
        ),
    ];
    let mut chat = Conversation::start(&turns.map(|(_, _, answer)| answer)).await;
    let session = chat.new_session().await;
    for (id, prompt, answer) in &turns[..2] {
        chat.send(&session, id, prompt, answer).await;
    }
    let old_tail = chat.history(&session, "?limit=2").await;
    assert_eq!(old_tail["total"], 4);
    assert_eq!(old_tail["hasMore"], true);
    assert_eq!(
        dialogue(&old_tail),
        [("user", turns[1].1), ("assistant", turns[1].2)]
    );

    let (id, prompt, answer) = turns[2];
    chat.send(&session, id, prompt, answer).await;
    let tail = chat.history(&session, "?limit=2").await;
    assert_eq!(tail["total"], 6);
    assert_eq!(tail["hasMore"], true);
    assert_eq!(dialogue(&tail), [("user", prompt), ("assistant", answer)]);
    let older = chat.history(&session, "?before=4&limit=2").await;
    assert_eq!(older["messages"], old_tail["messages"]);
    let first = chat.history(&session, "?before=2&limit=2").await;
    assert_eq!(first["hasMore"], false);
    assert_eq!(
        dialogue(&first),
        [("user", turns[0].1), ("assistant", turns[0].2)]
    );

    let index = chat.history(&session, "?view=prompt-index").await;
    assert_eq!(
        index["prompts"],
        json!(turns.iter().enumerate().map(|(turn, (id, prompt, _))| {
        let i = turn * 2;
        json!({"id":format!("{session}-{i}"),"index":i,"clientMessageId":id,"preview":prompt})
    }).collect::<Vec<_>>())
    );
    let jump = chat.history(&session, "?start=2&limit=1").await;
    assert_eq!(jump["start"], 2);
    assert_eq!(jump["end"], 3);
    assert_eq!(jump["messages"], json!([old_tail["messages"][0]]));
}

#[tokio::test]
async fn two_open_chats_keep_separate_transcripts_and_provider_context() {
    let first = "Review the garden plan.";
    let first_reply = "The garden needs shade.";
    let second = "Review the travel budget.";
    let second_reply = "Leave room for the train fare.";
    let follow_up = "Which area should I look at?";
    let follow_up_reply = "Start with the afternoon shade.";
    let mut chat = Conversation::start(&[first_reply, second_reply, follow_up_reply]).await;
    let garden = chat.new_session().await;
    let travel = chat.new_session().await;
    chat.send(&garden, "user-garden-review", first, first_reply)
        .await;
    assert_eq!(chat.history(&travel, "").await["messages"], json!([]));
    let request = chat
        .send(&travel, "user-travel-review", second, second_reply)
        .await;
    assert_eq!(dialogue(&request), [("user", second)]);

    let request = chat
        .send(&garden, "user-garden-followup", follow_up, follow_up_reply)
        .await;
    assert_eq!(
        dialogue(&request),
        [
            ("user", first),
            ("assistant", first_reply),
            ("user", follow_up)
        ]
    );
    assert_eq!(
        dialogue(&chat.history(&travel, "").await),
        [("user", second), ("assistant", second_reply)]
    );
    assert_eq!(chat.history(&garden, "").await["total"], 4);

    let (status, body) = call(
        &chat.client,
        &chat.gateway.base,
        Some(&chat.other),
        "GET",
        &format!("/api/sessions/{garden}/messages?view=prompt-index"),
        Value::Null,
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"], "SESSION_NOT_FOUND");
}

#[tokio::test]
async fn archiving_a_conversation_removes_it_from_active_chat_after_restart() {
    let mut chat = Conversation::start(&["The notes are ready."]).await;
    let session = chat.new_session().await;
    chat.send(
        &session,
        "user-review-archive",
        "Wrap up the review notes.",
        "The notes are ready.",
    )
    .await;

    let path = format!("/api/sessions/{session}");
    let (status, renamed) = chat
        .request("PATCH", &path, json!({"name":"Design review"}))
        .await;
    assert_eq!(status, 200, "{renamed}");
    assert_eq!(renamed["name"], "Design review");
    let (status, archived) = chat
        .request("POST", &format!("{path}/archive"), Value::Null)
        .await;
    assert_eq!(status, 200, "{archived}");
    assert_eq!(archived["status"], "archived");

    chat.gateway.restart();
    let (status, recent) = chat
        .request("GET", "/api/sessions/last-active", Value::Null)
        .await;
    assert_eq!(status, 200, "{recent}");
    assert!(recent["session"].is_null(), "{recent}");
    let (status, list) = chat
        .request("GET", "/api/sessions?status=archived", Value::Null)
        .await;
    assert_eq!(status, 200, "{list}");
    let archived = list["sessions"].as_array().unwrap();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0]["id"], session);
    assert_eq!(archived[0]["name"], "Design review");
    let (status, body) = chat
        .request("GET", &format!("{path}/messages"), Value::Null)
        .await;
    assert_eq!(status, 404, "{body}");

    let (status, body) = chat
        .request(
            "POST",
            "/api/chat",
            json!({"sessionId":session,"content":"Reopen the review."}),
        )
        .await;
    assert_eq!(status, 404, "{body}");
    assert!(chat.requests.try_recv().is_err());
}
