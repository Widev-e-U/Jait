//! Cross-chat effects through the standalone gateway and loopback fixtures.
#[path = "account_settings.rs"]
mod account_settings;
#[path = "plan_tools.rs"]
mod plan_tools;
use super::{Gateway, recorded_model, team_tools_fixture};
use reqwest::Client;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::task::JoinHandle;

const CONTROL: &str = "chat.control";
const CREATE: &str = "project.chat.create";
struct Chats {
    gateway: Gateway,
    client: Client,
    token: String,
    source: Value,
}
impl Chats {
    async fn start(model: &str) -> Self {
        let gateway = Gateway::start();
        let (client, token, source) = team_tools_fixture(&gateway, json!([])).await;
        let h = Self {
            gateway,
            client,
            token,
            source,
        };
        h.client.patch(h.url("auth/settings")).bearer_auth(&h.token)
            .json(&json!({"api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":model},"selected_model":"fixture-model"}))
            .send().await.unwrap().error_for_status().unwrap();
        h
    }
    fn url(&self, path: &str) -> String {
        format!("{}/api/{path}", self.gateway.base)
    }
    fn source(&self) -> &str {
        self.source["id"].as_str().unwrap()
    }
    async fn get(&self, path: &str) -> Value {
        self.client
            .get(self.url(path))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn post(&self, path: &str, value: Value) -> Value {
        self.client
            .post(self.url(path))
            .bearer_auth(&self.token)
            .json(&value)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap()
    }
    async fn choose(&self, id: &str, model: &str) {
        self.client.patch(self.url(&format!("sessions/{id}/state"))).bearer_auth(&self.token)
            .json(&json!({"chat.provider":"jait","chat.cliModels":{"jait":model,"unrelated":"unrelated-model"},
                "chat.reasoningEffort":"high","chat.providerRuntimeMode":"supervised"}))
            .send().await.unwrap().error_for_status().unwrap();
    }
    async fn target(&self) -> String {
        self.post(
            "sessions",
            json!({"projectId":self.source["projectId"],"projectPath":self.gateway.directory}),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .into()
    }
    fn start_call(&self, tool: &str, input: &Value) -> JoinHandle<Value> {
        let request=self.client.post(self.url("tools/execute")).bearer_auth(&self.token)
            .json(&json!({"tool":tool,"input":input,"sessionId":self.source(),"consentTimeoutMs":10000}));
        tokio::spawn(async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap()
        })
    }
    async fn denied(&self, tool: &str, input: Value) -> Value {
        let value = tokio::time::timeout(Duration::from_secs(5), self.start_call(tool, &input))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(value["ok"], false, "{value}");
        assert_eq!(self.get("consent/pending").await["requests"], json!([]));
        value
    }
    async fn reviewed(&self, tool: &str, input: Value) -> (Value, JoinHandle<Value>) {
        let mut call = self.start_call(tool, &input);
        let prompt = tokio::time::timeout(Duration::from_secs(7), async {
            loop {
                if call.is_finished() {
                    panic!(
                        "expected a consent request, received {:?}",
                        (&mut call).await
                    )
                }
                let pending = self.get("consent/pending").await;
                if let Some(first) = pending["requests"].as_array().unwrap().first() {
                    break first.clone();
                }
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(prompt["toolName"], tool);
        assert_eq!(prompt["individualApproval"], true);
        assert_ne!(prompt["canApproveForever"], true);
        assert_eq!(prompt["sessionId"], self.source());
        if let Some(text) = input.get("message").filter(|msg| *msg != "") {
            assert_eq!(prompt["preview"]["message"], *text)
        }
        let id = prompt["id"].as_str().unwrap();
        let rejected = self
            .client
            .post(self.url(&format!("consent/{id}/approve-all")))
            .bearer_auth(&self.token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 409);
        (prompt, call)
    }
    async fn finish(&self, prompt: Value, call: JoinHandle<Value>, approve: bool) -> Value {
        let id = prompt["id"].as_str().unwrap();
        let choice = if approve { "approve" } else { "reject" };
        self.post(&format!("consent/{id}/{choice}"), json!({}))
            .await;
        call.await.unwrap()
    }
    async fn approve(&self, tool: &str, input: Value) -> Value {
        let (prompt, call) = self.reviewed(tool, input).await;
        let value = self.finish(prompt, call, true).await;
        assert_eq!(value["ok"], true, "{value}");
        value["data"].clone()
    }
    async fn assert_streaming_accounts(&self, id: &str) {
        // While the model is held, the same URL must stay private across accounts.
        let invitation = self.post("auth/invitations", json!({})).await;
        let other = self
        .post(
            "auth/register",
            json!({"username":"other","password":"other-test-password","invitation":invitation["invitation"]}),
        )
        .await;
        for (token, expected) in [
            (self.token.as_str(), json!([id])),
            (other["access_token"].as_str().unwrap(), json!([])),
        ] {
            let list = self
                .client
                .get(self.url("sessions/streaming"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(list.status(), 200);
            assert_eq!(
                list.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store"
            );
            assert_eq!(
                list.json::<Value>().await.unwrap(),
                json!({"sessionIds": expected})
            );
        }
    }
    fn queued_failure(&self, id: &str) -> &'static str {
        let message = rusqlite::Connection::open_with_flags(
            self.gateway.directory.join("gateway.sqlite"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .and_then(|db| {
            db.query_row(
                "SELECT json_extract(payload, '$.message') FROM session_events
                 WHERE session_id=?1 AND type='rust.chat.stream'
                   AND json_extract(payload, '$.type') IN ('done','error')
                 ORDER BY log_id DESC LIMIT 1",
                [id],
                |row| row.get::<_, String>(0),
            )
        });
        match message.as_deref() {
            Ok("A turn is already active") => "busy",
            Ok("Chat capacity unavailable") => "capacity",
            Ok("Invalid chat history.") => "history",
            Ok("Invalid chat configuration.") => "configuration",
            Ok("The chat context changed.") => "context changed",
            Ok("The gateway could not read or save the chat.") => "storage",
            Ok("Chat event delivery failed.") => "delivery",
            Ok("The provider failed to complete the reply.") => "provider",
            Ok("Chat history limit reached") => "history limit",
            Ok(text) if text.starts_with("The request exceeds this model") => "context limit",
            Ok(_) => "other",
            Err(_) => "unavailable",
        }
    }

    async fn await_runtime(&self, id: &str, state: &str) {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let runtime = self.get(&format!("sessions/{id}/runtime")).await;
                if runtime["state"] == state && !runtime["running"].as_bool().unwrap() {
                    assert!(runtime["startedAt"].is_null());
                    return;
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn streaming_lists_are_private_during_and_after_a_turn() {
    let (writer, mut started) = tokio::sync::mpsc::unbounded_channel();
    let api = axum::Router::new().route("/v1/chat/completions", axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
        let writer = writer.clone();
        async move {
            if body["stream"] == false {
                return ([("content-type","application/json")],json!({"choices":[{"message":{"role":"assistant","content":"Task completed."}}]}).to_string());
            }
            let (release, wait) = tokio::sync::oneshot::channel::<()>();
            writer.send(release).unwrap();
            wait.await.unwrap();
            let delta = json!({"choices":[{"delta":{"content":"Done"},"finish_reason":"stop"}]});
            ([("content-type","text/event-stream")], format!("data: {delta}\n\ndata: [DONE]\n\n"))
        }
    }));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, api).await.unwrap() });
    let h = Chats::start(&base).await;
    let id = h.target().await;
    h.choose(&id, "fixture-model").await;
    let sent = h
        .approve(
            CONTROL,
            json!({"sessionId":id,"action":"send","message":"Start here"}),
        )
        .await;
    assert_eq!(sent["accepted"], true);
    let release = tokio::time::timeout(Duration::from_secs(6), started.recv())
        .await
        .unwrap()
        .unwrap();
    h.assert_streaming_accounts(&id).await;
    release.send(()).unwrap();
    h.await_runtime(&id, "completed").await;
    let idle = h
        .client
        .get(h.url("sessions/streaming"))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(idle.status(), 200);
    assert_eq!(
        idle.headers()[reqwest::header::CACHE_CONTROL],
        "private, no-store"
    );
    assert_eq!(
        idle.json::<Value>().await.unwrap(),
        json!({"sessionIds":[]})
    );
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn project_chat_create_pins_settings_and_reports_real_acceptance() {
    let (base, mut received, server) = recorded_model().await;
    let h = Chats::start(&base).await;
    let args = json!({"projectId":h.source["projectId"],"message":"Exact initial message\nPreserve this line."});
    // An account model exists but cannot stand in for a chat selection.
    h.denied(CREATE, args.clone()).await;
    h.choose(h.source(), "fixture-model").await;
    let mut invalid_settings = args.clone();
    invalid_settings["providerId"] = json!("p".repeat(129));
    let invalid = h.denied(CREATE, invalid_settings).await;
    assert_eq!(invalid["message"], "The chosen chat settings are invalid.");
    let (prompt, call) = h.reviewed(CREATE, args.clone()).await;
    assert_eq!(prompt["preview"]["projectId"], h.source["projectId"]);
    assert_eq!(prompt["preview"]["selection"]["model"], "fixture-model");
    assert_eq!(h.finish(prompt, call, false).await["ok"], false);
    let (prompt, call) = h.reviewed(CREATE, args.clone()).await;
    h.choose(h.source(), "changed").await;
    assert_eq!(h.finish(prompt, call, true).await["ok"], false);
    assert_eq!(
        h.get("tools/sessions.list").await["sessions"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(received.try_recv().is_err());
    h.choose(h.source(), "fixture-model").await;
    let data = h.approve(CREATE, args.clone()).await;
    let id = data["session"]["id"].as_str().unwrap();
    assert_ne!(id, h.source());
    assert_eq!(data["session"]["name"], "Exact initial message");
    assert_eq!(data["session"]["projectId"], h.source["projectId"]);
    assert_eq!(data["accepted"], true);
    assert_eq!(data["queued"], false);
    assert_eq!(data["href"], format!("/chat?sessionId={id}"));
    assert_eq!(data["destinationLinks"][0]["href"], data["href"]);
    let state = h.get(&format!("sessions/{id}/state")).await;
    assert_eq!(state["chat.provider"], "jait");
    assert_eq!(state["chat.cliModels"], json!({"jait":"fixture-model"}));
    assert_eq!(state["chat.reasoningEffort"], "high");
    assert_eq!(state["chat.providerRuntimeMode"], "supervised");
    let request = tokio::time::timeout(Duration::from_secs(8), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request["model"], "fixture-model");
    assert!(
        request["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["role"] == "user" && m["content"] == args["message"])
    );
    h.await_runtime(id, "completed").await;
    let visible = h.get(&format!("sessions/{id}/messages")).await;
    assert!(visible.to_string().contains("Direct answer"));
    let source = h.get(&format!("sessions/{}/messages", h.source())).await;
    assert!(!source.to_string().contains("Exact initial message"));
    let folder = h.gateway.directory.join("child");
    std::fs::create_dir(&folder).unwrap();
    let data = h
        .approve(
            CREATE,
            json!({"projectRoot":folder,"message":"In the child folder","title":"Child chat"}),
        )
        .await;
    assert_eq!(data["project"]["rootPath"], json!(folder));
    assert_eq!(data["session"]["name"], "Child chat");
    assert_ne!(data["session"]["projectId"], h.source["projectId"]);
    h.await_runtime(data["session"]["id"].as_str().unwrap(), "completed")
        .await;
    assert!(received.try_recv().is_ok());
    server.abort();
}

#[tokio::test]
async fn project_chat_create_returns_the_new_chat_when_submission_is_rejected() {
    let (base, mut received, server) = recorded_model().await;
    let h = Chats::start(&base).await;
    let provider = "missing-fixture-provider";
    let input = json!({
        "projectId": h.source["projectId"],
        "message": "Keep the created chat",
        "providerId": provider,
    });
    let (review, call) = h.reviewed(CREATE, input).await;
    let result = h.finish(review, call, true).await;
    assert_eq!(result["ok"], false, "{result}");
    assert!(
        result["message"].as_str().unwrap().contains("HTTP 400"),
        "{result}"
    );
    let data = &result["data"];
    let id = data["session"]["id"].as_str().unwrap();
    assert_ne!(id, h.source());
    assert_eq!(data["session"]["projectId"], h.source["projectId"]);
    assert_eq!(data["accepted"], false);
    assert_eq!(data["href"], format!("/chat?sessionId={id}"));
    assert_eq!(data["pageLinks"][0]["href"], data["href"]);
    assert_eq!(data["destinationLinks"][0]["href"], data["href"]);
    assert_eq!(
        h.get(&format!("sessions/{id}/state")).await["chat.provider"],
        provider
    );
    assert!(received.try_recv().is_err());
    server.abort();
}

#[tokio::test]
async fn cross_chat_refuses_foreign_sessions_self_and_unauthorized_settings() {
    let (base, mut received, server) = recorded_model().await;
    let h = Chats::start(&base).await;
    h.denied(CONTROL, json!({"sessionId":h.source(),"action":"status"}))
        .await;
    let target = h.target().await;
    h.denied(
        CONTROL,
        json!({"sessionId":target,"action":"send","message":"no selection"}),
    )
    .await;
    h.choose(&target, "fixture-model").await;
    for args in [
        json!({"sessionId":target,"action":"send","message":"hello","model":"different"}),
        json!({"sessionId":target,"action":"queue","message":"   "}),
        json!({"sessionId":target,"action":"steer","message":"idle"}),
    ] {
        h.denied(CONTROL, args).await;
    }
    h.choose(h.source(), "fixture-model").await;
    for input in [
        json!({"projectId":h.source["projectId"],"message":"no","runtimeMode":"full-access"}),
        json!({"projectId":h.source["projectId"],"message":"no","reasoningEffort":"bad value"}),
        json!({"projectRoot":h.gateway.directory.join(".git"),"message":"no"}),
        json!({"projectRoot":h.gateway.directory.parent(),"message":"no"}),
        json!({"projectRoot":"relative","message":"no"}),
    ] {
        h.denied(CREATE, input).await;
    }
    let invitation = h.post("auth/invitations", json!({})).await;
    let other=h.post("auth/register",json!({"username":"other","password":"other-test-password","invitation":invitation["invitation"]})).await;
    let foreign = h
        .client
        .post(h.url("sessions"))
        .bearer_auth(other["access_token"].as_str().unwrap())
        .json(&json!({"name":"private-title"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    for action in ["send", "queue", "status", "stop", "steer"] {
        let denied = h
            .denied(
                CONTROL,
                json!({"action":action,"sessionId":foreign["id"],"message":"unauthorized"}),
            )
            .await;
        assert!(!denied.to_string().contains("private-title"))
    }
    let (prompt, call) = h
        .reviewed(
            CONTROL,
            json!({"sessionId":target,"action":"send","message":"approved text"}),
        )
        .await;
    h.choose(&target, "changed").await;
    assert_eq!(h.finish(prompt, call, true).await["ok"], false);
    assert!(received.try_recv().is_err());
    server.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cross_chat_receipts_steering_cancellation_and_queue_use_the_target_session() {
    let (writer, mut requests) = tokio::sync::mpsc::unbounded_channel::<Value>();
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let api=axum::Router::new().route("/v1/chat/completions",axum::routing::post(move|axum::Json(body):axum::Json<Value>|{
        let writer=writer.clone();let count=count.clone();
        async move{
            if body["stream"]==false{
                return ([("content-type","application/json")],json!({"choices":[{"message":{"role":"assistant","content":"Task completed."}}]}).to_string())
            }
            writer.send(body).unwrap();
            if matches!(count.fetch_add(1,std::sync::atomic::Ordering::SeqCst),0|3){
                // The gateway must acknowledge the request while this turn
                // is waiting on the provider. The test stops this turn.
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
            let delta=json!({"choices":[{"delta":{"content":"Next answer"},"finish_reason":"stop"}]});
            ([("content-type","text/event-stream")],format!("data: {delta}\n\ndata: [DONE]\n\n"))
        }
    }));
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", socket.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(socket, api).await.unwrap() });
    let h = Chats::start(&base).await;
    let id = h.target().await;
    h.choose(&id, "fixture-model").await;
    h.choose(h.source(), "source-model").await;
    let input = |action: &str, msg: &str| json!({"sessionId":id,"action":action,"message":msg});
    let sent = h.approve(CONTROL, input("send", "Start here")).await;
    assert_eq!(sent["accepted"], true);
    assert_eq!(sent["queued"], false);
    let incoming = tokio::time::timeout(Duration::from_secs(6), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(incoming["model"], "fixture-model");
    assert!(incoming["messages"].to_string().contains("Start here"));
    h.assert_streaming_accounts(&id).await;
    h.denied(CONTROL, input("send", "Should not run")).await;
    let steered = h
        .approve(CONTROL, input("steer", "Consider this before finishing"))
        .await;
    assert!(steered["turnId"].is_string() && steered["queuedMessageId"].is_string());
    let payload = "z".repeat(220);
    let queued = h.approve(CONTROL, input("queue", &payload)).await;
    assert_eq!(queued["accepted"], true);
    assert_eq!(queued["queued"], true);
    let status = h.approve(CONTROL, input("status", "")).await;
    assert_eq!(status["state"], "running");
    assert!(status["startedAt"].is_string());
    assert_eq!(status["queued"].as_array().unwrap().len(), 1);
    assert_eq!(status["queued"][0]["content"], "z".repeat(200));
    let stopped = h.approve(CONTROL, input("stop", "")).await;
    assert_eq!(stopped["cancelled"], true);
    let next = match tokio::time::timeout(Duration::from_secs(8), requests.recv()).await {
        Ok(request) => request.unwrap(),
        Err(_) => {
            let runtime = h.approve(CONTROL, input("status", "")).await;
            panic!(
                "queued provider request timed out after stop, state={}, queued={:?}, category={}",
                runtime["state"],
                runtime["queued"].as_array().map(Vec::len),
                h.queued_failure(&id)
            );
        }
    };
    assert_eq!(next["model"], "fixture-model");
    assert!(next["messages"].to_string().contains(&payload));
    assert!(!next["messages"].to_string().contains("Should not run"));
    h.await_runtime(&id, "completed").await;
    assert_eq!(
        h.approve(CONTROL, input("status", "")).await["queued"],
        json!([])
    );
    let idle = h
        .approve(CONTROL, input("queue", "Idle queue starts immediately"))
        .await;
    assert_eq!(idle["queued"], false);
    h.await_runtime(&id, "completed").await;
    assert!(
        requests.try_recv().unwrap()["messages"]
            .to_string()
            .contains("Idle queue starts immediately")
    );
    assert!(requests.try_recv().is_err());

    // A changed target cannot consume a queued approval. Leave it visible
    // for the owner and send nothing to the replacement model.
    let send = h
        .approve(CONTROL, input("send", "Wait for a settings change"))
        .await;
    assert_eq!(send["accepted"], true);
    let held = tokio::time::timeout(Duration::from_secs(8), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(held["model"], "fixture-model");
    let queued = h
        .approve(CONTROL, input("queue", "Keep the original settings"))
        .await;
    assert_eq!(queued["queued"], true);
    h.choose(&id, "changed").await;
    assert_eq!(
        h.approve(CONTROL, input("stop", "")).await["cancelled"],
        true
    );
    h.await_runtime(&id, "queued").await;
    assert!(
        tokio::time::timeout(Duration::from_millis(650), requests.recv())
            .await
            .is_err()
    );
    let state = h.get(&format!("sessions/{id}/state")).await;
    assert_eq!(
        state["queued_messages"][0]["content"],
        "Keep the original settings"
    );
    server.abort();
}
