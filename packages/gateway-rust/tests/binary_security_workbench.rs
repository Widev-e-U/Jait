//! Security workbench routes through the production binary.
use axum::{Router, http::HeaderMap, http::HeaderValue, routing::get};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};
use tokio::net::TcpListener;

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-security-workbench-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-workbench-secret")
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

async fn start_target_server(hardened: Arc<AtomicBool>) -> u16 {
    let app = Router::new().route(
        "/",
        get({
            let hardened = hardened.clone();
            move || {
                let hardened = hardened.clone();
                async move {
                    let mut headers = HeaderMap::new();
                    if hardened.load(Ordering::SeqCst) {
                        headers.insert(
                            "x-content-type-options",
                            HeaderValue::from_static("nosniff"),
                        );
                        headers.insert("x-frame-options", HeaderValue::from_static("DENY"));
                    }
                    (headers, "ok")
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    port
}

#[tokio::test]
async fn security_workbench_routes_work_natively_through_the_binary() {
    let hardened = Arc::new(AtomicBool::new(false));
    let target_port = start_target_server(hardened.clone()).await;
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);

    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username": name, "password": "owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;

    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let mut request = client.request(method, target);
            if !token.is_empty() {
                request = request.bearer_auth(token);
            }
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    // 1. All 12 workbench routes require authentication.
    for (m, p, b) in [
        (M::GET, "/api/security/workbench", None),
        (M::POST, "/api/security/comparisons", Some(json!({}))),
        (M::GET, "/api/security/engines", None),
        (M::POST, "/api/security/checks", Some(json!({}))),
        (M::GET, "/api/security/checks/missing", None),
        (M::DELETE, "/api/security/checks/missing", None),
        (M::POST, "/api/security/checks/missing/cancel", None),
        (M::GET, "/api/security/checks/missing/report", None),
        (M::GET, "/api/security/findings/missing/plan", None),
        (M::POST, "/api/security/findings/missing/verify", None),
        (
            M::POST,
            "/api/security/findings/missing/decision",
            Some(json!({})),
        ),
        (M::POST, "/api/security/monitors", Some(json!({}))),
    ] {
        let (st, body) = call(m.clone(), p.into(), String::new(), b).await;
        assert_eq!(st, 401, "{m} {p} {body}");
    }

    // 2. Engine status reports nmap, nuclei, trivy without downloading.
    let (st, engines) = call(M::GET, "/api/security/engines".into(), owner.clone(), None).await;
    assert_eq!(st, 200, "{engines}");
    let names: Vec<&str> = engines
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert_eq!(names, vec!["nmap", "nuclei", "trivy"]);

    // 3. Initial workbench history is empty.
    let (st, history) = call(
        M::GET,
        "/api/security/workbench".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{history}");
    assert_eq!(history["runs"].as_array().unwrap().len(), 0);

    // 4. Create an authorized scope for the loopback HTTP target.
    let expires_at = (chrono::Utc::now() + chrono::Duration::minutes(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let (st, scope) = call(
        M::POST,
        "/api/security/scopes".into(),
        owner.clone(),
        Some(json!({
            "authorized": true,
            "targets": ["127.0.0.1"],
            "exclusions": [],
            "ports": [target_port],
            "methods": ["tcp", "http"],
            "expiresAt": expires_at,
        })),
    )
    .await;
    assert_eq!(st, 200, "{scope}");
    let scope_id = scope["id"].as_str().unwrap().to_owned();

    // 5. Start first HTTP check (unhardened target -> detects http.nosniff).
    let (st, started) = call(
        M::POST,
        "/api/security/checks".into(),
        owner.clone(),
        Some(json!({
            "scopeId": scope_id,
            "profile": "http",
            "target": "127.0.0.1",
            "port": target_port,
        })),
    )
    .await;
    assert_eq!(st, 202, "{started}");
    let run1_id = started["id"].as_str().unwrap().to_owned();

    // Wait for run1 to finish.
    let mut run1 = Value::Null;
    for _ in 0..50 {
        let (st, body) = call(
            M::GET,
            format!("/api/security/checks/{run1_id}"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(st, 200, "{body}");
        if body["status"] != "running" {
            run1 = body;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(run1["status"], "completed", "{run1}");
    let nosniff_finding = run1["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["ruleId"] == "http.nosniff")
        .expect("expected http.nosniff finding");
    let finding_id = nosniff_finding["id"].as_str().unwrap().to_owned();

    // Cross-user isolation: other user cannot inspect run1.
    let (st, _) = call(
        M::GET,
        format!("/api/security/checks/{run1_id}"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404);

    // 6. Export redacted report for run1.
    let (st, report) = call(
        M::GET,
        format!("/api/security/checks/{run1_id}/report"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{report}");
    assert!(report.is_object(), "{report}");

    // 7. Fetch remediation plan for finding.
    let (st, plan) = call(
        M::GET,
        format!("/api/security/findings/{finding_id}/plan"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{plan}");
    assert_eq!(plan["findingId"], finding_id);

    // 8. Record disposition decision on finding.
    let (st, decided) = call(
        M::POST,
        format!("/api/security/findings/{finding_id}/decision"),
        owner.clone(),
        Some(json!({"disposition": "accepted-risk"})),
    )
    .await;
    assert_eq!(st, 200, "{decided}");
    assert_eq!(decided["disposition"], "accepted-risk");

    // 9. Harden target and verify finding is now verified-absent.
    hardened.store(true, Ordering::SeqCst);
    let (st, verified) = call(
        M::POST,
        format!("/api/security/findings/{finding_id}/verify"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{verified}");
    assert_eq!(verified["status"], "verified-absent", "{verified}");

    // 10. Run a second check and compare run1 -> run2.
    let (st, started2) = call(
        M::POST,
        "/api/security/checks".into(),
        owner.clone(),
        Some(json!({
            "scopeId": scope_id,
            "profile": "http",
            "target": "127.0.0.1",
            "port": target_port,
        })),
    )
    .await;
    assert_eq!(st, 202, "{started2}");
    let run2_id = started2["id"].as_str().unwrap().to_owned();
    for _ in 0..50 {
        let (st, body) = call(
            M::GET,
            format!("/api/security/checks/{run2_id}"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(st, 200, "{body}");
        if body["status"] != "running" {
            assert_eq!(body["status"], "completed", "{body}");
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (st, comparison) = call(
        M::POST,
        "/api/security/comparisons".into(),
        owner.clone(),
        Some(json!({"beforeRunId": run1_id, "afterRunId": run2_id})),
    )
    .await;
    assert_eq!(st, 200, "{comparison}");
    assert_eq!(comparison["comparable"], true, "{comparison}");
    assert!(
        !comparison["noLongerObservedRules"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{comparison}"
    );

    // 11. Cancel endpoint succeeds on an owned check (no-op after completion).
    let (st, cancelled) = call(
        M::POST,
        format!("/api/security/checks/{run2_id}/cancel"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{cancelled}");
    assert_eq!(cancelled["ok"], true);

    // 12. Delete run2 and verify it is gone.
    let (st, deleted) = call(
        M::DELETE,
        format!("/api/security/checks/{run2_id}"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{deleted}");
    assert_eq!(deleted["ok"], true);
    let (st, _) = call(
        M::GET,
        format!("/api/security/checks/{run2_id}"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404);

    // 13. Schedule a scoped security monitor.
    let (st, monitor) = call(
        M::POST,
        "/api/security/monitors".into(),
        owner.clone(),
        Some(json!({
            "scopeId": scope_id,
            "profile": "http",
            "target": "127.0.0.1",
            "port": target_port,
            "minutes": 15,
        })),
    )
    .await;
    assert_eq!(st, 200, "{monitor}");
    assert_eq!(monitor["scopeId"], scope_id);
    assert!(monitor["jobId"].as_str().is_some(), "{monitor}");
}
