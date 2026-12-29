//! Exercise the private desktop entrypoint with the same stdin and readiness
//! contract the Tauri supervisor uses.
#![cfg(target_os = "linux")]

use serde_json::{Value, json};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const WAIT: Duration = Duration::from_secs(30);
const WEB_MARKER: &str = "desktop host web fixture";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-desktop-host-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(root.join("web")).unwrap();
        let root = root.canonicalize().unwrap();
        std::fs::write(root.join("web/index.html"), WEB_MARKER).unwrap();
        Self(root)
    }

    fn command(&self, port: u16) -> Command {
        self.command_in_state(port, &self.0.join("state"))
    }

    fn command_in_state(&self, port: u16, state: &Path) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .arg("--desktop-host")
            .arg(state)
            .arg(port.to_string())
            .arg("local")
            .arg(self.0.join("web"))
            .env_clear()
            .env("HOME", &self.0)
            .env("JAIT_RUST_HOST", "0.0.0.0")
            .env("HOOK_SECRET", "ignored-ambient-hook-token")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        command
    }

    async fn start(&self, port: u16) -> Child {
        start_host(self.command(port), port).await
    }
}

async fn start_host(mut command: Command, port: u16) -> Child {
    let mut child = command.spawn().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    timeout(WAIT, stdout.read_line(&mut line))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(line, format!("JAIT_DESKTOP_READY {port}\n"));
    child
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[tokio::test]
async fn desktop_host_serves_web_persists_identity_and_stops_with_its_parent() {
    let scratch = Scratch::new();
    let reserved = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reserved.local_addr().unwrap().port();
    drop(reserved);
    let base = format!("http://127.0.0.1:{port}");
    let mut child = scratch.start(port).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(&base)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        WEB_MARKER
    );
    // The bundled WebView and the gateway have different origins. The
    // preflight must allow the WebView while keeping arbitrary sites out.
    let preflight = |origin: &str| {
        client
            .request(reqwest::Method::OPTIONS, format!("{base}/api/auth/login"))
            .header("origin", origin)
            .header("access-control-request-method", "POST")
            .header(
                "access-control-request-headers",
                "content-type, authorization",
            )
            .send()
    };
    let origin = "tauri://localhost";
    let allowed = preflight(origin).await.unwrap();
    assert!(allowed.status().is_success());
    assert_eq!(allowed.headers()["access-control-allow-origin"], origin);
    assert_eq!(
        allowed.headers()["access-control-allow-credentials"],
        "true"
    );
    assert_eq!(
        allowed.headers()["access-control-allow-headers"],
        "content-type, authorization"
    );
    let denied = preflight("https://untrusted.example").await.unwrap();
    assert!(!denied.headers().contains_key("access-control-allow-origin"));

    let account = client
        .post(format!("{base}/api/auth/register"))
        .header("origin", origin)
        .json(&json!({"username":"desktop-owner", "password":"desktop-fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(account.headers()["access-control-allow-origin"], origin);
    let account: Value = account.json().await.unwrap();
    let token = account["access_token"].as_str().unwrap();
    let secrets: Value =
        serde_json::from_slice(&std::fs::read(scratch.0.join("state/host-secrets.json")).unwrap())
            .unwrap();

    let duplicate = scratch.command(port).spawn().unwrap();
    let output = timeout(WAIT, duplicate.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("A Rust gateway is already running for this user."),
        "{stderr}"
    );
    assert!(output.stdout.is_empty());

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(b"stop\n")
        .await
        .unwrap();
    assert!(
        timeout(WAIT, child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert!(!scratch.0.join("state/desktop-host.pid").exists());

    // Exercise the state-directory lock after the first host releases the Linux server slot.
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(scratch.0.join("state/desktop-host.native.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let blocked = scratch.command(port).spawn().unwrap();
    let output = timeout(WAIT, blocked.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Desktop host lock failed"), "{stderr}");
    assert!(output.stdout.is_empty());
    assert!(!scratch.0.join("state/desktop-host.pid").exists());
    drop(lock);

    let mut child = scratch.start(port).await;
    let sessions = client
        .get(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(
        sessions.status(),
        200,
        "the earlier desktop signing key should still work"
    );
    let wake = client
        .post(format!("{base}/hooks/wake"))
        .header("x-hook-token", secrets["hook"].as_str().unwrap())
        .json(&json!({"text":"desktop fixture wake"}))
        .send()
        .await
        .unwrap();
    assert!(
        wake.status().is_success(),
        "saved desktop hook secret should still work"
    );
    drop(child.stdin.take());
    assert!(
        timeout(WAIT, child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert!(!scratch.0.join("state/desktop-host.pid").exists());
}

#[tokio::test]
async fn desktop_floorplan_node_cache_uses_the_exact_private_state_directory() {
    use std::os::unix::fs::DirBuilderExt;

    let node = std::env::var_os("JAIT_TEST_NODE_BIN")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|dir| dir.join("node"))
                .find(|path| path.is_file())
        })
        .expect("the offline fixture needs Node");
    let client = reqwest::Client::builder().timeout(WAIT).build().unwrap();
    for mode in ["default", "explicit", "disabled", "nonprivate"] {
        let scratch = Scratch::new();
        let state = scratch.0.join("desktop state ");
        std::fs::DirBuilder::new()
            .mode(if mode == "nonprivate" { 0o755 } else { 0o700 })
            .create(&state)
            .unwrap();
        let project = state.join("project");
        std::fs::create_dir(&project).unwrap();
        let skill = scratch.0.join("skill");
        std::fs::create_dir_all(skill.join("scripts")).unwrap();
        std::fs::write(
            skill.join("scripts/scan.mjs"),
            r#"import { getCompileCacheDir } from "node:module";
import { realpathSync } from "node:fs";
const cache = getCompileCacheDir();
console.log(JSON.stringify({ cache: cache ? realpathSync(cache) : null }));
"#,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let mut command = scratch.command_in_state(port, &state);
        command
            .env("JAIT_NODE_BIN", &node)
            .env("JAIT_FLOORPLAN_SKILL_DIR", &skill);
        let default = state.join("cache/node-compile");
        let explicit = scratch.0.join("operator-cache");
        let expected = match mode {
            "default" => Some(&default),
            "explicit" => {
                command.env("NODE_COMPILE_CACHE", &explicit);
                Some(&explicit)
            }
            "disabled" => {
                command.env("NODE_DISABLE_COMPILE_CACHE", "1");
                None
            }
            _ => None,
        };
        let mut child = start_host(command, port).await;
        let base = format!("http://127.0.0.1:{port}");
        let account: Value = client
            .post(format!("{base}/api/auth/register"))
            .header("origin", "tauri://localhost")
            .json(&json!({"username":"desktop-owner", "password":"desktop-fixture-password"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let status: Value = client
            .post(format!("{base}/api/floorplan/scan"))
            .bearer_auth(account["access_token"].as_str().unwrap())
            .json(&json!({"projectRoot":project}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(status["ok"], true, "{mode}: {status}");
        let observed: Value = serde_json::from_str(status["output"].as_str().unwrap()).unwrap();
        match expected {
            Some(expected) => {
                let active = Path::new(observed["cache"].as_str().unwrap());
                assert!(
                    active.is_dir() && active.starts_with(expected),
                    "{mode}: {observed}"
                );
            }
            None => assert!(observed["cache"].is_null(), "{mode}: {observed}"),
        }
        assert_eq!(default.exists(), mode == "default", "{mode}");
        assert!(!scratch.0.join("desktop state/cache").exists(), "{mode}");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(b"stop\n")
            .await
            .unwrap();
        assert!(
            timeout(WAIT, child.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );
    }
}
