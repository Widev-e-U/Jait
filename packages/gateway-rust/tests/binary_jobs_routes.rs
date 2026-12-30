//! Scheduled job routes through the production binary.
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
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
            .join("../../.jait/artifacts/binary-jobs-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let (child, base) = Self::launch(&directory);
        Self {
            child,
            directory,
            base,
        }
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = Self::launch(&self.directory);
    }

    fn launch(directory: &Path) -> (Child, String) {
        let offline = json!({"id":"offline-fixture","name":"Offline", "command":directory.join("missing-adapter")});
        #[cfg(unix)]
        let adapters = json!([offline,{
            "id":"stalled-fixture","name":"Stalled","command":"/bin/sh",
            "args":["-c",r#"echo started > "$1" && exec /bin/sleep 30"#,"probe",directory.join("probe-started")],
        }]);
        #[cfg(not(unix))]
        let adapters = json!([offline]);
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", directory)
            // Exercise a failed local adapter without ever starting an installed CLI.
            .env("JAIT_ACP_PROVIDERS", adapters.to_string())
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
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
#[tokio::test]
async fn jobs_routes_through_the_binary() {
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

    // Auth required.
    let r = client.get(url("/api/jobs")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    let picker = client
        .get(url("/api/jobs/providers/available"))
        .send()
        .await
        .unwrap();
    assert_eq!(picker.status(), 401);

    // Validation.
    let (st, _) = call(M::POST, "/api/jobs".into(), owner.clone(), Some(json!({}))).await;
    assert_eq!(st, 400);
    let (st, _) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(json!({"name":"x","cron_expression":"nope"})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, _) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(json!({"name":"x","cron_expression":"* * * * *","job_type":"agent_task"})),
    )
    .await;
    assert_eq!(st, 400);

    // Create, list, get.
    let (st, job) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(json!({"name":"nightly","cron_expression":"0 3 * * *","enabled":false})),
    )
    .await;
    assert_eq!(st, 201, "{job}");
    assert_eq!(job["name"], "nightly");
    assert_eq!(job["job_type"], "system_job");
    assert_eq!(job["enabled"], false);
    let id = job["id"].as_str().unwrap().to_owned();
    for (path, token, total) in [
        ("/api/jobs", &owner, 1),
        ("/api/jobs?include_disabled=false", &owner, 0),
        ("/api/jobs", &other, 0),
    ] {
        let response = client
            .get(url(path))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let list = response.json::<Value>().await.unwrap();
        assert_eq!(list["total"], total, "{list}");
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), total as usize);
        if total == 1 {
            assert_eq!(items[0]["id"], id);
        }
    }
    let detail = client
        .get(url(&format!("/api/jobs/{id}")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(detail.headers()["cache-control"], "private, no-store");
    let st = detail.status().as_u16();
    let got = detail.json::<Value>().await.unwrap();
    assert_eq!(got["name"], job["name"]);
    assert!(st == 200 && got["id"] == id.as_str(), "{got}");

    // Another user cannot see or change it.
    for (m, p, body) in [
        (M::GET, format!("/api/jobs/{id}"), None),
        (
            M::PATCH,
            format!("/api/jobs/{id}"),
            Some(json!({"name":"hijack"})),
        ),
        (M::DELETE, format!("/api/jobs/{id}"), None),
        (M::GET, format!("/api/jobs/{id}/runs"), None),
        (M::POST, format!("/api/jobs/{id}/trigger"), Some(json!({}))),
    ] {
        let (st, b) = call(m.clone(), p.clone(), other.clone(), body).await;
        assert_eq!(st, 404, "{m} {p} {b}");
    }

    // Owner patch.
    let (st, b) = call(
        M::PATCH,
        format!("/api/jobs/{id}"),
        owner.clone(),
        Some(json!({"cron_expression":"bad"})),
    )
    .await;
    assert_eq!(st, 400, "{b}");
    let (st, b) = call(
        M::PATCH,
        format!("/api/jobs/{id}"),
        owner.clone(),
        Some(json!({"name":"renamed","enabled":true})),
    )
    .await;
    assert!(
        st == 200 && b["name"] == "renamed" && b["enabled"] == true,
        "{b}"
    );

    // Runs, providers.
    let runs = client
        .get(url(&format!("/api/jobs/{id}/runs")))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(runs.status(), 200);
    assert_eq!(runs.headers()["cache-control"], "private, no-store");
    let b = runs.json::<Value>().await.unwrap();
    assert!(b["items"].is_array(), "{b}");
    let catalogue = axum::Router::new().route(
        "/v1/models",
        axum::routing::get(|| async {
            axum::Json(serde_json::json!({"data": [{"id": "fixture-job-model"}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let catalogue_base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, catalogue).await.unwrap() });

    let saved = client
        .patch(url("/api/auth/settings"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"api_keys": {
            "OPENAI_API_KEY": "fixture-key",
            "OPENAI_BASE_URL": format!("{catalogue_base}/v1"),
            "OLLAMA_URL": catalogue_base,
            "OMNIROUTE_BASE_URL": catalogue_base,
        }}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let (st, b) = tokio::time::timeout(Duration::from_secs(10), async {
        let response = client
            .get(url("/api/jobs/providers/available"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let status = response.status().as_u16();
        (status, response.json::<Value>().await.unwrap())
    })
    .await
    .expect("a stalled CLI must not hold up the jobs picker");
    #[cfg(unix)]
    {
        assert!(gateway.directory.join("probe-started").is_file());
        assert_eq!(
            b["providers"]["stalled-fixture"]["models"],
            json!([]),
            "{b}"
        );
    }
    assert!(st == 200 && b["providers"].is_object(), "{b}");
    assert_eq!(
        b["providers"]["jait"]["models"],
        json!(["fixture-job-model"]),
        "{b}"
    );
    assert_eq!(
        b["providers"]["offline-fixture"]["models"],
        json!([]),
        "{b}"
    );

    // Manual trigger runs a native tool through the consent executor and records the run.
    let (st, tool_job) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(
            json!({"name":"list","cron_expression":"0 3 * * *","enabled":false,
            "payload":{"command":"file.list","args":{"path":"."}}}),
        ),
    )
    .await;
    assert_eq!(st, 201, "{tool_job}");
    let tool_id = tool_job["id"].as_str().unwrap().to_owned();
    let (st, run) = call(
        M::POST,
        format!("/api/jobs/{tool_id}/trigger"),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 200, "{run}");
    assert_eq!(run["status"], "completed", "{run}");
    assert!(run.to_string().contains("notes.txt"), "{run}");
    // A tool the gateway cannot run natively fails the run instead of silently succeeding.
    let (_, unknown) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(
            json!({"name":"x","cron_expression":"0 3 * * *","enabled":false,
            "payload":{"command":"no.such.tool"}}),
        ),
    )
    .await;
    let (st, run) = call(
        M::POST,
        format!("/api/jobs/{}/trigger", unknown["id"].as_str().unwrap()),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 200, "{run}");
    assert_eq!(run["status"], "failed", "{run}");

    // No manual trigger: the production cron poll must run an enabled job.
    let (st, automatic) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(json!({
            "name":"automatic list","cron_expression":"* * * * *","enabled":true,
            "payload":{"command":"file.list","args":{"path":"."}},
        })),
    )
    .await;
    assert_eq!(st, 201, "{automatic}");
    let automatic_id = automatic["id"].as_str().unwrap();
    let (st, disabled) = call(
        M::POST,
        "/api/jobs".into(),
        owner.clone(),
        Some(json!({
            "name":"disabled list","cron_expression":"* * * * *","enabled":false,
            "payload":{"command":"file.list","args":{"path":"."}},
        })),
    )
    .await;
    assert_eq!(st, 201, "{disabled}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(45);
    loop {
        let (st, runs) = call(
            M::GET,
            format!("/api/jobs/{automatic_id}/runs"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(st, 200, "{runs}");
        if let Some(run) = runs["items"].as_array().unwrap().first()
            && run["status"] == "completed"
        {
            assert_eq!(run["triggered_by"], "schedule", "{run}");
            assert!(run.to_string().contains("notes.txt"), "{run}");
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cron never completed the job: {runs}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (st, disabled_runs) = call(
        M::GET,
        format!("/api/jobs/{}/runs", disabled["id"].as_str().unwrap()),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(disabled_runs["total"], 0, "{disabled_runs}");
    let (st, _) = call(
        M::GET,
        format!("/api/jobs/{automatic_id}/runs"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404);

    // Delete.
    let (st, _) = call(M::DELETE, format!("/api/jobs/{id}"), owner.clone(), None).await;
    assert_eq!(st, 204);
    let (st, _) = call(M::DELETE, format!("/api/jobs/{id}"), owner.clone(), None).await;
    assert_eq!(st, 404);
}

async fn json_call(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: String,
    token: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let mut request = client.request(method, url).bearer_auth(token);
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

async fn register(
    client: &reqwest::Client,
    base: &str,
    name: &str,
    invitation: Option<Value>,
) -> String {
    let mut body = json!({"username":name, "password":"owner-pass-123"});
    if let Some(invitation) = invitation {
        body["invitation"] = invitation;
    }
    let response = client
        .post(format!("{base}/api/auth/register"))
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

async fn create_manual_job(
    client: &reqwest::Client,
    base: &str,
    owner: &str,
    name: &str,
    command: &str,
    args: Value,
) -> String {
    let (status, job) = json_call(
        client,
        reqwest::Method::POST,
        format!("{base}/api/jobs"),
        owner,
        Some(json!({
            "name": name,
            "cron_expression": "0 3 * * *",
            "enabled": false,
            "payload": {"command": command, "args": args},
        })),
    )
    .await;
    assert_eq!(status, 201, "{job}");
    job["id"].as_str().unwrap().to_owned()
}

async fn trigger_job(client: &reqwest::Client, base: &str, owner: &str, job_id: &str) -> Value {
    let (status, run) = json_call(
        client,
        reqwest::Method::POST,
        format!("{base}/api/jobs/{job_id}/trigger"),
        owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{run}");
    assert_eq!(run["job_id"], job_id, "{run}");
    assert_eq!(run["triggered_by"], "manual", "{run}");
    assert!(run["started_at"].is_string(), "{run}");
    assert!(run["completed_at"].is_string(), "{run}");
    run
}

#[tokio::test]
async fn manual_job_runs_remain_distinct_and_pageable_after_gateway_restart() {
    use reqwest::Method as M;

    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = register(&client, &gateway.base, "archive-owner", None).await;
    let job = create_manual_job(
        &client,
        &gateway.base,
        &owner,
        "List archived reports",
        "file.list",
        json!({"path":"."}),
    )
    .await;
    let first = trigger_job(&client, &gateway.base, &owner, &job).await;
    std::fs::write(gateway.directory.join("weekly-report.csv"), "rows\n12\n").unwrap();
    let second = trigger_job(&client, &gateway.base, &owner, &job).await;

    assert_ne!(first["id"], second["id"]);
    for run in [&first, &second] {
        assert_eq!(run["status"], "completed", "{run}");
        assert!(run["error"].is_null(), "{run}");
        assert!(
            run["result"].as_str().unwrap().contains("notes.txt"),
            "{run}"
        );
    }
    assert!(
        !first["result"]
            .as_str()
            .unwrap()
            .contains("weekly-report.csv")
    );
    assert!(
        second["result"]
            .as_str()
            .unwrap()
            .contains("weekly-report.csv")
    );

    gateway.restart();
    let history = format!("{}/api/jobs/{job}/runs", gateway.base);
    for run in [&first, &second] {
        let run_id = run["id"].as_str().unwrap();
        let (status, persisted) =
            json_call(&client, M::GET, format!("{history}/{run_id}"), &owner, None).await;
        assert_eq!(status, 200, "{persisted}");
        assert_eq!(&persisted, run);
    }

    let mut seen = Vec::new();
    for page in [1, 2, 3] {
        let response = client
            .get(format!("{history}?page={page}&size=1"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let result = response.json::<Value>().await.unwrap();
        assert_eq!(result["total"], 2, "{result}");
        assert_eq!(result["page"], page, "{result}");
        assert_eq!(result["size"], 1, "{result}");
        let items = result["items"].as_array().unwrap();
        assert_eq!(items.len(), usize::from(page < 3), "{result}");
        if let Some(run) = items.first() {
            assert!(run == &first || run == &second, "{run}");
            seen.push(run["id"].as_str().unwrap().to_owned());
        }
    }
    assert_ne!(seen[0], seen[1], "{seen:?}");
}

#[tokio::test]
async fn failed_job_run_details_are_scoped_to_the_owner_and_parent_job() {
    use reqwest::Method as M;

    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = register(&client, &gateway.base, "report-owner", None).await;
    let (status, invitation) = json_call(
        &client,
        M::POST,
        format!("{}/api/auth/invitations", gateway.base),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{invitation}");
    let other = register(
        &client,
        &gateway.base,
        "report-viewer",
        Some(invitation["invitation"].clone()),
    )
    .await;
    let job = create_manual_job(
        &client,
        &gateway.base,
        &owner,
        "List missing reports",
        "file.list",
        json!({"path":"missing-reports"}),
    )
    .await;
    let sibling = create_manual_job(
        &client,
        &gateway.base,
        &owner,
        "List current reports",
        "file.list",
        json!({"path":"."}),
    )
    .await;

    let run = trigger_job(&client, &gateway.base, &owner, &job).await;
    assert_eq!(run["status"], "failed", "{run}");
    assert!(run["result"].is_null(), "{run}");
    assert!(
        run["error"].as_str().is_some_and(|error| !error.is_empty()),
        "{run}"
    );
    let run_id = run["id"].as_str().unwrap();
    let detail = |parent| format!("{}/api/jobs/{parent}/runs/{run_id}", gateway.base);
    let (status, got) = json_call(&client, M::GET, detail(&job), &owner, None).await;
    assert_eq!(status, 200, "{got}");
    assert_eq!(got, run);
    for (parent, token) in [(&job, &other), (&sibling, &owner)] {
        let (status, body) = json_call(&client, M::GET, detail(parent), token, None).await;
        assert_eq!((status, body), (404, json!({"detail":"Job run not found"})));
    }

    let (status, body) = json_call(
        &client,
        M::DELETE,
        format!("{}/api/jobs/{job}", gateway.base),
        &owner,
        None,
    )
    .await;
    assert_eq!(status, 204, "{body}");
    let (status, body) = json_call(&client, M::GET, detail(&job), &owner, None).await;
    assert_eq!((status, body), (404, json!({"detail":"Job run not found"})));
}

/// Mirrors the reference's POST /api/jobs/:id/review and execution_review contract:
/// route-created jobs are approved, a revision-changing edit revokes approval, the
/// scheduler refuses unreviewed effects, and only the owner's current revision approves.
#[tokio::test]
async fn job_execution_review_through_the_binary() {
    use reqwest::Method as M;
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let base = gateway.base.clone();
    let url = |path: &str| format!("{base}{path}");
    let owner = register(&client, &base, "owner", None).await;
    let (_, invite) = json_call(
        &client,
        M::POST,
        url("/api/auth/invitations"),
        &owner,
        Some(json!({})),
    )
    .await;
    let other = register(&client, &base, "other", Some(invite["invitation"].clone())).await;

    let (st, job) = json_call(
        &client,
        M::POST,
        url("/api/jobs"),
        &owner,
        Some(json!({
            "name":"reviewed list","cron_expression":"0 3 * * *","enabled":false,
            "payload":{"command":"file.list","args":{"path":"."}},
        })),
    )
    .await;
    assert_eq!(st, 201, "{job}");
    assert!(
        job.get("execution_review").is_none(),
        "route-created jobs are approved: {job}"
    );
    let id = job["id"].as_str().unwrap().to_owned();
    let job_url = url(&format!("/api/jobs/{id}"));
    let review_url = url(&format!("/api/jobs/{id}/review"));
    let trigger_url = url(&format!("/api/jobs/{id}/trigger"));

    // Renaming keeps the reviewed effect; changing its input revokes approval.
    let (st, renamed) = json_call(
        &client,
        M::PATCH,
        job_url.clone(),
        &owner,
        Some(json!({"name":"renamed"})),
    )
    .await;
    assert!(
        st == 200 && renamed.get("execution_review").is_none(),
        "{renamed}"
    );
    let (st, edited) = json_call(
        &client,
        M::PATCH,
        job_url.clone(),
        &owner,
        Some(json!({
            "payload":{"command":"file.list","args":{"path":"./"}},
        })),
    )
    .await;
    assert_eq!(st, 200, "{edited}");
    let review = edited["execution_review"].clone();
    let revision = review["revision"].as_str().unwrap().to_owned();
    assert_eq!(revision.len(), 64, "{review}");
    assert_eq!(review["tool"], "file.list", "{review}");
    assert_eq!(
        review["project"],
        gateway.directory.to_string_lossy().as_ref(),
        "{review}"
    );
    assert_eq!(
        review["input"],
        json!({"path":"./"}),
        "job metadata is not part of the reviewed input"
    );
    let keys = edited
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    let position = |key: &str| keys.iter().position(|k| k == key).unwrap();
    assert!(position("enabled") < position("execution_review"));
    assert!(position("execution_review") < position("temporal_schedule_id"));
    let (_, listed) = json_call(&client, M::GET, url("/api/jobs"), &owner, None).await;
    assert_eq!(listed["items"][0]["execution_review"], review, "{listed}");

    // The scheduler refuses unreviewed effects through the consent executor.
    let (st, run) = json_call(
        &client,
        M::POST,
        trigger_url.clone(),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 200, "{run}");
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(
        run["error"], "Review this job's action in Jobs before it can run.",
        "{run}"
    );

    // Review validation follows the reference order: ownership, revision, freshness.
    let (st, body) = json_call(
        &client,
        M::POST,
        review_url.clone(),
        &other,
        Some(json!({"revision":revision})),
    )
    .await;
    assert_eq!((st, body), (404, json!({"detail":"Job not found"})));
    let (st, body) = json_call(
        &client,
        M::POST,
        url("/api/jobs/missing/review"),
        &owner,
        Some(json!({"revision":revision})),
    )
    .await;
    assert_eq!((st, body), (404, json!({"detail":"Job not found"})));
    let (st, body) = json_call(
        &client,
        M::POST,
        review_url.clone(),
        &owner,
        Some(json!({"revision":7})),
    )
    .await;
    assert_eq!(
        (st, body),
        (400, json!({"detail":"Review revision is required"}))
    );
    let (st, body) = json_call(
        &client,
        M::POST,
        review_url.clone(),
        &owner,
        Some(json!({"revision":"0".repeat(64)})),
    )
    .await;
    assert_eq!(
        (st, body),
        (
            409,
            json!({"detail":"Scheduled job changed. Refresh and review it again."})
        )
    );
    let (st, approved) = json_call(
        &client,
        M::POST,
        review_url.clone(),
        &owner,
        Some(json!({"revision":revision})),
    )
    .await;
    assert_eq!(st, 200, "{approved}");
    assert_eq!(approved["id"], id.as_str());
    assert!(approved.get("execution_review").is_none(), "{approved}");
    let (st, run) = json_call(
        &client,
        M::POST,
        trigger_url.clone(),
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 200, "{run}");
    assert_eq!(run["status"], "completed", "{run}");
    assert!(run.to_string().contains("notes.txt"), "{run}");

    // A recurrence change is a new revision; the stale approval no longer applies.
    let (st, rescheduled) = json_call(
        &client,
        M::PATCH,
        job_url.clone(),
        &owner,
        Some(json!({"cron_expression":"0 4 * * *"})),
    )
    .await;
    assert_eq!(st, 200, "{rescheduled}");
    assert_ne!(
        rescheduled["execution_review"]["revision"],
        revision.as_str(),
        "{rescheduled}"
    );
    let (st, _) = json_call(
        &client,
        M::POST,
        review_url.clone(),
        &owner,
        Some(json!({"revision":revision})),
    )
    .await;
    assert_eq!(st, 409);

    // A schedule-triggered run that needs review pauses the job instead of retrying every minute.
    let (st, paused) = json_call(
        &client,
        M::POST,
        url("/api/jobs"),
        &owner,
        Some(json!({
            "name":"needs review","cron_expression":"* * * * *","enabled":true,
            "payload":{"command":"file.list","args":{"path":"."}},
        })),
    )
    .await;
    assert_eq!(st, 201, "{paused}");
    let paused_id = paused["id"].as_str().unwrap().to_owned();
    let (st, revoked) = json_call(
        &client,
        M::PATCH,
        url(&format!("/api/jobs/{paused_id}")),
        &owner,
        Some(json!({
            "payload":{"command":"file.list","args":{"path":"./"}},
        })),
    )
    .await;
    assert!(
        st == 200 && revoked["enabled"] == true && revoked["execution_review"].is_object(),
        "{revoked}"
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(75);
    loop {
        let (_, runs) = json_call(
            &client,
            M::GET,
            url(&format!("/api/jobs/{paused_id}/runs")),
            &owner,
            None,
        )
        .await;
        if let Some(run) = runs["items"].as_array().unwrap().first()
            && run["status"] == "failed"
        {
            assert_eq!(run["triggered_by"], "schedule", "{run}");
            assert_eq!(
                run["error"], "Review this job's action in Jobs before it can run.",
                "{run}"
            );
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cron never ran the unreviewed job: {runs}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let (_, after) = json_call(
        &client,
        M::GET,
        url(&format!("/api/jobs/{paused_id}")),
        &owner,
        None,
    )
    .await;
    assert_eq!(after["enabled"], false, "{after}");
    assert!(after["execution_review"].is_object(), "{after}");
}
