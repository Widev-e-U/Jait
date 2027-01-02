//! The picker should use a quick sign-in result while a second agent is
//! still blocked. Only the local, synthetic agents and disposable home are used.
#![cfg(target_os = "linux")]
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use serde_json::{Value, json};
use std::{
    ffi::CString,
    fs::{self, OpenOptions},
    io::Write,
    os::unix::ffi::OsStrExt,
    path::Path,
    time::Duration,
};
use tokio::io::AsyncReadExt;

// The test controls initialization with named pipes. Neither agent can
// complete the slow check until the client has received the first list.
const AGENT: &str = r#"
IFS= read -r request || exit 1
printf x >> "$1/$2.calls"
if [ "$2" = held ]; then
    printf x > "$1/entered"
    IFS= read -r release < "$1/release" || exit 2
fi
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"authMethods":[]}}'
IFS= read -r more
"#;

fn pipe(dir: &Path, name: &str) -> fs::File {
    let path = dir.join(name);
    let fifo = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: the terminated path lives through the call and is inside this test's private directory.
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .unwrap()
}

fn row<'a>(list: &'a Value, id: &str) -> &'a Value {
    list["providers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .unwrap()
}

#[tokio::test]
async fn provider_list_keeps_fast_answers_while_a_cold_check_is_held() {
    let gateway = Gateway::launch("picker-auth", "isolated-auth-picker", |dir, command| {
        let agent = |id: &str| {
            json!({
                "id":id, "name":id, "command":"/bin/sh", "providerType":"claude-code",
                "args":["-c",AGENT,"fixture",dir,id]
            })
        };
        // No real provider executables, account homes or ambient credentials.
        command.env("PATH", dir).env(
            "JAIT_ACP_PROVIDERS",
            json!([agent("held"), agent("quick")]).to_string(),
        );
    });
    let mut release = pipe(&gateway.directory, "release");
    let mut entered =
        tokio::net::unix::pipe::Receiver::from_owned_fd(pipe(&gateway.directory, "entered").into())
            .unwrap();
    let base = gateway.base.as_str();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let registration = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"picker-user","password":"picker-owner-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let get = |url: &str| {
        let request = client.get(format!("{base}{url}")).bearer_auth(token);
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let list = "/api/providers";
    let (a, b, _) = tokio::time::timeout(Duration::from_secs(6), async {
        tokio::join!(get(list), get(list), async {
            let mut start = [0; 1];
            entered.read_exact(&mut start).await.unwrap();
            assert_eq!(start, [b'x']);
        })
    })
    .await
    .expect("a pending login check held the provider list");
    for listing in [&a, &b] {
        let held = row(listing, "held");
        assert_eq!(held["installed"], true);
        assert!(held["auth"]["authenticated"].is_null());
        assert_ne!(held["unavailableReason"], "Login required");
        let quick = row(listing, "quick");
        assert_eq!(quick["auth"]["authenticated"], false);
        assert_eq!(quick["available"], false);
    }
    writeln!(release, "finish").unwrap();
    let status = get("/api/providers/held/auth/status").await;
    assert_eq!(status["authenticated"], false);
    let cached = get(list).await;
    for id in ["held", "quick"] {
        assert_eq!(row(&cached, id)["auth"]["authenticated"], false);
        assert_eq!(row(&cached, id)["unavailableReason"], "Login required");
        assert_eq!(
            fs::read(gateway.directory.join(format!("{id}.calls"))).unwrap(),
            b"x"
        );
    }
}
