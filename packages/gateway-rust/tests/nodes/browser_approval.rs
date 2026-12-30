use super::{
    AsyncBufReadExt, BufReader, Gateway, LIMIT, command, credential_path, fs, json, owner, ready,
    stop, timeout,
};
use serde_json::Value;
use tokio::{io::Lines, process::ChildStderr};

async fn approval_url(lines: &mut Lines<BufReader<ChildStderr>>, base: &str) -> String {
    let first = timeout(LIMIT, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(first, "Open this link to approve this node:");
    let link = timeout(LIMIT, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let url = reqwest::Url::parse(link.trim()).unwrap();
    assert_eq!(url.origin(), reqwest::Url::parse(base).unwrap().origin());
    assert_eq!(url.path(), "/node-pairing");
    let hint = timeout(LIMIT, lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(hint, "Waiting for approval. Press Ctrl+C to cancel.");
    let query: Vec<_> = url.query_pairs().collect();
    assert_eq!(query.len(), 1);
    assert_eq!(query[0].0, "requestId");
    format!("{base}/api/nodes/pairing/{}", query[0].1)
}

#[tokio::test]
async fn node_command_browser_approval_requires_owner_decision_and_reconnects() {
    let gateway = Gateway::start();
    let client = reqwest::Client::new();
    let token = owner(&gateway, &client).await;
    let cookie = format!("jait_token={token}");
    let state = gateway.directory.join("device");
    let endpoint = format!("{}/ws", gateway.base.replacen("http:", "ws:", 1));
    let credential = credential_path(&state, &endpoint);
    let mut node = command(&gateway)
        .arg(&gateway.base)
        .args(["--name", "approved-native-node", "--browser-approval"])
        .spawn()
        .unwrap();
    let mut stderr = BufReader::new(node.stderr.take().unwrap()).lines();
    let request = approval_url(&mut stderr, &gateway.base).await;
    let decision = json!({"approve":true,"permissions":["filesystem"]});
    assert_eq!(
        client
            .post(&request)
            .json(&decision)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let preview: Value = client
        .get(&request)
        .header("cookie", &cookie)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(preview["name"], "approved-native-node");
    assert_eq!(preview["status"], "pending");
    assert!(!credential.exists() && !state.join("node-connection.json").exists());
    client
        .post(&request)
        .header("cookie", &cookie)
        .json(&decision)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let mut stdout = BufReader::new(node.stdout.take().unwrap()).lines();
    let connected = timeout(LIMIT, stdout.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(connected.starts_with("Jait node connected."));
    let saved: Value = serde_json::from_slice(&fs::read(&credential).unwrap()).unwrap();
    let secret = saved["credential"].as_str().unwrap();
    assert!(secret.starts_with("jait-node-"));
    assert_eq!(saved["nodeId"], preview["id"]);
    assert!(!connected.contains(secret));
    assert_eq!(saved.as_object().unwrap().len(), 2);

    stop(&mut node).await;
    while let Some(line) = stderr.next_line().await.unwrap() {
        assert!(!line.contains(secret));
    }
    let mut reconnected = ready(&mut command(&gateway)).await;
    stop(&mut reconnected).await;
}

#[tokio::test]
async fn node_command_browser_approval_denial_and_cancellation_leave_no_credentials() {
    let gateway = Gateway::start();
    let client = reqwest::Client::new();
    let token = owner(&gateway, &client).await;
    let cookie = format!("jait_token={token}");
    let state = gateway.directory.join("device");
    let endpoint = format!("{}/ws", gateway.base.replacen("http:", "ws:", 1));
    for denied in [true, false] {
        let mut node = command(&gateway)
            .arg(&gateway.base)
            .args(["--name", "pending-native-node", "--browser-approval"])
            .spawn()
            .unwrap();
        let mut stderr = BufReader::new(node.stderr.take().unwrap()).lines();
        let request = approval_url(&mut stderr, &gateway.base).await;
        if denied {
            client
                .post(&request)
                .header("cookie", &cookie)
                .json(&json!({"approve":false}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            assert!(
                !timeout(LIMIT, node.wait())
                    .await
                    .unwrap()
                    .unwrap()
                    .success()
            );
            let error = timeout(LIMIT, stderr.next_line())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            assert!(error.contains("Node approval was denied in the browser."));
        } else {
            stop(&mut node).await;
        }
        assert!(!credential_path(&state, &endpoint).exists());
        assert!(!state.join("node-connection.json").exists());
    }
}

#[tokio::test]
async fn node_command_browser_approval_rejects_json_prefix_media_type() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    let gateway = Gateway::start();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/team", listener.local_addr().unwrap());
    let child = command(&gateway)
        .arg(base)
        .arg("--browser-approval")
        .spawn()
        .unwrap();
    let (stream, _) = timeout(LIMIT, listener.accept()).await.unwrap().unwrap();
    let mut stream = BufReader::new(stream);
    let mut start = String::new();
    timeout(LIMIT, stream.read_line(&mut start))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(start, "POST /team/api/nodes/pairing HTTP/1.1\r\n");
    loop {
        let mut header = String::new();
        timeout(LIMIT, stream.read_line(&mut header))
            .await
            .unwrap()
            .unwrap();
        assert!(!header.is_empty());
        assert!(!header.to_ascii_lowercase().starts_with("authorization:"));
        if header == "\r\n" {
            break;
        }
    }
    let body = json!({
        "requestId":"fixture",
        "pollToken":"jait-pair-fixture",
        "expiresAt":chrono::Utc::now().timestamp() + 60,
    })
    .to_string();
    stream.get_mut().write_all(format!(
        "HTTP/1.1 201 Created\r\nContent-Type: application/jsonp\r\nContent-Length: {}\r\n\r\n{body}", body.len()
    ).as_bytes()).await.unwrap();
    let rejected = timeout(LIMIT, child.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(!rejected.status.success());
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(stderr.contains("invalid node approval response"));
    assert!(!stderr.contains("jait-pair-fixture") && !stderr.contains("requestId="));
}
