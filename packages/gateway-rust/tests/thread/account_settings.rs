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
    async fn assert_change(&self, data: &Value, fields: Value) {
        let links = data["destinationLinks"].as_array().unwrap();
        assert_eq!(links.len(), 2);
        let prefix = format!("/chat?sessionId={}&changeId=", self.source());
        let id = links[1]["href"]
            .as_str()
            .unwrap()
            .strip_prefix(&prefix)
            .unwrap();
        let change = self
            .get(&format!("sessions/{}/changes/{id}", self.source()))
            .await;
        assert_eq!(change["change"]["fields"], fields);
        assert_eq!(change["change"]["tool"], UPDATE);
        assert_eq!(change["change"].as_object().unwrap().len(), 3);
        assert!(!change.to_string().contains(PRIVATE));
        let other = self
            .client
            .get(self.url(&format!("sessions/unrelated/changes/{id}")))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        assert_eq!(other.status(), 404);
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
    h.assert_change(&email, json!(["signature", "signatureEnabled"]))
        .await;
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
    h.assert_change(&channel, json!(["notifications"])).await;
    let (prompt, call) = h
        .secret_prompt(json!({"channel":{"id":"telegram","credential":"prompt"}}))
        .await;
    let secret_result = h.secret_answer(prompt, call, true).await;
    assert_eq!(secret_result["ok"], true);
    assert!(secret_result.get("changeFields").is_none());
    h.assert_change(&secret_result["data"], json!(["token", "credential"]))
        .await;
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

#[cfg(target_os = "linux")]
mod speaker_session {
    use super::{Chats, UPDATE, json};
    use jait_gateway_security::http_auth::{
        AuthUser, current_timestamp, sign_auth_token_at, verify_auth_token,
    };
    use std::{
        fs,
        os::unix::fs::{MetadataExt, PermissionsExt, symlink},
        path::{Path, PathBuf},
    };

    const FIXTURE_KEY: &str = "isolated-repos-secret";

    fn expired(user: &AuthUser, key: &str) -> String {
        sign_auth_token_at(user, key, current_timestamp() - 8 * 86400).unwrap()
    }
    fn write_private(path: &Path, contents: &str) {
        fs::write(path, contents).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    async fn setup() -> (Chats, PathBuf, AuthUser, String) {
        let h = Chats::start("http://127.0.0.1:9/v1").await;
        let user: AuthUser = serde_json::from_value(h.get("auth/me").await).unwrap();
        let folder = h.gateway.directory.join("secrets");
        fs::create_dir_all(&folder).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
        let path = folder.join("jait-voice-token.txt");
        let old = expired(&user, FIXTURE_KEY);
        write_private(&path, &old);
        (h, path, user, old)
    }

    #[tokio::test]
    async fn approved_owner_recovers_speaker_without_reviving_old_bearer() {
        let (h, path, user, old) = setup().await;
        let args = json!({"speakerSession":"renew"});
        for invalid in [
            json!({"speakerSession":"other"}),
            json!({"speakerSession":"renew","path":"elsewhere"}),
            json!({"speakerSession":"renew","theme":"dark"}),
            json!({"speakerSession":{"token":"never-accepted"}}),
        ] {
            h.denied(UPDATE, invalid).await;
        }
        let dry = h
            .post(
                "tools/execute",
                json!({
                    "sessionId":h.source(),"tool":UPDATE,"dryRun":true,"input":args
                }),
            )
            .await;
        assert_eq!(dry["data"]["requiresConsent"], true);
        assert!(!dry.to_string().contains(&old));
        let (prompt, call) = h.reviewed(UPDATE, args.clone()).await;
        assert!(!prompt.to_string().contains(&old));
        assert_eq!(prompt["preview"]["speakerSession"], "renew");
        assert_eq!(h.finish(prompt, call, false).await["ok"], false);
        assert!(fs::read_to_string(&path).unwrap() == old);
        let (prompt, call) = h.reviewed(UPDATE, args.clone()).await;
        let replacement = path.with_extension("replacement");
        write_private(&replacement, &old);
        fs::rename(&replacement, &path).unwrap();
        assert_eq!(h.finish(prompt, call, true).await["ok"], false);
        assert!(fs::read_to_string(&path).unwrap() == old);

        let (prompt, call) = h.reviewed(UPDATE, args.clone()).await;
        let result = h.finish(prompt, call, true).await;
        assert_eq!(result["ok"], true);
        let fresh = fs::read_to_string(&path).unwrap().trim().to_owned();
        assert_ne!(fresh.len(), 0);
        assert!(fresh != old);
        assert!(!result.to_string().contains(&old) && !result.to_string().contains(&fresh));
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o7777, 0o600);
        assert_eq!(verify_auth_token(&fresh, FIXTURE_KEY), Some(user));
        assert!(verify_auth_token(&old, FIXTURE_KEY).is_none());
        for (token, me, refresh) in [(&old, 401, 204), (&fresh, 200, 200)] {
            let response = h
                .client
                .get(h.url("auth/me"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), me);
            let response = h
                .client
                .post(h.url("auth/refresh"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), refresh);
        }
        h.denied(UPDATE, args).await; // An active file cannot be silently replaced.
        assert!(fs::read_to_string(&path).unwrap().trim() == fresh);
    }

    #[tokio::test]
    async fn refuses_unsafe_files_foreign_bindings_and_invalid_signatures() {
        let (h, path, user, old) = setup().await;
        let args = json!({"speakerSession":"renew"});
        let different = AuthUser {
            id: "other".into(),
            username: user.username.clone(),
        };
        for unusable in [
            "malformed".to_owned(),
            "x".repeat(8193),
            expired(&different, FIXTURE_KEY),
            expired(&user, "separate-fixture-key"),
            h.token.clone(),
        ] {
            write_private(&path, &unusable);
            let result = h.denied(UPDATE, args.clone()).await;
            assert!(!result.to_string().contains(&unusable));
            assert!(fs::read_to_string(&path).unwrap() == unusable);
        }
        write_private(&path, &old);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        h.denied(UPDATE, args.clone()).await;
        write_private(&path, &old);
        let folder = path.parent().unwrap();
        fs::set_permissions(folder, fs::Permissions::from_mode(0o755)).unwrap();
        h.denied(UPDATE, args.clone()).await;
        fs::set_permissions(folder, fs::Permissions::from_mode(0o700)).unwrap();
        let original = path.with_extension("copy");
        fs::hard_link(&path, &original).unwrap();
        h.denied(UPDATE, args.clone()).await;
        fs::remove_file(&path).unwrap();
        h.denied(UPDATE, args.clone()).await;
        symlink(&original, &path).unwrap();
        h.denied(UPDATE, args.clone()).await;
        assert!(path.is_symlink());
        assert!(fs::read_to_string(&original).unwrap() == old);
        let moved = folder.with_extension("elsewhere");
        fs::rename(folder, &moved).unwrap();
        symlink(&moved, folder).unwrap();
        write_private(&moved.join("jait-voice-token.txt.real"), &old);
        fs::rename(moved.join("jait-voice-token.txt.real"), &path).unwrap();
        h.denied(UPDATE, args).await;
        assert!(fs::read_to_string(&path).unwrap() == old);
    }

    #[tokio::test]
    async fn another_signed_in_user_cannot_renew_even_a_matching_speaker_file() {
        let (mut h, path, _, _) = setup().await;
        let invite = h.post("auth/invitations", json!({})).await;
        let other = h
            .post(
                "auth/register",
                json!({
                    "username":"other","password":"other-pass-123","invitation":invite["invitation"]
                }),
            )
            .await;
        h.token = other["access_token"].as_str().unwrap().to_owned();
        let user: AuthUser = serde_json::from_value(h.get("auth/me").await).unwrap();
        let dir = h.gateway.directory.join("secondary");
        fs::create_dir(&dir).unwrap();
        let project = h
            .post(
                "projects",
                json!({"title":"Other","rootPath":dir,"nodeId":"gateway"}),
            )
            .await;
        h.source = h
            .post(
                "sessions",
                json!({"projectId":project["id"],"projectPath":dir}),
            )
            .await;
        let other_login = expired(&user, FIXTURE_KEY);
        write_private(&path, &other_login);
        let result = h.denied(UPDATE, json!({"speakerSession":"renew"})).await;
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("gateway owner")
        );
        assert!(fs::read_to_string(&path).unwrap() == other_login);
    }
}
