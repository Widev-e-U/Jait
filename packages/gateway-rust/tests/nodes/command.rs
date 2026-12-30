//! Launch the actual node subcommand and never touch the operator's state.
#[path = "admission.rs"]
mod admission;
#[path = "browser_approval.rs"]
mod browser_approval;
#[cfg(target_os = "linux")]
#[path = "files.rs"]
mod files;
use super::{Gateway, node_ws_connect, node_ws_read, node_ws_send};
use jait_gateway::services::primary_link::credential_path;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, symlink},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::{Child, Command},
    time::timeout,
};

const LIMIT: Duration = Duration::from_secs(15);

fn command(primary: &Gateway) -> Command {
    let mut command = Command::new(super::gateway_binary());
    command
        .env_clear()
        .env("HOME", &primary.directory)
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("JAIT_STATE_DIR", primary.directory.join("device"))
        .env("JWT_SECRET", "not-for-shell")
        .env("OPENAI_API_KEY", "not-for-shell")
        .env("JAIT_RUST_PORT", "invalid-listen-port")
        .current_dir(&primary.directory)
        .kill_on_drop(true)
        .arg("node")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

async fn ready(command: &mut Command) -> Child {
    let mut child = command.spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let line = timeout(LIMIT, lines.next_line()).await.unwrap().unwrap();
    assert!(
        line.is_some_and(|s| s.starts_with("Jait node connected.")),
        "node did not connect"
    );
    child
}

async fn stop(child: &mut Child) {
    // SAFETY: this is our direct, still-unreaped child.
    assert_eq!(
        unsafe { libc::kill(child.id().unwrap() as i32, libc::SIGTERM) },
        0
    );
    assert!(
        timeout(LIMIT, child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
}

async fn owner(primary: &Gateway, client: &reqwest::Client) -> String {
    let result: Value = client
        .post(format!("{}/api/auth/register", primary.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    result["access_token"].as_str().unwrap().to_owned()
}

async fn event(socket: &mut tokio::net::TcpStream, kind: &str) -> Value {
    timeout(LIMIT, async {
        loop {
            let frame = node_ws_read(socket).await;
            if frame["type"] == kind {
                break frame["payload"].clone();
            }
        }
    })
    .await
    .unwrap()
}

async fn set_grants(socket: &mut tokio::net::TcpStream, id: &str, grants: Value) {
    let request_id = uuid::Uuid::new_v4().to_string();
    node_ws_send(socket,json!({"type":"nodes.update-permissions","payload":{"nodeId":id,"requestId":request_id,"grants":grants}})).await;
    assert_eq!(
        event(socket, "nodes.permissions.saved").await["requestId"],
        request_id
    );
}

#[tokio::test]
async fn node_command_pairs_runs_scoped_pty_and_reconnects_without_bootstrap_token() {
    let primary = Gateway::start();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(LIMIT)
        .build()
        .unwrap();
    let token = owner(&primary, &client).await;
    let mut browser = node_ws_connect(&primary.base, Some(&token)).await;
    assert_eq!(
        event(&mut browser, "session.created").await["authenticated"],
        true
    );
    let mut device = ready(
        command(&primary)
            .arg(format!("\u{feff}{}\u{00a0}", primary.base))
            .args(["--name", "\u{feff}Paired fixture\u{00a0}"])
            .env("JAIT_PRIMARY_TOKEN", &token),
    )
    .await;
    let registered = event(&mut browser, "fs.node-registered").await;
    assert_eq!(registered["name"], "Paired fixture");
    let id = registered["nodeId"].as_str().unwrap();
    let state = primary.directory.join("device");
    let endpoint = format!("{}/ws", primary.base.replacen("http:", "ws:", 1));
    let connection = state.join("node-connection.json");
    let pairing = credential_path(&state, &endpoint);
    for file in [&connection, &pairing, &state.join("node-id")] {
        assert_eq!(fs::metadata(file).unwrap().mode() & 0o777, 0o600);
        assert!(!fs::read_to_string(file).unwrap().contains(&token));
    }
    let saved: Value = serde_json::from_slice(&fs::read(&connection).unwrap()).unwrap();
    assert_eq!(
        saved,
        json!({"gateway":endpoint, "nodeName":"Paired fixture"})
    );
    let original = fs::read(&pairing).unwrap();
    let record: Value = serde_json::from_slice(&original).unwrap();
    assert_eq!(record["nodeId"], id);
    assert!(
        record["credential"]
            .as_str()
            .unwrap()
            .starts_with("jait-node-")
    );
    let post = |path: &str, data: Value| {
        client
            .post(format!("{}/api/terminals{path}", primary.base))
            .bearer_auth(&token)
            .json(&data)
            .send()
    };
    let root = primary.directory.join("device-project");
    fs::create_dir(&root).unwrap();
    // Alpine has a POSIX shell and no Bash. The PTY and revocation
    // assertions apply to both, including the interactive shell's process id.
    let shell = if std::path::Path::new("/bin/bash").is_file() {
        "/bin/bash"
    } else {
        "/bin/sh"
    };
    let create = || {
        post(
            "",
            json!({"nodeId":id,"projectRoot":root,"shell":shell,"cols":111,"rows":31}),
        )
    };
    assert_eq!(create().await.unwrap().status(), 403);
    set_grants(&mut browser, id, json!({"terminal":true})).await;
    let terminal: Value = create()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(terminal["metadata"]["remote"], true);
    assert_eq!(terminal["metadata"]["nodeId"], id);
    assert_eq!(terminal["metadata"]["shell"], shell);
    let tid = terminal["id"].as_str().unwrap();
    let resize = post(&format!("/{tid}/resize"), json!({"cols":132,"rows":44}))
        .await
        .unwrap();
    assert_eq!(resize.status(), 200);
    let result:Value = post(&format!("/{tid}/execute"),json!({
        "command":r#"test -z "$JAIT_PRIMARY_TOKEN$JWT_SECRET$OPENAI_API_KEY" && test -d . && printf 'paired-shell\n' && pwd && stty size"#,
        "timeout":5000
    })).await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert_eq!(result["exitCode"], 0);
    assert_eq!(result["timedOut"], false);
    let out = result["output"].as_str().unwrap();
    assert!(
        out.contains("paired-shell")
            && out.contains("44 132")
            && out.contains(root.to_str().unwrap()),
        "unexpected terminal output {out:?}, expected root {root:?}"
    );
    let write = post(&format!("/{tid}/write"), json!({"data":"exit 23\n"}))
        .await
        .unwrap();
    assert_eq!(write.status(), 200);
    let exit = event(&mut browser, "terminal.exit").await;
    assert_eq!(exit["terminalId"], tid);
    assert_eq!(exit["exitCode"], 23);
    // An idle PTY has no pending request to cancel. Revoking terminal access
    // must stop its shell on the device, even before the next write.
    let idle: Value = create()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tid = idle["id"].as_str().unwrap();
    let write = post(
        &format!("/{tid}/write"),
        json!({"data":"printf '%s\\n' \"$$\" > .shell-id\n"}),
    )
    .await
    .unwrap();
    assert_eq!(write.status(), 200);
    let pid: i32 = timeout(LIMIT, async {
        loop {
            if let Some(pid) = fs::read_to_string(root.join(".shell-id"))
                .ok()
                .and_then(|v| v.trim().parse().ok())
            {
                break pid;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert!(pid > 1);
    // SAFETY: signal zero checks existence without delivering a signal.
    assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
    set_grants(&mut browser, id, json!({"terminal":false})).await;
    timeout(LIMIT, async {
        loop {
            // SAFETY: existence check only.
            if unsafe { libc::kill(pid, 0) } != 0 {
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::ESRCH)
                );
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(create().await.unwrap().status(), 403);
    set_grants(&mut browser, id, json!({"terminal":true})).await;
    let stale = post(&format!("/{tid}/write"), json!({"data":"stale"}))
        .await
        .unwrap();
    assert_eq!(stale.status(), 400);
    let fresh: Value = create()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_ne!(fresh["id"], tid);
    assert_eq!(
        client
            .delete(format!(
                "{}/api/terminals/{}",
                primary.base,
                fresh["id"].as_str().unwrap()
            ))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    stop(&mut device).await;

    let mut resumed = ready(&mut command(&primary)).await;
    let registered = event(&mut browser, "fs.node-registered").await;
    assert_eq!(registered["nodeId"], id);
    assert_eq!(registered["name"], "Paired fixture");
    assert!(fs::read(&pairing).unwrap() == original);
    stop(&mut resumed).await;

    let failed = timeout(
        LIMIT,
        command(&primary)
            .arg("--pair")
            .arg(&primary.base)
            .env("JAIT_PRIMARY_TOKEN", "invalid-synthetic-user-token")
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!failed.status.success());
    assert!(!String::from_utf8_lossy(&failed.stderr).contains("invalid-synthetic-user-token"));
    assert!(fs::read(&pairing).unwrap() == original);
}

#[tokio::test]
async fn node_command_rejects_unsafe_destinations_and_state_before_disclosure() {
    let primary = Gateway::start();
    let help = command(&primary).arg("--help").output().await.unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--pair"));
    let state = primary.directory.join("device");
    assert!(!state.exists());
    for destination in [
        "http://192.0.2.1",
        "ws://localhost.invalid",
        "https://hidden-key@example.invalid",
        "https://@example.invalid",
        "https:///example.invalid",
        "http://127.0.0.1/?token=hidden-key",
        "http://localhost\\bad",
        "file:///ignored",
        "--bad",
    ] {
        let result = timeout(
            LIMIT,
            command(&primary)
                .arg(destination)
                .env("JAIT_PRIMARY_TOKEN", "hidden-key")
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!result.status.success());
        assert!(!String::from_utf8_lossy(&result.stderr).contains("hidden-key"));
        assert!(!state.exists());
    }
    let result = timeout(
        LIMIT,
        command(&primary)
            .env("JAIT_PRIMARY_GATEWAY", "https://example.invalid")
            .env("JAIT_PRIMARY_TOKEN", "hidden-key")
            .arg(&primary.base)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("differs"));
    let path = state.join("node-connection.json");
    assert!(!path.exists());
    let other = primary.directory.join("untrusted");
    fs::write(&other, "unchanged").unwrap();
    symlink(&other, &path).unwrap();
    let result = timeout(
        LIMIT,
        command(&primary)
            .arg(&primary.base)
            .env("JAIT_PRIMARY_TOKEN", "hidden-key")
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("private"));
    assert_eq!(fs::read_to_string(other).unwrap(), "unchanged");
    for (index, malformed) in [r#"{"gateway":"private-canary""#, r#"{"gateway":42}"#]
        .into_iter()
        .enumerate()
    {
        let state = primary.directory.join(format!("invalid-state-{index}"));
        fs::DirBuilder::new().mode(0o700).create(&state).unwrap();
        let path = state.join("node-connection.json");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .unwrap();
        file.write_all(malformed.as_bytes()).unwrap();
        drop(file);
        let result = timeout(
            LIMIT,
            command(&primary)
                .env("JAIT_STATE_DIR", &state)
                .arg(&primary.base)
                .env("JAIT_PRIMARY_TOKEN", "hidden-key")
                .output(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(!result.status.success());
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains("Saved node connection settings are invalid."));
        assert!(!stderr.contains("private-canary"));
        assert!(!stderr.contains("hidden-key"));
        assert_eq!(fs::read_to_string(&path).unwrap(), malformed);
        assert!(!state.join("node-id").exists());
    }
}
