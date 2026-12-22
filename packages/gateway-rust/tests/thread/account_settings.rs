//! Settings read and write belong to the authenticated interactive session.
//! The fixture never contacts a provider or sends a real message.
use super::{Chats, Duration, JoinHandle, Value, json};

const GET: &str = "settings.get";
const UPDATE: &str = "settings.update";
const PRIVATE: &str = "private-test-only-key-011";
impl Chats {
    async fn settings(&self) -> Value {
        let result = self
            .post(
                "tools/execute",
                json!({"sessionId":self.source(),"tool":GET,"input":{}}),
            )
            .await;
        assert_eq!(result["ok"], true, "{result}");
        assert!(!result.to_string().contains(PRIVATE));
        assert!(!result.to_string().contains("fixture-key"));
        assert!(result["data"].get("userId").is_none());
        assert!(result["data"].get("apiKeys").is_none());
        result["data"].clone()
    }
    async fn patch_account(&self, input: Value) {
        self.client
            .patch(self.url("auth/settings"))
            .bearer_auth(&self.token)
            .json(&input)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    async fn secret_prompt(&self, input: Value) -> (Value, JoinHandle<Value>) {
        let (prompt, call) = self.reviewed(UPDATE, input).await;
        assert!(!prompt.to_string().contains(PRIVATE));
        let id = prompt["id"].as_str().unwrap();
        self.post(&format!("consent/{id}/approve"), json!({})).await;
        let secret = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                assert!(!call.is_finished(), "Private entry was skipped");
                let pending = self.get("secrets/requests").await;
                if let Some(item) = pending["requests"].as_array().unwrap().first() {
                    break item.clone();
                }
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(secret["sessionId"], self.source());
        assert_eq!(secret["requestedBy"], UPDATE);
        assert!(!secret.to_string().contains(PRIVATE));
        (secret, call)
    }
    async fn secret_answer(&self, secret: Value, call: JoinHandle<Value>, approve: bool) -> Value {
        let id = secret["id"].as_str().unwrap();
        let (action, input) = if approve {
            ("submit", json!({"value":PRIVATE}))
        } else {
            ("cancel", json!({}))
        };
        let response = self
            .post(&format!("secrets/requests/{id}/{action}"), input)
            .await;
        let result = call.await.unwrap();
        assert!(!response.to_string().contains(PRIVATE));
        assert!(!result.to_string().contains(PRIVATE));
        assert_eq!(self.get("secrets/requests").await["requests"], json!([]));
        result
    }
}
#[tokio::test]
async fn account_settings_bind_approval_to_saved_fields_and_validate_closed_schema() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    let before = h.settings().await;
    assert_eq!(before["configuredCredentials"], json!(["OPENAI_API_KEY"]));
    assert_eq!(before["config"]["OPENAI_BASE_URL"], "http://127.0.0.1:9/v1");
    assert_eq!(before["selectedModel"], "fixture-model");
    assert_eq!(before["defaultChatRuntimeMode"], "supervised");
    assert_eq!(before["defaultAgentSandbox"], false);
    assert_eq!(before["jaitBackend"], "openai");
    assert_eq!(before["disabledTools"], json!([]));
    for invalid in [
        json!({}),
        json!({"theme":null}),
        json!({"selectedModel":false}),
        json!({"chatProvider":" "}),
        json!({"config":{"OPENAI_API_KEY":PRIVATE}}),
        json!({"credential":"OPENAI_API_KEY","theme":"light"}),
        json!({"apiKeys":{"foo":PRIVATE}}),
        json!({"navigationOrder":["chat",3]}),
        json!({"config":{"OPENAI_BASE_URL":"http://127.0.0.1:8/v1"}}),
        json!({"config":{"GEMINI_BASE_URL":"https://example.invalid/?access=private"}}),
        json!({"disabledTools":["missing.tool"]}),
        json!({"backendCredential":"no-such-backend"}),
        json!({"channel":{"id":"telegram","token":PRIVATE}}),
        json!({"meetingRecording":{"obsidianToken":PRIVATE}}),
        json!({"emailAccount":{"id":"unknown","displayName":"Someone"}}),
    ] {
        let reply = h.denied(UPDATE, invalid).await;
        assert!(!reply.to_string().contains(PRIVATE));
    }
    let dry=h.post("tools/execute",json!({"sessionId":h.source(),"tool":UPDATE,"dryRun":true,"input":{"config":{"OPENAI_API_KEY":PRIVATE}}})).await;
    assert!(!dry.to_string().contains(PRIVATE));
    let (prompt, call) = h.reviewed(UPDATE, json!({"theme":"light"})).await;
    assert_eq!(prompt["preview"]["theme"], "light");
    assert_eq!(h.finish(prompt, call, false).await["ok"], false);
    assert_eq!(h.settings().await["theme"], before["theme"]);
    let (prompt, call) = h.reviewed(UPDATE, json!({"theme":"light"})).await;
    h.patch_account(json!({"theme":"dark"})).await;
    assert_eq!(h.finish(prompt, call, true).await["ok"], false);
    assert_eq!(h.settings().await["theme"], "dark");
    let updated = h
        .approve(
            UPDATE,
            json!({"theme":"light","selectedModel":null,"chatStreamingAction":"queue",
        "jaitBackend":"ollama","navigationOrder":["chat","settings","chat"],
        "config":{"OLLAMA_MODEL":"  fixture  "}}),
        )
        .await;
    assert_eq!(updated["href"], "/settings");
    assert_eq!(updated["destinationLinks"][0]["href"], "/settings");
    let current = h.settings().await;
    assert_eq!(current["theme"], "light");
    assert!(current["selectedModel"].is_null());
    assert_eq!(current["navigationOrder"], json!(["chat", "settings"]));
    assert_eq!(current["chatStreamingAction"], "queue");
    assert_eq!(current["jaitBackend"], "ollama");
    assert_eq!(current["config"]["OLLAMA_MODEL"], "fixture");
    h.approve(UPDATE, json!({"config":{"OLLAMA_MODEL":null}}))
        .await;
    assert!(h.settings().await["config"]["OLLAMA_MODEL"].is_null());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_settings_private_credentials_never_follow_a_changed_destination() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    let backend = |host: &str| json!({"backendInstances":[{"id":"local","name":"Server","type":"vllm","baseUrl":host}]});
    h.approve(UPDATE, backend("127.0.0.1:9")).await;
    let (request, job) = h.secret_prompt(json!({"backendCredential":"local"})).await;
    assert!(
        request["prompt"]
            .as_str()
            .unwrap()
            .contains("http://127.0.0.1:9/v1")
    );
    h.patch_account(json!({"theme":"dark"})).await;
    assert_eq!(h.secret_answer(request, job, true).await["ok"], true);
    let account = h.settings().await;
    assert_eq!(account["theme"], "dark");
    assert_eq!(account["backendInstances"][0]["hasCredential"], true);
    h.approve(UPDATE, backend("http://127.0.0.1:9/v1")).await;
    assert_eq!(
        h.settings().await["backendInstances"][0]["hasCredential"],
        true
    );
    let (request, job) = h.secret_prompt(json!({"backendCredential":"local"})).await;
    h.approve(UPDATE, backend("127.0.0.1:8")).await;
    assert_eq!(h.secret_answer(request, job, true).await["ok"], false);
    assert_eq!(
        h.settings().await["backendInstances"][0]["hasCredential"],
        false
    );
    let (request, job) = h.secret_prompt(json!({"credential":"BRAVE_API_KEY"})).await;
    assert_eq!(h.secret_answer(request, job, false).await["ok"], false);
    assert_eq!(
        h.settings().await["configuredCredentials"],
        json!(["OPENAI_API_KEY"])
    );
    let (request, job) = h.secret_prompt(json!({"credential":"BRAVE_API_KEY"})).await;
    assert_eq!(h.secret_answer(request, job, true).await["ok"], true);
    assert_eq!(
        h.settings().await["configuredCredentials"],
        json!(["OPENAI_API_KEY", "BRAVE_API_KEY"])
    );
    h.approve(UPDATE, json!({"clearCredential":"BRAVE_API_KEY"}))
        .await;
    assert_eq!(
        h.settings().await["configuredCredentials"],
        json!(["OPENAI_API_KEY"])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn account_settings_use_owned_email_channel_and_meeting_services() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    {
        let db = rusqlite::Connection::open(h.gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute("INSERT INTO email_accounts (id,user_id,provider,email,display_name,status,error,created_at,updated_at)
            SELECT 'account-test',user_id,'imap','user@example.invalid','Original','error',?1,'2026-01-02','2026-01-02' FROM sessions WHERE id=?2",
            rusqlite::params![PRIVATE,h.source()]).unwrap();
    }
    let before = h.settings().await;
    assert_eq!(before["emailAccounts"][0]["displayName"], "Original");
    let email=h.approve(UPDATE,json!({"emailAccount":{"id":"account-test","signature":"Only for tests","signatureEnabled":false}})).await;
    assert!(
        email["destinationLinks"][0]["href"]
            .as_str()
            .unwrap()
            .contains("account-test")
    );
    let email = h.get("email/accounts").await;
    assert_eq!(email["accounts"][0]["signature"], "Only for tests");
    assert_eq!(email["accounts"][0]["signatureEnabled"], false);
    let channel = h
        .approve(
            UPDATE,
            json!({"channel":{"id":"telegram","notifications":true}}),
        )
        .await;
    assert!(
        channel["destinationLinks"][0]["href"]
            .as_str()
            .unwrap()
            .contains("telegram")
    );
    let (prompt, call) = h
        .secret_prompt(json!({"channel":{"id":"telegram","credential":"prompt"}}))
        .await;
    assert_eq!(h.secret_answer(prompt, call, true).await["ok"], true);
    let current = h.settings().await;
    let tg = current["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "telegram")
        .unwrap();
    assert_eq!(tg["config"]["notifications"], true);
    assert_eq!(tg["hasCredential"], true);
    assert!(tg.get("qr").is_none());
    assert!(tg["config"].get("token").is_none());
    h.approve(
        UPDATE,
        json!({"channel":{"id":"telegram","credential":"clear"}}),
    )
    .await;
    h.denied(
        UPDATE,
        json!({"meetingRecording":{"obsidianCredential":"prompt"}}),
    )
    .await;
    let observation=h.approve(UPDATE,json!({"meetingRecording":{"obsidianUrl":"http://127.0.0.1:12345","obsidianVault":"Private"}})).await;
    assert_eq!(observation["meetingRecording"]["obsidianVault"], "Private");
    let (prompt, call) = h
        .secret_prompt(json!({"meetingRecording":{"obsidianCredential":"prompt"}}))
        .await;
    assert_eq!(h.secret_answer(prompt, call, true).await["ok"], true);
    assert_eq!(
        h.settings().await["meetingRecording"]["hasObsidianToken"],
        true
    );
    h.denied(
        UPDATE,
        json!({"meetingRecording":{"obsidianUrl":"http://127.0.0.1:12344"}}),
    )
    .await;
    h.approve(
        UPDATE,
        json!({"meetingRecording":{"obsidianUrl":"http://localhost:12345/"}}),
    )
    .await;
    assert_eq!(
        h.settings().await["meetingRecording"]["obsidianUrl"],
        "http://localhost:12345/"
    );
    h.approve(
        UPDATE,
        json!({"meetingRecording":{"obsidianUrl":"http://127.0.0.1:12345"}}),
    )
    .await;
    h.approve(
        UPDATE,
        json!({"meetingRecording":{"obsidianCredential":"clear"}}),
    )
    .await;
    let after = h.settings().await;
    assert_eq!(after["meetingRecording"]["hasObsidianToken"], false);
    assert_eq!(
        after["meetingRecording"]["obsidianUrl"],
        "http://127.0.0.1:12345"
    );
    assert_eq!(
        after["channels"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == "telegram")
            .unwrap()["hasCredential"],
        false
    );

    let invitation = h.post("auth/invitations", json!({})).await;
    let other=h.post("auth/register",json!({"username":"guest","password":"other-test-password","invitation":invitation["invitation"]})).await;
    let token = other["access_token"].as_str().unwrap().to_owned();
    let source = h
        .client
        .post(h.url("sessions"))
        .bearer_auth(&token)
        .json(&json!({"name":"Other"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let guest = Chats { token, source, ..h };
    let isolated = guest.settings().await;
    assert!(isolated.get("channels").is_none() && isolated.get("meetingRecording").is_none());
    assert_eq!(isolated["emailAccounts"], json!([]));
    guest
        .denied(UPDATE, json!({"channel":{"id":"telegram","progress":true}}))
        .await;
    guest
        .denied(
            UPDATE,
            json!({"meetingRecording":{"obsidianVault":"other"}}),
        )
        .await;
    guest
        .denied(
            UPDATE,
            json!({"emailAccount":{"id":"account-test","displayName":"other"}}),
        )
        .await;
}
