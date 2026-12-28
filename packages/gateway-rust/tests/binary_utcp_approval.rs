use serde_json::{Value, json};
use std::{fs, net::TcpListener, process::Stdio, time::Duration};
use tokio::process::Command;

async fn post(request: reqwest::RequestBuilder, body: Value) -> Value {
    request
        .json(&body)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn utcp_listing_requires_canonical_saved_approval() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("approval-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let base = format!("http://127.0.0.1:{port}");
    let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
        .env_clear()
        .env("HOME", &dir)
        .env("JAIT_STATE_DIR", &dir)
        .env("JAIT_RUST_APPLICATION", "1")
        .env("JAIT_RUST_PORT", port.to_string())
        .env("JWT_SECRET", "fixture-only-utcp-approval-0123456789")
        .env("JAIT_RUST_DB", dir.join("gateway.sqlite"))
        .env("JAIT_RUST_PROJECT_ROOT", &dir)
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            assert!(child.try_wait().unwrap().is_none());
            if http
                .get(format!("{base}/health"))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let auth = post(
        http.post(format!("{base}/api/auth/register")),
        json!({"username":"owner","password":"owner-pass-123"}),
    )
    .await;
    let token = auth["access_token"].as_str().unwrap();
    let session = post(
        http.post(format!("{base}/api/sessions")).bearer_auth(token),
        json!({}),
    )
    .await;
    let cases: Vec<(Value, bool)> =
        serde_json::from_str(include_str!("fixtures/utcp-approval-cases.json")).unwrap();
    let mut rows:Vec<_>=cases.iter().enumerate().map(|(i,(digest,_))|{
        let id=format!("manual_{i}");
        json!({"id":id,"name":id,"ownerId":auth["user"]["id"],"vaultVariables":{},"approvedToolDigest":digest,
        "callTemplate":{"name":id,"call_template_type":"http","url":"http://127.0.0.1:19876/manual","http_method":"GET"}})
    }).collect();
    let path = dir.join("utcp-manuals.json");
    let list = async || {
        post(http.post(format!("{base}/api/tools/execute")).bearer_auth(token),
        json!({"tool":"utcp.list_manuals","sessionId":session["id"],"input":{"ownerId":"other"}})).await
    };
    let saved = json!({"manuals":rows}).to_string();
    fs::write(&path, &saved).unwrap();
    let result = list().await;
    assert_eq!(result["ok"], true);
    let manuals = result["data"]["manuals"].as_array().unwrap();
    assert_eq!(manuals.len(), cases.len());
    for (i, (row, (_, approved))) in manuals.iter().zip(&cases).enumerate() {
        assert_eq!(row["id"], format!("manual_{i}"));
        assert_eq!(row["approved"], *approved, "case {i}");
        assert_eq!(row["status"], "disconnected");
        assert_eq!(row["toolCount"], 0);
        assert!(row.get("approvedToolDigest").is_none());
    }
    assert_eq!(fs::read_to_string(&path).unwrap(), saved);
    // A changed owner must take effect even with the same session and manual ID.
    rows[0]["ownerId"] = json!("other");
    let changed = json!({"manuals":rows}).to_string();
    fs::write(&path, &changed).unwrap();
    let after = list().await;
    assert_eq!(after["data"]["manuals"], json!(&manuals[1..]));
    assert_eq!(fs::read_to_string(path).unwrap(), changed);
    child.kill().await.unwrap();
}
