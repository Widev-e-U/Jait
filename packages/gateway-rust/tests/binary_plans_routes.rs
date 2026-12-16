//! Plan routes through the production binary.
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
            .join("../../.jait/artifacts/binary-plans-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let (child, base) = Self::spawn(&directory);
        Self {
            child,
            directory,
            base,
        }
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = Self::spawn(&self.directory);
    }

    fn spawn(directory: &std::path::Path) -> (Child, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", directory)
            .env("PATH", std::env::var_os("PATH").expect("fixture git PATH"))
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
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
        (child, format!("http://{address}"))
    }

    async fn register_users(&self, client: &reqwest::Client) -> (String, String) {
        let owner = self.register_user(client, "owner", None).await;
        let other = self.register_user(client, "other", Some(&owner)).await;
        (owner, other)
    }

    async fn register_user(
        &self,
        client: &reqwest::Client,
        name: &str,
        invited_by: Option<&str>,
    ) -> String {
        let mut body = json!({"username":name, "password":"owner-pass-123"});
        if let Some(inviter) = invited_by {
            let invite = client
                .post(format!("{}/api/auth/invitations", self.base))
                .bearer_auth(inviter)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            body["invitation"] = invite["invitation"].clone();
        }
        // Password hashing in debug builds competes with the other gateways in this suite.
        let response = client
            .post(format!("{}/api/auth/register", self.base))
            .timeout(Duration::from_secs(30))
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        response.json::<Value>().await.unwrap()["access_token"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
/// Minimal WebSocket client over the gateway's own frame codec.
struct WsClient(tokio::net::TcpStream);

impl WsClient {
    async fn connect(base: &str, token: &str) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"));
        Self(stream)
    }

    /// Next text message, or None if nothing arrives within `wait`.
    async fn next(&mut self, wait: Duration) -> Option<serde_json::Value> {
        use jait_gateway::ws::{OpCode, read_frame, write_client_frame};
        tokio::time::timeout(wait, async {
            loop {
                let frame = read_frame(&mut self.0, 1 << 20).await.unwrap()?;
                match frame.opcode {
                    OpCode::Text => return serde_json::from_str(frame.text()?).ok(),
                    OpCode::Ping => {
                        write_client_frame(&mut self.0, OpCode::Pong, &frame.payload, [1, 2, 3, 4])
                            .await
                            .unwrap()
                    }
                    OpCode::Pong => {}
                    _ => return None,
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn until(&mut self, kind: &str, wait: Duration) -> Option<serde_json::Value> {
        let deadline = tokio::time::Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            let message = self.next(left).await?;
            if message["type"] == kind {
                return Some(message);
            }
        }
        None
    }
}

async fn plan_tool_session(gateway: &Gateway, client: &reqwest::Client, token: &str) -> String {
    let session: Value = client
        .post(format!("{}/api/sessions", gateway.base))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    session["id"].as_str().unwrap().to_owned()
}

async fn inspect_plan_tool(
    gateway: &Gateway,
    client: &reqwest::Client,
    token: &str,
    session: &str,
    name: &str,
    input: Value,
) -> Value {
    client
        .post(format!("{}/api/tools/execute", gateway.base))
        .bearer_auth(token)
        .json(&json!({"tool": name, "sessionId": session, "input": input}))
        .timeout(Duration::from_secs(8))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

async fn approve_plan_tool(
    gateway: &Gateway,
    client: &reqwest::Client,
    token: &str,
    session: &str,
    name: &str,
    input: Value,
    expected_status: Option<&str>,
) -> Value {
    let run = expected_status.map(|status| (input["runId"].as_str().unwrap().to_owned(), status));
    let plan = input["planId"].as_str().map(str::to_owned);
    let action = inspect_plan_tool(gateway, client, token, session, name, input);
    tokio::pin!(action);
    let approve = async {
        let pending = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let body: Value = client
                    .get(format!("{}/api/consent/pending", gateway.base))
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(request) =
                    body["requests"].as_array().unwrap().iter().find(|request| {
                        request["toolName"] == name && request["sessionId"] == session
                    })
                {
                    return request["id"].as_str().unwrap().to_owned();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("plan control must request consent");
        if let Some((run, status)) = run {
            let view: Value = client
                .get(format!("{}/api/plan-runs/{run}", gateway.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(
                view["run"]["status"], status,
                "run changed before consent: {view}"
            );
        }
        if let Some(plan) = plan {
            let list: Value = client
                .get(format!("{}/api/plan-runs", gateway.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert!(
                list["runs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|run| run["planId"] != plan)
            );
        }
        client
            .post(format!("{}/api/consent/{pending}/approve", gateway.base))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    };
    tokio::select! {
        biased;
        () = approve => {}
        result = &mut action => panic!("Plan control returned before approval: {result}"),
    }
    action.await
}

#[tokio::test]
async fn plan_template_catalog_requires_authentication_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let url = format!("{}/api/plan-templates", gateway.base);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);

    let (owner, other) = gateway.register_users(&client).await;
    let expected: Value =
        serde_json::from_str(include_str!("../src/services/plan-templates.json")).unwrap();
    assert_eq!(expected["templates"].as_array().unwrap().len(), 5);
    let session = plan_tool_session(&gateway, &client, &owner).await;
    let tools = inspect_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.template.list",
        json!({}),
    )
    .await;
    assert_eq!(
        tools,
        json!({"ok": true, "message": "Plan templates", "data": expected["templates"]})
    );
    for token in [owner, other] {
        let response = client.get(&url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "application/json");
        let body: Value = response.json().await.unwrap();
        assert_eq!(body, expected);
    }
}

#[tokio::test]
async fn draft_plan_tool_persists_proposed_tasks_and_scopes_the_repository() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let repo: Value = client
        .post(format!("{}/api/repos", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"name":"Draft fixture","localPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo_id = repo["repo"]["id"].as_str().unwrap();
    let session = plan_tool_session(&gateway, &client, &owner).await;
    let other_session = plan_tool_session(&gateway, &client, &other).await;
    let mut owner_socket = WsClient::connect(&gateway.base, &owner).await;
    let tasks = json!([
        {"id":"review","title":"Review", "dependsOn":["report"],
            "resources":{"reads":["docs"]},"worker":{"kind":"none"},
            "verification":[{"id":"report-check","label":"Check report","check":{"kind":"content","path":"docs/report.md","contains":["Ready"]}}]},
        {"id":"report","title":"Report","resources":{"writes":["docs"],"protectTests":true},
            "verification":[{"id":"schema","label":"Check JSON","check":{"kind":"json","path":"docs/meta.json","schema":{"type":"object","required":["ready"],"properties":{"ready":{"type":"boolean"}}}}}]},
    ]);
    let foreign = approve_plan_tool(
        &gateway,
        &client,
        &other,
        &other_session,
        "plan.create",
        json!({"repoId":repo_id,"title":"Foreign draft","tasks":tasks}),
        None,
    )
    .await;
    assert_eq!(foreign["ok"], false, "{foreign}");
    assert_eq!(foreign["message"], "Repository not found");
    let mut cycle = tasks.clone();
    cycle[1]["dependsOn"] = json!(["review"]);
    let invalid = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.create",
        json!({"title":"Cycle","tasks":cycle}),
        None,
    )
    .await;
    assert_eq!(invalid["ok"], false, "{invalid}");
    assert_eq!(invalid["data"]["issues"][0]["code"], "cycle");
    let mut self_approved = tasks.clone();
    self_approved[0]["status"] = json!("approved");
    let invalid = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.create",
        json!({"title":"Self-approved","tasks":self_approved}),
        None,
    )
    .await;
    assert_eq!(invalid["ok"], false, "{invalid}");
    let url = format!("{}/api/repos/{repo_id}/plans", gateway.base);
    let listed: Value = client
        .get(&url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["plans"], json!([]));

    let created = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.create",
        json!({"title":"  Author draft  ","tasks":tasks}),
        None,
    )
    .await;
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!(created["data"]["repoId"], repo_id);
    assert_eq!(created["data"]["order"], json!(["report", "review"]));
    assert_eq!(created["data"]["approvalRequired"], true);
    let plan = &created["data"]["plan"];
    assert_eq!(plan["title"], "Author draft");
    assert_eq!(plan["status"], "draft");
    assert_eq!(plan["tasks"][0]["id"], "review");
    assert_eq!(plan["tasks"][0]["status"], "proposed");
    assert_eq!(plan["tasks"][1]["status"], "proposed");
    assert_eq!(plan["tasks"][1]["description"], "");
    assert_eq!(plan["tasks"][1]["resources"], tasks[1]["resources"]);
    let event = owner_socket
        .until("plan.created", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(event["payload"]["plan"], *plan);

    let template = approve_plan_tool(
        &gateway, &client, &owner, &session, "plan.create",
        json!({"repoId":repo_id,"template":{"id":"docs-update","params":{"codeDir":"src","doc":"docs/guide.md"}}}), None,
    ).await;
    assert_eq!(template["ok"], true, "{template}");
    assert!(
        template["data"]["plan"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|task| task["status"] == "proposed")
    );
    gateway.restart();
    let listed: Value = client
        .get(format!("{}/api/repos/{repo_id}/plans", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let plans = listed["plans"].as_array().unwrap();
    assert_eq!(plans.len(), 2);
    assert!(plans.contains(plan));
    assert!(plans.contains(&template["data"]["plan"]));
}

#[tokio::test]
async fn plan_routes_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let (owner, other) = gateway.register_users(&client).await;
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

    let dir = gateway.directory.to_string_lossy().to_string();

    let (st, _) = call(M::GET, "/api/plans/nope".into(), String::new(), None).await;
    assert_eq!(st, 401);

    let (st, b) = call(
        M::POST,
        "/api/repos".into(),
        owner.clone(),
        Some(json!({"name":"plan-repo","localPath":dir})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    let repo = b["repo"]["id"].as_str().unwrap().to_owned();
    let list_path = format!("/api/repos/{repo}/plans");
    let mut owner_ws = WsClient::connect(&gateway.base, &owner).await;
    let mut other_ws = WsClient::connect(&gateway.base, &other).await;

    // Another user cannot see or create plans in the owner's repo.
    let (st, _) = call(M::GET, list_path.clone(), other.clone(), None).await;
    assert_eq!(st, 404);
    let (st, _) = call(
        M::POST,
        list_path.clone(),
        other.clone(),
        Some(json!({"title":"x"})),
    )
    .await;
    assert_eq!(st, 404);

    let (st, b) = call(M::GET, list_path.clone(), owner.clone(), None).await;
    assert!(st == 200 && b["plans"] == json!([]), "{b}");
    let (st, b) = call(
        M::POST,
        list_path.clone(),
        owner.clone(),
        Some(json!({"title":"Roadmap","tasks":[{"id":"t1","title":"First","status":"proposed"}]})),
    )
    .await;
    assert_eq!(st, 201, "{b}");
    let id = b["plan"]["id"].as_str().unwrap().to_owned();
    assert_eq!(b["plan"]["title"], "Roadmap");
    let event = owner_ws
        .until("plan.created", Duration::from_secs(2))
        .await
        .expect("owner receives plan.created");
    assert_eq!(event["payload"]["plan"]["id"], id);
    assert!(
        other_ws
            .until("plan.created", Duration::from_millis(250))
            .await
            .is_none(),
        "other user received private plan event"
    );
    let (_, b) = call(M::GET, list_path.clone(), owner.clone(), None).await;
    assert_eq!(b["plans"].as_array().unwrap().len(), 1, "{b}");

    let plan_path = format!("/api/plans/{id}");
    let (st, b) = call(M::GET, plan_path.clone(), owner.clone(), None).await;
    assert!(st == 200 && b["plan"]["id"] == id.as_str(), "{b}");
    for (m, p, body) in [
        (M::GET, plan_path.clone(), None),
        (M::PATCH, plan_path.clone(), Some(json!({"title":"hijack"}))),
        (M::DELETE, plan_path.clone(), None),
        (M::POST, format!("{plan_path}/start"), Some(json!({}))),
        (
            M::POST,
            format!("{plan_path}/tasks/t1/start"),
            Some(json!({})),
        ),
    ] {
        let (st, b) = call(m.clone(), p.clone(), other.clone(), body).await;
        assert_eq!(st, 404, "{m} {p} {b}");
    }

    let (st, b) = call(
        M::PATCH,
        plan_path.clone(),
        owner.clone(),
        Some(json!({"title":"Renamed","status":"active"})),
    )
    .await;
    assert!(
        st == 200 && b["plan"]["title"] == "Renamed" && b["plan"]["status"] == "active",
        "{b}"
    );
    let event = owner_ws
        .until("plan.updated", Duration::from_secs(2))
        .await
        .expect("owner receives plan.updated");
    assert_eq!(event["payload"]["plan"]["title"], "Renamed");
    assert!(
        other_ws
            .until("plan.updated", Duration::from_millis(250))
            .await
            .is_none(),
        "other user received private plan event"
    );
    // Unknown statuses are ignored rather than stored.
    let (_, b) = call(
        M::PATCH,
        plan_path.clone(),
        owner.clone(),
        Some(json!({"status":"bogus"})),
    )
    .await;
    assert_eq!(b["plan"]["status"], "active", "{b}");

    // Starting with no approved tasks is rejected.
    let (st, _) = call(
        M::POST,
        format!("{plan_path}/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = call(
        M::POST,
        format!("{plan_path}/tasks/missing/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    // Starting a task approves it and returns the repo view.
    let (st, b) = call(
        M::POST,
        format!("{plan_path}/tasks/t1/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(
        st == 200 && b["task"]["id"] == "t1" && b["repo"]["id"] == repo.as_str(),
        "{b}"
    );
    let (_, b) = call(M::GET, plan_path.clone(), owner.clone(), None).await;
    assert_eq!(b["plan"]["tasks"][0]["status"], "approved", "{b}");
    let (st, b) = call(
        M::POST,
        format!("{plan_path}/start"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(
        st == 200 && b["tasks"].as_array().unwrap().len() == 1,
        "{b}"
    );

    // Delete: owner succeeds once.
    let (st, b) = call(M::DELETE, plan_path.clone(), owner.clone(), None).await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let event = owner_ws
        .until("plan.deleted", Duration::from_secs(2))
        .await
        .expect("owner receives plan.deleted");
    assert_eq!(event["payload"]["planId"], id);
    assert!(
        other_ws
            .until("plan.deleted", Duration::from_millis(250))
            .await
            .is_none(),
        "other user received private plan event"
    );
    let (st, _) = call(M::GET, plan_path, owner.clone(), None).await;
    assert_eq!(st, 404);
}

#[tokio::test]
async fn built_in_plan_templates_are_available_to_signed_in_users_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let url = format!("{}/api/plan-templates", gateway.base);
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let expected: Value =
        serde_json::from_str(include_str!("../src/services/plan-templates.json")).unwrap();
    for token in [owner, other] {
        let response = client.get(&url).bearer_auth(token).send().await.unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "application/json");
        assert_eq!(response.json::<Value>().await.unwrap(), expected);
    }
    let templates = expected["templates"].as_array().unwrap();
    assert_eq!(templates.len(), 5);
    assert_eq!(templates[0]["id"], "code-migration");
    assert_eq!(templates[0]["parameters"][2]["default"], "tests");
    assert_eq!(templates[0]["tasks"][1]["dependsOn"], json!(["analyze"]));
}

#[tokio::test]
async fn plan_template_instantiation_validates_and_returns_proposed_tasks_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, _) = gateway.register_users(&client).await;
    let url = format!(
        "{}/api/plan-templates/code-migration/instantiate",
        gateway.base
    );
    let params = json!({"params": {
        "source": " src/{{target}}.ts ",
        "target": "src/parser.rs",
        "testCommand": "bun test --filter parser"
    }});
    assert_eq!(
        client
            .post(&url)
            .json(&params)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    let result = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&params)
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 200);
    let plan = result.json::<Value>().await.unwrap();
    assert_eq!(
        plan["title"],
        "Port a module to another language or framework"
    );
    let tasks = plan["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 3);
    assert!(tasks.iter().all(|task| task["status"] == "proposed"));
    assert_eq!(
        tasks[0]["resources"]["reads"],
        json!(["src/{{target}}.ts", "tests"])
    );
    assert_eq!(tasks[1]["dependsOn"], json!(["analyze"]));
    assert_eq!(tasks[1]["resources"]["writes"], json!(["src/parser.rs"]));

    let absent_body = client.post(&url).bearer_auth(&owner).send().await.unwrap();
    assert_eq!(absent_body.status(), 400);
    assert_eq!(
        absent_body.json::<Value>().await.unwrap()["message"],
        "body must be object"
    );

    let missing = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 400);
    let body = missing.json::<Value>().await.unwrap();
    assert_eq!(
        body["error"],
        "template parameter \"source\" is required: Path of the module to port, e.g. src/parser.ts"
    );
    assert_eq!(body["issues"], json!([]));

    let unknown = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&json!({"params":{"unexpected":"value"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 400);
    assert_eq!(
        unknown.json::<Value>().await.unwrap()["error"],
        "unknown template parameters: unexpected"
    );

    let mut invalid_path = params;
    invalid_path["params"]["source"] = json!("../private.ts");
    let invalid = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&invalid_path)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(
        invalid.json::<Value>().await.unwrap()["issues"],
        json!([
            {"code":"invalid_resource", "taskId":"analyze", "message":"resources.reads entry \"../private.ts\" is not a safe project path or name:<id>"},
            {"code":"invalid_verification", "taskId":"analyze", "message":"gate \"source-exists\": artifact path must be a project-relative file"},
            {"code":"invalid_resource", "taskId":"port", "message":"resources.reads entry \"../private.ts\" is not a safe project path or name:<id>"}
        ])
    );
}

#[tokio::test]
async fn persisted_plan_runs_and_attempts_are_projected_for_the_owner() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username = 'owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let definition = json!({"originSessionId":"source-chat","order":["second","first","saved-agent","acp","named-resource","explicit-empty"],"tasks":[
        {"id":"first","title":"First","dependsOn":["second"],"claims":{"reads":["notes.txt"],"writes":[],"protects":["notes.txt"]},"maxAttempts":2},
        {"id":"second","title":"Second","dependsOn":[],"claims":{"reads":[],"writes":["src"]},"maxAttempts":1},
        {"id":"saved-agent","title":"Saved agent","dependsOn":[],"claims":{"reads":[],"writes":["src"]},"maxAttempts":1,
         "worker":{"kind":"agent","agentId":"agent-1","name":"Reviewer","base":{"kind":"jait"}},"tools":["file.list"]},
        {"id":"acp","title":"ACP worker","dependsOn":[],"claims":{"reads":[],"writes":["src"]},"maxAttempts":1,
         "worker":{"kind":"acp","providerId":"fixture-provider"}},
        {"id":"named-resource","title":"Named resource","dependsOn":[],"claims":{"reads":["name:issue-tracker"],"writes":[]},"maxAttempts":1,
         "worker":{"kind":"jait","model":"fixture-model"}},
         {"id":"explicit-empty","title":"No tools","dependsOn":[],"claims":{"reads":[],"writes":["src"]},"maxAttempts":1,
          "worker":{"kind":"agent","agentId":"fixture-agent","name":"No tools","base":{"kind":"jait"}},"tools":[]}
    ]});
    db.execute("INSERT INTO orchestration_runs (id, plan_id, user_id, title, status, paused, max_workers, definition, created_at, updated_at) VALUES ('run', 'source-plan', ?1, 'Saved run', 'failed', 1, 3, ?2, '2026-01-01', '2026-01-02')", rusqlite::params![owner_id, definition.to_string()]).unwrap();
    db.execute("INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, result, updated_at) VALUES ('run', 'first', 'failed', 2, 'invalid json', '2026-01-02'), ('run', 'second', 'passed', 1, NULL, '2026-01-02'), ('run', 'saved-agent', 'passed', 1, NULL, '2026-01-02'), ('run', 'acp', 'passed', 1, NULL, '2026-01-02'), ('run', 'named-resource', 'passed', 1, NULL, '2026-01-02'), ('run', 'explicit-empty', 'passed', 1, NULL, '2026-01-02')", []).unwrap();
    db.execute("INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, outcome, started_at) VALUES ('try-two', 'run', 'first', 2, 'failed', ?1, '2026-01-02'), ('try-one', 'run', 'first', 1, 'interrupted', NULL, '2026-01-01')", [r#"{"report":{"summary":"Attempt report"},"verification":[{"passed":false}]}"#]).unwrap();
    drop(db);

    let list = format!("{}/api/plan-runs", gateway.base);
    let run = format!("{list}/run");
    let attempts = format!("{run}/tasks/first/attempts");
    assert_eq!(client.get(&list).send().await.unwrap().status(), 401);
    let list_payload: Value = client
        .get(&list)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let payload: Value = client
        .get(&run)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let view = &payload["run"];
    assert_eq!(list_payload["runs"], json!([view]));
    assert_eq!(view["id"], "run");
    assert_eq!(view["planId"], "source-plan");
    assert_eq!(view["paused"], true);
    assert_eq!(view["workerSessionId"], "workflow:run");
    assert_eq!(view["originSessionId"], "source-chat");
    assert_eq!(view["integrationBranch"], "jait/wf/run/integration");
    assert_eq!(view["pendingApprovals"], json!([]));
    let worker_and_tools: Vec<_> = view["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|task| json!([task["workerLabel"], task["tools"]]))
        .collect();
    assert_eq!(
        worker_and_tools,
        vec![
            json!([
                "jait",
                ["file.read", "file.list", "file.write", "file.patch"]
            ]),
            json!(["jait", ["file.read", "file.list"]]),
            json!(["agent:Reviewer", ["file.list"]]),
            json!(["acp:fixture-provider", []]),
            json!(["jait:fixture-model", []]),
            json!(["agent:No tools", []]),
        ]
    );
    assert_eq!(view["tasks"][0]["taskId"], "second");
    assert_eq!(view["tasks"][0]["resources"]["protects"], json!([]));
    assert_eq!(
        view["tasks"][1]["resources"]["protects"],
        json!(["notes.txt"])
    );
    assert!(view["tasks"][1]["result"].is_null());
    let history: Value = client
        .get(&attempts)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(history["attempts"][0]["id"], "try-one");
    assert_eq!(history["attempts"][1]["attemptNo"], 2);
    assert_eq!(
        history["attempts"][1]["result"],
        json!({"summary":"Attempt report"})
    );
    assert_eq!(
        history["attempts"][1]["verification"],
        json!([{"passed":false}])
    );
    let missing = client
        .get(format!("{run}/tasks/missing/attempts"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    assert_eq!(
        missing.json::<Value>().await.unwrap(),
        json!({"error":"task not found"})
    );
    let other_list: Value = client
        .get(&list)
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(other_list, json!({"runs":[]}));

    let owner_session = plan_tool_session(&gateway, &client, &owner).await;
    let catalogue: Value = client
        .get(format!("{}/api/tools", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    for (name, input, expected) in [
        ("plan.run.list", json!({}), &list_payload["runs"]),
        ("plan.run.status", json!({"runId": "run"}), view),
        (
            "plan.run.attempts",
            json!({"runId": "run", "taskId": "first"}),
            &history["attempts"],
        ),
    ] {
        assert!(
            catalogue["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|tool| tool["name"] == name)
        );
        let mut result =
            inspect_plan_tool(&gateway, &client, &owner, &owner_session, name, input).await;
        assert_eq!(result["ok"], true, "{result}");
        if let Some(data) = result["data"].as_object_mut() {
            assert_eq!(
                data.remove("pageLinks"),
                Some(json!([{"pageId": "chat", "title": "Chat", "href": "/"}]))
            );
        }
        assert_eq!(&result["data"], expected);
    }
    let other_session = plan_tool_session(&gateway, &client, &other).await;
    let denied = inspect_plan_tool(
        &gateway,
        &client,
        &other,
        &other_session,
        "plan.run.status",
        json!({"runId": "run"}),
    )
    .await;
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(denied["message"], "run not found");
    assert!(denied["data"].get("tasks").is_none());
    let missing_task = inspect_plan_tool(
        &gateway,
        &client,
        &owner,
        &owner_session,
        "plan.run.attempts",
        json!({"runId": "run", "taskId": "missing"}),
    )
    .await;
    assert_eq!(missing_task["ok"], false, "{missing_task}");
    assert_eq!(missing_task["message"], "task not found");

    let conflict = client
        .post(format!("{run}/cancel"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(conflict.status(), 409);
    assert_eq!(
        conflict.json::<Value>().await.unwrap(),
        json!({"error":"run is failed and cannot be cancelled"})
    );
    for endpoint in [run, attempts] {
        let denied = client
            .get(endpoint)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"error":"run not found"})
        );
    }
}

#[tokio::test]
async fn plan_integration_reports_owned_local_review_branch_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let checkout = gateway.directory.join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(&checkout)
            .env("HOME", &gateway.directory)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Plan Test",
                "-c",
                "user.email=plan@fixture.invalid",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-b", "main"]);
    git(&["commit", "--allow-empty", "-m", "Base"]);
    let base = git(&["rev-parse", "HEAD"]);
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    db.execute(
        "INSERT INTO automation_repositories (id, name, local_path, user_id, created_at, updated_at)
         SELECT 'repo', 'Local checkout', ?1, id, '2026-01-01', '2026-01-01' FROM users WHERE username = 'owner'",
        [checkout.to_str().unwrap()],
    ).unwrap();
    db.execute(
        "INSERT INTO orchestration_runs (id, repo_id, user_id, title, status, paused, max_workers, definition, created_at, updated_at)
         SELECT 'integration-run', 'repo', id, 'Saved run', 'passed', 0, 1, '{\"order\":[],\"tasks\":[]}', '2026-01-01', '2026-01-01' FROM users WHERE username = 'owner'",
        [],
    ).unwrap();
    let endpoint = format!("{}/api/plan-runs/integration-run/integration", gateway.base);
    assert_eq!(client.get(&endpoint).send().await.unwrap().status(), 401);
    let denied = client
        .get(&endpoint)
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
    assert_eq!(
        denied.json::<Value>().await.unwrap(),
        json!({"error":"run not found"})
    );
    let view = || async {
        let response: Value = client
            .get(&endpoint)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        response["integration"].clone()
    };
    let branch = "jait/wf/integration-run/integration";
    assert_eq!(
        view().await,
        json!({
            "runId":"integration-run", "exists":false, "branch":branch, "head":null,
            "targetBranch":"main", "targetHead":base, "applied":false, "commitsAhead":0,
            "changedFiles":[], "changedFilesOmitted":0, "worktrees":0,
        })
    );
    git(&["switch", "-c", branch]);
    for number in 0..200 {
        std::fs::write(checkout.join(format!("file-{number:03}")), "review change").unwrap();
    }
    std::fs::write(checkout.join("a\nreview file"), "review change").unwrap();
    git(&["add", "--all"]);
    git(&["commit", "-m", "Review"]);
    let head = git(&["rev-parse", "HEAD"]);
    git(&["switch", "main"]);
    let worktree = gateway
        .directory
        .join("worktrees/workflows/integration-run/integration");
    std::fs::create_dir_all(worktree.parent().unwrap()).unwrap();
    git(&["worktree", "add", worktree.to_str().unwrap(), branch]);
    for status in ["running", "interrupted"] {
        db.execute(
            "UPDATE orchestration_runs SET status=?1 WHERE id='integration-run'",
            [status],
        )
        .unwrap();
        for (operation, flags, expected) in [
            (
                "apply",
                json!({"allowPartial":true}),
                format!("run is {status}; wait for it to finish before applying"),
            ),
            (
                "cleanup",
                json!({"deleteMergedBranches":true}),
                format!("run is {status}; clean it up once it has finished or been cancelled"),
            ),
        ] {
            let response = client
                .post(format!(
                    "{}/api/plan-runs/integration-run/{operation}",
                    gateway.base
                ))
                .bearer_auth(&owner)
                .json(&flags)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 409);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":expected})
            );
            assert!(worktree.is_dir());
            assert_eq!(git(&["rev-parse", "HEAD"]), base);
        }
    }
    db.execute(
        "UPDATE orchestration_runs SET status='passed' WHERE id='integration-run'",
        [],
    )
    .unwrap();
    let review = view().await;
    let files = review["changedFiles"].as_array().unwrap();
    assert_eq!(files.len(), 200);
    assert_eq!(files[0], "a\nreview file");
    assert_eq!(review["changedFilesOmitted"], 1);
    assert_eq!(review["head"], head);
    assert_eq!(review["targetHead"], base);
    assert_eq!(review["commitsAhead"], 1);
    assert_eq!(review["applied"], false);
    assert_eq!(review["worktrees"], 1);
    let session = plan_tool_session(&gateway, &client, &owner).await;
    let mut tool = inspect_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.run.integration",
        json!({"runId": "integration-run"}),
    )
    .await;
    assert_eq!(tool["ok"], true, "{tool}");
    tool["data"].as_object_mut().unwrap().remove("pageLinks");
    assert_eq!(tool["data"], review);
    assert_eq!(git(&["rev-parse", "HEAD"]), base);
    assert_eq!(git(&["status", "--porcelain"]), "");
    let other_session = plan_tool_session(&gateway, &client, &other).await;
    for tool in ["plan.run.apply", "plan.run.cleanup"] {
        let denied = approve_plan_tool(
            &gateway,
            &client,
            &other,
            &other_session,
            tool,
            json!({"runId": "integration-run"}),
            None,
        )
        .await;
        assert_eq!(denied["ok"], false, "{denied}");
        assert_eq!(denied["message"], "run not found");
    }
    assert_eq!(git(&["rev-parse", "HEAD"]), base);
    assert!(worktree.is_dir());

    let apply = format!("{}/api/plan-runs/integration-run/apply", gateway.base);
    let cleanup = format!("{}/api/plan-runs/integration-run/cleanup", gateway.base);
    git(&["merge", "--no-ff", "--no-commit", branch]);
    let blocked = client
        .post(&apply)
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(blocked.status(), 409);
    let blocked: Value = blocked.json().await.unwrap();
    assert_eq!(
        blocked["error"],
        "the repository checkout has a merge in progress; finish or abort it first"
    );
    assert_eq!(git(&["rev-parse", "MERGE_HEAD"]), head);
    git(&["merge", "--abort"]);

    let dirty = worktree.join("untracked.txt");
    std::fs::write(&dirty, "keep this worktree").unwrap();
    let merged_task = "jait/wf/integration-run/t-merged";
    let unmerged_task = "jait/wf/integration-run/t-unmerged";
    git(&["branch", merged_task, &head]);
    let tree = git(&["rev-parse", "HEAD^{tree}"]);
    let unmerged_commit = git(&["commit-tree", &tree, "-p", &base, "-m", "Unmerged task"]);
    git(&["branch", unmerged_task, &unmerged_commit]);
    let pruned = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.run.cleanup",
        json!({"runId": "integration-run", "deleteMergedBranches": true}),
        Some("passed"),
    )
    .await;
    assert_eq!(pruned["ok"], true, "{pruned}");
    assert_eq!(pruned["data"]["deletedBranches"], json!([merged_task]));
    assert_eq!(pruned["data"]["kept"], json!([worktree]));
    assert_eq!(git(&["rev-parse", "HEAD"]), base);
    assert_eq!(
        git(&["rev-parse", "--verify", unmerged_task]),
        unmerged_commit
    );
    assert_eq!(git(&["rev-parse", "--verify", branch]), head);
    let merged = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.run.apply",
        json!({"runId": "integration-run"}),
        Some("passed"),
    )
    .await;
    assert_eq!(merged["ok"], true, "{merged}");
    let merge_commit = git(&["rev-parse", "HEAD"]);
    assert_eq!(git(&["rev-parse", "HEAD^1"]), base);
    assert_eq!(git(&["rev-parse", "HEAD^2"]), head);
    let cleanup_view = json!({"removed":[],"kept":[worktree],"deletedBranches":[]});
    assert_eq!(merged["data"]["head"], merge_commit);
    assert_eq!(merged["data"]["targetBranch"], "main");
    assert_eq!(merged["data"]["merged"], true);
    assert_eq!(merged["data"]["cleanup"], cleanup_view);

    let repeated: Value = client
        .post(apply)
        .bearer_auth(&owner)
        .json(&json!({"cleanup": false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        repeated["applied"],
        json!({"runId":"integration-run","branch":branch,"targetBranch":"main","merged":false,"head":merge_commit,"cleanup":null})
    );
    let rejected_cleanup: Value = client
        .post(cleanup)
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
    assert_eq!(rejected_cleanup["cleanup"], cleanup_view);
    assert_eq!(
        std::fs::read_to_string(&dirty).unwrap(),
        "keep this worktree"
    );
    std::fs::remove_file(dirty).unwrap();
    let cleaned = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &session,
        "plan.run.cleanup",
        json!({"runId": "integration-run"}),
        Some("passed"),
    )
    .await;
    assert_eq!(cleaned["ok"], true, "{cleaned}");
    assert_eq!(cleaned["data"]["removed"], json!([worktree]));
    assert_eq!(cleaned["data"]["kept"], json!([]));
    assert!(!worktree.exists());
    assert_eq!(git(&["rev-parse", "--verify", branch]), head);
    let applied = view().await;
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["commitsAhead"], 0);
    assert_eq!(applied["changedFiles"], json!([]));
    git(&["switch", "--detach", &base]);
    assert!(view().await["targetBranch"].is_null());

    db.execute(
        "UPDATE automation_repositories SET device_id = 'paired' WHERE id = 'repo'",
        [],
    )
    .unwrap();
    assert_eq!(
        client
            .get(&endpoint)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    db.execute(
        "UPDATE automation_repositories SET device_id = NULL, user_id = (SELECT id FROM users WHERE username = 'other') WHERE id = 'repo'",
        [],
    ).unwrap();
    assert_eq!(
        client
            .get(&endpoint)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    db.execute(
        "UPDATE automation_repositories SET user_id = (SELECT id FROM users WHERE username = 'owner'), local_path = ?1 WHERE id = 'repo'",
        [gateway.directory.parent().unwrap().to_str().unwrap()],
    ).unwrap();
    assert_eq!(
        client
            .get(&endpoint)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
}

#[tokio::test]
async fn plan_runs_recover_and_cancel_through_the_binary() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(2)).unwrap();
    let definition = json!({"order":["active","done","queued"],"tasks":[
        {"id":"active","title":"Active","dependsOn":[],"claims":{"reads":[],"writes":[]},"maxAttempts":2},
        {"id":"done","title":"Done","dependsOn":[],"claims":{"reads":[],"writes":[]},"maxAttempts":1},
        {"id":"queued","title":"Queued","dependsOn":["active"],"claims":{"reads":[],"writes":[]},"maxAttempts":1}
    ]});
    db.execute(
        "INSERT INTO orchestration_runs (id, user_id, title, status, max_workers, definition, created_at, updated_at)
         SELECT 'recover', id, 'Interrupted run', 'running', 2, ?1, '2026-01-01', '2026-01-02'
         FROM users WHERE username = 'owner'",
        [definition.to_string()],
    )
    .unwrap();
    db.execute_batch(
        "INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, current_attempt_id, updated_at)
         VALUES ('recover', 'active', 'verifying', 1, 'attempt', '2026-01-02'),
                ('recover', 'done', 'passed', 1, NULL, '2026-01-02'),
                ('recover', 'queued', 'pending', 0, NULL, '2026-01-02');
         INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, started_at)
         VALUES ('attempt', 'recover', 'active', 1, 'verifying', '2026-01-02');",
    )
    .unwrap();
    drop(db);
    gateway.restart();

    let run = format!("{}/api/plan-runs/recover", gateway.base);
    let cancel = format!("{run}/cancel");
    assert_eq!(client.post(&cancel).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .post(&cancel)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let recovered: Value = client
        .get(&run)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(recovered["run"]["status"], "interrupted");
    assert_eq!(recovered["run"]["paused"], true);
    assert_eq!(recovered["run"]["tasks"][0]["state"], "interrupted");
    assert!(recovered["run"]["tasks"][0]["currentAttemptId"].is_null());
    assert_eq!(recovered["run"]["tasks"][1]["state"], "passed");
    assert_eq!(recovered["run"]["tasks"][2]["state"], "pending");
    let mut cancelled = None;
    for _ in 0..2 {
        let response: Value = client
            .post(&cancel)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = &cancelled {
            assert_eq!(&response, first);
        }
        assert_eq!(response["run"]["status"], "cancelled");
        assert_eq!(response["run"]["error"], "cancelled by operator");
        assert_eq!(response["run"]["tasks"][0]["state"], "cancelled");
        assert_eq!(response["run"]["tasks"][1]["state"], "passed");
        assert_eq!(response["run"]["tasks"][2]["state"], "cancelled");
        cancelled = Some(response);
    }
    gateway.restart();
    let run = format!("{}/api/plan-runs/recover", gateway.base);
    let persisted: Value = client
        .get(&run)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(Some(persisted), cancelled);
    let history: Value = client
        .get(format!("{run}/tasks/active/attempts"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let attempt = &history["attempts"][0];
    assert_eq!(attempt["id"], "attempt");
    assert_eq!(attempt["state"], "interrupted");
    assert!(
        attempt["error"]
            .as_str()
            .unwrap()
            .contains("outcome unknown")
    );
    assert!(attempt["finishedAt"].is_string());
}

#[tokio::test]
async fn meeting_settings_and_live_preview_through_the_binary() {
    use axum::{
        Json, Router,
        body::Bytes,
        http::HeaderMap,
        response::Redirect,
        routing::{get, post},
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let local = format!("http://localhost:{}", addr.port());
    let mock = Router::new()
        .route("/health", get(|| async { Json(json!({"ready":true})) }))
        .route("/models", get(|headers: HeaderMap| async move {
            assert!(!headers.contains_key("authorization"));
            Json(json!({"data":[null, {"id":"configured-model"}, {"id":"alternate"},
                {"id":"configured-model"}, {"id":""}, {"id":42}, {"id":"😀".repeat(251)}]}))
        }))
        .route("/redirect/models", get(|| async { Redirect::temporary("/models") }))
        .route("/transcribe", post(|headers: HeaderMap, body: Bytes| async move {
            assert_eq!(headers["content-type"], "audio/wav");
            assert_eq!(body.as_ref(), b"abc");
            Json(json!({"segments":[{"start":0.5,"text":"  one\n two  "},{"start":1,"text":"  "}]}))
        }))
        .route("/redirect/health", get(|| async { Redirect::temporary("/health") }))
        .route("/chat/completions", post(|body: Bytes| async move {
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(body["model"], "configured-model");
            assert_eq!(body["stream"], false);
            assert_eq!(body["temperature"], 0.3);
            assert!(body["messages"][0]["content"].as_str().unwrap().contains("live meeting assistant"));
            assert!(body["messages"][1]["content"].as_str().unwrap().contains("Launch ist am Freitag."));
            assert_eq!(body["messages"][2]["role"], "user");
            assert_eq!(body["messages"][3]["role"], "assistant");
            assert_eq!(body["messages"][4]["content"], "Was wurde zum Launch gesagt?");
            Json(json!({"choices":[{"message":{"content":"Geplant ist der Launch am Freitag."}}]}))
        }));
    let mock = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let base = format!("{}/api/meeting-recordings", gateway.base);
    let settings = format!("{base}/settings");
    let summary_models = format!("{base}/summary-models");
    let models = || client.get(&summary_models).bearer_auth(&owner).send();
    let save = |input: Value| {
        client
            .put(&settings)
            .bearer_auth(&owner)
            .json(&input)
            .send()
    };
    let check = || {
        client
            .post(format!("{base}/test"))
            .bearer_auth(&owner)
            .send()
    };
    let preview = |input: Value| {
        client
            .post(format!("{base}/preview"))
            .bearer_auth(&owner)
            .json(&input)
            .send()
    };
    assert_eq!(client.get(&settings).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(&settings)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .post(format!("{base}/preview"))
            .bearer_auth(&other)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let defaults: Value = client
        .get(&settings)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(defaults["nemotronModel"], "nemotron");
    assert_eq!(defaults["configured"], false);
    assert_eq!(check().await.unwrap().status(), 409);
    assert_eq!(
        client.get(&summary_models).send().await.unwrap().status(),
        401
    );
    assert_eq!(
        client
            .get(&summary_models)
            .bearer_auth(&other)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let missing = models().await.unwrap();
    assert_eq!(missing.status(), 409);
    assert_eq!(
        missing.json::<Value>().await.unwrap(),
        json!({"error":"Save the Nemotron URL first."})
    );
    let mut input = json!({"parakeetUrl":local,"nemotronUrl":local,"nemotronModel":"configured-model","obsidianUrl":local,"obsidianVault":"fixture-vault","obsidianToken":"fixture-token"});
    let mut partial = input.clone();
    partial["obsidianVault"] = json!("");
    partial["obsidianToken"] = json!("");
    assert_eq!(save(partial).await.unwrap().status(), 200);
    let listed = models().await.unwrap().error_for_status().unwrap();
    assert_eq!(
        listed.json::<Value>().await.unwrap(),
        json!(["configured-model", "alternate"])
    );
    let mut redirected = input.clone();
    redirected["nemotronUrl"] = json!(format!("{local}/redirect"));
    assert_eq!(save(redirected).await.unwrap().status(), 200);
    let failed = models().await.unwrap();
    assert_eq!(failed.status(), 502);
    assert_eq!(
        failed.json::<Value>().await.unwrap(),
        json!({"error":"Could not load models from the saved Nemotron URL."})
    );
    for unsafe_url in [
        "https://example.com:449",
        "http://127.0.0.1",
        "http://[::ffff:8.8.8.8]:9000",
        "http://127.0.0.1:9000/?x=1",
        "http://name:pass@127.0.0.1:9000",
    ] {
        let mut invalid = input.clone();
        invalid["parakeetUrl"] = json!(unsafe_url);
        assert_eq!(save(invalid).await.unwrap().status(), 400);
    }
    let mut mapped = input.clone();
    mapped["parakeetUrl"] = json!("http://[::ffff:127.0.0.1]:9000");
    assert_eq!(save(mapped).await.unwrap().status(), 200);
    let configured: Value = save(input.clone())
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(configured["configured"], true);
    assert_eq!(configured["hasObsidianToken"], true);
    assert!(configured.get("obsidianToken").is_none());
    input.as_object_mut().unwrap().remove("obsidianToken");
    assert_eq!(save(input.clone()).await.unwrap().status(), 200);
    let persisted: Value = client
        .get(&settings)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(configured, persisted);
    let checks: Value = check()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        checks,
        json!([{"service":"Parakeet","ok":true},{"service":"Nemotron","ok":true}])
    );
    assert_eq!(
        preview(json!({"audio":"!!!!","mimeType":"audio/wav"}))
            .await
            .unwrap()
            .status(),
        400
    );
    let segments: Value = preview(json!({"audio":"YWJj","mimeType":"audio/wav"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(segments, json!([{"start":0.5,"text":"one two"}]));
    input["parakeetUrl"] = json!(format!("{local}/redirect"));
    assert_eq!(save(input.clone()).await.unwrap().status(), 200);
    let checks: Value = check()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(checks[0], json!({"service":"Parakeet","ok":false}));
    input["obsidianToken"] = json!("");
    let cleared: Value = save(input)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["configured"], true);
    assert_eq!(cleared["hasObsidianToken"], false);
    let ask_url = format!("{base}/ask");
    let ask_input = json!({
        "transcript": "[00:02:00] Maya: Launch ist am Freitag.",
        "question": "Was wurde zum Launch gesagt?",
        "history": [
            {"role": "user", "content": "Wann ist der Launch?"},
            {"role": "assistant", "content": "Das wurde noch nicht gesagt."},
        ],
    });
    assert_eq!(
        client
            .post(&ask_url)
            .json(&ask_input)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(&ask_url)
            .bearer_auth(&other)
            .json(&ask_input)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let mut invalid_ask = ask_input.clone();
    invalid_ask["transcript"] = json!("  ");
    let invalid = client
        .post(&ask_url)
        .bearer_auth(&owner)
        .json(&invalid_ask)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    assert_eq!(
        invalid.json::<Value>().await.unwrap(),
        json!({"error":"Invalid meeting question."})
    );
    let answered: Value = client
        .post(&ask_url)
        .bearer_auth(&owner)
        .json(&ask_input)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        answered,
        json!({"answer":"Geplant ist der Launch am Freitag."})
    );
    mock.abort();
}

#[tokio::test]
async fn meeting_dictation_label_persists_through_the_binary() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let (owner, member) = gateway.register_users(&client).await;
    let settings = format!("{}/api/meeting-recordings/settings", gateway.base);
    let patch = |token: &str, body: Value| {
        client
            .patch(&settings)
            .bearer_auth(token)
            .json(&body)
            .send()
    };
    let label = json!({"dictationVoiceLabel":"  Owner  "});
    assert_eq!(patch(&member, label.clone()).await.unwrap().status(), 403);
    let missing = patch(&owner, label.clone()).await.unwrap();
    assert_eq!(missing.status(), 400);
    assert_eq!(
        missing.json::<Value>().await.unwrap(),
        json!({"error":"Save a Parakeet URL to enable the voice profile."})
    );
    for invalid in [
        json!({"dictationVoiceLabel":"Name:"}),
        json!({"dictationVoiceLabel":"Name\u{2028}Other"}),
        json!({"dictationVoiceLabel":null}),
        json!({"dictationVoiceLabel":"Name","parakeetUrl":""}),
    ] {
        let response = patch(&owner, invalid).await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap(),
            json!({"error":"Invalid speaker name."})
        );
    }
    let input = json!({
        "parakeetUrl":"http://127.0.0.1:9200","nemotronUrl":"","nemotronModel":"nemotron",
        "obsidianUrl":"","obsidianVault":"","obsidianToken":"fixture-token",
    });
    client
        .put(&settings)
        .bearer_auth(&owner)
        .json(&input)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let setup: Value = patch(&owner, label)
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(setup["dictationVoiceLabel"], "Owner");
    assert_eq!(setup["voiceProfileSamples"], 0);
    assert_eq!(setup["learnMeetingVoices"], false);
    assert_eq!(setup["hasObsidianToken"], true);
    assert!(setup.get("obsidianToken").is_none());
    assert!(setup.get("voiceProfile").is_none());

    gateway.restart();
    let settings = format!("{}/api/meeting-recordings/settings", gateway.base);
    let saved: Value = client
        .get(&settings)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved, setup);
    let cleared: Value = client
        .patch(&settings)
        .bearer_auth(&owner)
        .json(&json!({"dictationVoiceLabel":""}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["dictationVoiceLabel"], "");
    assert_eq!(cleared["voiceProfileSamples"], 0);
    assert_eq!(cleared["parakeetUrl"], input["parakeetUrl"]);
    assert_eq!(cleared["hasObsidianToken"], true);
}

#[tokio::test]
async fn meeting_jobs_review_retry_and_resume_through_the_binary() {
    use axum::{Json, Router, body::Bytes, http::HeaderMap, routing::post};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    };

    let id = "80ac90de-7ade-4e4f-8af9-febfc9d6e241";
    let another = "e6e2e0b3-9c15-44d7-b8d6-f0e2e00c065f";
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let transcribed = Arc::new(AtomicUsize::new(0));
    let summarized = Arc::new(AtomicUsize::new(0));
    let summary_started = Arc::new(tokio::sync::Notify::new());
    let release_summary = Arc::new(tokio::sync::Notify::new());
    let mock = Router::new()
        .route("/transcribe", post({
            let count = transcribed.clone();
            move |headers: HeaderMap, bytes: Bytes| async move {
                assert_eq!(headers["content-type"], "audio/wav");
                assert_eq!(bytes.as_ref(), b"abc");
                count.fetch_add(1, SeqCst);
                Json(json!({"segments":[{"start":3661.9,"text":"  Some\t speech  "}]}))
            }
        }))
        .route("/chat/completions", post({
            let count = summarized.clone();
            let summary_started = summary_started.clone();
            let release_summary = release_summary.clone();
            move |Json(request): Json<Value>| async move {
                assert_eq!(request["model"], "meeting-fixture");
                let system = &request["messages"][0];
                assert_eq!(system["role"], "system");
                assert!(system["content"].as_str().unwrap().contains(
                    "Attribute statements to named speakers only when the transcript supports the attribution."
                ));
                let user: Value = serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
                assert_eq!(user["transcriptExcerpt"], "Reviewed content");
                count.fetch_add(1, SeqCst);
                summary_started.notify_one();
                release_summary.notified().await;
                Json(json!({"choices":[{"message":{"content":"# Summary\nReviewed meeting."},"finish_reason":"stop"}]}))
            }
        }));
    let fixture = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });

    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let (owner, guest) = gateway.register_users(&client).await;
    let url = |base: &str, path: &str| format!("{base}/api/meeting-recordings/{path}");
    let jobs = url(&gateway.base, "jobs");
    let get = |base: &str| client.get(url(base, "jobs")).bearer_auth(&owner).send();
    assert_eq!(client.get(&jobs).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .get(&jobs)
            .bearer_auth(&guest)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        get(&gateway.base)
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        Value::Null
    );
    let input = |id: &str| json!({"id":id,"startedAt":"2026-11-29T02:00:00.000Z","totalBytes":3,"mimeType":"audio/wav"});
    let create = |id: &str| {
        client
            .post(&jobs)
            .bearer_auth(&owner)
            .json(&input(id))
            .send()
    };
    assert_eq!(create(id).await.unwrap().status(), 409);
    let settings =
        json!({"parakeetUrl":endpoint,"nemotronUrl":endpoint,"nemotronModel":"meeting-fixture"});
    client
        .put(url(&gateway.base, "settings"))
        .bearer_auth(&owner)
        .json(&settings)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(create("invalid").await.unwrap().status(), 400);
    for _ in 0..2 {
        let created: Value = create(id)
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(created["stage"], "uploading");
        assert_eq!(created["uploadedBytes"], 0);
    }
    assert_eq!(create(another).await.unwrap().status(), 409);
    let submit = client
        .post(format!("{jobs}/{id}/submit"))
        .bearer_auth(&owner);
    assert_eq!(
        submit.try_clone().unwrap().send().await.unwrap().status(),
        409
    );
    let audio = |offset, encoded| {
        client
            .put(format!("{jobs}/{id}/audio"))
            .bearer_auth(&owner)
            .json(&json!({"offset":offset,"audio":encoded}))
            .send()
    };
    assert_eq!(audio(1, "YWJj").await.unwrap().status(), 409);
    assert_eq!(audio(0, "!!!!").await.unwrap().status(), 400);
    for _ in 0..2 {
        let appended: Value = audio(0, "YWJj")
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(appended["uploadedBytes"], 3);
    }
    assert_eq!(
        submit
            .try_clone()
            .unwrap()
            .json(&Value::Null)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    submit
        .json(&json!({"complete":false,"transcript":"A live edit"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let wait_for = |base: &str, stage: &str| {
        let stage = stage.to_owned();
        let base = base.to_owned();
        async {
            tokio::time::timeout(Duration::from_secs(10), async move {
                loop {
                    let value: Value = get(&base)
                        .await
                        .unwrap()
                        .error_for_status()
                        .unwrap()
                        .json()
                        .await
                        .unwrap();
                    if value["stage"] == stage {
                        break value;
                    }
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap()
        }
    };
    let review = wait_for(&gateway.base, "reviewing").await;
    assert_eq!(
        review["transcript"],
        "[01:01:01] Some speech\n\nLive edits and speaker assignments\nA live edit"
    );
    let attachment_id = "b1c2c3d4-1234-4abc-8def-0123456789ab";
    let attachments_url = format!("{jobs}/{id}/attachments");
    let attachment_read = format!(
        "{}/{id}/attachments/{attachment_id}",
        url(&gateway.base, "notes")
    );
    let attachment_input = json!({"attachments":[{"id":attachment_id,"name":"../screen.png","mimeType":"image/png","data":"AQID"}]});
    assert_eq!(
        client
            .post(&attachments_url)
            .bearer_auth(&guest)
            .json(&attachment_input)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let mut invalid_attachment = attachment_input.clone();
    invalid_attachment["attachments"][0]["mimeType"] = json!("text/plain");
    assert_eq!(
        client
            .post(&attachments_url)
            .bearer_auth(&owner)
            .json(&invalid_attachment)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let added: Value = client
        .post(&attachments_url)
        .bearer_auth(&owner)
        .json(&attachment_input)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        added,
        json!([{"id":attachment_id,"name":"screen.png","mimeType":"image/png","size":3}])
    );
    let fetched = client
        .get(&attachment_read)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(fetched.status(), 200);
    assert_eq!(fetched.headers()["content-type"], "image/png");
    assert_eq!(fetched.bytes().await.unwrap().as_ref(), [1, 2, 3]);
    assert_eq!(
        client
            .get(&attachment_read)
            .bearer_auth(&guest)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        client
            .delete(format!("{attachments_url}/{attachment_id}"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .get(&attachment_read)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&attachments_url)
            .bearer_auth(&owner)
            .json(&attachment_input)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    client
        .post(format!("{jobs}/{id}/save"))
        .bearer_auth(&owner)
        .json(&json!({"transcript":"Reviewed content"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), summary_started.notified())
        .await
        .unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_meeting_note BEFORE INSERT ON meeting_notes BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END").unwrap();
    release_summary.notify_one();
    let failed = wait_for(&gateway.base, "failed").await;
    assert_eq!(failed["error"], "Jait Memory could not save the note.");
    assert!(failed.get("transcript").is_none());
    db.execute_batch("DROP TRIGGER reject_meeting_note")
        .unwrap();
    drop(db);
    gateway.restart();
    client
        .post(url(&gateway.base, &format!("jobs/{id}/retry")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let complete = wait_for(&gateway.base, "complete").await;
    let path = format!("Meetings/2026/11/2026-11-29 Meeting {id}.md");
    assert_eq!(complete["notePath"], path);
    assert_eq!(complete["noteUrl"], format!("/memory?meeting={id}"));
    assert!(complete.get("transcript").is_none() && complete.get("error").is_none());
    assert_eq!(transcribed.load(SeqCst), 1);
    assert_eq!(summarized.load(SeqCst), 1);

    let notes = url(&gateway.base, "notes");
    assert_eq!(
        client
            .get(&notes)
            .bearer_auth(&guest)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let tied_id = "ffffffff-ffff-ffff-ffff-ffffffffffff";
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        assert_eq!(
            db.execute(
                "INSERT INTO meeting_notes (user_id, id, path, started_at, markdown)
                 SELECT user_id, ?, path, started_at, markdown FROM meeting_notes WHERE id = ?",
                [tied_id, id],
            )
            .unwrap(),
            1
        );
    }
    let listed = client.get(&notes).bearer_auth(&owner).send().await.unwrap();
    assert_eq!(listed.headers()["cache-control"], "no-store");
    assert_eq!(
        listed.json::<Value>().await.unwrap(),
        json!([
            {"id":tied_id,"path":path,"startedAt":input(id)["startedAt"]},
            {"id":id,"path":path,"startedAt":input(id)["startedAt"]}
        ])
    );
    for missing in ["invalid", "00000000-0000-0000-0000-000000000000"] {
        let response = client
            .get(format!("{notes}/{missing}"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
        assert_eq!(response.headers()["cache-control"], "no-store");
    }
    let note_url = format!("{notes}/{id}");
    let note = client
        .get(&note_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        note["markdown"]
            .as_str()
            .unwrap()
            .ends_with("## Transcript\n\n    Reviewed content\n")
    );
    assert!(note["markdown"].as_str().unwrap().contains(&format!(
        "## Screenshots\n\n![screen.png](attachments/{attachment_id})\n"
    )));
    for (revision, status) in [(1.5, 400), (1.0, 200), (1.0, 409)] {
        assert_eq!(
            client
                .put(&note_url)
                .bearer_auth(&owner)
                .json(&json!({"markdown":"# Edited note","revision":revision}))
                .send()
                .await
                .unwrap()
                .status(),
            status
        );
    }

    let jobs = url(&gateway.base, "jobs");
    client
        .post(&jobs)
        .bearer_auth(&owner)
        .json(&input(another))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client
        .put(format!("{jobs}/{another}/audio"))
        .bearer_auth(&owner)
        .json(&json!({"offset":0,"audio":"YWJj"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let review: Value = client
        .post(format!("{jobs}/{another}/submit"))
        .bearer_auth(&owner)
        .json(&json!({"complete":true,"transcript":"Live transcript"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(review["stage"], "reviewing");
    assert_eq!(review["transcript"], "Live transcript");
    for (target, expected) in [(id, 409), (another, 200)] {
        assert_eq!(
            client
                .delete(format!("{jobs}/{target}"))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .status(),
            expected
        );
    }
    assert_eq!(
        get(&gateway.base)
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["id"],
        id
    );
    client
        .post(&jobs)
        .bearer_auth(&owner)
        .json(&input(another))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client
        .put(format!("{jobs}/{another}/audio"))
        .bearer_auth(&owner)
        .json(&json!({"offset":0,"audio":"YWJj"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    // Simulate a bad persisted chunk without relaxing the upload contract.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE meeting_recording_chunks SET byte_offset = 1 WHERE recording_id = ?",
            [another],
        )
        .unwrap(),
        1
    );
    client
        .post(format!("{jobs}/{another}/submit"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let corrupt = wait_for(&gateway.base, "failed").await;
    assert_eq!(corrupt["id"], another);
    assert_eq!(
        corrupt["error"],
        "Parakeet could not transcribe this recording."
    );
    assert_eq!(transcribed.load(SeqCst), 1);
    fixture.abort();
}

#[tokio::test]
async fn approved_check_only_plan_does_not_require_a_model_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = gateway.register_user(&client, "owner", None).await;
    let root = gateway.directory.join("checks");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("notes.txt"), "Fixture notes").unwrap();
    const SCOPED_JSON: bool = cfg!(any(target_os = "linux", windows));
    let mut verification = vec![
        json!({"id":"notes","label":"Check notes","check":{"kind":"artifact","path":"notes.txt"}}),
    ];
    if SCOPED_JSON {
        std::fs::write(root.join("meta.json"), br#"{"ready":true,"count":1}"#).unwrap();
        verification.extend([
            json!({"id":"json","label":"Check metadata","check":{"kind":"json","path":"meta.json",
                "schema":{"type":"object","required":["ready"],"properties":{"ready":{"type":"boolean"},"count":{"enum":[1.0]}}}}}),
            json!({"id":"wrong-type","label":"Reject a mismatched field","required":false,"check":{"kind":"json","path":"meta.json",
                "schema":{"properties":{"ready":{"type":"number"}}}}}),
        ]);
    }
    #[cfg(target_os = "linux")]
    {
        let outside = gateway.directory.join("outside.json");
        std::fs::write(&outside, br#"{"ready":true}"#).unwrap();
        std::os::unix::fs::symlink(outside, root.join("outside.json")).unwrap();
        verification.push(json!({"id":"external","label":"Reject external metadata","required":false,"check":{"kind":"json","path":"outside.json"}}));
    }
    let request = |path: String, body: Option<Value>| {
        let client = client.clone();
        let owner = owner.clone();
        let url = format!("{}{path}", gateway.base);
        async move {
            let request = match body {
                Some(body) => client.post(url).json(&body),
                None => client.get(url),
            };
            request
                .bearer_auth(owner)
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
    let repo = request(
        "/api/repos".into(),
        Some(json!({"name":"Check fixture","localPath":root})),
    )
    .await;
    let repo_id = repo["repo"]["id"].as_str().unwrap();
    let plan = request(
        format!("/api/repos/{repo_id}/plans"),
        Some(json!({
            "title":"Check artifact",
            "tasks":[{"id":"check","title":"Check","status":"approved",
                "worker":{"kind":"none"},"resources":{"reads":["."]},
                "verification":verification,
            }],
        })),
    )
    .await;
    let plan_id = plan["plan"]["id"].as_str().unwrap();
    let started = request(format!("/api/plans/{plan_id}/runs"), Some(json!({}))).await;
    assert_eq!(started["run"]["tasks"][0]["workerLabel"], "none");
    let run_id = started["run"]["id"].as_str().unwrap();
    let run = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let view = request(format!("/api/plan-runs/{run_id}"), None).await;
            if view["run"]["status"] != "running" {
                break view;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the check-only task should finish without a provider");
    assert_eq!(run["run"]["status"], "passed", "{run}");
    let history = request(
        format!("/api/plan-runs/{run_id}/tasks/check/attempts"),
        None,
    )
    .await;
    assert_eq!(
        history["attempts"][0]["result"]["summary"],
        "check-only task: no agent ran; the gates decide"
    );
    assert_eq!(history["attempts"][0]["verification"][0]["gateId"], "notes");
    assert_eq!(history["attempts"][0]["verification"][0]["passed"], true);
    let gates = history["attempts"][0]["verification"].as_array().unwrap();
    if SCOPED_JSON {
        assert_eq!(gates[1]["gateId"], "json");
        assert_eq!(gates[1]["passed"], true);
        assert_eq!(gates[2]["passed"], false);
        assert_eq!(
            gates[2]["detail"],
            "meta.json does not satisfy the schema: $.ready should be number, found boolean"
        );
    }
    #[cfg(target_os = "linux")]
    {
        assert_eq!(gates[3]["gateId"], "external");
        assert_eq!(gates[3]["passed"], false);
        assert_eq!(gates[3]["detail"], "file resolves outside the repository");
    }
}

#[tokio::test]
async fn approved_saved_agent_plan_uses_owned_profile_snapshot_through_the_binary() {
    use axum::{Json, Router, routing::post};
    use reqwest::Method as M;
    use std::sync::Arc;
    use tokio::sync::{Notify, mpsc};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let release_first_task = Arc::new(Notify::new());
    let first_task = release_first_task.clone();
    let (observed, mut requests) = mpsc::channel::<Value>(4);
    let provider = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let observed = observed.clone();
            let first_task = first_task.clone();
            async move {
                let task: Value =
                    serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                observed.send(body).await.unwrap();
                let summary = if task["taskId"] == "prepare" {
                    first_task.notified().await;
                    "Predecessor result with fixture-workflow-key"
                } else {
                    "Completed the approved task"
                };
                let report = json!({
                    "taskId":task["taskId"], "attemptId":task["attemptId"], "status":"completed",
                    "summary":summary, "changedFiles":[], "artifacts":[],
                });
                let chunk = json!({"choices":[{"index":0,"delta":{"content":report.to_string()},"finish_reason":"stop"}]});
                ([ ("content-type", "text/event-stream") ], format!("data: {chunk}\n\ndata: [DONE]\n\n"))
            }
        }),
    );
    let model = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let call = |method, path: String, token: &str, body: Option<Value>| {
        let request = client
            .request(method, format!("{}{path}", gateway.base))
            .bearer_auth(token);
        async move {
            let request = match body {
                Some(body) => request.json(&body),
                None => request,
            };
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            (status, response.json::<Value>().await.unwrap())
        }
    };
    let (status, settings) = call(
        M::PATCH,
        "/api/auth/settings".into(),
        &owner,
        Some(json!({
            "chat_provider":"jait", "jait_backend":"openai", "selected_model":"fixture-default",
            "api_keys":{"OPENAI_API_KEY":"fixture-workflow-key", "OPENAI_BASE_URL":endpoint},
        })),
    )
    .await;
    assert_eq!(status, 200, "{settings}");
    let profile = |name, persona, model, paused| {
        json!({
            "name":name, "persona":persona, "model":model, "role":"Reviewer", "avatar":"Nova",
            "providerId":"jait", "paused":paused, "skillIds":[], "repositoryIds":[], "allowedTools":["file.read"],
            "schedule":{"kind":"adaptive","rules":""}, "notificationChannels":[], "notificationEvents":[],
        })
    };
    for (token, id, name, paused) in [
        (&other, "foreign-agent", "Private reviewer", false),
        (&owner, "paused-agent", "Paused reviewer", true),
        (&owner, "saved-agent", "Evidence reviewer", false),
    ] {
        let (status, saved) = call(
            M::PUT,
            format!("/api/persona-agents/{id}"),
            token,
            Some(profile(
                name,
                "Quote the source.",
                "fixture-saved-model",
                paused,
            )),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
    }
    let (status, repo) = call(
        M::POST,
        "/api/repos".into(),
        &owner,
        Some(json!({"name":"Plan fixture", "localPath":gateway.directory})),
    )
    .await;
    assert_eq!(status, 200, "{repo}");
    let plans = format!("/api/repos/{}/plans", repo["repo"]["id"].as_str().unwrap());
    let create_plan = |tasks: Value| {
        let pending = call(
            M::POST,
            plans.clone(),
            &owner,
            Some(json!({"title":"Saved agent", "tasks":tasks})),
        );
        async move {
            let (status, plan) = pending.await;
            assert_eq!(status, 201, "{plan}");
            format!("/api/plans/{}/runs", plan["plan"]["id"].as_str().unwrap())
        }
    };
    let verification = json!([
        {"id":"notes","label":"Check notes","check":{"kind":"artifact","path":"notes.txt"}},
    ]);
    for (agent, code, message) in [
        (
            "missing-agent",
            "agent_unavailable",
            "agent missing-agent: not found among your saved agents",
        ),
        (
            "foreign-agent",
            "agent_unavailable",
            "agent foreign-agent: not found among your saved agents",
        ),
        (
            "paused-agent",
            "agent_unavailable",
            "agent paused-agent: Paused reviewer is paused; resume the agent before running the plan",
        ),
        (
            "!invalid",
            "invalid_worker",
            "worker agentId must be a saved agent id from the Agents page",
        ),
    ] {
        let plan = create_plan(json!([{"id":"review","title":"Review","status":"approved",
            "resources":{}, "worker":{"kind":"agent","agentId":agent}, "verification":verification}]))
        .await;
        let (status, error) = call(M::POST, plan, &owner, Some(json!({}))).await;
        assert_eq!(status, 400, "{error}");
        assert_eq!(
            error["issues"],
            json!([{"code":code,"taskId":"review","message":message}])
        );
    }
    let plan_without_resources = create_plan(json!([
        {"id":"review","title":"Review","status":"approved", "verification":verification,
            "worker":{"kind":"agent","agentId":"saved-agent"}},
    ]))
    .await;
    let (status, error) = call(M::POST, plan_without_resources, &owner, Some(json!({}))).await;
    assert_eq!(status, 501, "{error}");
    let plan_without_checks = create_plan(json!([
        {"id":"review","title":"Review","status":"approved", "resources":{},
            "worker":{"kind":"agent","agentId":"saved-agent"}},
    ]))
    .await;
    let (status, error) = call(M::POST, plan_without_checks, &owner, Some(json!({}))).await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["issues"][0]["code"], "missing_verification");
    let plan = create_plan(json!([
        {"id":"prepare","title":"Prepare","status":"approved","resources":{},"verification":verification},
        {"id":"review","title":"Review","status":"approved","resources":{},"tools":[],"dependsOn":["prepare"],
            "verification":verification, "worker":{"kind":"agent","agentId":"saved-agent","name":"Forged reviewer","base":{"kind":"jait","model":"forged-model"}}},
    ])).await;
    let (status, started) = call(M::POST, plan, &owner, Some(json!({}))).await;
    assert_eq!(status, 201, "{started}");
    let run_id = started["run"]["id"].as_str().unwrap();
    assert_eq!(
        started["run"]["tasks"][1]["workerLabel"],
        "agent:Evidence reviewer"
    );
    assert_eq!(started["run"]["tasks"][1]["tools"], json!([]));
    let first = tokio::time::timeout(Duration::from_secs(8), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first["model"], "fixture-default");
    let (status, saved) = call(
        M::PUT,
        "/api/persona-agents/saved-agent".into(),
        &owner,
        Some(profile(
            "Updated reviewer",
            "An updated persona.",
            "fixture-updated-model",
            false,
        )),
    )
    .await;
    assert_eq!(status, 200, "{saved}");
    release_first_task.notify_one();
    let second = tokio::time::timeout(Duration::from_secs(8), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second["model"], "fixture-saved-model");
    assert!(second.get("tools").is_none());
    let task: Value =
        serde_json::from_str(second["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        task["dependencyResults"],
        json!([
            {"taskId":"prepare","summary":"Predecessor result with [redacted]","changedFiles":[],"artifacts":[]},
        ])
    );
    let instructions = second["messages"][0]["content"].as_str().unwrap();
    assert!(
        instructions.contains("You are Evidence reviewer, Reviewer, a saved agent of the owner.")
    );
    assert!(instructions.contains("Quote the source."));
    assert!(instructions.contains("You have no workspace or tools."));
    let finished = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let (status, view) =
                call(M::GET, format!("/api/plan-runs/{run_id}"), &owner, None).await;
            assert_eq!(status, 200, "{view}");
            if view["run"]["status"] != "running" {
                break view;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(finished["run"]["status"], "passed", "{finished}");
    assert_eq!(
        finished["run"]["tasks"][1]["workerLabel"],
        "agent:Evidence reviewer"
    );
    model.abort();
}

#[tokio::test]
async fn approved_text_plan_dispatch_and_cancel_through_the_binary() {
    use axum::{Json, Router, http::HeaderMap, routing::post};
    use reqwest::Method as M;
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let (requests, mut received) = tokio::sync::mpsc::channel::<Value>(8);
    let block_initial_crash_request = std::sync::Arc::new(AtomicBool::new(true));
    let model = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(body): Json<Value>| {
            let requests = requests.clone();
            let block_initial_crash_request = block_initial_crash_request.clone();
            async move {
                assert_eq!(headers["authorization"], "Bearer fixture-workflow-key");
                assert!(body.get("tools").is_none());
                let task: Value = serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
                let expected_model = if task["taskId"] == "finish" {
                    "fixture-task-model"
                } else {
                    "fixture-workflow-model"
                };
                assert_eq!(body["model"], expected_model);
                requests.send(task.clone()).await.unwrap();
                if task["title"] == "Hold"
                    || (task["taskId"] == "crash"
                        && block_initial_crash_request.swap(false, Ordering::SeqCst))
                {
                    std::future::pending::<()>().await;
                }
                let report = json!({
                    "taskId":task["taskId"], "attemptId":task["attemptId"], "status":"completed",
                    "summary":"Completed with fixture-workflow-key",
                });
                let chunk = json!({"choices":[{"index":0,"delta":{"content":report.to_string()},"finish_reason":"stop"}]});
                ([ ("content-type", "text/event-stream") ], format!("data: {chunk}\n\ndata: [DONE]\n\n"))
            }
        }),
    );
    let model = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let mut owner_socket = WsClient::connect(&gateway.base, &owner).await;
    let mut other_socket = WsClient::connect(&gateway.base, &other).await;
    let request = |base: &str, method: M, path: String, token: &str, body: Option<Value>| {
        let client = client.clone();
        let target = format!("{base}{path}");
        let token = token.to_owned();
        async move {
            let request = client.request(method, target).bearer_auth(token);
            let request = if let Some(body) = body {
                request.json(&body)
            } else {
                request
            };
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    let call = |method, path, token, body| request(&gateway.base, method, path, token, body);
    let third_owner = gateway.register_user(&client, "third", Some(&owner)).await;
    for token in [&owner, &other, &third_owner] {
        let (status, settings) = call(
            M::PATCH,
            "/api/auth/settings".into(),
            token,
            Some(json!({
                "chat_provider":"jait", "jait_backend":"openai", "selected_model":"fixture-workflow-model",
                "api_keys":{"OPENAI_API_KEY":"fixture-workflow-key", "OPENAI_BASE_URL":endpoint},
            })),
        )
        .await;
        assert_eq!(status, 200, "{settings}");
        assert_eq!(settings["selected_model"], "fixture-workflow-model");
    }
    let repository_root = gateway.directory.join("workflow-repo");
    std::fs::create_dir(&repository_root).unwrap();
    let (status, repository) = call(
        M::POST,
        "/api/repos".into(),
        &owner,
        Some(json!({
            "name":"workflow-fixture", "localPath":repository_root,
        })),
    )
    .await;
    assert_eq!(status, 200, "{repository}");
    let plans = format!(
        "/api/repos/{}/plans",
        repository["repo"]["id"].as_str().unwrap()
    );
    let create_plan = |task: Value| {
        let request = call(
            M::POST,
            plans.clone(),
            &owner,
            Some(json!({"title":"Workflow", "tasks":[task]})),
        );
        async move {
            let (status, plan) = request.await;
            assert_eq!(status, 201, "{plan}");
            format!("/api/plans/{}/runs", plan["plan"]["id"].as_str().unwrap())
        }
    };
    let proposed =
        create_plan(json!({"id":"draft","title":"Wait","status":"proposed","resources":{}})).await;
    let (status, refused) = call(M::POST, proposed.clone(), &owner, Some(json!({}))).await;
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["issues"][0]["code"], "task_not_approved");
    let unsupported = create_plan(json!({"id":"scoped","title":"Write","status":"approved","worker":{"kind":"acp","providerId":"codex"},"resources":{"writes":["out.txt"]}})).await;
    assert_eq!(
        call(M::POST, unsupported, &owner, Some(json!({}))).await.0,
        501
    );

    let held = create_plan(
        json!({"id":"held","title":"Hold","status":"approved","resources":{},"maxAttempts":1}),
    )
    .await;
    assert_eq!(
        call(M::POST, held.clone(), &other, Some(json!({}))).await.0,
        404
    );
    for (body, message) in [
        (None, "body must be object"),
        (
            Some(json!({"maxWorkers": null})),
            "body/maxWorkers must be >= 1",
        ),
        (
            Some(json!({"maxWorkers": "9"})),
            "body/maxWorkers must be <= 8",
        ),
        (
            Some(json!({"maxWorkers": [2.5]})),
            "body/maxWorkers must be integer",
        ),
        (
            Some(json!({"maxWorkers": [[2]]})),
            "body/maxWorkers must be integer",
        ),
        (
            Some(json!({"maxWorkers": ""})),
            "body/maxWorkers must be integer",
        ),
    ] {
        let (status, error) = call(M::POST, held.clone(), &owner, body).await;
        assert_eq!(status, 400, "{error}");
        assert_eq!(
            error,
            json!({
                "statusCode": 400, "code": "FST_ERR_VALIDATION", "error": "Bad Request", "message": message,
            })
        );
    }
    let (status, error) = call(
        M::POST,
        held.clone(),
        &owner,
        Some(json!({"maxWorkers":"Infinity"})),
    )
    .await;
    assert_eq!(status, 400, "{error}");
    assert_eq!(error["issues"][0]["code"], "invalid_workers");
    let (status, error) = call(
        M::POST,
        held.clone(),
        &other,
        Some(json!({"maxWorkers":"1"})),
    )
    .await;
    assert_eq!(status, 404, "{error}");
    let (status, error) = call(
        M::POST,
        held.clone(),
        "invalid",
        Some(json!({"maxWorkers":0})),
    )
    .await;
    assert_eq!(status, 401, "{error}");
    let (status, run) = call(
        M::POST,
        held.clone(),
        &owner,
        Some(json!({"maxWorkers":["0x1"],"extra":true})),
    )
    .await;
    assert_eq!(status, 201, "{run}");
    assert_eq!(run["run"]["maxWorkers"], 1);
    assert_eq!(run["run"].get("originSessionId"), Some(&Value::Null));
    assert_eq!(run["run"].get("integrationBranch"), Some(&Value::Null));
    assert_eq!(run["run"]["tasks"][0]["workerLabel"], "jait");
    assert_eq!(run["run"]["tasks"][0]["tools"], json!([]));
    let held_run = format!("/api/plan-runs/{}", run["run"]["id"].as_str().unwrap());
    let first = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first["taskId"], "held");
    let held_changed = json!({"runId":run["run"]["id"],"planId":run["run"]["planId"]});
    for checkpoint in ["run creation", "worker claim"] {
        let event = owner_socket
            .until("plan.run.changed", Duration::from_secs(5))
            .await
            .unwrap_or_else(|| panic!("missing plan.run.changed for {checkpoint}"));
        assert_eq!(event["sessionId"], "");
        assert_eq!(event["payload"], held_changed);
    }
    let cancel = format!("{held_run}/cancel");
    assert_eq!(call(M::POST, cancel, &other, None).await.0, 404);
    let owner_session = plan_tool_session(&gateway, &client, &owner).await;
    let other_session = plan_tool_session(&gateway, &client, &other).await;
    let control = json!({"runId":held_run.rsplit('/').next().unwrap(),"reason":"  Stopping the fixture worker  "});
    let denied = approve_plan_tool(
        &gateway,
        &client,
        &other,
        &other_session,
        "plan.run.cancel",
        control.clone(),
        None,
    )
    .await;
    assert_eq!(denied["ok"], false, "{denied}");
    assert_eq!(denied["message"], "run not found");
    let stopped = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &owner_session,
        "plan.run.cancel",
        control,
        Some("running"),
    )
    .await;
    assert_eq!(stopped["ok"], true, "{stopped}");
    assert_eq!(stopped["data"]["status"], "cancelled");
    assert_eq!(stopped["data"]["error"], "Stopping the fixture worker");
    let (status, run) = call(M::GET, held_run.clone(), &owner, None).await;
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["run"]["status"], "cancelled");
    assert_eq!(run["run"]["error"], "Stopping the fixture worker");
    let cancelled = owner_socket
        .until("plan.run.changed", Duration::from_secs(5))
        .await
        .expect("a committed cancellation changes the run");
    assert_eq!(cancelled["payload"], held_changed);
    assert!(
        other_socket
            .until("plan.run.changed", Duration::from_millis(250))
            .await
            .is_none()
    );
    let (_, history) = call(
        M::GET,
        format!("{held_run}/tasks/held/attempts"),
        &owner,
        None,
    )
    .await;
    assert_eq!(history["attempts"][0]["state"], "cancelled");
    assert_eq!(history["attempts"][0]["id"], first["attemptId"]);

    let verification_command = "printf verified > gate-proof.txt";
    #[cfg(unix)]
    {
        let external_file = gateway.directory.join("outside-artifact.txt");
        std::fs::write(&external_file, "outside repository").unwrap();
        std::os::unix::fs::symlink(external_file, repository_root.join("unsafe-artifact")).unwrap();
    }
    let invalid_artifact = create_plan(json!({
        "id":"invalid-artifact", "title":"Invalid artifact", "status":"approved", "resources":{},
        "verification":[{"id":"escape", "label":"Escape", "check":{"kind":"artifact", "path":"../outside-artifact.txt"}}],
    }))
    .await;
    let (status, invalid) = call(M::POST, invalid_artifact, &owner, Some(json!({}))).await;
    assert_eq!(status, 400, "{invalid}");
    assert_eq!(invalid["issues"][0]["code"], "invalid_verification");
    let finish = create_plan(json!({
        "id":"finish", "title":"Finish", "status":"approved", "description":"Summarize text", "resources":{},
        "worker":{"kind":"jait","backend":"openai","model":"fixture-task-model"},
        "verification":[
            {"kind":"command", "label":"repo check", "command":verification_command},
            {"id":"optional-check", "label":"Optional check", "required":false,
                "check":{"kind":"command", "command":"printf optional > optional-proof.txt", "timeoutSeconds":5.0}},
            {"id":"artifact", "label":"Proof file", "check":{"kind":"artifact", "path":"./gate-proof.txt"}},
            {"id":"unsafe-artifact", "label":"Unsafe file", "required":false,
                "check":{"kind":"artifact", "path":"unsafe-artifact"}},
        ],
    }))
    .await;
    let plan_id = |path: &str| path.split('/').nth(3).unwrap().to_owned();
    let start_input = json!({"planId":plan_id(&finish),"maxWorkers":3});
    for (token, session, input, message) in [
        (
            &other,
            &other_session,
            start_input.clone(),
            "plan not found",
        ),
        (
            &owner,
            &owner_session,
            json!({"planId":plan_id(&finish),"maxWorkers":9}),
            "maxWorkers must be an integer from 1 to 8",
        ),
    ] {
        let denied = approve_plan_tool(
            &gateway,
            &client,
            token,
            session,
            "plan.run.start",
            input,
            None,
        )
        .await;
        assert_eq!(denied["ok"], false, "{denied}");
        assert_eq!(denied["message"], message);
    }
    let unapproved = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &owner_session,
        "plan.run.start",
        json!({"planId":plan_id(&proposed)}),
        None,
    )
    .await;
    assert_eq!(unapproved["ok"], false, "{unapproved}");
    assert_eq!(unapproved["message"], refused["error"]);
    let started = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &owner_session,
        "plan.run.start",
        start_input,
        None,
    )
    .await;
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["message"], "Plan run started");
    assert_eq!(started["data"]["maxWorkers"], 3);
    assert_eq!(started["data"]["originSessionId"], owner_session);
    assert_eq!(
        started["data"]["tasks"][0]["workerLabel"],
        "jait:fixture-task-model"
    );
    let finish_id = started["data"]["id"].as_str().unwrap();
    let finished_run = format!("/api/plan-runs/{finish_id}");
    // This arrives while the first fixture response is still pending, so cancelling
    // the persisted attempt also freed the actual provider slot.
    let second = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second["taskId"], "finish");
    let workflow_session = format!("workflow:{finish_id}");
    let wait_for_approval = |previous: Option<String>| {
        let session = &workflow_session;
        let call = &call;
        let owner = &owner;
        tokio::time::timeout(Duration::from_secs(5), async move {
            loop {
                let (status, pending) =
                    call(M::GET, "/api/consent/pending".into(), owner, None).await;
                assert_eq!(status, 200, "{pending}");
                if let Some(request) =
                    pending["requests"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|request| {
                            request["sessionId"] == *session
                                && request["id"].as_str() != previous.as_deref()
                        })
                {
                    assert_eq!(request["toolName"], "terminal.run");
                    return request["id"].as_str().unwrap().to_owned();
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
    };
    let approval_id = wait_for_approval(None)
        .await
        .expect("an approved plan must still request command consent");
    let origin_path = format!("/api/consent/pending/{owner_session}");
    let (status, pending) = call(M::GET, origin_path.clone(), &owner, None).await;
    assert_eq!(status, 200, "{pending}");
    assert!(
        pending["requests"]
            .as_array()
            .unwrap()
            .iter()
            .any(|request| {
                request["id"] == approval_id
                    && request["sessionId"] == workflow_session
                    && request["originSessionId"] == owner_session
            }),
        "{pending}"
    );
    assert_eq!(call(M::GET, origin_path, &other, None).await.0, 404);
    let proof = repository_root.join("gate-proof.txt");
    assert!(!proof.exists());
    let mobile_pending = "/api/mobile/consent/pending".to_owned();
    for (token, visible) in [(&owner, true), (&other, false)] {
        let (status, pending) = call(M::GET, mobile_pending.clone(), token, None).await;
        assert_eq!(status, 200, "{pending}");
        assert_eq!(
            pending["requests"]
                .as_array()
                .unwrap()
                .iter()
                .any(|request| {
                    request["id"] == approval_id && request["sessionId"] == workflow_session
                }),
            visible,
            "{pending}"
        );
    }
    let approve = format!("/api/mobile/consent/{approval_id}/approve");
    let (status, denied) = call(M::POST, approve.clone(), &other, None).await;
    assert_eq!(status, 404, "{denied}");
    assert!(!proof.exists());
    let (status, approved) = call(M::POST, approve, &owner, None).await;
    assert_eq!(approved, json!({"ok":true}));
    assert_eq!(status, 200, "{approved}");
    let optional_id = wait_for_approval(Some(approval_id))
        .await
        .expect("an optional gate still requests command consent");
    let (status, rejected) = call(
        M::POST,
        format!("/api/mobile/consent/{optional_id}/reject"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, 200, "{rejected}");
    let completed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, value) = call(M::GET, finished_run.clone(), &owner, None).await;
            assert_eq!(status, 200, "{value}");
            if value["run"]["status"] != "running" {
                break value;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed["run"]["status"], "passed", "{completed}");
    let finished_changed = json!({"runId":run["run"]["id"],"planId":run["run"]["planId"]});
    for checkpoint in ["run creation", "worker claim", "worker finish"] {
        let event = owner_socket
            .until("plan.run.changed", Duration::from_secs(5))
            .await
            .unwrap_or_else(|| panic!("missing plan.run.changed for {checkpoint}"));
        assert_eq!(event["payload"], finished_changed);
    }
    assert_eq!(
        completed["run"]["tasks"][0]["result"]["summary"],
        "Completed with [redacted]"
    );
    let (_, history) = call(
        M::GET,
        format!("{finished_run}/tasks/finish/attempts"),
        &owner,
        None,
    )
    .await;
    assert_eq!(history["attempts"][0]["state"], "passed");
    let outcomes = history["attempts"][0]["verification"].as_array().unwrap();
    assert_eq!(outcomes.len(), 4);
    assert_eq!(
        outcomes[0],
        json!({
            "label":"repo check", "command":verification_command, "passed":true,
            "exitCode":0, "output":"Command completed (exit code 0)",
        })
    );
    assert_eq!(outcomes[1]["gateId"], "optional-check");
    assert_eq!(outcomes[1]["label"], "Optional check");
    assert_eq!(outcomes[1]["required"], false);
    assert_eq!(outcomes[1]["passed"], false);
    assert!(
        outcomes[1]["detail"]
            .as_str()
            .is_some_and(|detail| !detail.is_empty())
    );
    assert_eq!(
        outcomes[2],
        json!({
            "gateId":"artifact", "label":"Proof file", "required":true, "passed":true,
            "detail":"artifact file exists in the repository",
        })
    );
    let unsafe_detail = if cfg!(unix) {
        "file resolves outside the repository"
    } else {
        "artifact could not be verified"
    };
    assert_eq!(
        outcomes[3],
        json!({
            "gateId":"unsafe-artifact", "label":"Unsafe file", "required":false, "passed":false,
            "detail":unsafe_detail,
        })
    );
    assert!(!repository_root.join("optional-proof.txt").exists());
    assert_eq!(std::fs::read_to_string(proof).unwrap(), "verified");
    assert!(!gateway.directory.join("gate-proof.txt").exists());
    assert_eq!(history["attempts"][0]["id"], second["attemptId"]);

    let (status, run) = call(M::POST, held, &owner, Some(json!({}))).await;
    assert_eq!(status, 201, "{run}");
    let halted_run = format!("/api/plan-runs/{}", run["run"]["id"].as_str().unwrap());
    let third = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(third["taskId"], "held");
    let (status, outcome) = call(
        M::POST,
        "/api/agent-control/halt".into(),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{outcome}");
    assert_eq!(call(M::POST, finish, &owner, Some(json!({}))).await.0, 409);
    let interrupted = || async {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let (_, value) = call(M::GET, halted_run.clone(), &owner, None).await;
                if value["run"]["status"] != "running" {
                    assert_eq!(value["run"]["status"], "interrupted", "{value}");
                    assert_eq!(value["run"]["paused"], true);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .unwrap();
    };
    interrupted().await;
    let resume = format!("{halted_run}/resume");
    let decide =
        |decision, note| json!({"decisions":[{"taskId":"held","decision":decision,"note":note}]});
    let retry = decide("retry", "Inspected the interrupted text request");
    assert_eq!(
        call(M::POST, resume.clone(), &other, Some(retry.clone()))
            .await
            .0,
        404
    );
    assert_eq!(
        call(M::POST, resume.clone(), &owner, Some(retry.clone()))
            .await
            .0,
        409
    );
    assert_eq!(
        call(
            M::POST,
            "/api/agent-control/resume".into(),
            &owner,
            Some(json!({}))
        )
        .await
        .0,
        200
    );
    assert_eq!(
        call(M::POST, resume.clone(), &owner, Some(json!({})))
            .await
            .0,
        409
    );
    assert_eq!(
        call(
            M::POST,
            resume.clone(),
            &owner,
            Some(decide("retry", "   "))
        )
        .await
        .0,
        409
    );
    let (status, resumed) = call(M::POST, resume.clone(), &owner, Some(retry.clone())).await;
    assert_eq!(status, 200, "{resumed}");
    assert_eq!(resumed["run"]["status"], "running");
    assert_eq!(resumed["run"]["paused"], false);
    let fourth = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fourth["taskId"], "held");
    assert_ne!(fourth["attemptId"], third["attemptId"]);
    assert_eq!(
        call(
            M::POST,
            "/api/agent-control/halt".into(),
            &owner,
            Some(json!({}))
        )
        .await
        .0,
        200
    );
    interrupted().await;
    assert_eq!(
        call(
            M::POST,
            "/api/agent-control/resume".into(),
            &owner,
            Some(json!({}))
        )
        .await
        .0,
        200
    );
    let (status, refused) = call(M::POST, resume.clone(), &owner, Some(retry)).await;
    assert_eq!(status, 409, "{refused}");
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .contains("no attempts left")
    );
    let (status, closed) = call(
        M::POST,
        resume,
        &owner,
        Some(decide("fail", "Inspected both attempts")),
    )
    .await;
    assert_eq!(status, 200, "{closed}");
    assert_eq!(closed["run"]["status"], "failed");
    assert_eq!(closed["run"]["paused"], false);
    assert_eq!(
        closed["run"]["tasks"][0]["lastError"],
        "failed after inspection: Inspected both attempts"
    );
    let (status, history) = call(
        M::GET,
        format!("{halted_run}/tasks/held/attempts"),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, 200, "{history}");
    assert_eq!(history["attempts"].as_array().unwrap().len(), 2);
    for (index, attempt) in [third, fourth].into_iter().enumerate() {
        assert_eq!(history["attempts"][index]["id"], attempt["attemptId"]);
        assert_eq!(history["attempts"][index]["state"], "interrupted");
    }

    let crash_plan = create_plan(json!({
        "id":"crash", "title":"Crash recovery", "status":"approved",
        "resources":{}, "maxAttempts":2,
    }))
    .await;
    let (status, run) = call(M::POST, crash_plan, &owner, Some(json!({}))).await;
    assert_eq!(status, 201, "{run}");
    let crash_run = format!("/api/plan-runs/{}", run["run"]["id"].as_str().unwrap());
    let attempts = format!("{crash_run}/tasks/crash/attempts");
    let active = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(active["taskId"], "crash");
    let (status, history) = call(M::GET, attempts.clone(), &owner, None).await;
    assert_eq!(status, 200, "{history}");
    assert_eq!(history["attempts"][0]["id"], active["attemptId"]);
    assert_eq!(history["attempts"][0]["state"], "running");

    gateway.restart();
    let call = |method, path, token, body| request(&gateway.base, method, path, token, body);
    let (status, recovered) = call(M::GET, crash_run.clone(), &owner, None).await;
    assert_eq!(status, 200, "{recovered}");
    assert_eq!(recovered["run"]["status"], "interrupted");
    assert_eq!(recovered["run"]["paused"], true);
    assert_eq!(recovered["run"]["tasks"][0]["state"], "interrupted");
    assert_eq!(call(M::GET, crash_run.clone(), &other, None).await.0, 404);
    let resume = format!("{crash_run}/resume");
    assert_eq!(
        call(M::POST, resume.clone(), &owner, Some(json!({})))
            .await
            .0,
        409
    );
    assert!(received.try_recv().is_err());

    let run_id = crash_run.rsplit('/').next().unwrap();
    let without_decisions = approve_plan_tool(
        &gateway,
        &client,
        &owner,
        &owner_session,
        "plan.run.resume",
        json!({"runId":run_id}),
        Some("interrupted"),
    )
    .await;
    assert_eq!(without_decisions["ok"], false, "{without_decisions}");
    assert!(
        without_decisions["message"]
            .as_str()
            .unwrap()
            .contains("crash")
    );
    assert!(received.try_recv().is_err());
    let resumed = approve_plan_tool(&gateway, &client, &owner, &owner_session, "plan.run.resume", json!({
        "runId":run_id, "decisions":[{"taskId":"crash", "decision":"retry", "note":"Reviewed interrupted worker"}],
    }), Some("interrupted")).await;
    assert_eq!(resumed["ok"], true, "{resumed}");
    assert_eq!(resumed["data"]["paused"], false);
    let retried = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retried["taskId"], "crash");
    assert_ne!(retried["attemptId"], active["attemptId"]);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, run) = call(M::GET, crash_run.clone(), &owner, None).await;
            assert_eq!(status, 200, "{run}");
            if run["run"]["status"] != "running" {
                assert_eq!(run["run"]["status"], "passed", "{run}");
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let (status, history) = call(M::GET, attempts, &owner, None).await;
    assert_eq!(status, 200, "{history}");
    assert_eq!(history["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(history["attempts"][0]["id"], active["attemptId"]);
    assert_eq!(history["attempts"][0]["state"], "interrupted");
    assert_eq!(history["attempts"][1]["id"], retried["attemptId"]);
    assert_eq!(history["attempts"][1]["state"], "passed");
    assert!(received.try_recv().is_err());

    let (status, plan) = call(
        M::POST,
        plans,
        &owner,
        Some(json!({
            "title":"Halt with ready work",
            "tasks":[
                {"id":"first", "title":"Hold", "status":"approved"},
                {"id":"next", "title":"Next", "status":"approved"},
            ],
        })),
    )
    .await;
    assert_eq!(status, 201, "{plan}");
    let plan_id = plan["plan"]["id"].as_str().unwrap();
    let (status, run) = call(
        M::POST,
        format!("/api/plans/{plan_id}/runs"),
        &owner,
        Some(json!({"maxWorkers":1})),
    )
    .await;
    assert_eq!(status, 201, "{run}");
    let run_id = run["run"]["id"].as_str().unwrap();
    let run_path = format!("/api/plan-runs/{run_id}");
    let first = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first["taskId"], "first");
    let agent_control = |action| {
        call(
            M::POST,
            format!("/api/agent-control/{action}"),
            &owner,
            Some(json!({})),
        )
    };
    assert_eq!(agent_control("halt").await.0, 200);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, run) = call(M::GET, run_path.clone(), &owner, None).await;
            assert_eq!(status, 200, "{run}");
            if run["run"]["tasks"][0]["state"] == "interrupted" {
                assert_eq!(run["run"]["status"], "interrupted", "{run}");
                assert_eq!(run["run"]["paused"], true, "{run}");
                assert_eq!(run["run"]["tasks"][1]["state"], "ready", "{run}");
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(agent_control("resume").await.0, 200);
    let resume_path = format!("{run_path}/resume");
    assert_eq!(
        call(M::POST, resume_path.clone(), &owner, Some(json!({})))
            .await
            .0,
        409
    );
    assert!(received.try_recv().is_err());
    let (status, run) = call(M::POST, resume_path, &owner, Some(json!({
        "decisions":[{"taskId":"first", "decision":"fail", "note":"Reviewed interrupted worker"}],
    }))).await;
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["run"]["paused"], false, "{run}");
    let next = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next["taskId"], "next");

    let (status, plan) = call(
        M::POST,
        format!(
            "/api/repos/{}/plans",
            repository["repo"]["id"].as_str().unwrap()
        ),
        &owner,
        Some(json!({
            "title":"Bounded concurrent text work",
            "tasks":[
                {"id":"first-active", "title":"Hold", "status":"approved"},
                {"id":"second-active", "title":"Hold", "status":"approved"},
                {"id":"capacity-wait", "title":"Wait for capacity", "status":"approved"},
            ],
        })),
    )
    .await;
    assert_eq!(status, 201, "{plan}");
    let (status, run) = call(
        M::POST,
        format!("/api/plans/{}/runs", plan["plan"]["id"].as_str().unwrap()),
        &owner,
        Some(json!({"maxWorkers":3})),
    )
    .await;
    assert_eq!(status, 201, "{run}");
    let run_path = format!("/api/plan-runs/{}", run["run"]["id"].as_str().unwrap());
    let started = tokio::time::timeout(Duration::from_secs(5), async {
        let first = received.recv().await.unwrap();
        let second = received.recv().await.unwrap();
        [first, second]
    })
    .await
    .unwrap();
    let mut started = started
        .each_ref()
        .map(|request| request["taskId"].as_str().unwrap());
    started.sort_unstable();
    assert_eq!(started, ["first-active", "second-active"]);
    assert!(
        tokio::time::timeout(Duration::from_millis(250), received.recv())
            .await
            .is_err()
    );
    let start_owned_run = async |token: &str, name: &str, tasks: Value| {
        let root = gateway.directory.join(name);
        std::fs::create_dir(&root).unwrap();
        let (status, repo) = request(
            &gateway.base,
            M::POST,
            "/api/repos".into(),
            token,
            Some(json!({"name":name, "localPath":root})),
        )
        .await;
        assert_eq!(status, 200, "{repo}");
        let repo_id = repo["repo"]["id"].as_str().unwrap();
        let (status, plan) = request(
            &gateway.base,
            M::POST,
            format!("/api/repos/{repo_id}/plans"),
            token,
            Some(json!({"title":"Capacity fixture", "tasks":tasks})),
        )
        .await;
        assert_eq!(status, 201, "{plan}");
        let plan_id = plan["plan"]["id"].as_str().unwrap();
        let (status, run) = request(
            &gateway.base,
            M::POST,
            format!("/api/plans/{plan_id}/runs"),
            token,
            Some(json!({"maxWorkers":2})),
        )
        .await;
        assert_eq!(status, 201, "{run}");
        format!("/api/plan-runs/{}", run["run"]["id"].as_str().unwrap())
    };
    let other_run = start_owned_run(
        &other,
        "other-workflow",
        json!([
            {"id":"other-first", "title":"Hold", "status":"approved"},
            {"id":"other-second", "title":"Hold", "status":"approved"},
        ]),
    )
    .await;
    let mut other_started = tokio::time::timeout(Duration::from_secs(5), async {
        [
            received.recv().await.unwrap(),
            received.recv().await.unwrap(),
        ]
    })
    .await
    .unwrap()
    .map(|task| task["taskId"].as_str().unwrap().to_owned());
    other_started.sort_unstable();
    assert_eq!(other_started, ["other-first", "other-second"]);

    let global_wait = start_owned_run(
        &third_owner,
        "third-workflow",
        json!([{"id":"global-wait", "title":"Wait for global capacity", "status":"approved"}]),
    )
    .await;
    assert!(
        tokio::time::timeout(Duration::from_millis(250), received.recv())
            .await
            .is_err()
    );
    let (status, run) = call(M::GET, global_wait, &third_owner, None).await;
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["run"]["tasks"][0]["state"], "ready", "{run}");
    assert_eq!(agent_control("halt").await.0, 200);
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, run) = call(M::GET, run_path.clone(), &owner, None).await;
            assert_eq!(status, 200, "{run}");
            if run["run"]["status"] == "interrupted" {
                let tasks = run["run"]["tasks"].as_array().unwrap();
                assert_eq!(tasks[0]["state"], "interrupted", "{run}");
                assert_eq!(tasks[1]["state"], "interrupted", "{run}");
                assert_eq!(tasks[2]["state"], "ready", "{run}");
                assert_eq!(run["run"]["paused"], true, "{run}");
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let admitted = tokio::time::timeout(Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admitted["taskId"], "global-wait");
    let (status, run) = call(M::GET, other_run.clone(), &other, None).await;
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["run"]["status"], "running", "{run}");
    for task in run["run"]["tasks"].as_array().unwrap() {
        assert_eq!(task["state"], "running", "{run}");
    }
    assert_eq!(
        call(
            M::POST,
            format!("{other_run}/cancel"),
            &other,
            Some(json!({}))
        )
        .await
        .0,
        200
    );
    model.abort();
}
