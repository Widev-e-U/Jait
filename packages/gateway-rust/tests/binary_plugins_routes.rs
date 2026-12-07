//! Black-box HTTP tests for `/api/plugins/*` through the composed `jait-gateway` binary.

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn spawn(state_dir: &Path) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-plugins-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_STATE_DIR", state_dir)
            .env("JWT_SECRET", "binary-plugins-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value["event"] == "gateway.ready"
                {
                    let _ = tx.send(value["address"].as_str().unwrap_or("").to_owned());
                    return;
                }
            }
        });
        let address = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(address) => address,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("gateway failed to become ready: {error}");
            }
        };
        assert!(address.starts_with("127.0.0.1:"));
        Self {
            child,
            directory,
            base: format!("http://{address}"),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap()
}

async fn sign_in(client: &reqwest::Client, base: &str, username: &str, password: &str) -> String {
    let response = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({ "username": username, "password": password }))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let body: Value = response.json().await.unwrap();
    body["access_token"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn plugin_routes_discover_persist_configure_and_toggle_through_the_binary() {
    let state_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("binary-plugins-state-{}", uuid::Uuid::new_v4()));
    let native_dir = state_dir.join("extensions/hello-plugin");
    let openclaw_dir = state_dir.join("extensions/oc-sample");
    std::fs::create_dir_all(&native_dir).unwrap();
    std::fs::create_dir_all(&openclaw_dir).unwrap();
    let state_dir = state_dir.canonicalize().unwrap();
    let native_dir = state_dir.join("extensions/hello-plugin");
    let openclaw_dir = state_dir.join("extensions/oc-sample");

    let gateway = Gateway::spawn(&state_dir);
    let http = client();

    // Unauthenticated requests fail closed with 401.
    for (method, path) in [
        (reqwest::Method::GET, "/api/plugins"),
        (reqwest::Method::POST, "/api/plugins/scan"),
        (reqwest::Method::GET, "/api/plugins/hello-plugin"),
    ] {
        let status = http
            .request(method, format!("{}{}", gateway.base, path))
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, 401, "{path} must require auth");
    }

    let token = sign_in(
        &http,
        &gateway.base,
        "plugin-owner",
        "correct-horse-battery",
    )
    .await;

    // Empty before first scan.
    let initial: Value = http
        .get(format!("{}/api/plugins", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial, json!([]));

    let missing_enable = http
        .post(format!(
            "{}/api/plugins/does-not-exist/enable",
            gateway.base
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing_enable.status(), 400);

    // Add manifests after startup discovery so this test exercises the explicit scan.
    std::fs::write(
        native_dir.join("jait.plugin.json"),
        serde_json::to_string_pretty(&json!({
            "id": "hello-plugin",
            "displayName": "Hello Plugin",
            "version": "1.2.3",
            "description": "Test native plugin",
            "author": "Jait Test",
            "main": "index.js"
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(native_dir.join("index.js"), "export default {};\n").unwrap();

    std::fs::write(
        openclaw_dir.join("openclaw.plugin.json"),
        serde_json::to_string_pretty(&json!({
            "id": "oc-sample",
            "name": "OC Sample",
            "version": "0.4.0",
            "description": "OpenClaw test plugin"
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(openclaw_dir.join("index.js"), "export default {};\n").unwrap();

    // Scan discovers both native and OpenClaw manifests.
    let scanned_res = http
        .post(format!("{}/api/plugins/scan", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(scanned_res.status(), 200);
    let scanned: Value = scanned_res.json().await.unwrap();
    let ids: Vec<&str> = scanned
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert!(
        ids.contains(&"hello-plugin"),
        "missing hello-plugin: {scanned}"
    );
    assert!(
        ids.contains(&"openclaw:oc-sample"),
        "missing openclaw:oc-sample: {scanned}"
    );

    // Get existing plugin + 404 for unknown plugin.
    let fetched: Value = http
        .get(format!("{}/api/plugins/hello-plugin", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["id"], "hello-plugin");
    assert_eq!(fetched["displayName"], "Hello Plugin");
    assert_eq!(fetched["version"], "1.2.3");
    assert_eq!(fetched["status"], "installed");

    let missing_status = http
        .get(format!("{}/api/plugins/does-not-exist", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(missing_status, 404);

    // Enable plugin.
    let enabled_res = http
        .post(format!("{}/api/plugins/hello-plugin/enable", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(enabled_res.status(), 200);
    let enabled: Value = enabled_res.json().await.unwrap();
    assert_eq!(enabled["status"], "enabled");

    // Read initial config, patch twice (shallow merge), and verify persistence.
    let cfg0: Value = http
        .get(format!("{}/api/plugins/hello-plugin/config", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg0, json!({}));

    let cfg1_res = http
        .patch(format!("{}/api/plugins/hello-plugin/config", gateway.base))
        .bearer_auth(&token)
        .json(&json!({ "apiKey": "secret-1", "retries": 3 }))
        .send()
        .await
        .unwrap();
    assert_eq!(cfg1_res.status(), 200);
    let cfg1: Value = cfg1_res.json().await.unwrap();
    assert_eq!(cfg1, json!({ "apiKey": "secret-1", "retries": 3 }));

    let cfg2: Value = http
        .patch(format!("{}/api/plugins/hello-plugin/config", gateway.base))
        .bearer_auth(&token)
        .json(&json!({ "retries": 5 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg2, json!({ "apiKey": "secret-1", "retries": 5 }));

    let cfg_get: Value = http
        .get(format!("{}/api/plugins/hello-plugin/config", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cfg_get, json!({ "apiKey": "secret-1", "retries": 5 }));

    // Disable plugin.
    let disabled_res = http
        .post(format!("{}/api/plugins/hello-plugin/disable", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(disabled_res.status(), 200);
    let disabled: Value = disabled_res.json().await.unwrap();
    assert_eq!(disabled["status"], "disabled");

    // Uninstall removes DB record without deleting files on disk.
    let uninstall_res = http
        .delete(format!("{}/api/plugins/hello-plugin", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(uninstall_res.status(), 200);
    assert_eq!(
        uninstall_res.json::<Value>().await.unwrap(),
        json!({ "ok": true })
    );
    assert!(native_dir.join("jait.plugin.json").exists());

    let after_delete_status = http
        .get(format!("{}/api/plugins/hello-plugin", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(after_delete_status, 404);

    drop(gateway);
    let _ = std::fs::remove_dir_all(&state_dir);
}
