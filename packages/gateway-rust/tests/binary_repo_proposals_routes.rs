//! Repository routes through the production binary.
use reqwest::Method;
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
            .join("../../.jait/artifacts/binary-proposals-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .env("LLM_PROVIDER", "openai")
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
async fn repository_todos_and_proposal_aliases_are_owner_scoped() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let owner = response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let response = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let invitation = response.json::<Value>().await.unwrap()["invitation"].clone();
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"owner-pass-123", "invitation":invitation}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let other = response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let response = client
        .post(url("/api/repos"))
        .bearer_auth(&owner)
        .json(
            &json!({"name":"Repo", "localPath": gateway.directory.join("repo").to_string_lossy()}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let repo = response.json::<Value>().await.unwrap()["repo"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let todos = format!("/api/repos/{repo}/todos");
    let proposals = format!("/api/repos/{repo}/proposals");
    let response = client.get(url(&todos)).send().await.unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .post(url(&proposals))
        .bearer_auth(&other)
        .json(&json!({"message":"unauthorized"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .post(url(&format!("{todos}/generate")))
        .bearer_auth(&other)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .post(url(&todos))
        .bearer_auth(&owner)
        .json(&json!({"message":"  Fix bug  ", "tags":[" Bug ","bug","UX"], "priority":"high"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let created = response.json::<Value>().await.unwrap();
    let id = created["todo"]["id"].as_str().unwrap();
    assert_eq!(created["todo"]["message"], "Fix bug");
    assert_eq!(created["todo"]["priority"], "high");
    assert_eq!(
        serde_json::from_str::<Value>(created["todo"]["tags"].as_str().unwrap()).unwrap(),
        json!(["bug", "ux"])
    );
    let response = client
        .get(url(&proposals))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let list = response.json::<Value>().await.unwrap();
    assert_eq!(list["proposals"][0]["id"], id);
    for path in [&todos, &proposals] {
        let response = client
            .get(url(path))
            .bearer_auth(&other)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
    }
    let alias = format!("/api/repo-proposals/{id}");
    let todo = format!("/api/jait-todos/{id}");
    let response = client
        .patch(url(&alias))
        .bearer_auth(&other)
        .json(&json!({"status":"done"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .delete(url(&todo))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .patch(url(&alias))
        .bearer_auth(&owner)
        .json(&json!({"status":"invalid"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let response = client
        .patch(url(&alias))
        .bearer_auth(&owner)
        .json(&json!({"status":"done"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap()["proposal"]["status"],
        "done"
    );
    // POST /api/repos/:repoId/proposals creates a proposal for the owner. DELETE /api/repo-proposals/:id
    // removes it for the owner; a non-owner gets the same 404 as the other owner-scoped routes.
    let response = client
        .post(url(&proposals))
        .bearer_auth(&owner)
        .json(&json!({"message":"Write the changelog"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 201);
    let extra = response.json::<Value>().await.unwrap()["proposal"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let extra_alias = format!("/api/repo-proposals/{extra}");
    let response = client
        .delete(url(&extra_alias))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .delete(url(&extra_alias))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap(), json!({"ok": true}));
    let response = client
        .post(url(&format!("{todos}/generate")))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert_eq!(
        response.json::<Value>().await.unwrap()["error"],
        "No API key configured. Set an OpenAI API key in settings."
    );
    let response = client
        .delete(url(&todo))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let response = client
        .get(url(&todos))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.json::<Value>().await.unwrap()["todos"], json!([]));

    let repo_path = gateway.directory.join("repo");
    std::fs::create_dir(&repo_path).unwrap();
    for args in [
        &["init", "--initial-branch=main"][..],
        &[
            "-c",
            "user.name=Todo Test",
            "-c",
            "user.email=todo@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "Fixture",
        ],
    ] {
        let output = Command::new("git")
            .current_dir(&repo_path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = tokio::spawn(async move {
        let routes = axum::Router::new().route("/v1/chat/completions", axum::routing::post(|| async {
            ([("content-type", "text/event-stream")], concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"Done\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            ))
        }));
        axum::serve(listener, routes).await.unwrap();
    });
    client
        .patch(url("/api/auth/settings"))
        .bearer_auth(&owner)
        .json(&json!({
            "api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"test-key"},
            "selected_model":"test-model"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let created: Value = client
        .post(url(&todos))
        .bearer_auth(&owner)
        .json(&json!({"message":"Deliver the assigned Todo"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["todo"]["id"].as_str().unwrap();
    let todo = format!("/api/jait-todos/{id}");
    let response = client
        .get(url(&todos))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        response.json::<Value>().await.unwrap()["workActionsAvailable"],
        true
    );

    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute(
            "INSERT INTO persona_agents (id,user_id,data,updated_at)
             SELECT username || '-agent',id,?1,'now' FROM users WHERE username IN ('owner','other')",
            [json!({"providerId":"jait"}).to_string()],
        )
        .unwrap();
    }
    let work = format!("{todo}/work");
    let start = format!("{todo}/start");
    let assign = |agent: &str| json!({"action":"assign","agentId":agent,"revision":0});
    for (path, body) in [
        (&work, assign("owner-agent")),
        (&start, json!({"revision":0})),
    ] {
        let response = client.post(url(path)).json(&body).send().await.unwrap();
        assert_eq!(response.status(), 401);
        let response = client
            .post(url(path))
            .bearer_auth(&other)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
    }
    let response = client
        .post(url(&work))
        .bearer_auth(&owner)
        .json(&assign("other-agent"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    let response = client
        .post(url(&work))
        .bearer_auth(&owner)
        .json(&assign("owner-agent"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let assigned = response.json::<Value>().await.unwrap();
    assert_eq!(assigned["todo"]["work"]["assigneeId"], "owner-agent");
    assert_eq!(assigned["todo"]["work"]["revision"], 1);
    for (path, body) in [
        (&work, assign("owner-agent")),
        (&start, json!({"revision":0})),
    ] {
        let response = client
            .post(url(path))
            .bearer_auth(&owner)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 409);
    }

    let response = client
        .post(url(&start))
        .bearer_auth(&owner)
        .json(&json!({"revision":1}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let started: Value = response.json().await.unwrap();
    assert_eq!(status, 200, "{started}");
    let work = &started["todo"]["work"];
    assert_eq!(started["todo"]["status"], "in_progress");
    assert_eq!(work["assigneeId"], "owner-agent");
    let thread_id = work["threadId"].as_str().unwrap();
    assert_eq!(work["attemptId"], thread_id);
    let persisted: Value = client
        .get(url(&todos))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["todos"][0]["work"]["threadId"], thread_id);
    let retried: Value = client
        .post(url(&start))
        .bearer_auth(&owner)
        .json(&json!({"revision": work["revision"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(retried["todo"]["work"]["threadId"], thread_id);
    model.abort();
}

struct TodoFixture {
    gateway: Gateway,
    client: reqwest::Client,
    owner: String,
    list_path: String,
}

impl TodoFixture {
    async fn start() -> Self {
        let gateway = Gateway::start();
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let registered = client
            .post(format!("{}/api/auth/register", gateway.base))
            .json(&json!({"username":"todo-owner", "password":"owner-pass-123"}))
            .send()
            .await
            .unwrap();
        assert_eq!(registered.status(), 200);
        let owner = registered.json::<Value>().await.unwrap()["access_token"]
            .as_str()
            .unwrap()
            .to_owned();

        let mut fixture = Self {
            gateway,
            client,
            owner,
            list_path: String::new(),
        };
        let repo = fixture
            .call(
                Method::POST,
                "/api/repos",
                Some(json!({
                    "name":"Documentation",
                    "localPath": fixture.gateway.directory.join("documentation"),
                })),
                200,
            )
            .await;
        let repo_id = repo["repo"]["id"].as_str().unwrap();
        fixture.list_path = format!("/api/repos/{repo_id}/todos");
        fixture
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>, expected: u16) -> Value {
        let mut request = self
            .client
            .request(method.clone(), format!("{}{path}", self.gateway.base))
            .bearer_auth(&self.owner);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        assert_eq!(status, expected, "{method} {path}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    async fn create(&self, body: Value) -> Value {
        self.call(Method::POST, &self.list_path, Some(body), 201)
            .await["todo"]
            .clone()
    }

    async fn list(&self) -> Value {
        self.call(Method::GET, &self.list_path, None, 200).await["todos"].clone()
    }
}

#[tokio::test]
async fn todo_partial_edits_keep_omitted_fields_and_allow_clearing_metadata() {
    let fixture = TodoFixture::start().await;
    let original = fixture
        .create(json!({
            "message":"  Review the café installation guide  ",
            "priority":"high",
            "dueDate":"2027-01-15",
            "tags":[" Documentation ", "DOCumentation", " release "],
            "sourceThreadId":"guide-review",
            "sourceThreadTitle":"Installation guide review",
        }))
        .await;
    let id = original["id"].as_str().unwrap();
    let path = format!("/api/jait-todos/{id}");
    assert_eq!(original["message"], "Review the café installation guide");
    assert_eq!(original["dueDate"], "2027-01-15");
    assert_eq!(
        serde_json::from_str::<Value>(original["tags"].as_str().unwrap()).unwrap(),
        json!(["documentation", "release"])
    );

    let renamed = fixture
        .call(
            Method::PATCH,
            &path,
            Some(json!({"message":"  Publish the café installation guide  "})),
            200,
        )
        .await;
    let renamed = &renamed["todo"];
    assert_eq!(renamed["message"], "Publish the café installation guide");
    for field in [
        "id",
        "repoId",
        "dueDate",
        "priority",
        "tags",
        "sourceThreadId",
        "sourceThreadTitle",
    ] {
        assert_eq!(renamed[field], original[field], "{field}");
    }

    for (body, error) in [
        (
            json!({"message":"  ", "priority":"low"}),
            "message must not be empty",
        ),
        (
            json!({"message":"Unexpected rewrite", "priority":"urgent"}),
            "invalid priority",
        ),
    ] {
        let rejected = fixture.call(Method::PATCH, &path, Some(body), 400).await;
        assert_eq!(rejected["error"], error);
        assert_eq!(fixture.list().await, json!([renamed]));
    }

    let cleared = fixture
        .call(
            Method::PATCH,
            &path,
            Some(json!({"dueDate":null, "tags":[], "priority":"low"})),
            200,
        )
        .await;
    let cleared = &cleared["todo"];
    assert!(cleared["dueDate"].is_null(), "{cleared}");
    assert_eq!(cleared["tags"], "[]");
    assert_eq!(cleared["priority"], "low");
    assert_eq!(cleared["sourceThreadId"], "guide-review");
    assert_eq!(cleared["sourceThreadTitle"], "Installation guide review");
    assert_eq!(fixture.list().await, json!([cleared]));
}

#[tokio::test]
async fn todo_completion_history_survives_reopen_and_ignores_repeated_completion() {
    let fixture = TodoFixture::start().await;
    let todo = fixture
        .create(json!({"message":"Publish the migration checklist"}))
        .await;
    let id = todo["id"].as_str().unwrap();
    let path = format!("/api/jait-todos/{id}");
    let proposal_path = format!("/api/repo-proposals/{id}");
    assert_eq!(todo["status"], "open");
    assert!(todo["completedAt"].is_null());
    assert_eq!(todo["completionHistory"], "[]");

    let done = fixture
        .call(Method::PATCH, &path, Some(json!({"status":"done"})), 200)
        .await;
    let done = &done["todo"];
    assert!(done["completedAt"].is_string(), "{done}");
    let reported_history =
        serde_json::from_str::<Value>(done["completionHistory"].as_str().unwrap()).unwrap();
    assert_eq!(
        reported_history,
        json!([{"completedAt":done["completedAt"], "previousStatus":"open"}])
    );

    let repeated = fixture
        .call(
            Method::PATCH,
            &proposal_path,
            Some(json!({"status":"done"})),
            200,
        )
        .await;
    assert_eq!(repeated["proposal"]["completedAt"], done["completedAt"]);
    assert_eq!(
        repeated["proposal"]["completionHistory"],
        done["completionHistory"]
    );

    let reopened = fixture
        .call(
            Method::PATCH,
            &path,
            Some(json!({"status":"in_progress"})),
            200,
        )
        .await;
    assert!(reopened["todo"]["completedAt"].is_null(), "{reopened}");
    assert_eq!(
        reopened["todo"]["completionHistory"],
        done["completionHistory"]
    );

    let completed_again = fixture
        .call(Method::PATCH, &path, Some(json!({"status":"done"})), 200)
        .await;
    let completed_again = &completed_again["todo"];
    assert!(
        completed_again["completedAt"].is_string(),
        "{completed_again}"
    );
    let history =
        serde_json::from_str::<Value>(completed_again["completionHistory"].as_str().unwrap())
            .unwrap();
    assert_eq!(
        history,
        json!([
            {"completedAt":completed_again["completedAt"], "previousStatus":"in_progress"},
            reported_history[0],
        ])
    );
    assert_eq!(fixture.list().await, json!([completed_again]));
}

#[tokio::test]
async fn todo_lease_handoff_releases_the_old_attempt_and_allows_the_new_agent_to_claim() {
    let fixture = TodoFixture::start().await;
    for (id, name) in [("writer", "Writer"), ("reviewer", "Reviewer")] {
        let profile = fixture
            .call(
                Method::PUT,
                &format!("/api/persona-agents/{id}"),
                Some(json!({
                    "name":name, "persona":"Maintain documentation", "avatar":"Nova",
                    "providerId":"jait", "requiresApproval":false, "paused":false,
                    "repositoryIds":[], "skillIds":[], "allowedTools":[],
                    "schedule":{"kind":"adaptive","rules":""},
                    "notificationChannels":[], "notificationEvents":[],
                })),
                200,
            )
            .await;
        assert_eq!(profile["id"], id);
    }
    let todo = fixture
        .create(json!({"message":"Review the upgrade notes"}))
        .await;
    let id = todo["id"].as_str().unwrap();
    let path = format!("/api/jait-todos/{id}");
    let work = format!("{path}/work");

    fixture
        .call(
            Method::POST,
            &work,
            Some(json!({"action":"claim", "revision":0})),
            409,
        )
        .await;
    let assigned = fixture
        .call(
            Method::POST,
            &work,
            Some(json!({"action":"assign", "agentId":"writer", "revision":0})),
            200,
        )
        .await;
    assert_eq!(assigned["todo"]["status"], "open");
    assert_eq!(assigned["todo"]["work"]["assigneeId"], "writer");
    let claimed = fixture
        .call(
            Method::POST,
            &work,
            Some(json!({"action":"claim", "revision":assigned["todo"]["work"]["revision"]})),
            200,
        )
        .await;
    let claim = &claimed["todo"]["work"];
    let attempt = claim["attemptId"].as_str().unwrap();
    assert_eq!(claimed["todo"]["status"], "in_progress");
    assert!(claim["leaseExpiresAt"].is_string(), "{claim}");

    let rejected = fixture
        .call(Method::PATCH, &path, Some(json!({"status":"done"})), 409)
        .await;
    assert_eq!(
        rejected["error"],
        "Resolve the active claim or review before moving this Todo"
    );
    let edited = fixture
        .call(Method::PATCH, &path, Some(json!({"priority":"high"})), 200)
        .await;
    assert_eq!(edited["todo"]["priority"], "high");
    assert_eq!(&edited["todo"]["work"], claim);

    let renewed = fixture
        .call(
            Method::POST,
            &work,
            Some(json!({
                "action":"renew", "attemptId":attempt, "revision":claim["revision"],
            })),
            200,
        )
        .await;
    let renewal = &renewed["todo"]["work"];
    assert_eq!(renewal["attemptId"], attempt);
    assert_eq!(renewal["revision"], claim["revision"].as_i64().unwrap() + 1);
    fixture
        .call(
            Method::POST,
            &work,
            Some(json!({
                "action":"handoff", "attemptId":attempt, "agentId":"reviewer",
                "revision":claim["revision"],
            })),
            409,
        )
        .await;
    let handed_off = fixture
        .call(
            Method::POST,
            &work,
            Some(json!({
                "action":"handoff", "attemptId":attempt, "agentId":"reviewer",
                "revision":renewal["revision"],
            })),
            200,
        )
        .await;
    let handoff = &handed_off["todo"]["work"];
    assert_eq!(handed_off["todo"]["status"], "open");
    assert_eq!(handoff["assigneeId"], "reviewer");
    assert!(handoff["leaseExpiresAt"].is_null(), "{handoff}");
    assert!(handoff["attemptId"].is_null(), "{handoff}");

    let reclaimed = fixture
        .call(
            Method::POST,
            &work,
            Some(json!({"action":"claim", "revision":handoff["revision"]})),
            200,
        )
        .await;
    let new_claim = &reclaimed["todo"]["work"];
    assert_eq!(reclaimed["todo"]["status"], "in_progress");
    assert_eq!(new_claim["assigneeId"], "reviewer");
    assert_ne!(new_claim["attemptId"].as_str().unwrap(), attempt);
    fixture
        .call(
            Method::POST,
            &work,
            Some(json!({
                "action":"renew", "attemptId":attempt, "revision":new_claim["revision"],
            })),
            409,
        )
        .await;
    assert_eq!(fixture.list().await, json!([reclaimed["todo"]]));
}
