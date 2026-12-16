//! Use the same binary and two isolated accounts as the MCP tests.
use super::{Harness, StatusCode};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

const WRITE: &str = "file.write_secret";
const FIXTURE: &str = "only-for-the-private-fixture";

impl Harness {
    async fn private_start(&self, input: Value) -> JoinHandle<Value> {
        let mut action = self.execute(WRITE, input);
        let approval = self.pending(&mut action).await;
        assert_eq!(approval["toolName"], WRITE);
        assert!(self.private_list(&self.token).await.is_empty());
        assert_eq!(self.decide(&approval, "approve").await, StatusCode::OK);
        action
    }

    async fn private_list(&self, token: &str) -> Vec<Value> {
        let response = self
            .client
            .get(format!("{}/api/secrets/requests", self.gateway.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(!response.to_string().contains(FIXTURE));
        response["requests"].as_array().unwrap().clone()
    }

    async fn private_prompt(&self, action: &mut JoinHandle<Value>) -> Value {
        let end = Instant::now() + Duration::from_secs(8);
        loop {
            if action.is_finished() {
                panic!("expected private prompt, got {:?}", action.await)
            }
            if let Some(request) = self.private_list(&self.token).await.pop() {
                assert!(self.private_list(&self.other).await.is_empty());
                assert_eq!(request["sessionId"], self.session);
                assert_eq!(request["secretType"], "api-key");
                assert_eq!(request["requestedBy"], WRITE);
                assert!(request["prompt"].as_str().unwrap().contains("plaintext"));
                return request;
            }
            assert!(Instant::now() < end);
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    async fn private_submit(&self, token: &str, prompt: &Value, body: Value) -> StatusCode {
        let id = prompt["id"].as_str().unwrap();
        let response = self
            .client
            .post(format!(
                "{}/api/secrets/requests/{id}/submit",
                self.gateway.base
            ))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status();
        assert!(!response.text().await.unwrap().contains(FIXTURE));
        status
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn secret_file_writer_checks_private_selection_and_permissions_at_the_binary() {
    let h = Harness::start(false).await;
    assert!(h.visible(&h.token, WRITE).await);
    let project = h.gateway.directory.join("project");
    let file = project.join("settings.json");
    fs::write(&file, json!({"items":[{"keep":1}]}).to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let mut call=h.private_start(json!({"path":"settings.json","jsonPointer":"/items/0/a~1b/~0key","vaultKey":"example"})).await;
    let prompt = h.private_prompt(&mut call).await;
    assert!(
        prompt["prompt"]
            .as_str()
            .unwrap()
            .contains("/items/0/a~1b/~0key")
    );
    assert!(prompt.get("savedSecretId").is_none());
    assert_eq!(
        h.private_submit(&h.other, &prompt, json!({"value":"foreign"}))
            .await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        h.private_submit(
            &h.token,
            &prompt,
            json!({"value":"line\nbreak","remember":true})
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"useSaved":true}))
            .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"value":FIXTURE,"remember":true}))
            .await,
        StatusCode::OK
    );
    let result = call.await.unwrap();
    assert!(!result.to_string().contains(FIXTURE));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let rendered = serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap();
    assert_eq!(rendered["items"][0]["keep"], 1);
    assert_eq!(rendered["items"][0]["a/b"]["~key"], FIXTURE);
    let key = project.join("key.txt");
    let mut call = h
        .private_start(json!({"path":"key.txt","vaultKey":"example"}))
        .await;
    let prompt = h.private_prompt(&mut call).await;
    assert!(prompt["savedSecretId"].is_string());
    assert!(!key.exists());
    assert_eq!(
        h.private_submit(
            &h.token,
            &prompt,
            json!({"value":"also-supplied","useSaved":true})
        )
        .await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"useSaved":true}))
            .await,
        StatusCode::OK
    );
    let result = call.await.unwrap();
    assert_eq!(result["ok"], true, "{result}");
    assert!(!result.to_string().contains(FIXTURE));
    assert_eq!(fs::read_to_string(&key).unwrap(), FIXTURE);
    assert_eq!(
        fs::metadata(key).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let config = h.gateway.state_dir.join("mcp-servers.json");
    let mut doc = serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap();
    // Replace the endpoint on disk after boot. This check makes no request to it.
    doc["servers"][0]["url"] = json!("https://example.org/private-mcp");
    fs::write(&config, doc.to_string()).unwrap();
    let mut call = h
        .private_start(
            json!({"mcpServerId":"demo","mcpHeader":"authorization","vaultKey":"example"}),
        )
        .await;
    let prompt = h.private_prompt(&mut call).await;
    let label = prompt["prompt"].as_str().unwrap();
    assert!(
        label.contains("Authorization for demo")
            && label.contains("https://example.org/private-mcp")
    );
    assert!(!label.contains("sdk-fixture-credential"));
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"useSaved":true}))
            .await,
        StatusCode::OK
    );
    let result = call.await.unwrap();
    assert_eq!(result["ok"], true, "{result}");
    let doc = serde_json::from_slice::<Value>(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(
        doc["servers"][0]["headers"],
        json!({"Authorization":FIXTURE})
    );
    assert_eq!(doc["servers"][0]["rejectHeaderRedirects"], true);
    assert_eq!(
        fs::metadata(config).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(h.peer.count("initialize"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn secret_file_writer_refuses_races_links_and_cancelled_requests() {
    let h = Harness::start(false).await;
    let project = h.gateway.directory.join("project");
    let out = h.gateway.directory.join("unrelated");
    fs::write(&out, "untouched").unwrap();
    fs::create_dir(project.join("place")).unwrap();
    fs::write(project.join("place/current"), "before MARK after").unwrap();
    symlink(&out, project.join("link")).unwrap();
    fs::hard_link(&out, project.join("hard")).unwrap();
    for path in [
        "../unrelated",
        "link",
        "hard",
        ".git/config",
        "missing/subfile",
    ] {
        let call = h
            .private_start(json!({"path":path,"vaultKey":"example"}))
            .await;
        assert_eq!(call.await.unwrap()["ok"], false);
        assert!(h.private_list(&h.token).await.is_empty());
    }
    let file = project.join("place/current");
    let input = json!({"path":"place/current","marker":"MARK","vaultKey":"example"});
    let mut call = h.private_start(input.clone()).await;
    let prompt = h.private_prompt(&mut call).await;
    fs::write(&file, "changed MARK").unwrap();
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"value":FIXTURE}))
            .await,
        StatusCode::OK
    );
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(fs::read_to_string(&file).unwrap(), "changed MARK");
    let mut call = h.private_start(input.clone()).await;
    let prompt = h.private_prompt(&mut call).await;
    let id = prompt["id"].as_str().unwrap();
    h.client
        .post(format!(
            "{}/api/secrets/requests/{id}/cancel",
            h.gateway.base
        ))
        .bearer_auth(&h.token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"value":FIXTURE}))
            .await,
        StatusCode::NOT_FOUND
    );
    let mut call = h.private_start(input).await;
    let prompt = h.private_prompt(&mut call).await;
    fs::rename(project.join("place"), project.join("previous")).unwrap();
    symlink(&h.gateway.directory, project.join("place")).unwrap();
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"value":FIXTURE}))
            .await,
        StatusCode::OK
    );
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(
        fs::read_to_string(project.join("previous/current")).unwrap(),
        "changed MARK"
    );
    assert!(!h.gateway.directory.join("current").exists());
    let created = project.join("racing-file");
    let mut call = h
        .private_start(json!({"path":"racing-file","vaultKey":"example"}))
        .await;
    let prompt = h.private_prompt(&mut call).await;
    fs::write(&created, "created by user").unwrap();
    assert_eq!(
        h.private_submit(&h.token, &prompt, json!({"value":FIXTURE}))
            .await,
        StatusCode::OK
    );
    assert_eq!(call.await.unwrap()["ok"], false);
    assert_eq!(fs::read_to_string(created).unwrap(), "created by user");
    assert_eq!(fs::read_to_string(out).unwrap(), "untouched");
    assert!(h.private_list(&h.token).await.is_empty());
}
