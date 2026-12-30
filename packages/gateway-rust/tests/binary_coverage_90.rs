//! Composed gateway coverage for job, session, plan, and todo routes.
//! - `GET /api/jobs/:id/runs/:runId`
//! - `GET /api/sessions/:sessionId/changes/:changeId`
//! - `POST /api/plans/:id/generate`
//! - `POST /api/repos/:repoId/todos/generate`
//! - `GET /api/plan-runs` and `GET /api/plan-runs/:runId` (with live `pendingApprovals`)
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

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

struct Gateway {
    child: Child,
    base: String,
    directory: PathBuf,
    db_path: PathBuf,
}

impl Gateway {
    async fn spawn(prefix: &str) -> Self {
        Self::spawn_with_env(prefix, &[]).await
    }

    async fn spawn_with_env(prefix: &str, env: &[(&str, &str)]) -> Self {
        let directory = scratch_dir(prefix);
        let state_dir = directory.join(".jait");
        std::fs::create_dir_all(&state_dir).unwrap();
        let db_path = state_dir.join("gateway.sqlite");
        let port = reserve_port();
        let base = format!("http://127.0.0.1:{port}");
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "coverage-90-secret-0123456789abcdef")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .envs(env.iter().copied())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn jait-gateway");
        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("jait-gateway exited early with {status}");
            }
            if client
                .get(format!("{base}/health"))
                .send()
                .await
                .is_ok_and(|res| res.status().is_success())
            {
                return Self {
                    child,
                    base,
                    directory,
                    db_path,
                };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("jait-gateway failed to become healthy within 15s");
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn register_pair(http: &reqwest::Client, base: &str) -> (String, String, String) {
    let owner: Value = http
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username": "cov-owner", "password": "StrongPassword123!"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap().to_owned();
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();

    let inv: Value = http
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
    let other: Value = http
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": "cov-other",
            "password": "StrongPassword123!",
            "invitation": inv["invitation"]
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
    (owner_token, owner_id, other_token)
}

#[tokio::test(flavor = "multi_thread")]
async fn job_single_run_and_session_change_routes_work_through_the_binary() {
    let gw = Gateway::spawn("cov90-job-change").await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner_token, _owner_id, other_token) = register_pair(&http, &gw.base).await;

    // 1. GET /api/jobs/:id/runs/:runId
    let created_job: Value = http
        .post(format!("{}/api/jobs", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "name": "single-run-check",
            "cron_expression": "0 0 * * *",
            "job_type": "system_job",
            "tool_name": "gateway.status",
            "enabled": false
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let job_id = created_job["id"].as_str().unwrap().to_owned();

    let triggered: Value = http
        .post(format!("{}/api/jobs/{job_id}/trigger", gw.base))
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
    let run_id = triggered["id"].as_str().unwrap().to_owned();

    let unauth = http
        .get(format!("{}/api/jobs/{job_id}/runs/{run_id}", gw.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    let foreign = http
        .get(format!("{}/api/jobs/{job_id}/runs/{run_id}", gw.base))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
    assert_eq!(
        foreign.json::<Value>().await.unwrap(),
        json!({"detail": "Job run not found"})
    );
    let missing_job = http
        .get(format!("{}/api/jobs/nonexistent/runs/{run_id}", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing_job.status(), 404);
    assert_eq!(
        missing_job.json::<Value>().await.unwrap(),
        json!({"detail": "Job run not found"})
    );

    let run_response = http
        .get(format!("{}/api/jobs/{job_id}/runs/{run_id}", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(run_response.status(), 200);
    assert_eq!(run_response.headers()["cache-control"], "private, no-store");
    let single_run: Value = run_response.json().await.unwrap();
    assert_eq!(single_run["id"], run_id);
    assert_eq!(single_run["job_id"], job_id);

    let missing_run = http
        .get(format!("{}/api/jobs/{job_id}/runs/nonexistent", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing_run.status(), 404);
    assert_eq!(
        missing_run.json::<Value>().await.unwrap(),
        json!({"detail": "Job run not found"})
    );

    // 2. GET /api/sessions/:sessionId/changes/:changeId
    let session: Value = http
        .post(format!("{}/api/sessions", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"name": "Recorded Changes"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap().to_owned();

    {
        let db = rusqlite::Connection::open(&gw.db_path).unwrap();
        db.busy_timeout(Duration::from_secs(2)).unwrap();
        db.execute(
            "INSERT INTO audit_log (id, timestamp, session_id, action_id, action_type, tool_name, side_effects, status)
             VALUES (?1, '2026-12-06T12:00:00.000Z', ?2, 'act-valid', 'tool.result', 'settings.update', ?3, 'completed')",
            rusqlite::params![
                "chg-valid",
                &session_id,
                json!({"kind": "jait-change", "fields": ["selectedModel", "api_keys"]}).to_string()
            ],
        )
        .unwrap();
        db.execute(
            "INSERT INTO audit_log (id, timestamp, session_id, action_id, action_type, tool_name, side_effects, status)
             VALUES (?1, '2026-12-06T12:00:01.000Z', ?2, 'act-bad', 'tool.result', 'settings.update', ?3, 'completed')",
            rusqlite::params![
                "chg-bad-field",
                &session_id,
                json!({"kind": "jait-change", "fields": ["INVALID-FIELD"]}).to_string()
            ],
        )
        .unwrap();
    }

    assert_eq!(
        http.get(format!(
            "{}/api/sessions/{session_id}/changes/chg-valid",
            gw.base
        ))
        .send()
        .await
        .unwrap()
        .status(),
        401
    );
    assert_eq!(
        http.get(format!(
            "{}/api/sessions/{session_id}/changes/chg-valid",
            gw.base
        ))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap()
        .status(),
        404
    );
    assert_eq!(
        http.get(format!(
            "{}/api/sessions/{session_id}/changes/chg-bad-field",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .status(),
        404
    );
    let response = http
        .get(format!(
            "{}/api/sessions/{session_id}/changes/chg-valid",
            gw.base
        ))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let change: Value = response.json().await.unwrap();
    assert_eq!(change["change"]["tool"], "settings.update");
    assert_eq!(
        change["change"]["fields"],
        json!(["selectedModel", "api_keys"])
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn plans_and_todos_generate_routes_work_through_the_binary() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_route = calls.clone();
    let mock_llm = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            calls_route.fetch_add(1, Ordering::SeqCst);
            async move {
                let sys = body["messages"][0]["content"].as_str().unwrap_or("");
                let content = if sys.contains("engineering manager") {
                    json!([
                        {"title": "Add coverage test", "description": "Verify generated plan tasks"},
                        {"title": "Refactor helper", "description": "Simplify helper logic"}
                    ])
                    .to_string()
                } else {
                    json!([
                        {"message": "Existing todo item", "priority": "low", "tags": ["dup"], "dueDate": null},
                        {"message": "Write regression test for todo generation", "priority": "high", "tags": ["Tests", "rust"], "dueDate": null}
                    ])
                    .to_string()
                };
                axum::Json(json!({
                    "choices": [{
                        "message": { "role": "assistant", "content": content }
                    }]
                }))
            }
        }),
    );
    let llm_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let llm_base = format!("http://{}/v1", llm_listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(llm_listener, mock_llm).await.unwrap() });

    let gw = Gateway::spawn("cov90-generate").await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, _owner_id, other_token) = register_pair(&http, &gw.base).await;

    // Configure owner's LLM settings.
    http.patch(format!("{}/api/auth/settings", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "api_keys": {
                "OPENAI_BASE_URL": llm_base,
                "OPENAI_API_KEY": "gen-test-key",
                "OPENAI_MODEL": "gen-model"
            }
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    // Seed a local project file so repository_context exercises local reads too.
    std::fs::write(gw.directory.join("README.md"), "# Test Repo\n").unwrap();
    http.post(format!("{}/api/projects", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "title": "Gen Project",
            "rootPath": gw.directory,
            "nodeId": "gateway"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    let repo: Value = http
        .post(format!("{}/api/repos", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({
            "name": "gen-repo",
            "localPath": gw.directory,
            "deviceId": "gateway"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo_id = repo["repo"]["id"].as_str().unwrap().to_owned();

    // Create a plan and generate tasks via POST /api/plans/:id/generate.
    let plan: Value = http
        .post(format!("{}/api/repos/{repo_id}/plans", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"title": "Generated Plan", "tasks": []}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let plan_id = plan["plan"]["id"].as_str().unwrap().to_owned();

    assert_eq!(
        http.post(format!("{}/api/plans/{plan_id}/generate", gw.base))
            .bearer_auth(&other_token)
            .json(&json!({"prompt": "add tests"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    let generated_plan: Value = http
        .post(format!("{}/api/plans/{plan_id}/generate", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"prompt": "add tests"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(generated_plan["generated"], 2);
    assert_eq!(generated_plan["plan"]["tasks"].as_array().unwrap().len(), 2);

    // Seed an existing todo to verify deduplication, then call POST /api/repos/:repoId/todos/generate.
    http.post(format!("{}/api/repos/{repo_id}/todos", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"message": "Existing todo item"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();

    assert_eq!(
        http.post(format!("{}/api/repos/{repo_id}/todos/generate", gw.base))
            .bearer_auth(&other_token)
            .json(&json!({"prompt": "find gaps"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    let generated_todos: Value = http
        .post(format!("{}/api/repos/{repo_id}/todos/generate", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"prompt": "find gaps"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let todos = generated_todos["todos"].as_array().unwrap();
    assert_eq!(todos.len(), 1, "duplicate existing todo must be filtered");
    assert_eq!(
        todos[0]["message"],
        "Write regression test for todo generation"
    );
    assert_eq!(todos[0]["priority"], "high");
    assert!(calls.load(Ordering::SeqCst) >= 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn gateway_acp_generates_plans_and_prompts_the_repository_owner_for_supervised_actions() {
    const AGENT: &str = r#"
import json, os, sys

def send(**message):
    print(json.dumps({"jsonrpc": "2.0", **message}), flush=True)

mode = model = prompt_id = None
for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    params = request.get("params", {})
    if method == "initialize":
        send(id=request["id"], result={"protocolVersion": 1, "agentCapabilities": {}})
    elif method == "session/new":
        assert params["cwd"] == os.getcwd() and os.path.basename(os.getcwd()) == "repository"
        send(id=request["id"], result={"sessionId": "generation", "modes": {}, "configOptions": [
            {"type": "select", "id": "model", "category": "model", "name": "Model",
             "currentValue": "default", "options": [{"value": "fixture-model", "name": "Fixture model"}]}
        ]})
    elif method == "session/set_config_option":
        assert params["configId"] == "model"
        model = params["value"]
        send(id=request["id"], result={})
    elif method == "session/set_mode":
        mode = params["modeId"]
        send(id=request["id"], result={})
    elif method == "session/prompt":
        assert model == "fixture-model"
        prompt = "".join(block.get("text", "") for block in params["prompt"])
        plan = "engineering manager" in prompt
        if plan:
            assert "generate plan tasks" in prompt and mode == "full-access"
            generated = [{"title": "Generated through ACP", "description": "Check the plan"}]
        else:
            assert "reviewing a project" in prompt and "find missing todos" in prompt and mode == "supervised"
            generated = [{"message": "Generated after consent", "priority": "high"}]
        prompt_id = request["id"]
        send(id="permission", method="session/request_permission", params={
            "sessionId": "generation", "toolCall": {"toolCallId": "read", "title": "Read project notes", "kind": "read"},
            "options": [{"optionId": "allow", "kind": "allow_once"}, {"optionId": "deny", "kind": "reject_once"}]
        })
    elif request.get("id") == "permission":
        assert request["result"]["outcome"]["optionId"] == "allow"
        output = json.dumps(generated)
        for chunk in [output[:len(output)//2], output[len(output)//2:]]:
            send(method="session/update", params={"sessionId": "generation", "update": {
                "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": chunk}
            }})
        send(id=prompt_id, result={"stopReason": "end_turn"})
    elif method and "id" in request:
        send(id=request["id"], result={})
"#;
    let providers = json!([{
        "id": "generation-fixture", "command": "/usr/bin/python3", "args": ["-u", "-c", AGENT],
        "modes": ["full-access", "supervised"], "auth": false
    }])
    .to_string();
    let gw = Gateway::spawn_with_env(
        "cov90-acp-generation",
        &[("JAIT_ACP_PROVIDERS", &providers)],
    )
    .await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, _, other) = register_pair(&http, &gw.base).await;
    let cwd = gw.directory.join("repository");
    std::fs::create_dir(&cwd).unwrap();
    let post = |path: &str, body: Value| {
        let req = http
            .post(format!("{}/api/{path}", gw.base))
            .bearer_auth(&owner)
            .json(&body);
        async move {
            req.send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    post(
        "projects",
        json!({"title":"Generation","rootPath":cwd,"nodeId":"gateway"}),
    )
    .await;
    let repo = post(
        "repos",
        json!({"name":"Generation","localPath":cwd,"deviceId":"gateway"}),
    )
    .await;
    let repo_id = repo["repo"]["id"].as_str().unwrap();
    let plan = post(
        &format!("repos/{repo_id}/plans"),
        json!({"title":"Generation","tasks":[]}),
    )
    .await;
    let plan_id = plan["plan"]["id"].as_str().unwrap();
    let body =
        |prompt| json!({"provider":"generation-fixture","model":"fixture-model","prompt":prompt});
    let plan = post(
        &format!("plans/{plan_id}/generate"),
        body("generate plan tasks"),
    )
    .await;
    assert_eq!(plan["plan"]["tasks"][0]["title"], "Generated through ACP");

    let pending = |token: &str| {
        let request = http
            .get(format!("{}/api/consent/pending", gw.base))
            .bearer_auth(token);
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
    let generation = tokio::spawn(post(
        &format!("repos/{repo_id}/todos/generate"),
        body("find missing todos"),
    ));
    let request = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response = pending(&owner).await;
            if let Some(request) = response["requests"].as_array().unwrap().first() {
                break request.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("supervised generation requests individual consent");
    assert_eq!(request["individualApproval"], true);
    assert!(
        pending(&other).await["requests"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let path = format!("consent/{}/approve", request["id"].as_str().unwrap());
    let denied = http
        .post(format!("{}/api/{path}", gw.base))
        .bearer_auth(&other)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
    post(&path, json!({"scope":"once"})).await;
    let todos = generation.await.unwrap();
    assert_eq!(todos["todos"][0]["message"], "Generated after consent");
    assert!(
        pending(&owner).await["requests"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_run_views_include_live_approvals_through_the_binary() {
    let gw = Gateway::spawn("cov90-plan-runs").await;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (owner_token, owner_id, other_token) = register_pair(&http, &gw.base).await;

    // Seed a workflow run and matching owner session `workflow:run-live` so a real consent
    //    request created via POST /api/tools/execute appears in GET /api/plan-runs and GET /api/plan-runs/:runId.
    let run_id = "run-live";
    let worker_session_id = format!("workflow:{run_id}");
    {
        let db = rusqlite::Connection::open(&gw.db_path).unwrap();
        db.busy_timeout(Duration::from_secs(2)).unwrap();
        let definition = json!({
            "order": ["t1"],
            "tasks": [{"id": "t1", "title": "Write file", "dependsOn": [], "claims": {"reads": [], "writes": ["a.txt"]}, "maxAttempts": 1}]
        });
        db.execute(
            "INSERT INTO orchestration_runs (id, plan_id, user_id, title, status, paused, max_workers, definition, created_at, updated_at)
             VALUES (?1, NULL, ?2, 'Live Approval Run', 'running', 0, 1, ?3, '2026-12-06T12:00:00Z', '2026-12-06T12:00:00Z')",
            rusqlite::params![run_id, &owner_id, definition.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, updated_at)
             VALUES (?1, 't1', 'running', 1, '2026-12-06T12:00:00Z')",
            [run_id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO sessions (id, user_id, name, status, project_path, created_at, last_active_at)
             VALUES (?1, ?2, 'Workflow Session', 'active', ?3, '2026-12-06T12:00:00Z', '2026-12-06T12:00:00Z')",
            rusqlite::params![&worker_session_id, &owner_id, gw.directory.to_str().unwrap()],
        )
        .unwrap();
    }

    // Spawn a supervised tool execution that blocks awaiting consent on `workflow:run-live`.
    let exec_client = http.clone();
    let exec_base = gw.base.clone();
    let exec_token = owner_token.clone();
    let exec_session = worker_session_id.clone();
    let pending_tool = tokio::spawn(async move {
        let _ = exec_client
            .post(format!("{exec_base}/api/tools/execute"))
            .bearer_auth(&exec_token)
            .json(&json!({
                "tool": "file.write",
                "input": { "path": "workflow-note.txt", "content": "hello" },
                "sessionId": exec_session
            }))
            .send()
            .await;
    });

    // Wait for the live pending approval to appear in GET /api/plan-runs/:runId and GET /api/plan-runs.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut approval_id = None;
    while Instant::now() < deadline {
        let single: Value = http
            .get(format!("{}/api/plan-runs/{run_id}", gw.base))
            .bearer_auth(&owner_token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = single["run"]["pendingApprovals"]
            .as_array()
            .and_then(|arr| arr.first())
        {
            assert_eq!(first["toolName"], "file.write");
            approval_id = first["id"].as_str().map(str::to_owned);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let approval_id =
        approval_id.expect("live pending approval did not appear in GET /api/plan-runs/:runId");

    let list_view: Value = http
        .get(format!("{}/api/plan-runs", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let listed_run = list_view["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == run_id)
        .expect("run must appear in GET /api/plan-runs");
    assert_eq!(listed_run["pendingApprovals"][0]["id"], approval_id);

    // Foreign user must not see the run.
    assert_eq!(
        http.get(format!("{}/api/plan-runs/{run_id}", gw.base))
            .bearer_auth(&other_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // A matching session ID cannot expose approvals after ownership changes.
    let db = rusqlite::Connection::open(&gw.db_path).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE sessions SET user_id = (SELECT id FROM users WHERE username = 'cov-other') WHERE id = ?1",
            [&worker_session_id],
        )
        .unwrap(),
        1
    );
    let reassigned: Value = http
        .get(format!("{}/api/plan-runs/{run_id}", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(reassigned["run"]["pendingApprovals"], json!([]));
    for token in [&owner_token, &other_token] {
        assert_eq!(
            http.get(format!("{}/api/consent/{approval_id}", gw.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
    }
    assert_eq!(
        db.execute(
            "UPDATE sessions SET user_id = ?1 WHERE id = ?2",
            [&owner_id, &worker_session_id],
        )
        .unwrap(),
        1
    );
    drop(db);

    // Reject the pending consent so the tool execution completes and pendingApprovals clears.
    http.post(format!("{}/api/consent/{approval_id}/reject", gw.base))
        .bearer_auth(&owner_token)
        .json(&json!({"reason": "test cleanup"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(5), pending_tool).await;

    let cleared: Value = http
        .get(format!("{}/api/plan-runs/{run_id}", gw.base))
        .bearer_auth(&owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["run"]["pendingApprovals"], json!([]));
}
