//! Black-box binary tests for `/api/browser-profiles`, `teamsCalendarAuthorization`, and `personaSelfCheck`.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start(extra_env: &[(&str, String)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-profiles-services-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", &directory)
            .env("JAIT_STATE_DIR", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-profiles-services-secret")
            .env("HOOK_SECRET", "isolated-hook-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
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

async fn register_two_users(client: &reqwest::Client, base: &str) -> (String, String) {
    let owner: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"alice","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();
    let invite: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username":"bob",
            "password":"owner-pass-123",
            "invitation": invite["invitation"],
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap().to_owned();
    (owner_token, other_token)
}

#[tokio::test]
async fn browser_profiles_routes_persist_and_enforce_isolation_through_the_binary() {
    let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-profiles-services-tests")
        .join(format!("stop-marker-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&scratch).unwrap();
    let stop_file = scratch.join("stopped.txt");
    let token_file = scratch.join("viewer-token.txt");
    let fail_once = scratch.join("fail-once");
    std::fs::write(&fail_once, "1").unwrap();

    // The composed binary launches private setups through the container runtime
    // (`docker`), so stand in for it with a fake executable: `run` extracts the
    // viewer token and port, serves the noVNC ready check and the websockify
    // upgrade from a local stand-in, and `stop` records the container name.
    let bin_dir = scratch.join("bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let seen_token_file = scratch.join("viewer-token-seen.txt");
    let server_pid_file = scratch.join("viewer-server.pid");
    let server_log = scratch.join("viewer-server.log");
    let viewer_server = bin_dir.join("viewer_server.py");
    std::fs::write(
        &viewer_server,
        r##"import base64, hashlib, socketserver, sys
port = int(sys.argv[1]); expected = sys.argv[2]; seen_file = sys.argv[3]
GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
def frame(payload):
    head = bytearray([0x82])
    if len(payload) < 126: head.append(len(payload))
    elif len(payload) < 65536: head.append(126); head += len(payload).to_bytes(2, "big")
    else: head.append(127); head += len(payload).to_bytes(8, "big")
    return bytes(head) + payload
def read_exact(conn, n):
    data = b""
    while len(data) < n:
        chunk = conn.recv(n - len(data))
        if not chunk: raise ConnectionError("closed")
        data += chunk
    return data
class Handler(socketserver.BaseRequestHandler):
    def handle(self):
        conn = self.request
        req = b""
        while b"\r\n\r\n" not in req:
            chunk = conn.recv(4096)
            if not chunk: return
            req += chunk
        head, _, rest = req.partition(b"\r\n\r\n")
        lines = head.decode("latin1").split("\r\n")
        target = lines[0].split(" ")[1]
        path, _, query = target.partition("?")
        if path == "/vnc_lite.html":
            body = b"ok"
            conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n" + body)
            return
        if path != "/websockify":
            conn.sendall(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            return
        token = query.split("=", 1)[1] if query.startswith("token=") else ""
        with open(seen_file, "w") as fh: fh.write(token)
        if token != expected:
            conn.sendall(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            return
        headers = {}
        for line in lines[1:]:
            if ":" in line:
                k, v = line.split(":", 1); headers[k.strip().lower()] = v.strip()
        accept = base64.b64encode(hashlib.sha1((headers["sec-websocket-key"] + GUID).encode()).digest()).decode()
        conn.sendall(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: " + accept + "\r\n\r\n").encode())
        buf = rest
        while True:
            while len(buf) < 2:
                chunk = conn.recv(4096)
                if not chunk: return
                buf += chunk
            opcode = buf[0] & 0x0F
            masked = buf[1] & 0x80
            length = buf[1] & 0x7F
            idx = 2
            if length == 126:
                while len(buf) < idx + 2: buf += conn.recv(4096)
                length = int.from_bytes(buf[idx:idx+2], "big"); idx += 2
            elif length == 127:
                while len(buf) < idx + 8: buf += conn.recv(4096)
                length = int.from_bytes(buf[idx:idx+8], "big"); idx += 8
            mask = b""
            if masked:
                while len(buf) < idx + 4: buf += conn.recv(4096)
                mask = buf[idx:idx+4]; idx += 4
            while len(buf) < idx + length:
                chunk = conn.recv(4096)
                if not chunk: return
                buf += chunk
            payload = buf[idx:idx+length]; buf = buf[idx+length:]
            if mask: payload = bytes(b ^ mask[i % 4] for i, b in enumerate(payload))
            if opcode == 8:
                conn.sendall(frame(payload)); return
            if opcode in (1, 2, 0):
                conn.sendall(frame(payload))
socketserver.ThreadingTCPServer.allow_reuse_address = True
with socketserver.ThreadingTCPServer(("127.0.0.1", port), Handler) as server:
    server.serve_forever()
"##,
    )
    .unwrap();
    let fake_docker = bin_dir.join("docker");
    std::fs::write(
        &fake_docker,
        format!(
            "#!/bin/bash\n\
             if [ \"$1\" = \"stop\" ]; then\n\
             printf '%s' \"${{@: -1}}\" > '{}'\n\
             if [ -f '{}' ]; then kill \"$(cat '{}')\" 2>/dev/null; rm -f '{}'; fi\n\
             exit 0\n\
             fi\n\
             if [ \"$1\" = \"run\" ]; then\n\
             if [ -f '{}' ]; then rm -f '{}'; exit 1; fi\n\
             token=\"\"; port=\"\"; name=\"\"; prev=\"\"\n\
             for a in \"$@\"; do\n\
             case \"$prev\" in\n\
             -e) case \"$a\" in JAIT_VIEWER_TOKEN=*) token=\"${{a#JAIT_VIEWER_TOKEN=}}\";; esac ;;\n\
             -p) port=\"${{a#127.0.0.1:}}\"; port=\"${{port%%:*}}\" ;;\n\
             --name) name=\"$a\" ;;\n\
             esac\n\
             prev=\"$a\"\n\
             done\n\
             printf '%s' \"$token\" > '{}'\n\
             /usr/bin/python3 '{}' \"$port\" \"$token\" '{}' >>'{}' 2>&1 </dev/null &\n\
             echo $! > '{}'\n\
             printf '%s\\n' \"$name\"\n\
             exit 0\n\
             fi\n\
             exit 1\n",
            stop_file.display(),
            server_pid_file.display(),
            server_pid_file.display(),
            server_pid_file.display(),
            fail_once.display(),
            fail_once.display(),
            token_file.display(),
            viewer_server.display(),
            seen_token_file.display(),
            server_log.display(),
            server_pid_file.display(),
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_docker, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let gateway = Gateway::start(&[
        ("PATH", path_env),
        ("JAIT_CONTAINER_RUNTIME", "docker".into()),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (alice, bob) = register_two_users(&client, &gateway.base).await;
    let url = format!("{}/api/browser-profiles", gateway.base);

    // Unauthenticated rejected.
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .post(&url)
            .json(&json!({"action":"create","name":"Work"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Initial GET returns Cache-Control: no-store and empty state.
    let init_resp = client.get(&url).bearer_auth(&alice).send().await.unwrap();
    assert_eq!(init_resp.status(), 200);
    assert_eq!(init_resp.headers()["cache-control"], "no-store");
    let init_body: Value = init_resp.json().await.unwrap();
    assert_eq!(
        init_body,
        json!({"profiles":[],"agents":null,"teams":null,"setup":null})
    );

    // Validation & create/rename/select + cross-user isolation.
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&alice)
            .json(&json!({"action":"create","name":"   "}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let created: Value = client
        .post(&url)
        .bearer_auth(&alice)
        .json(&json!({"action":"create","name":"Work"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["profiles"][0]["id"].as_str().unwrap().to_owned();
    // Case-insensitive duplicate name rejected with 409.
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&alice)
            .json(&json!({"action":"create","name":"work"}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    // Bob cannot see or select Alice's profile.
    let bob_state: Value = client
        .get(&url)
        .bearer_auth(&bob)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bob_state["profiles"], json!([]));
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&bob)
            .json(&json!({"action":"select","target":"agents","id":id}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    let selected: Value = client
        .post(&url)
        .bearer_auth(&alice)
        .json(&json!({"action":"select","target":"teams","id":id}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(selected["teams"], json!(id));
    let renamed: Value = client
        .post(&url)
        .bearer_auth(&alice)
        .json(&json!({"action":"rename","id":id,"name":"Office"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(renamed["profiles"][0]["name"], "Office");

    // First open fails (503) and releases the busy lock so retry succeeds.
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&alice)
            .json(&json!({"action":"open","id":id}))
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
    let opened_resp = client
        .post(&url)
        .bearer_auth(&alice)
        .json(&json!({"action":"open","id":id,"store":true}))
        .send()
        .await
        .unwrap();
    assert_eq!(opened_resp.status(), 200);
    let opened_text = opened_resp.text().await.unwrap();
    let viewer_token = std::fs::read_to_string(&token_file).unwrap();
    assert!(!viewer_token.is_empty());
    assert!(
        !opened_text.contains(&viewer_token),
        "viewer token must never leak in response body"
    );
    let opened: Value = serde_json::from_str(&opened_text).unwrap();
    let source = opened["setup"]["source"].as_str().unwrap().to_owned();
    let port: u16 = source
        .split("api/live-view/")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        opened["setup"],
        json!({
            "id": id,
            "source": format!("/noVNC/vnc_lite.html?path=api/live-view/{port}/websockify"),
        })
    );
    assert_eq!(opened["profiles"][0]["busy"], "private");

    // The private live view relays only for the owner, carries the viewer token
    // to the setup container, and echoes frames through the stand-in viewer.
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        connect_async,
        tungstenite::{Message, client::IntoClientRequest},
    };
    let request = |auth: &str| {
        let mut req = format!(
            "{}/api/live-view/{port}/websockify?token={auth}",
            gateway.base.replacen("http", "ws", 1)
        )
        .into_client_request()
        .unwrap();
        req.headers_mut()
            .insert("origin", gateway.base.parse().unwrap());
        req
    };
    assert!(matches!(
        connect_async(request(&bob)).await,
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 403
    ));
    let (mut socket, _) = connect_async(request(&alice)).await.unwrap();
    let frame = Message::Binary(b"RFB 003.008\n".to_vec().into());
    socket.send(frame.clone()).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        frame
    );
    assert_eq!(
        std::fs::read_to_string(&seen_token_file).unwrap(),
        viewer_token
    );

    // Concurrent open rejected with 409.
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&alice)
            .json(&json!({"action":"open","id":id}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    // Bob cannot close Alice's setup.
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&bob)
            .json(&json!({"action":"close","id":id}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert!(!stop_file.exists());
    // Alice closes her setup; stop hook runs and busy lock clears.
    let closed: Value = client
        .post(&url)
        .bearer_auth(&alice)
        .json(&json!({"action":"close","id":id}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(closed["setup"], Value::Null);
    assert!(closed["profiles"][0].get("busy").is_none());
    assert!(
        std::fs::read_to_string(&stop_file)
            .unwrap()
            .starts_with("jait-browser-sb-")
    );
    // After close the live view is gone: new upgrades are forbidden and the
    // already-open relay is revoked instead of holding the setup port open.
    assert!(matches!(
        connect_async(request(&alice)).await,
        Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 403
    ));
    let ended = tokio::time::timeout(Duration::from_secs(5), socket.next()).await;
    assert!(
        matches!(ended, Ok(None))
            || matches!(ended, Ok(Some(Ok(Message::Close(_)))))
            || matches!(ended, Ok(Some(Err(_)))),
        "live-view relay must end after the private setup closes"
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

#[tokio::test]
async fn teams_calendar_denial_through_the_binary() {
    let gateway = Gateway::start(&[
        ("OUTLOOK_OAUTH_CLIENT_ID", "fixture-outlook-id".into()),
        (
            "OUTLOOK_OAUTH_CLIENT_SECRET",
            "fixture-outlook-secret".into(),
        ),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (alice, _bob) = register_two_users(&client, &gateway.base).await;

    // teamsCalendarAuthorization: /api/email/oauth/callback handles teams-calendar.* state with no-store text/plain.
    let denied = client
        .get(format!(
            "{}/api/email/oauth/callback?state=teams-calendar.unknown&error=access_denied",
            gateway.base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 200);
    assert_eq!(denied.headers()["cache-control"], "no-store");
    assert!(
        denied.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/plain")
    );
    assert_eq!(
        denied.text().await.unwrap(),
        "Calendar access was not granted."
    );
    // Starting Teams reauth with Outlook OAuth credentials exercises start_teams_calendar_authorization cleanly.
    let reauth: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams",
            gateway.base
        ))
        .bearer_auth(&alice)
        .json(&json!({"signInEmail": "alice@example.com"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reauth["phase"], "waiting_login");
    let _ = client
        .delete(format!(
            "{}/api/messenger/bridge-reauth/teams",
            gateway.base
        ))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap();
}

#[tokio::test]
async fn persona_self_check_persists_one_supervised_thread_through_the_binary() {
    // Local mock System One server for personaSelfCheck.
    let s1_calls = Arc::new(AtomicUsize::new(0));
    let s1_counter = s1_calls.clone();
    let s1_app = axum::Router::new().fallback(move || {
        let counter = s1_counter.clone();
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
            axum::Json(json!({
                "choices": [{
                    "message": {
                        "content": serde_json::to_string(&json!({
                            "answers": {
                                "next": {
                                    "type": "choice",
                                    "choice": "update",
                                    "confidence": 0.95
                                }
                            }
                        })).unwrap()
                    }
                }]
            }))
        }
    });
    let s1_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let s1_addr = s1_listener.local_addr().unwrap();
    let s1_handle = tokio::spawn(async move {
        let _ = axum::serve(s1_listener, s1_app).await;
    });

    let gateway = Gateway::start(&[("JAIT_PERSONA_SELF_CHECK_INTERVAL_MS", "80".into())]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (alice, _bob) = register_two_users(&client, &gateway.base).await;

    // personaSelfCheck: configure System One for Alice, save an active persona agent, verify periodic sweep creates one deduplicated supervised thread.
    let s1_url = format!("http://{s1_addr}");
    assert_eq!(
        client
            .patch(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(&alice)
            .json(&json!({
                "api_keys": {
                    "SYSTEM_ONE_BASE_URL": s1_url,
                }
            }))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let user_id: String = db
        .query_row("SELECT id FROM users WHERE username = 'alice'", [], |r| {
            r.get(0)
        })
        .unwrap();
    let profile_json = json!({
        "id": "james",
        "name": "James",
        "persona": "Check calendar deadlines.",
        "avatar": "James",
        "providerId": "jait",
        "model": "owner-model",
        "repositoryIds": [],
        "allowedTools": [],
        "paused": false,
        "usesAllSkills": true,
        "skillIds": [],
        "schedule": {"kind": "adaptive", "rules": ""},
        "notificationChannels": [],
        "notificationEvents": [],
    })
    .to_string();
    db.execute(
        "INSERT INTO persona_agents (id, user_id, data, updated_at) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params!["james", user_id, profile_json, "2026-01-01T00:00:00Z"],
    )
    .unwrap();
    drop(db);

    let created_thread = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let listed: Value = client
                .get(format!("{}/api/threads", gateway.base))
                .bearer_auth(&alice)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let threads = listed["threads"].as_array().cloned().unwrap_or_default();
            if let Some(found) = threads
                .into_iter()
                .find(|t| t["personaAgentId"] == "james" && t["title"] == "Agent self-check")
            {
                break found;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "No supervised self-check thread after {} decision calls",
            s1_calls.load(Ordering::SeqCst)
        )
    });
    assert_eq!(created_thread["runtimeMode"], "supervised");
    assert!(s1_calls.load(Ordering::SeqCst) >= 1);

    // Wait across another interval tick and verify deduplication prevents duplicate threads.
    tokio::time::sleep(Duration::from_millis(180)).await;
    let listed_again: Value = client
        .get(format!("{}/api/threads", gateway.base))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let count = listed_again["threads"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["personaAgentId"] == "james" && t["title"] == "Agent self-check")
        .count();
    assert_eq!(
        count, 1,
        "personaSelfCheck cooldown must prevent duplicate self-check threads within one interval"
    );

    s1_handle.abort();
}
