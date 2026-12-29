//! Composed gateway black-box coverage for Batch 2 routes:
//! - `POST /api/network/ssh/test`
//! - `POST /api/network/deploy`
//! - `POST /api/plans/:id/runs` (multi-task DAG, resource claims, verification gates)
//! - `POST /api/plan-runs/:runId/resume` (multi-task inspection & resume)

use serde_json::{Value, json};
use std::{
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn reserve_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn scratch_dir(prefix: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

struct Gateway {
    child: Child,
    base: String,
    directory: PathBuf,
    state_dir: PathBuf,
}

impl Gateway {
    async fn spawn(prefix: &str, extra_env: &[(&str, String)]) -> Self {
        let directory = scratch_dir(prefix);
        let state_dir = directory.join(".jait");
        std::fs::create_dir_all(&state_dir).unwrap();
        let db_path = state_dir.join("gateway.sqlite");
        let port = reserve_port();
        let base = format!("http://127.0.0.1:{port}");

        let base_path = std::env::var_os("PATH").unwrap_or_default();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("HOME", &directory)
            .env("PATH", base_path)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "coverage-100-batch2-secret-012345678")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut gateway = Self {
            child: cmd.spawn().expect("spawn jait-gateway"),
            base,
            directory,
            state_dir,
        };

        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Some(status) = gateway.child.try_wait().unwrap() {
                panic!("jait-gateway exited early with {status}");
            }
            if client
                .get(format!("{}/health", gateway.base))
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
            {
                return gateway;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        panic!("jait-gateway did not become healthy");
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
        .json(&json!({
            "username": "owner",
            "password": "owner-password-1234",
            "displayName": "Owner"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"]
        .as_str()
        .expect("owner access token")
        .to_owned();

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
    let invite_code = invite["invitation"].as_str().expect("invitation code");

    let other: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "other",
            "password": "other-password-1234",
            "displayName": "Other",
            "invitation": invite_code
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"]
        .as_str()
        .expect("other access token")
        .to_owned();
    (owner_token, other_token)
}

#[tokio::test]
async fn network_ssh_test_and_deploy_enforce_scope_and_work_through_the_binary() {
    let fixture = scratch_dir("batch2-ssh-fixture");
    let script = include_str!("fixtures/offline-commands/fake-ssh");
    let fake_ssh = if let Some(path) = std::env::var_os("JAIT_TEST_FAKE_SSH") {
        let path = PathBuf::from(path);
        assert_eq!(
            path,
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/offline-commands/fake-ssh")
        );
        assert_eq!(std::fs::read(&path).unwrap(), script.as_bytes());
        path
    } else {
        let fake_ssh = fixture.join("fake-ssh");
        write_executable(&fake_ssh, script);
        fake_ssh
    };
    let gateway = Gateway::spawn(
        "batch2-network",
        &[("JAIT_SSH_BIN", fake_ssh.to_string_lossy().into_owned())],
    )
    .await;
    let client = reqwest::Client::new();
    let (owner, other) = register_two_users(&client, &gateway.base).await;

    // Spin up a loopback mock SSH banner server
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let ssh_port = listener.local_addr().unwrap().port();
    let closed_port = reserve_port();
    let banner_task = tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let _ = sock.write_all(b"SSH-2.0-OpenSSH_9.6p1 JaitTest\r\n").await;
            let _ = sock.shutdown().await;
        }
    });

    // Unauthenticated -> 401
    assert_eq!(
        client
            .post(format!("{}/api/network/ssh/test", gateway.base))
            .json(&json!({ "ip": "127.0.0.1", "port": ssh_port }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(format!("{}/api/network/deploy", gateway.base))
            .json(&json!({ "ip": "127.0.0.1", "username": "root" }))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Without an authorized scope -> 403 fail closed (SSRF/network probe protection)
    assert_eq!(
        client
            .post(format!("{}/api/network/ssh/test", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({ "ip": "127.0.0.1", "port": ssh_port }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{}/api/network/deploy", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({ "ip": "127.0.0.1", "username": "root", "port": ssh_port }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Create explicit owner-owned AssessmentScope authorizing 127.0.0.1 on ssh_port & closed_port
    let expires_at = (chrono::Utc::now() + chrono::Duration::minutes(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let scope_res = client
        .post(format!("{}/api/security/scopes", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "authorized": true,
            "targets": ["127.0.0.1"],
            "exclusions": [],
            "ports": [ssh_port, closed_port],
            "expiresAt": expires_at,
            "reason": "Authorized loopback SSH verification"
        }))
        .send()
        .await
        .unwrap();
    let scope_status = scope_res.status();
    let scope_body: Value = scope_res.json().await.unwrap();
    assert!(
        scope_status == 200 || scope_status == 201,
        "{scope_status}: {scope_body}"
    );

    // Other user does NOT inherit owner's scope -> 403
    assert_eq!(
        client
            .post(format!("{}/api/network/ssh/test", gateway.base))
            .bearer_auth(&other)
            .json(&json!({ "ip": "127.0.0.1", "port": ssh_port }))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );

    // Owner tests open mock SSH port -> reachable: true + SSH banner
    let ssh_ok: Value = client
        .post(format!("{}/api/network/ssh/test", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "ip": "127.0.0.1", "port": ssh_port }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ssh_ok["ip"], "127.0.0.1");
    assert_eq!(ssh_ok["reachable"], true);
    assert_eq!(ssh_ok["authMethods"], json!(["password", "publickey"]));
    assert_eq!(ssh_ok["platform"], "SSH-2.0-OpenSSH_9.6p1 JaitTest");

    // Owner tests closed scoped port -> reachable: false
    let ssh_closed: Value = client
        .post(format!("{}/api/network/ssh/test", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "ip": "127.0.0.1", "port": closed_port }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ssh_closed["reachable"], false);
    assert_eq!(ssh_closed["authMethods"], json!([]));

    // Owner guided deploy via fake-ssh -> 200 ok: true
    let deploy_ok: Value = client
        .post(format!("{}/api/network/deploy", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "ip": "127.0.0.1",
            "username": "jaituser",
            "port": ssh_port
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(deploy_ok["ok"], true, "{deploy_ok}");
    assert_eq!(deploy_ok["url"], "http://127.0.0.1:8000");

    // Interactive deploy into an owned terminal
    let term: Value = client
        .post(format!("{}/api/terminals", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "cwd": gateway.directory }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let term_id = term["id"]
        .as_str()
        .or_else(|| term["terminal"]["id"].as_str())
        .unwrap()
        .to_owned();

    let term_deploy: Value = client
        .post(format!("{}/api/network/deploy", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "ip": "127.0.0.1",
            "username": "jaituser",
            "terminalId": term_id
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(term_deploy["ok"], true);
    assert_eq!(term_deploy["terminalId"], term_id);

    // Unknown terminal -> 404
    assert_eq!(
        client
            .post(format!("{}/api/network/deploy", gateway.base))
            .bearer_auth(&owner)
            .json(&json!({
                "ip": "127.0.0.1",
                "username": "jaituser",
                "terminalId": "nonexistent-term"
            }))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    banner_task.abort();
    let _ = std::fs::remove_dir_all(&fixture);
}

#[tokio::test]
async fn plan_runs_dag_claims_verification_and_resume_through_the_binary() {
    let gateway = Gateway::spawn("batch2-plan-runs", &[]).await;
    let client = reqwest::Client::new();
    let (owner, other) = register_two_users(&client, &gateway.base).await;

    // Spin up a mock OpenAI SSE server that records execution order and replies with valid ModelReport JSON
    let order = Arc::new(Mutex::new(Vec::<String>::new()));
    let order_for_srv = order.clone();
    let llm_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let llm_port = llm_listener.local_addr().unwrap().port();
    let llm_task = tokio::spawn(async move {
        while let Ok((mut sock, _)) = llm_listener.accept().await {
            let order_ref = order_for_srv.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let mut content_len = 0usize;
                let mut header_end = None;
                loop {
                    let Ok(n) = sock.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&buf[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + content_len
                    {
                        break;
                    }
                }
                let body_bytes = header_end
                    .map(|end| &buf[end..buf.len().min(end + content_len)])
                    .unwrap_or(&[]);
                let req_json: Value = serde_json::from_slice(body_bytes).unwrap_or(Value::Null);
                let user_msg = req_json["messages"]
                    .as_array()
                    .and_then(|msgs| msgs.iter().find(|m| m["role"] == "user"))
                    .and_then(|m| m["content"].as_str())
                    .unwrap_or("{}");
                let prompt: Value = serde_json::from_str(user_msg).unwrap_or(Value::Null);
                let task_id = prompt["taskId"].as_str().unwrap_or("unknown").to_owned();
                let attempt_id = prompt["attemptId"].as_str().unwrap_or("unknown").to_owned();
                order_ref.lock().unwrap().push(task_id.clone());

                let report_str = json!({
                    "taskId": task_id,
                    "attemptId": attempt_id,
                    "status": "completed",
                    "summary": format!("Completed {task_id}"),
                    "changedFiles": [],
                    "artifacts": []
                })
                .to_string();
                let chunk1 = json!({
                    "choices": [{
                        "delta": { "content": report_str },
                        "finish_reason": null
                    }]
                });
                let chunk2 = json!({
                    "choices": [{
                        "delta": {},
                        "finish_reason": "stop"
                    }]
                });
                let sse = format!("data: {chunk1}\n\ndata: {chunk2}\n\ndata: [DONE]\n\n");
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    sse.len(),
                    sse
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    // Configure owner Jait LLM settings to point at our loopback OpenAI-compatible mock
    let settings_res = client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "chat_provider": "jait",
            "jait_backend": "openai",
            "selected_model": "gpt-4o-mini",
            "api_keys": {
                "OPENAI_API_KEY": "sk-test-local-plan",
                "OPENAI_BASE_URL": format!("http://127.0.0.1:{llm_port}/v1")
            }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(settings_res.status(), 200);

    // Register a local git repo so repo_id / worktree / verification cwd works
    let repo_dir = gateway.directory.join("plan-repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    Command::new("git")
        .current_dir(&repo_dir)
        .args(["init", "-q"])
        .status()
        .unwrap();
    // Seed a committed artifact so artifact verification gates have a file
    // to find in both the repo root and any linked worktree.
    std::fs::write(repo_dir.join("out.txt"), "seed\n").unwrap();
    Command::new("git")
        .current_dir(&repo_dir)
        .args(["add", "out.txt"])
        .status()
        .unwrap();
    Command::new("git")
        .current_dir(&repo_dir)
        .args([
            "-c",
            "user.name=Plan Test",
            "-c",
            "user.email=plan-test@example.com",
            "commit",
            "-qm",
            "seed out.txt",
        ])
        .status()
        .unwrap();
    let repo: Value = client
        .post(format!("{}/api/repos", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "name": "plan-repo", "localPath": repo_dir }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo_id = repo["repo"]["id"].as_str().unwrap().to_owned();

    // 1. Report the cycle without the task that leads into it.
    let gate = json!([{ "id": "exists", "label": "Artifact exists", "check": { "kind": "artifact", "path": "out.txt" } }]);
    let cyclic: Value = client
        .post(format!("{}/api/repos/{repo_id}/plans", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "title": "Cyclic Plan",
            "tasks": [
                { "id": "lead", "title": "Lead-in", "status": "approved", "dependsOn": ["b"], "verification": gate },
                { "id": "a", "title": "Task A", "status": "approved", "dependsOn": ["b"], "verification": gate },
                { "id": "b", "title": "Task B", "status": "approved", "dependsOn": ["a"], "verification": gate }
            ]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let cyclic_plan_id = cyclic["plan"]["id"].as_str().unwrap();
    let cyclic_run = client
        .post(format!("{}/api/plans/{cyclic_plan_id}/runs", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(cyclic_run.status(), 400);
    assert_eq!(
        cyclic_run.json::<Value>().await.unwrap(),
        json!({
            "error": "dependency cycle: b -> a -> b",
            "issues": [{ "code": "cycle", "taskId": "b", "message": "dependency cycle: b -> a -> b" }]
        })
    );

    // 2. Multi-task DAG plan with resource claims & a real verification command gate
    let dag_plan: Value = client
        .post(format!("{}/api/repos/{repo_id}/plans", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "title": "DAG Plan",
            "tasks": [
                {
                    "id": "step-2",
                    "title": "Second step",
                    "status": "approved",
                    "dependsOn": ["step-1"],
                    "resources": { "reads": ["out.txt"], "writes": ["final.txt"] },
                    "verification": gate
                },
                {
                    "id": "step-1",
                    "title": "First step",
                    "status": "approved",
                    "resources": { "writes": ["out.txt"] },
                    "verification": [{ "label": "smoke-check", "command": "echo verified-ok" }]
                },
                { "id": "z-first", "title": "First high-priority task", "status": "approved", "priority": 5, "verification": gate },
                { "id": "a-second", "title": "Second high-priority task", "status": "approved", "priority": 5, "verification": gate }
            ]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let dag_plan_id = dag_plan["plan"]["id"].as_str().unwrap().to_owned();

    let started = client
        .post(format!("{}/api/plans/{dag_plan_id}/runs", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "maxWorkers": 1 }))
        .send()
        .await
        .unwrap();
    let start_status = started.status();
    let start_body: Value = started.json().await.unwrap();
    assert_eq!(start_status, 201, "{start_body}");
    let run_id = start_body["run"]["id"].as_str().unwrap().to_owned();
    assert!(
        start_body["run"]["integrationBranch"].is_string(),
        "resource claims produce an integration branch: {start_body}"
    );
    let task_ids: Vec<_> = start_body["run"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["taskId"].as_str().unwrap())
        .collect();
    assert_eq!(task_ids, ["step-1", "step-2", "z-first", "a-second"]);

    // Wait for the run, approving the workflow verification command when it appears.
    let mut approved_gate = false;
    let finished = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let view: Value = client
                .get(format!("{}/api/plan-runs/{run_id}", gateway.base))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if view["run"]["status"] != "running" {
                break view;
            }
            let approvals = view["run"]["pendingApprovals"].as_array().unwrap();
            if let Some(approval) = approvals.first() {
                assert!(!approved_gate, "unexpected second approval: {approval}");
                assert_eq!(approvals.len(), 1);
                assert_eq!(approval["toolName"], "terminal.run", "{approval}");
                let id = approval["id"].as_str().unwrap();
                client
                    .post(format!("{}/api/consent/{id}/approve", gateway.base))
                    .bearer_auth(&owner)
                    .json(&json!({}))
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap();
                approved_gate = true;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("DAG plan run did not finish");

    assert!(
        approved_gate,
        "verification command must require workflow consent"
    );
    assert_eq!(finished["run"]["status"], "passed", "{finished}");
    assert_eq!(
        *order.lock().unwrap(),
        ["z-first", "a-second", "step-1", "step-2"]
    );
    let step1 = finished["run"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["taskId"] == "step-1")
        .expect("step-1 in finished run");
    // The run view prepends a synthetic scope gate, so find the command
    // gate outcome by label; its output carries the verified stdout.
    let smoke = step1["verification"]
        .as_array()
        .unwrap()
        .iter()
        .find(|gate| gate["label"] == "smoke-check")
        .expect("smoke-check outcome");
    assert_eq!(smoke["passed"], true, "{step1}");
    assert_eq!(smoke["output"], "verified-ok", "{step1}");

    // 3. Multi-task resume (POST /api/plan-runs/:runId/resume) after interruption
    let resume_plan: Value = client
        .post(format!("{}/api/repos/{repo_id}/plans", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "title": "Resume Plan",
            "tasks": [
                { "id": "r1", "title": "Resume 1", "status": "approved", "verification": gate },
                { "id": "r2", "title": "Resume 2", "status": "approved", "dependsOn": ["r1"], "verification": gate }
            ]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let resume_plan_id = resume_plan["plan"]["id"].as_str().unwrap().to_owned();

    // Halt owner so we can create a paused/interrupted run deterministically
    let resume_run_id = {
        let created: Value = client
            .post(format!("{}/api/plans/{resume_plan_id}/runs", gateway.base))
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
        let rid = created["run"]["id"].as_str().unwrap().to_owned();
        // Wait for it to pass first, then simulate an interrupted state on r2 in SQLite
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let v: Value = client
                    .get(format!("{}/api/plan-runs/{rid}", gateway.base))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if v["run"]["status"] != "running" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await;
        let conn = rusqlite::Connection::open(gateway.state_dir.join("gateway.sqlite")).unwrap();
        conn.execute(
            "UPDATE orchestration_runs SET status = 'interrupted', paused = 1, finished_at = NULL WHERE id = ?1",
            [&rid],
        )
        .unwrap();
        conn.execute(
            "UPDATE orchestration_task_runs SET state = 'interrupted', finished_at = NULL WHERE run_id = ?1 AND task_id = 'r2'",
            [&rid],
        )
        .unwrap();
        rid
    };

    // Non-owner -> 404
    assert_eq!(
        client
            .post(format!(
                "{}/api/plan-runs/{resume_run_id}/resume",
                gateway.base
            ))
            .bearer_auth(&other)
            .json(&json!({ "decisions": [] }))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // Without decision for interrupted task r2 -> 409
    assert_eq!(
        client
            .post(format!(
                "{}/api/plan-runs/{resume_run_id}/resume",
                gateway.base
            ))
            .bearer_auth(&owner)
            .json(&json!({ "decisions": [] }))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );

    // With retry decision -> 200 and completes
    let resumed = client
        .post(format!(
            "{}/api/plan-runs/{resume_run_id}/resume",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({
            "decisions": [{
                "taskId": "r2",
                "decision": "retry",
                "note": "inspected workspace and safe to retry"
            }]
        }))
        .send()
        .await
        .unwrap();
    let resumed_status = resumed.status();
    let resumed_body: Value = resumed.json().await.unwrap();
    assert_eq!(resumed_status, 200, "{resumed_body}");
    assert_eq!(resumed_body["run"]["paused"], false);

    let after_resume = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let v: Value = client
                .get(format!("{}/api/plan-runs/{resume_run_id}", gateway.base))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if v["run"]["status"] != "running" {
                break v;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("resumed run did not finish");
    assert_eq!(after_resume["run"]["status"], "passed", "{after_resume}");

    llm_task.abort();
}
