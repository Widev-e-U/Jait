//! A local provider asks for one allowed file, then a sibling outside the
//! review scope. Real gateway tools answer both before the final verdict.
use super::{Duration, Gateway, Value, json};
use axum::{Json, Router, http::HeaderMap, routing::post};

fn tool_delta(id: &str, path: &str) -> Value {
    json!({"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"file_read","arguments":json!({"path":path}).to_string()}}]})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_check_only_reviews_follow_deterministic_checks_and_obey_their_read_scope() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Value>(16);
    let router=Router::new().route("/v1/chat/completions",post(move|headers:HeaderMap,Json(body):Json<Value>|{
        let tx=tx.clone();
        async move{
            assert_eq!(headers["authorization"],"Bearer private-review-key");
            let input:Value=serde_json::from_str(body["messages"][1]["content"].as_str().unwrap()).unwrap();
            let round=body["messages"].as_array().unwrap().iter().filter(|m|m["role"]=="tool").count();
            tx.send(body.clone()).await.unwrap();
            let (delta,stop)=match (body["model"].as_str(),round){
                (Some("review-fixture"),0)=>(tool_delta("read","allowed.txt"),"tool_calls"),
                (Some("review-fixture"),1)=>(tool_delta("sibling","sibling.txt"),"tool_calls"),
                (Some("review-fixture"),2)=>(json!({"content":json!({"verdict":"pass","reasons":"Satisfied private-review-key"}).to_string()}),"stop"),
                (Some("task-fixture"),0)=>(tool_delta("task","allowed.txt"),"tool_calls"),
                (Some("task-fixture"),1)=>(json!({"content":json!({"status":"completed","taskId":input["taskId"],"attemptId":input["attemptId"],"summary":"Used approved evidence"}).to_string()}),"stop"),
                _=>panic!("unexpected model or round")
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
    let (owner, _) = gateway.register_users(&client).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    client
        .patch(url("auth/settings"))
        .bearer_auth(&owner)
        .json(&json!({
            "chat_provider":"jait","jait_backend":"openai","selected_model":"owner-selection",
            "api_keys":{"OPENAI_API_KEY":"private-review-key","OPENAI_BASE_URL":endpoint}
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let call = |path: &str, body: Value| {
        let request = client.post(url(path)).bearer_auth(&owner).json(&body);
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
    let root = gateway.directory.join("review");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("allowed.txt"), "allowed evidence").unwrap();
    std::fs::write(root.join("sibling.txt"), "never quote the other file").unwrap();
    let repo = call("repos", json!({"name":"Owned","localPath":root})).await;
    let plans = format!("repos/{}/plans", repo["repo"]["id"].as_str().unwrap());
    let agent = client
        .put(url("persona-agents/scoped"))
        .bearer_auth(&owner)
        .json(&json!({
            "name":"File reader","role":"Inspect output","persona":"fixture-profile-marker",
            "providerId":"jait","model":"task-fixture","avatar":"Nova","paused":false,
            "repositoryIds":[],"skillIds":[],"allowedTools":["file.read"],
            "schedule":{"kind":"adaptive","rules":""},"notificationChannels":[],
            "notificationEvents":[]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(agent["allowedTools"], json!([]));
    // A check-only task may still call a model. A blocked required review
    // must not consume an attempt, and an optional one cannot hold up local work.
    let usage = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    usage.busy_timeout(Duration::from_secs(3)).unwrap();
    usage.execute_batch("INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at)
        SELECT 'review-budget',id,'openai','gateway','fixture','now','now' FROM users WHERE username='owner';
        INSERT INTO provider_usage(account_id,rate_limit_type,provider_type,status,utilization,resets_at,is_using_overage,raw_json,updated_at)
        VALUES ('review-budget','monthly','openai','rejected',1.0,NULL,0,'{}','now');").unwrap();
    let review_task = |id: &str, required: bool| {
        json!({
            "id":id,"title":"Inspect","status":"approved","worker":{"kind":"none"},
            "resources":{"reads":["allowed.txt"]},"verification":[
                {"id":"local","label":"File","check":{"kind":"artifact","path":"allowed.txt"}},
                {"id":"judge","label":"Review","required":required,"check":{"kind":"review","criteria":"Compare",
                    "model":"review-fixture","backend":"openai","paths":["allowed.txt"]}}
            ]
        })
    };
    let plan = call(&plans, json!({"title":"Capacity","tasks":[review_task("required",true),review_task("optional",false)]})).await;
    let run = call(
        &format!("plans/{}/runs", plan["plan"]["id"].as_str().unwrap()),
        json!({}),
    )
    .await;
    let path = format!("plan-runs/{}", run["run"]["id"].as_str().unwrap());
    tokio::time::timeout(Duration::from_secs(16), async {
        loop {
            let view = client
                .get(url(&path))
                .bearer_auth(&owner)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            let tasks = view["run"]["tasks"].as_array().unwrap();
            let waiting = tasks.iter().find(|t| t["taskId"] == "required").unwrap();
            assert_eq!(waiting["state"], "ready", "{view}");
            assert_eq!(waiting["attemptCount"], 0);
            let local = tasks.iter().find(|t| t["taskId"] == "optional").unwrap();
            if local["state"] == "passed" {
                assert_eq!(local["verification"][0]["passed"], true, "{view}");
                assert_eq!(local["verification"][1]["passed"], false);
                assert_eq!(
                    local["verification"][1]["detail"],
                    "provider capacity unavailable"
                );
                break;
            }
            assert!(
                matches!(
                    local["state"].as_str(),
                    Some("running" | "ready" | "verifying")
                ),
                "{view}"
            );
            tokio::time::sleep(Duration::from_millis(32)).await;
        }
    })
    .await
    .unwrap();
    assert!(rx.try_recv().is_err());
    call(&format!("{path}/cancel"), json!({})).await;
    assert_eq!(usage.execute("UPDATE provider_usage SET resets_at='2001-01-01T00:00:00Z' WHERE account_id='review-budget'",[]).unwrap(),1);
    drop(usage);
    for (file, expected, worker, saved) in [
        ("missing.txt", "failed", false, false),
        ("allowed.txt", "passed", false, false),
        ("allowed.txt", "passed", true, false),
        ("allowed.txt", "passed", true, true),
    ] {
        let mut task = json!({"id":"check","title":"Verify output","status":"approved","worker":{"kind":"none"},
            "resources":{"reads":["allowed.txt","sibling.txt"]},"maxAttempts":1,"verification":[
            {"id":"review","label":"Review","check":{"kind":"review","criteria":"Compare the evidence","paths":["allowed.txt"],"model":"review-fixture","backend":"openai"}},
            {"id":"exists","label":"File","check":{"kind":"artifact","path":file}}]});
        if saved {
            task["worker"] = json!({"kind":"agent","agentId":"scoped"});
            task["tools"] = json!(["file.read", "file.stat", "file.list"]);
        } else if worker {
            task["worker"] = json!({"kind":"jait","backend":"openai","model":"task-fixture"});
            task["tools"] = json!(["file.read"]);
        }
        let plan = call(&plans, json!({"title":"Review","tasks":[task]})).await;
        let run = call(
            &format!("plans/{}/runs", plan["plan"]["id"].as_str().unwrap()),
            json!({}),
        )
        .await;
        let path = format!("plan-runs/{}", run["run"]["id"].as_str().unwrap());
        let final_run = tokio::time::timeout(Duration::from_secs(16), async {
            loop {
                let value = client
                    .get(url(&path))
                    .bearer_auth(&owner)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if value["run"]["status"] != "running" {
                    break value["run"].clone();
                }
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(final_run["status"], expected, "{final_run}");
        assert!(!final_run.to_string().contains("private-review-key"));
        let checks = &final_run["tasks"][0]["verification"];
        assert_eq!(checks[0]["gateId"], "exists", "{final_run}");
        assert_eq!(checks[1]["gateId"], "review");
        if expected == "failed" {
            assert!(
                checks[1]["detail"]
                    .as_str()
                    .unwrap()
                    .contains("required deterministic")
            );
            assert!(rx.try_recv().is_err());
            continue;
        }
        if worker {
            let first = rx.try_recv().unwrap();
            assert_eq!(first["model"], "task-fixture");
            if saved {
                assert!(
                    first["messages"][0]["content"]
                        .as_str()
                        .unwrap()
                        .contains("fixture-profile-marker")
                );
                assert_eq!(final_run["tasks"][0]["workerLabel"], "agent:File reader");
                assert_eq!(
                    final_run["tasks"][0]["tools"],
                    json!(["file.read", "file.stat", "file.list"])
                );
                assert!(!final_run.to_string().contains("fixture-profile-marker"));
            }
            let mut worker_tools: Vec<_> = first["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|tool| tool["function"]["name"].as_str().unwrap())
                .collect();
            worker_tools.sort_unstable();
            let expected_tools: &[&str] = if saved {
                &["file_list", "file_read", "file_stat"]
            } else {
                &["file_read"]
            };
            assert_eq!(worker_tools, expected_tools);
            let answer = rx.try_recv().unwrap();
            assert!(answer["messages"].to_string().contains("allowed evidence"));
        }
        let first = rx.try_recv().unwrap();
        assert_eq!(first["model"], "review-fixture");
        assert!(!first.to_string().contains("fixture-profile-marker"));
        let mut names = first["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        names.sort_unstable();
        assert_eq!(names, ["file_list", "file_read"]);
        let next = rx.try_recv().unwrap();
        assert!(
            next["messages"].to_string().contains("allowed evidence"),
            "{next}"
        );
        let last = rx.try_recv().unwrap();
        let reply = last["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(reply["role"], "tool");
        assert_eq!(
            serde_json::from_str::<Value>(reply["content"].as_str().unwrap()).unwrap()["ok"],
            false
        );
        assert!(!last.to_string().contains("never quote the other file"));
        assert!(rx.try_recv().is_err());
    }
    model.abort();
}
