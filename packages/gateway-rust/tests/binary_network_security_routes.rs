//! Network, security-assessment, code-graph and repo-scoped routes through the production binary.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-net-store-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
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
#[tokio::test]
async fn network_security_codegraph_through_the_binary() {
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
            let mut body = json!({"username":name, "password":"owner-pass-123"});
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
            let mut request = client.request(method, target).bearer_auth(token);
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

    let stored_run = {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        let user_id = |name| {
            db.query_row("SELECT id FROM users WHERE username = ?1", [name], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
        };
        let seed_run = |id, username, started_at| {
            let operator = user_id(username);
            let run = json!({
                "id": id, "operatorId": operator, "scopeId": "stored-scope",
                "startedAt": started_at, "completedAt": started_at, "status": "completed",
                "scope": {"targets": ["192.0.2.10"]}, "input": {"profile": "fixture"},
                "profileRevision": "fixture-revision", "engine": "fixture", "engineVersion": "1",
                "evidence": [{"target": "192.0.2.10", "summary": "Synthetic record"}],
                "findings": [{"target": "192.0.2.11", "decisionBy": operator}],
                "coverageGaps": ["Synthetic gap for 192.0.2.10"]
            });
            db.execute(
                "INSERT INTO security_check_runs (id, operator_id, scope_id, started_at, data)
                 VALUES (?1, ?2, 'stored-scope', ?3, ?4)",
                rusqlite::params![id, operator, started_at, run.to_string()],
            )
            .unwrap();
            run
        };
        seed_run("older-run", "owner", "2026-01-01T00:00:00.000Z");
        seed_run("other-run", "other", "2026-01-03T00:00:00.000Z");
        seed_run("stored-run", "owner", "2026-01-02T00:00:00.000Z")
    };
    let (status, body) = call(
        M::GET,
        "/api/security/checks/stored-run".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, stored_run);
    let (status, history) = call(
        M::GET,
        "/api/security/workbench".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(history["runs"].as_array().unwrap().len(), 2);
    assert_eq!(history["runs"][0], stored_run);
    assert_eq!(history["runs"][1]["id"], "older-run");
    let report_path = "/api/security/checks/stored-run/report";
    let (status, report) = call(M::GET, report_path.into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["format"], "jait-security-report-v1");
    assert_eq!(report["redacted"], true);
    assert_eq!(report["run"]["evidence"][0]["target"], "asset-1");
    assert_eq!(report["findings"][0]["target"], "asset-2");
    assert_eq!(report["findings"][0]["decisionBy"], "operator");
    assert_eq!(
        report["run"]["coverageGaps"][0],
        "Synthetic gap for [address]"
    );
    for path in [report_path, "/api/security/checks/stored-run"] {
        let (status, body) = call(M::GET, path.into(), other.clone(), None).await;
        assert_eq!((status, body), (404, json!({"error": "Check not found"})));
        assert_eq!(client.get(url(path)).send().await.unwrap().status(), 401);
    }
    let (status, history) = call(
        M::GET,
        "/api/security/workbench".into(),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(history["runs"].as_array().unwrap().len(), 1);
    assert_eq!(history["runs"][0]["id"], "other-run");
    let (other_delete, _) = call(
        M::DELETE,
        "/api/security/checks/stored-run".into(),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(other_delete, 400);
    let (status, _) = call(
        M::DELETE,
        "/api/security/checks/stored-run".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        call(M::GET, report_path.into(), owner.clone(), None)
            .await
            .0,
        404
    );

    let o = owner.clone();
    let x = other.clone();

    // Everything here requires a login.
    for (m, p, b) in [
        (M::GET, "/api/network/interfaces", None),
        (M::GET, "/api/network/scan/latest", None),
        (M::GET, "/api/network/nodes", None),
        (M::GET, "/api/network/devices", None),
        (M::GET, "/api/network/topology", None),
        (M::POST, "/api/network/nodes/register", Some(json!({}))),
        (M::POST, "/api/network/ssh/enable", Some(json!({}))),
        (M::GET, "/api/code-graph", None),
        (M::POST, "/api/code-graph/index", Some(json!({}))),
        (M::GET, "/api/security/assessments", None),
        (M::POST, "/api/security/scopes", Some(json!({}))),
        (M::GET, "/api/repos/nope/pull-requests", None),
        (M::GET, "/api/repos/nope/todos", None),
        (M::PATCH, "/api/repo-proposals/nope", Some(json!({}))),
    ] {
        let (st, _) = call(m.clone(), p.into(), String::new(), b).await;
        assert_eq!(st, 401, "{m} {p}");
    }

    // Network owner paths.
    let (st, b) = call(M::GET, "/api/network/interfaces".into(), o.clone(), None).await;
    assert!(st == 200 && b["interfaces"].is_array(), "{b}");
    let (st, b) = call(M::GET, "/api/network/scan/latest".into(), o.clone(), None).await;
    assert!(st == 200 && b["ok"] == false, "{b}");
    let (st, b) = call(M::GET, "/api/network/nodes".into(), o.clone(), None).await;
    assert!(st == 200 && b["nodes"] == json!([]), "{b}");
    let (st, b) = call(M::GET, "/api/network/devices".into(), o.clone(), None).await;
    assert!(st == 200 && b["devices"] == json!([]), "{b}");
    let (st, b) = call(M::GET, "/api/network/topology".into(), o.clone(), None).await;
    assert!(
        st == 200 && b["hosts"] == json!([]) && b["gateway"].is_null(),
        "{b}"
    );
    let (st, b) = call(
        M::POST,
        "/api/network/nodes/register".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 400 && b["error"] == "id and ip are required", "{b}");
    let (st, b) = call(
        M::POST,
        "/api/network/ssh/enable".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(
        st == 200 && b["command"].is_string() && b["steps"].is_array(),
        "{b}"
    );

    // Security assessments start empty; scopes require explicit authorization.
    let (st, b) = call(M::GET, "/api/security/assessments".into(), o.clone(), None).await;
    assert!(
        st == 200 && b["scopes"] == json!([]) && b["runs"] == json!([]),
        "{b}"
    );
    let (st, b) = call(
        M::GET,
        "/api/security/assessments/nope".into(),
        o.clone(),
        None,
    )
    .await;
    assert!(st == 404 && b["error"] == "Assessment not found", "{b}");
    let (st, b) = call(
        M::POST,
        "/api/security/assessments".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 400 && b["error"] == "scopeId required", "{b}");
    let (st, b) = call(
        M::POST,
        "/api/security/assessments/nope/cancel".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404, "{b}");
    let (st, b) = call(
        M::POST,
        "/api/security/scopes".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(
        st == 400 && b["error"] == "Explicit target authorization is required",
        "{b}"
    );

    // An authorized loopback scope runs real TCP-connect checks against a
    // listener this test owns, stays private to its operator and can be
    // cancelled while it is still probing.
    let open = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let open_port = open.local_addr().unwrap().port();
    // Hold every reservation until all ports are chosen so they are distinct,
    // then release them so each refuses connections.
    let reserved: Vec<_> = (0..15)
        .map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap())
        .collect();
    let closed_ports: Vec<u16> = reserved
        .iter()
        .map(|listener| listener.local_addr().unwrap().port())
        .collect();
    drop(reserved);
    let expires_at = (chrono::Utc::now() + chrono::Duration::minutes(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let scope_body = |ports: Vec<u16>| {
        json!({
            "authorized": true,
            "targets": ["127.0.0.1"],
            "exclusions": [],
            "ports": ports,
            "expiresAt": expires_at,
            "methods": ["tcp"],
        })
    };
    let (st, scope) = call(
        M::POST,
        "/api/security/scopes".into(),
        o.clone(),
        Some(scope_body(vec![open_port, closed_ports[0]])),
    )
    .await;
    assert_eq!(st, 200, "{scope}");
    assert_eq!(scope["targets"], json!(["127.0.0.1"]), "{scope}");
    assert_eq!(scope["profile"], "tcp-connect-v1", "{scope}");
    assert_eq!(scope["nodeId"], "gateway", "{scope}");
    let scope_id = scope["id"].as_str().unwrap().to_owned();

    // Another account can neither use nor see the owner's scope.
    let (st, b) = call(
        M::POST,
        "/api/security/assessments".into(),
        x.clone(),
        Some(json!({"scopeId": scope_id})),
    )
    .await;
    assert!(st == 400 && b["error"] == "Scope not found", "{b}");

    let (st, run) = call(
        M::POST,
        "/api/security/assessments".into(),
        o.clone(),
        Some(json!({"scopeId": scope_id})),
    )
    .await;
    assert_eq!(st, 202, "{run}");
    assert_eq!(run["scopeId"], scope_id.as_str(), "{run}");
    assert_eq!(run["plannedChecks"], 2, "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let run_path = format!("/api/security/assessments/{run_id}");

    let wait_for = |path: String, status: &'static str| {
        let call = &call;
        let o = o.clone();
        async move {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            loop {
                let (st, body) = call(M::GET, path.clone(), o.clone(), None).await;
                assert_eq!(st, 200, "{body}");
                if body["status"] != "running" {
                    assert_eq!(body["status"], status, "{body}");
                    return body;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "assessment did not finish: {body}"
                );
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    };
    let finished = wait_for(run_path.clone(), "completed").await;
    let states: Vec<(u64, String)> = finished["observations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|observation| {
            assert_eq!(observation["target"], "127.0.0.1", "{observation}");
            (
                observation["port"].as_u64().unwrap(),
                observation["state"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        states,
        vec![
            (u64::from(open_port), "open".to_owned()),
            (u64::from(closed_ports[0]), "refused".to_owned()),
        ],
        "{finished}"
    );
    assert!(finished["completedAt"].is_string(), "{finished}");

    for (method, path, body) in [
        (M::GET, run_path.clone(), None),
        (M::POST, format!("{run_path}/cancel"), Some(json!({}))),
    ] {
        let (st, b) = call(method.clone(), path.clone(), x.clone(), body).await;
        assert!(
            st == 404 && b["error"] == "Assessment not found",
            "{method} {path} {b}"
        );
    }
    let (st, b) = call(M::GET, "/api/security/assessments".into(), x.clone(), None).await;
    assert!(
        st == 200 && b["scopes"] == json!([]) && b["runs"] == json!([]),
        "{b}"
    );
    let (st, b) = call(M::GET, "/api/security/assessments".into(), o.clone(), None).await;
    assert_eq!(st, 200, "{b}");
    assert_eq!(b["scopes"][0]["id"], scope_id.as_str(), "{b}");
    assert_eq!(b["runs"][0]["id"], run_id.as_str(), "{b}");
    assert_eq!(b["runs"][0]["status"], "completed", "{b}");

    // The scan entry point uses the same authorized scope and keeps its latest result per owner.
    let scan_path = "/api/network/scan";
    for (token, body, expected) in [
        (&x, json!({"scopeId": scope_id}), "Scope not found"),
        (
            &o,
            json!({"scopeId": scope_id, "subnet": "127.0.0.0/8"}),
            "An existing explicitly authorized scopeId is required; subnet discovery is not authorized by this route",
        ),
    ] {
        let (st, rejected) = call(M::POST, scan_path.into(), token.clone(), Some(body)).await;
        assert_eq!(st, 400, "{rejected}");
        assert_eq!(rejected["error"], expected, "{rejected}");
    }
    let (st, scan) = call(
        M::POST,
        scan_path.into(),
        o.clone(),
        Some(json!({"scopeId": scope_id})),
    )
    .await;
    assert_eq!(st, 202, "{scan}");
    assert_eq!(scan["scopeId"], scope_id, "{scan}");
    let scan_id = scan["id"].as_str().unwrap();
    assert_ne!(scan_id, run_id);
    wait_for(format!("/api/security/assessments/{scan_id}"), "completed").await;
    let latest_path = "/api/network/scan/latest";
    let (st, latest) = call(M::GET, latest_path.into(), o.clone(), None).await;
    assert_eq!(st, 200, "{latest}");
    assert_eq!(latest["assessment"]["id"], scan_id, "{latest}");
    assert_eq!(latest["hosts"][0]["ip"], "127.0.0.1", "{latest}");
    assert_eq!(
        latest["hosts"][0]["openPorts"],
        json!([open_port]),
        "{latest}"
    );
    let (st, other_latest) = call(M::GET, latest_path.into(), x.clone(), None).await;
    assert_eq!(st, 200, "{other_latest}");
    assert_eq!(other_latest["ok"], false, "{other_latest}");

    // A long scope (15 ports at the 200 ms pacing) is cancelled mid-run.
    let (st, scope) = call(
        M::POST,
        "/api/security/scopes".into(),
        o.clone(),
        Some(scope_body(closed_ports.clone())),
    )
    .await;
    assert_eq!(st, 200, "{scope}");
    let (st, run) = call(
        M::POST,
        "/api/security/assessments".into(),
        o.clone(),
        Some(json!({"scopeId": scope["id"]})),
    )
    .await;
    assert_eq!(st, 202, "{run}");
    let run_path = format!("/api/security/assessments/{}", run["id"].as_str().unwrap());
    let (st, b) = call(
        M::POST,
        format!("{run_path}/cancel"),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 200 && b == json!({"ok": true}), "{b}");
    let cancelled = wait_for(run_path, "cancelled").await;
    let observed = cancelled["observations"].as_array().unwrap().len();
    assert!(observed < closed_ports.len(), "{cancelled}");
    drop(open);

    // The composed code-graph service resolves real, owner-scoped projects.
    let project_directory = gateway.directory.join("project");
    std::fs::create_dir(&project_directory).unwrap();
    let root = project_directory.to_str().unwrap();
    let (status, project) = call(
        M::POST,
        "/api/projects".into(),
        o.clone(),
        Some(json!({"title":"Code graph fixture", "rootPath":root})),
    )
    .await;
    assert_eq!(status, 201, "{project}");
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("projectRoot", root)
        .finish();
    for (token, expected) in [(&o, 200), (&x, 404)] {
        let response = client
            .get(url(&format!("/api/code-graph?{query}")))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap();
        assert_eq!(status, expected, "{body}");
        if expected == 200 {
            assert_eq!(body["index"]["status"], "missing", "{body}");
            assert_eq!(body["index"]["projectRoot"], root, "{body}");
        } else {
            assert_eq!(body["error"], "Project not found", "{body}");
        }
    }
    let response = client
        .get(url(&format!("/api/code-graph/snapshot?{query}")))
        .bearer_auth(&o)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 409);
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["code"], "GRAPH_NOT_READY", "{body}");

    // Code graph requires a project root; unknown repos are 404 for repo-scoped routes.
    for (m, p) in [
        (M::GET, "/api/code-graph"),
        (M::GET, "/api/code-graph/snapshot"),
    ] {
        let (st, b) = call(m.clone(), p.into(), o.clone(), None).await;
        assert!(
            st == 400 && b["error"] == "projectRoot is required",
            "{m} {p} {b}"
        );
    }
    for p in ["index", "query", "path", "graphrag/prepare"] {
        let (st, b) = call(
            M::POST,
            format!("/api/code-graph/{p}"),
            o.clone(),
            Some(json!({})),
        )
        .await;
        assert!(
            st == 400 && b["error"] == "projectRoot is required",
            "{p} {b}"
        );
    }
    for (m, p, body) in [
        (M::GET, "/api/repos/nope/pull-requests", None),
        (M::GET, "/api/repos/nope/pull-requests/1", None),
        (M::GET, "/api/repos/nope/todos", None),
        (M::POST, "/api/repos/nope/todos", Some(json!({}))),
        (M::GET, "/api/repos/nope/proposals", None),
        (M::POST, "/api/repos/nope/proposals", Some(json!({}))),
    ] {
        let (st, b) = call(m.clone(), p.into(), o.clone(), body).await;
        assert!(
            st == 404 && b["error"] == "Repository not found",
            "{m} {p} {b}"
        );
    }
    for m in [M::PATCH, M::DELETE] {
        let (st, b) = call(
            m.clone(),
            "/api/repo-proposals/nope".into(),
            o.clone(),
            Some(json!({})),
        )
        .await;
        assert!(st == 404 && b["error"] == "Todo not found", "{m} {b}");
    }
    let _ = x;
}
