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

#[cfg(unix)]
#[path = "profiles/project_check.rs"]
mod project_check;

#[cfg(unix)]
#[path = "profiles/teams.rs"]
mod teams;

#[path = "profiles/lifetime_agent.rs"]
mod lifetime_agent;

#[path = "profiles/persona_migration.rs"]
mod persona_migration;

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start(extra_env: &[(&str, String)]) -> Self {
        Self::start_with_database(extra_env, |_| ()).0
    }

    fn start_with_database<T>(
        extra_env: &[(&str, String)],
        initialize: impl FnOnce(&std::path::Path) -> T,
    ) -> (Self, T) {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-profiles-services-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let database = directory.join("gateway.sqlite");
        let initialized = initialize(&database);
        let (child, base) = Self::spawn(&directory, extra_env);
        (
            Self {
                child,
                directory,
                base,
            },
            initialized,
        )
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = Self::spawn(&self.directory, &[]);
    }

    fn spawn(directory: &std::path::Path, extra_env: &[(&str, String)]) -> (Child, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", directory)
            .env("JAIT_STATE_DIR", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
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
                    // Keep draining stdout so shutdown can emit its final event.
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
        (child, format!("http://{address}"))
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
        .join("../../.jait/artifacts/disposable/binary-profiles-services-tests")
        .join(format!("stop-marker-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&scratch).unwrap();
    let stop_file = scratch.join("stopped.txt");
    let token_file = scratch.join("viewer-token.txt");
    let fail_once = scratch.join("fail-once");
    std::fs::write(&fail_once, "1").unwrap();

    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::{
        accept_hdr_async, connect_async,
        tungstenite::{
            Message,
            client::IntoClientRequest,
            handshake::server::{Request, Response},
        },
    };
    let viewer = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = viewer.local_addr().unwrap().port();
    let start_cmd = format!(
        "if [ -f '{}' ]; then rm -f '{}'; exit 1; fi; printf '%s' \"$JAIT_VIEWER_TOKEN\" > '{}'; printf '{{\"containerName\":\"test-profile-box\",\"novncPort\":{port}}}'",
        fail_once.display(),
        fail_once.display(),
        token_file.display()
    );
    let stop_cmd = format!(
        "printf '%s' \"$JAIT_PROFILE_CONTAINER\" > '{}'",
        stop_file.display()
    );

    let gateway = Gateway::start(&[
        ("JAIT_BROWSER_PROFILE_SETUP_CMD", start_cmd),
        ("JAIT_BROWSER_PROFILE_STOP_CMD", stop_cmd),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (alice, bob) = register_two_users(&client, &gateway.base).await;
    let url = format!("{}/api/browser-profiles", gateway.base);

    // Unauthenticated rejected.
    let denied = client.get(&url).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert_eq!(denied.headers()["cache-control"], "no-store");
    assert_eq!(
        denied.json::<Value>().await.unwrap(),
        json!({"detail":"login_required"})
    );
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

    let malformed = client
        .post(&url)
        .bearer_auth(&alice)
        .header("content-type", "application/json")
        .body("{")
        .send()
        .await
        .unwrap();
    let invalid_request = json!({"error": "Invalid browser profile request."});
    assert_eq!(malformed.status(), 400);
    assert_eq!(malformed.headers()["cache-control"], "no-store");
    assert_eq!(malformed.json::<Value>().await.unwrap(), invalid_request);

    // Keep reading the early response when the server stops accepting the upload.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let address = gateway.base.strip_prefix("http://").unwrap();
    let oversized = json!({"padding": "x".repeat(1024 * 1024)}).to_string();
    let (head, payload) = tokio::time::timeout(Duration::from_secs(10), async {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let headers = format!(
            "POST /api/browser-profiles HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {alice}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nExpect: 100-continue\r\nConnection: close\r\n\r\n",
            oversized.len()
        );
        stream.write_all(headers.as_bytes()).await.unwrap();
        let mut first = [0; 25];
        stream.read_exact(&mut first).await.unwrap();
        let mut response = Vec::new();
        if &first == b"HTTP/1.1 100 Continue\r\n\r\n" {
            // One byte over the Rust limit is sufficient to trigger the rejection.
            stream
                .write_all(&oversized.as_bytes()[..(64 * 1024 + 1)])
                .await
                .unwrap();
        } else {
            response.extend_from_slice(&first);
        }
        stream.read_to_end(&mut response).await.unwrap();
        let response = String::from_utf8(response).unwrap();
        let (head, payload) = response.split_once("\r\n\r\n").unwrap();
        (head.to_owned(), serde_json::from_str::<Value>(payload).unwrap())
    })
    .await
    .expect("server did not reject the oversized browser-profile upload");
    assert!(head.starts_with("HTTP/1.1 400 "), "{head}");
    assert!(
        head.lines()
            .any(|line| line.eq_ignore_ascii_case("cache-control: no-store")),
        "{head}"
    );
    assert_eq!(payload, invalid_request);

    let after_rejection: Value = client
        .get(&url)
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(after_rejection, init_body);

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
    assert_eq!(
        opened["setup"],
        json!({
            "id": id,
            "source": format!("/noVNC/vnc_lite.html?path=api/live-view/{port}/websockify"),
        })
    );
    assert_eq!(opened["profiles"][0]["busy"], "private");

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
    assert!(
        matches!(connect_async(request(&bob)).await, Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 403)
    );
    let server = tokio::spawn(async move {
        let (socket, _) = viewer.accept().await.unwrap();
        // Tungstenite fixes the handshake callback's error type to an HTTP response.
        #[expect(clippy::result_large_err)]
        let mut peer = accept_hdr_async(socket, |req: &Request, response: Response| {
            assert!(req.uri().path() == "/websockify");
            assert!(req.uri().query() == Some(format!("token={viewer_token}").as_str()));
            Ok(response)
        })
        .await
        .unwrap();
        let frame = peer.next().await.unwrap().unwrap();
        peer.send(frame).await.unwrap();
        // Leave the upstream open to prove the gateway revokes the existing relay.
        let _ = peer.next().await;
    });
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
    assert!(
        matches!(connect_async(request(&alice)).await, Err(tokio_tungstenite::tungstenite::Error::Http(r)) if r.status() == 403)
    );
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    assert!(closed["profiles"][0].get("busy").is_none());
    assert_eq!(
        std::fs::read_to_string(&stop_file).unwrap(),
        "test-profile-box"
    );
    let _ = std::fs::remove_dir_all(&scratch);
}

#[cfg(unix)]
#[tokio::test]
async fn browser_profiles_use_pinned_docker_and_reclaim_owned_sessions_through_the_binary() {
    // Exercise production setup, with only the Docker engine replaced by a checked fixture.
    let engine = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/offline-commands/profile-docker"
    );
    if let Some(mounted) = std::env::var_os("JAIT_TEST_PROFILE_DOCKER") {
        assert_eq!(std::path::Path::new(&mounted), std::path::Path::new(engine));
    }
    let mut gateway = Gateway::start(&[
        ("JAIT_RUST_PREVIEW_DOCKER_EXECUTABLE", engine.to_owned()),
        (
            "JAIT_RUST_PREVIEW_DOCKER_SOCKET",
            "/run/jait-profiles-fixture.sock".to_owned(),
        ),
        ("JAIT_MAX_BROWSER_SANDBOXES", "1".into()),
    ]);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(25))
        .build()
        .unwrap();
    let (alice, bob) = register_two_users(&client, &gateway.base).await;
    let url = format!("{}/api/browser-profiles", gateway.base);
    let post = |user: &str, body: Value| client.post(&url).bearer_auth(user).json(&body).send();
    let created: Value = post(&alice, json!({"action":"create","name":"Personal"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = &created["profiles"][0]["id"];
    let open = |store: bool| post(&alice, json!({"action":"open","id":id,"store":store}));
    let close = || post(&alice, json!({"action":"close","id":id}));

    let http = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = http.local_addr().unwrap().port();
    std::fs::write(gateway.directory.join("port"), port.to_string()).unwrap();
    let probes = Arc::new(AtomicUsize::new(0));
    let count = probes.clone();
    let viewer = tokio::spawn(async move {
        let app = axum::Router::new().route(
            "/vnc_lite.html",
            axum::routing::get(move || async move {
                count.fetch_add(1, Ordering::SeqCst);
                "ready"
            }),
        );
        axum::serve(http, app).await.unwrap();
    });
    let scenario = |value: &str| {
        std::fs::write(gateway.directory.join("scenario"), value).unwrap();
        std::fs::write(gateway.directory.join("operations"), "").unwrap();
    };
    let ops = || std::fs::read_to_string(gateway.directory.join("operations")).unwrap();
    let lease = gateway.directory.join("lease");
    for (mode, expected) in [
        ("full", "info\nps\n"),
        ("collision", "info\nps\nimage\ncreate\ninspect\n"),
        ("lost", "info\nps\nimage\ncreate\ninspect\nrm\n"),
        (
            "public",
            "info\nps\nimage\ncreate\ninspect\nstart\ninspect\nrm\n",
        ),
        (
            "debugger",
            "info\nps\nimage\ncreate\ninspect\nstart\ninspect\nrm\n",
        ),
    ] {
        scenario(mode);
        let response = open(false).await.unwrap();
        assert_eq!(response.status(), 503, "{mode}");
        assert_eq!(ops(), expected, "{mode}");
        assert_eq!(lease.exists(), mode == "collision", "{mode}");
        let snapshot: Value = client
            .get(&url)
            .bearer_auth(&alice)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(snapshot["setup"].is_null());
        assert!(snapshot["profiles"][0].get("busy").is_none());
    }
    assert_eq!(probes.load(Ordering::SeqCst), 0);
    scenario("store");
    let opened: Value = open(true)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        ops(),
        "info\nps\nimage\ncreate\ninspect\nstart\ninspect\ninspect\n"
    );
    assert_eq!(opened["profiles"][0]["busy"], "private");
    assert_eq!(
        opened["setup"],
        json!({
            "id": id, "source": format!("/noVNC/vnc_lite.html?path=api/live-view/{port}/websockify"),
        })
    );
    assert_eq!(probes.load(Ordering::SeqCst), 1);
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(&alice)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let inventory: Value = client
        .post(format!("{}/api/tools/execute", gateway.base))
        .bearer_auth(&alice)
        .json(
            &json!({"tool":"browser.profiles","sessionId":session["id"],"input":{"action":"list"}}),
        )
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(inventory["ok"], true, "{inventory}");
    assert_eq!(
        inventory["data"]["profiles"][0],
        json!({"id":id,"name":"Personal","busy":"private"})
    );
    assert!(inventory["data"].get("setup").is_none());
    assert!(!inventory.to_string().contains("api/live-view/"));
    let first: Value = serde_json::from_slice(&std::fs::read(&lease).unwrap()).unwrap();
    assert_eq!(
        post(&bob, json!({"action":"close","id":id}))
            .await
            .unwrap()
            .status(),
        200
    );
    assert!(lease.exists());
    for mode in ["stop-failed", "daemon-unavailable"] {
        scenario(mode);
        assert_eq!(close().await.unwrap().status(), 503, "{mode}");
        assert_eq!(open(false).await.unwrap().status(), 409, "{mode}");
        assert_eq!(ops(), "stop\nps\n");
        assert!(lease.exists());
    }
    scenario("reused-name");
    let closed: Value = close()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(closed["setup"].is_null());
    assert!(closed["profiles"][0].get("busy").is_none());
    assert_eq!(ops(), "stop\nps\n");
    let replacement: Value = serde_json::from_slice(&std::fs::read(&lease).unwrap()).unwrap();
    assert_eq!(replacement["name"], first["name"]);
    assert_eq!(replacement["id"], json!("b".repeat(64)));
    assert_eq!(replacement["attempt"], "replacement");
    // End the fixture's independent replacement before starting another setup.
    std::fs::remove_file(&lease).unwrap();
    scenario("settings");
    assert_eq!(open(false).await.unwrap().status(), 200);
    let second: Value = serde_json::from_slice(&std::fs::read(&lease).unwrap()).unwrap();
    assert_eq!(first["name"], second["name"]);
    assert_ne!(first["attempt"], second["attempt"]);
    assert_eq!(probes.load(Ordering::SeqCst), 2);
    scenario("shutdown");
    assert!(
        Command::new("kill")
            .args(["-TERM", &gateway.child.id().to_string()])
            .status()
            .unwrap()
            .success()
    );
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Some(status) = gateway.child.try_wait().unwrap() {
                assert!(status.success(), "gateway shutdown failed: {status}");
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("graceful gateway shutdown");
    assert_eq!(ops(), "stop\n");
    assert!(!lease.exists());
    viewer.abort();
}

#[tokio::test]
async fn teams_calendar_denial_through_the_binary() {
    let gateway = Gateway::start(&[
        ("JAIT_TEAMS_REAUTH_CMD", "sleep 30".into()),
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
    // Calendar authorization must wait until the Teams host confirms sign-in.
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
async fn persona_self_check_waits_for_its_direct_chat_and_completes_through_the_binary() {
    const JAMES_TURN: &str = "Hold the calendar chat.";
    const OTHER_TURN: &str = "Hold the unrelated chat.";
    let s1_calls = Arc::new(AtomicUsize::new(0));
    let s1_counter = s1_calls.clone();
    let decision_started = Arc::new(tokio::sync::Notify::new());
    let release_decision = Arc::new(tokio::sync::Notify::new());
    let pending_decision = decision_started.clone();
    let decision_gate = release_decision.clone();
    let james_started = Arc::new(tokio::sync::Notify::new());
    let other_started = Arc::new(tokio::sync::Notify::new());
    let release_james = Arc::new(tokio::sync::Notify::new());
    let release_other = Arc::new(tokio::sync::Notify::new());
    let james_model = (james_started.clone(), release_james.clone());
    let other_model = (other_started.clone(), release_other.clone());
    let requests = Arc::new(std::sync::Mutex::new(Vec::new()));
    let model_requests = requests.clone();
    let release = Arc::new(tokio::sync::Notify::new());
    let finish_model = release.clone();
    let s1_app = axum::Router::new().route(
        "/model/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let requests = model_requests.clone();
            let finish = finish_model.clone();
            let james = james_model.clone();
            let other = other_model.clone();
            async move {
                if body["stream"] != true {
                    let summary = json!({"choices":[{"message":{"content":"Calendar checked."}}]});
                    return ([("content-type", "application/json")], summary.to_string());
                }
                let text = body.to_string();
                let held_turn = if text.contains(JAMES_TURN) {
                    Some(james)
                } else if text.contains(OTHER_TURN) {
                    Some(other)
                } else {
                    None
                };
                if let Some((started, release)) = held_turn {
                    started.notify_one();
                    release.notified().await;
                } else {
                    requests.lock().unwrap().push(body);
                    finish.notified().await;
                }
                let event = json!({"choices":[{"delta":{"content":"Calendar checked."},"finish_reason":"stop"}]});
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {event}\n\ndata: [DONE]\n\n"),
                )
            }
        }),
    ).fallback(move |axum::Json(body): axum::Json<Value>| {
        let counter = s1_counter.clone();
        let started = pending_decision.clone();
        let release = decision_gate.clone();
        async move {
            let choice = if body.to_string().contains("Check calendar deadlines.") {
                if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                    started.notify_one();
                    release.notified().await;
                }
                "update"
            } else {
                "idle"
            };
            axum::Json(json!({
                "choices": [{
                    "message": {
                        "content": serde_json::to_string(&json!({
                            "answers": {
                                "next": {
                                    "type": "choice",
                                    "choice": choice,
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
    let (alice, bob) = register_two_users(&client, &gateway.base).await;

    // personaSelfCheck: configure System One for Alice, save an active persona agent, verify periodic sweep creates one deduplicated supervised thread.
    let s1_url = format!("http://{s1_addr}");
    assert_eq!(
        client
            .patch(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(&alice)
            .json(&json!({
                "api_keys": {
                    "SYSTEM_ONE_BASE_URL": s1_url,
                    "OPENAI_BASE_URL": format!("http://{s1_addr}/model/v1"),
                    "OPENAI_API_KEY": "fixture-key",
                    "OPENAI_MODEL": "owner-model",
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
    for (id, name, persona) in [
        ("other-agent", "Other", "Review the unrelated source."),
        ("james", "James", "Check calendar deadlines."),
    ] {
        let profile = json!({
            "name": name, "persona": persona, "avatar": "Nova",
            "providerId": "jait", "model": "owner-model",
            "requiresApproval": false, "paused": false, "repositoryIds": [],
            "usesAllSkills": true, "skillIds": [], "allowedTools": [],
            "schedule": { "kind": "adaptive", "rules": "" },
            "notificationChannels": [], "notificationEvents": []
        });
        client
            .put(format!("{}/api/persona-agents/{id}", gateway.base))
            .bearer_auth(&alice)
            .json(&profile)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    drop(db);

    tokio::time::timeout(Duration::from_secs(8), decision_started.notified())
        .await
        .expect("the first James decision should be in flight");
    // A scheduled decision owns the same reservation as the manual route.
    for (token, status) in [(&bob, 404), (&alice, 200)] {
        let response = client
            .post(format!(
                "{}/api/persona-agents/james/self-check",
                gateway.base
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status);
        if status == 200 {
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"status":"in_progress"})
            );
        }
    }
    assert_eq!(s1_calls.load(Ordering::SeqCst), 1);
    let start_direct = |agent: &'static str, text: &'static str| {
        let client = client.clone();
        let base = gateway.base.clone();
        let alice = alice.clone();
        async move {
            let session: Value = client
                .post(format!("{base}/api/sessions"))
                .bearer_auth(&alice)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            client
                .post(format!("{base}/api/chat"))
                .bearer_auth(&alice)
                .json(&json!({"sessionId":session["id"],"content":text,"personaAgentId":agent}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
        }
    };
    let (james_chat, other_chat) = tokio::join!(
        start_direct("james", JAMES_TURN),
        start_direct("other-agent", OTHER_TURN),
    );
    tokio::time::timeout(Duration::from_secs(8), async {
        tokio::join!(james_started.notified(), other_started.notified());
    })
    .await
    .expect("both direct turn requests should reach their provider");
    release_decision.notify_one();
    // Let the pending decision return and several later sweeps discover the held chat.
    tokio::time::sleep(Duration::from_millis(330)).await;
    assert_eq!(s1_calls.load(Ordering::SeqCst), 1);
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM agent_threads WHERE user_id=?1 AND persona_agent_id='james'",
                [&user_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            count, 0,
            "an already reviewed profile must still defer while its chat runs"
        );
    }
    release_james.notify_one();
    assert!(
        james_chat
            .text()
            .await
            .unwrap()
            .contains("Calendar checked.")
    );
    // Keep the other persona's turn open through James's supervised self-check.

    let running_thread = tokio::time::timeout(Duration::from_secs(10), async {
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
                assert_ne!(found["status"], "error", "self-check failed: {found}");
                if found["status"] == "running" {
                    break found;
                }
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
    let thread_id = running_thread["id"].as_str().unwrap();
    let session_id = running_thread["sessionId"].as_str().unwrap();
    let thread_url = format!("{}/api/threads/{thread_id}", gateway.base);
    assert_eq!(
        client
            .get(&thread_url)
            .bearer_auth(&bob)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(running_thread.get("runtimeMode").is_none());
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let (mode, scope): (String, String) = db
            .query_row(
                "SELECT t.runtime_mode, ss.value FROM agent_threads t
             JOIN sessions s ON s.id=t.session_id AND s.user_id=t.user_id
             JOIN session_state ss ON ss.session_id=t.id AND ss.key='thread.personaSelfCheck'
             WHERE t.id=?1 AND t.user_id=?2 AND t.persona_agent_id='james' AND s.id=?3",
                rusqlite::params![thread_id, user_id, session_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(mode, "supervised");
        // The profile is unassigned, so the turn has evidence and no host tool scope.
        assert_eq!(scope, "[]");
    }

    release.notify_one();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let thread: Value = client
                .get(&thread_url)
                .bearer_auth(&alice)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_ne!(thread["status"], "error", "self-check failed: {thread}");
            if thread["status"] == "completed" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("self-check should finish its supervised model turn");
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let output: String = db.query_row(
        "SELECT content FROM messages WHERE session_id=?1 AND role='assistant' ORDER BY created_at DESC LIMIT 1",
        [session_id],
        |row| row.get(0),
    ).unwrap();
    assert_eq!(output, "Calendar checked.");
    drop(db);
    assert!(s1_calls.load(Ordering::SeqCst) >= 2);
    release_other.notify_one();
    assert!(
        other_chat
            .text()
            .await
            .unwrap()
            .contains("Calendar checked.")
    );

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

    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["model"], "owner-model");
    assert!(calls[0]["tools"].as_array().is_none_or(Vec::is_empty));
    assert!(
        calls[0]["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| {
                message["role"] == "user"
                    && message["content"].as_str().is_some_and(|text| {
                        text.contains("Check calendar deadlines.")
                            && text.contains("This periodic check grants no permissions.")
                    })
            })
    );
    s1_handle.abort();
}

#[tokio::test]
async fn profile_tool_requires_individual_consent_and_excludes_private_setup() {
    let gateway = Gateway::start(&[]);
    let base = &gateway.base;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, other) = register_two_users(&client, base).await;
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let tool = |input: Value| {
        client
            .post(format!("{base}/api/tools/execute"))
            .bearer_auth(&owner)
            .json(&json!({"tool":"browser.profiles","sessionId":id,"input":input}))
    };
    let list = || async {
        tool(json!({"action":"list"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let initial = list().await;
    assert_eq!(
        initial["data"],
        json!({"profiles":[],"teams":null,"agents":null,
            "pageLinks":[{"pageId":"settings","title":"Settings","href":"/settings"}]}),
        "{initial}"
    );
    for input in [
        json!({"action":"open","id":uuid::Uuid::new_v4().to_string()}),
        json!({"action":"list","owner":"other"}),
        json!({"action":"create","name":""}),
    ] {
        let invalid = tool(input)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(invalid["ok"], false, "{invalid}");
    }
    client
        .post(format!("{base}/api/consent/pending/{id}/approve-all"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    for decision in ["reject", "approve"] {
        let create = tool(json!({"action":"create","name":"Office"}));
        let running =
            tokio::spawn(
                async move { create.send().await.unwrap().json::<Value>().await.unwrap() },
            );
        let request = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let pending: Value = client
                    .get(format!("{base}/api/consent/pending"))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(request) = pending["requests"].as_array().and_then(|r| r.first()) {
                    break request.clone();
                }
                assert!(
                    !running.is_finished(),
                    "profile action ran without approval"
                );
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(request["toolName"], "browser.profiles");
        assert_eq!(request["preview"]["name"], "Office");
        assert_ne!(request["canApproveForever"], true);
        assert_eq!(list().await, initial);
        let consent_id = request["id"].as_str().unwrap();
        client
            .post(format!("{base}/api/consent/{consent_id}/{decision}"))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let result = running.await.unwrap();
        assert_eq!(result["ok"], decision == "approve", "{result}");
    }
    let saved = list().await;
    assert_eq!(saved["data"]["profiles"][0]["name"], "Office");
    assert!(saved["data"].get("setup").is_none());
    for (token, expected) in [(&owner, 1), (&other, 0)] {
        let state: Value = client
            .get(format!("{base}/api/browser-profiles"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(state["profiles"].as_array().unwrap().len(), expected);
    }
}
