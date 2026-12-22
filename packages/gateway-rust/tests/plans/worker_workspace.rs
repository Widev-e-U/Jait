//! A writer and a dependent reader through the composed gateway. Neither
//! tool approval nor a passing verification gate grants an apply decision.
use super::{Command, Duration, Gateway, Value, json};
use axum::{Json, Router, routing::post};

fn write(id: &str, path: &str) -> Value {
    json!({"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"file_write","arguments":json!({"path":path,"content":"fresh"}).to_string()}}]})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_tools_worktree_writes_require_consent_and_explicit_apply() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(8);
    let router=Router::new().route("/v1/chat/completions",post(move|Json(body):Json<Value>|{
        let tx=tx.clone();
        async move{
            let input:Value=serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            let round=body["messages"].as_array().unwrap().iter().filter(|m|m["role"]=="tool").count();
            tx.send(body).await.unwrap();
            let (delta,stop)=match round{
                0=>(write("protected","src/tests/fixture.txt"),"tool_calls"),
                1=>(write("approved","src/result.txt"),"tool_calls"),
                2=>(json!({"content":json!({"status":"completed","taskId":input["taskId"],"attemptId":input["attemptId"],"summary":"Recorded result","changedFiles":["src/result.txt"]}).to_string()}),"stop"),
                _=>panic!("unexpected round")
            };
            let event=json!({"choices":[{"index":0,"delta":delta,"finish_reason":stop}]});
            ([("content-type","text/event-stream")],format!("data: {event}\n\ndata: [DONE]\n\n"))
        }
    }));
    let model = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    client
        .patch(url("auth/settings"))
        .bearer_auth(&owner)
        .json(&json!({
            "chat_provider":"jait","jait_backend":"openai","selected_model":"owner-selection",
            "api_keys":{"OPENAI_API_KEY":"fixture-key","OPENAI_BASE_URL":endpoint}
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let read = |path: &str, user: &str| {
        let request = client.get(url(path)).bearer_auth(user);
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
    let call = |path: &str, body: Value| {
        let request = client.post(url(path)).bearer_auth(&owner).json(&body);
        async move {
            let response = request.send().await.unwrap();
            let status = response.status();
            let value = response.json::<Value>().await.unwrap();
            assert!(status.is_success(), "{status} {value}");
            value
        }
    };
    let root = gateway.directory.join("writer");
    let result = root.join("src/result.txt");
    let fixture = root.join("src/tests/fixture.txt");
    std::fs::create_dir_all(fixture.parent().unwrap()).unwrap();
    std::fs::write(&fixture, "protected").unwrap();
    let git = |args: &[&str]| {
        let response = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &gateway.directory)
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            response.status.success(),
            "{:?}",
            String::from_utf8_lossy(&response.stderr)
        );
        String::from_utf8(response.stdout).unwrap()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Workflow test"]);
    git(&["config", "user.email", "test@localhost"]);
    git(&["add", "src"]);
    git(&["commit", "-qm", "fixture"]);
    let orig = git(&["rev-parse", "HEAD"]);
    let repo = call("repos", json!({"name":"Owned","localPath":root})).await;
    let gate = json!({"id":"evidence","label":"Output","check":{"kind":"content","path":"src/result.txt","contains":["fresh"]}});
    let plans = format!("repos/{}/plans", repo["repo"]["id"].as_str().unwrap());
    let plan=call(&plans,json!({"title":"Write then inspect","tasks":[
        {"id":"writer","title":"Write","status":"approved","worker":{"kind":"jait","model":"writer-fixture","backend":"openai"},"tools":["file.write"],
            "resources":{"writes":["src"],"protectTests":true},"maxAttempts":1,"verification":[gate]},
        {"id":"reader","title":"Inspect","status":"approved","worker":{"kind":"none"},"dependsOn":["writer"],
            "resources":{"reads":["src/result.txt"]},"maxAttempts":1,"verification":[gate]}
    ]})).await;
    let run = call(
        &format!("plans/{}/runs", plan["plan"]["id"].as_str().unwrap()),
        json!({}),
    )
    .await;
    let id = run["run"]["id"].as_str().unwrap();
    let path = format!("plan-runs/{id}");
    let session = format!("workflow:{id}");
    let consent = tokio::time::timeout(Duration::from_secs(18), async {
        loop {
            if let Some(req) = read("consent/pending", &owner).await["requests"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["sessionId"] == session)
            {
                break req.clone();
            }
            let info = read(&path, &owner).await;
            assert_eq!(info["run"]["status"], "running", "{info}");
            tokio::time::sleep(Duration::from_millis(32)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(consent["toolName"], "file.write");
    assert_eq!(
        rx.try_recv().unwrap()["tools"][0]["function"]["name"],
        "file_write"
    );
    let protected = rx
        .try_recv()
        .expect("protected file must be refused before consent");
    let reply = protected["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(reply["content"].as_str().unwrap()).unwrap()["ok"],
        false
    );
    assert!(
        read("consent/pending", &other).await["requests"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let approve = format!("consent/{}/approve", consent["id"].as_str().unwrap());
    // TS parity (consent-workflow.test.ts): worker sessions never bulk-approve,
    // so approve-all is not found rather than individually-approval-required.
    let response = client
        .post(url(&format!("{approve}-all")))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 404, "{approve}-all");
    for operation in [format!("{path}/apply"), format!("{path}/cleanup")] {
        let response = client
            .post(url(&operation))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 409, "{operation}");
    }
    assert!(!result.exists());
    assert!(rx.try_recv().is_err());
    call(&approve, json!({})).await;
    let completed = tokio::time::timeout(Duration::from_secs(18), async {
        loop {
            let value = read(&path, &owner).await;
            if value["run"]["status"] != "running" {
                break value["run"].clone();
            }
            tokio::time::sleep(Duration::from_millis(32)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(completed["status"], "passed", "{completed}");
    let tasks = completed["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 2);
    let writer = tasks
        .iter()
        .find(|t| t["taskId"] == "writer" || t["id"] == "writer")
        .unwrap();
    let report = &writer["result"];
    assert_eq!(report["taskId"], "writer");
    assert_eq!(report["changedFiles"], json!(["src/result.txt"]));
    let history = read(&format!("{path}/tasks/writer/attempts"), &owner).await;
    let attempts = history["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0]["id"], report["attemptId"]);
    assert_eq!(&attempts[0]["result"], report);
    let checks = writer["verification"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["gateId"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(checks, ["system:scope", "evidence", "system:integration"]);
    let status = read(&format!("{path}/integration"), &owner).await;
    assert_eq!(status["integration"]["exists"], true, "{status}");
    assert_eq!(status["integration"]["applied"], false);
    assert_eq!(
        status["integration"]["changedFiles"],
        json!(["src/result.txt"])
    );
    assert_eq!(git(&["rev-parse", "HEAD"]), orig);
    assert!(!result.exists());
    assert_eq!(
        git(&["show", &format!("jait/wf/{id}/integration:src/result.txt")]),
        "fresh"
    );
    let applied = call(&format!("{path}/apply"), json!({"cleanup":true})).await;
    assert_eq!(applied["applied"]["merged"], true, "{applied}");
    assert_eq!(std::fs::read_to_string(result).unwrap(), "fresh");
    assert_eq!(std::fs::read_to_string(fixture).unwrap(), "protected");
    assert!(git(&["status", "--porcelain"]).is_empty());
    model.abort();
}
