use std::{fs, net::TcpListener, path::Path, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
};

#[tokio::test]
async fn utcp_rejects_repeated_owner_before_discovery() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("owner-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let body = include_str!("fixtures/utcp-owner-conflict.json").replace(
        "127.0.0.1:19876",
        &listener.local_addr().unwrap().to_string(),
    );
    let path = dir.join("utcp-manuals.json");
    fs::write(&path, &body).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
        .env_clear()
        .env("HOME", &dir)
        .env("JAIT_STATE_DIR", &dir)
        .env("JAIT_RUST_APPLICATION", "1")
        .env("JAIT_RUST_PORT", "0")
        .env("JWT_SECRET", "fixture-only-utcp-ownership-0123456789")
        .env("JAIT_RUST_DB", dir.join("gateway.sqlite"))
        .env("JAIT_RUST_PROJECT_ROOT", &dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(line) = lines.next_line().await.unwrap() {
            assert!(!line.contains("first-owner") && !line.contains("last-owner"));
            if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line)
                && value["event"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("utcp."))
            {
                assert_eq!(value, serde_json::json!({"event":"utcp.invalid-config"}));
                return;
            }
        }
        panic!("missing UTCP startup diagnostic");
    })
    .await
    .unwrap();
    child.kill().await.unwrap();
    assert_eq!(fs::read_to_string(path).unwrap(), body);
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
