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
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);

    let invitation = post(
        http.post(format!("{base}/api/auth/invitations"))
            .bearer_auth(token),
        json!({}),
    )
    .await;
    let second_owner = post(
        http.post(format!("{base}/api/auth/register")),
        json!({
            "username": "second-owner",
            "password": "fixture-password-123",
            "invitation": invitation["invitation"],
        }),
    )
    .await;
    let second_token = second_owner["access_token"].as_str().unwrap();
    let second_session = post(
        http.post(format!("{base}/api/sessions"))
            .bearer_auth(second_token),
        json!({}),
    )
    .await;
    let row = |id: &str, owner: &Value| {
        json!({
            "id": id, "name": id, "ownerId": owner, "enabled": true, "vaultVariables": {},
            "callTemplate": {
                "name": id, "call_template_type": "http",
                "url": "https://example.invalid/manual", "http_method": "GET"
            }
        })
    };
    let first_id = &auth["user"]["id"];
    let second_id = &second_owner["user"]["id"];
    let mut duplicates = [
        row("shared_manual", first_id),
        row("shared_manual", second_id),
    ];
    for _ in 0..2 {
        let saved = json!({
            "manuals": [
                duplicates[0], row("first_unique", first_id),
                duplicates[1], row("second_unique", second_id)
            ]
        })
        .to_string();
        fs::write(&path, &saved).unwrap();
        for (listing_token, listing_session, expected) in [
            (token, &session["id"], "first_unique"),
            (second_token, &second_session["id"], "second_unique"),
        ] {
            let listing = post(
                http.post(format!("{base}/api/tools/execute"))
                    .bearer_auth(listing_token),
                json!({"tool":"utcp.list_manuals","sessionId":listing_session}),
            )
            .await;
            assert_eq!(listing["ok"], true);
            let visible = listing["data"]["manuals"].as_array().unwrap();
            assert_eq!(visible.len(), 1);
            assert_eq!(visible[0]["id"], expected);
            assert_eq!(fs::read_to_string(&path).unwrap(), saved);
        }
        duplicates.swap(0, 1);
    }
    child.kill().await.unwrap();
}

#[tokio::test]
async fn utcp_manual_write_remains_unmounted_after_owner_consent() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("unmounted-utcp-add-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();

    let discovery = TcpListener::bind("127.0.0.1:0").unwrap();
    discovery.set_nonblocking(true).unwrap();
    let manual_url = format!("http://{}/manual", discovery.local_addr().unwrap());
    let replacement_url = format!("http://{}/replacement", discovery.local_addr().unwrap());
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
        .env("JWT_SECRET", "fixture-only-utcp-add-unmounted-0123456789")
        .env("JAIT_RUST_DB", dir.join("gateway.sqlite"))
        .env("JAIT_RUST_PROJECT_ROOT", &dir)
        .stdout(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            assert!(child.try_wait().unwrap().is_none());
            if http
                .get(format!("{base}/health"))
                .send()
                .await
                .is_ok_and(|response| response.status().is_success())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();

    let owner = post(
        http.post(format!("{base}/api/auth/register")),
        json!({"username":"owner","password":"owner-pass-123"}),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let invitation = post(
        http.post(format!("{base}/api/auth/invitations"))
            .bearer_auth(token),
        json!({}),
    )
    .await;
    let second_owner = post(
        http.post(format!("{base}/api/auth/register")),
        json!({
            "username": "second-owner",
            "password": "fixture-password-123",
            "invitation": invitation["invitation"],
        }),
    )
    .await;
    let second_token = second_owner["access_token"].as_str().unwrap();
    assert_ne!(owner["user"]["id"], second_owner["user"]["id"]);
    let session = post(
        http.post(format!("{base}/api/sessions")).bearer_auth(token),
        json!({}),
    )
    .await;
    let session_id = session["id"].as_str().unwrap();
    let path = dir.join("utcp-manuals.json");
    let original = serde_json::to_vec_pretty(&json!({"manuals":[{
        "id":"manual_0","name":"Manual 0","ownerId":owner["user"]["id"],"vaultVariables":{},
        "callTemplate":{"name":"manual_0","call_template_type":"http","url":manual_url,"http_method":"GET"}
    }]}))
    .unwrap();
    fs::write(&path, &original).unwrap();

    let catalogue: Value = http
        .get(format!("{base}/api/tools"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let tools = catalogue["tools"].as_array().unwrap();
    assert!(tools.iter().any(|tool| tool["name"] == "utcp.list_manuals"));
    assert!(tools.iter().all(|tool| tool["name"] != "utcp.add_manual"));

    let execute = || {
        http.post(format!("{base}/api/tools/execute"))
            .bearer_auth(token)
    };
    let list = || {
        post(
            execute(),
            json!({"tool":"utcp.list_manuals","sessionId":session_id}),
        )
    };
    let listed = list().await;
    assert_eq!(listed["ok"], true);
    assert_eq!(listed["data"]["manuals"][0]["id"], "manual_0");

    let attempt = tokio::spawn(post(
        execute(),
        json!({
            "tool":"utcp.add_manual","sessionId":session_id,"consentTimeoutMs":9_000,
            "input":{"name":"Manual 0","url":replacement_url}
        }),
    ));
    let pending = || async {
        http.get(format!("{base}/api/consent/pending/{session_id}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let request_id = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let response = pending().await;
            let requests = response["requests"].as_array().unwrap();
            if let Some(request) = requests
                .iter()
                .find(|row| row["toolName"] == "utcp.add_manual")
            {
                assert_eq!(request["sessionId"], session_id);
                assert_eq!(request["policy"]["consentLevel"], "dangerous");
                break request["id"].as_str().unwrap().to_owned();
            }
            assert!(
                !attempt.is_finished(),
                "tool call ended before the consent request"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    let denied = http
        .post(format!("{base}/api/consent/{request_id}/approve"))
        .bearer_auth(second_token)
        .json(&json!({"scope":"once"}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), reqwest::StatusCode::NOT_FOUND);
    let remaining = pending().await;
    assert_eq!(remaining["requests"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["requests"][0]["id"], request_id);
    assert!(!attempt.is_finished());
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(
        discovery.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    let approved = post(
        http.post(format!("{base}/api/consent/{request_id}/approve"))
            .bearer_auth(token),
        json!({"scope":"once"}),
    )
    .await;
    assert_eq!(approved["ok"], true);
    assert_eq!(
        attempt.await.unwrap(),
        json!({"ok":false,"message":"Unknown tool: utcp.add_manual"})
    );
    assert_eq!(pending().await["requests"], json!([]));
    let replay = http
        .post(format!("{base}/api/consent/{request_id}/approve"))
        .bearer_auth(token)
        .json(&json!({"scope":"once"}))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), reqwest::StatusCode::NOT_FOUND);
    assert_eq!(pending().await["requests"], json!([]));
    assert_eq!(list().await, listed);

    child.kill().await.unwrap();
    assert_eq!(fs::read(path).unwrap(), original);
    assert_eq!(
        discovery.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
