//! Check-only workflows use the repository owned by the authenticated
//! account. These cases deliberately configure no provider or model.
use super::{Duration, Gateway, Value, json};

#[cfg(target_os = "linux")]
#[tokio::test]
async fn plan_check_only_verifies_outputs_without_an_agent_or_exposing_file_bytes() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let (owner, guest) = gateway.register_users(&client).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let post = |path: &str, body: Value| client.post(url(path)).bearer_auth(&owner).json(&body);
    let get = |path: &str| client.get(url(path)).bearer_auth(&owner);
    let root = gateway.directory.join("owned");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join("proof.txt"),
        "alpha\nbeta\nnever-include-this-line\n",
    )
    .unwrap();
    std::fs::write(
        root.join("report.json"),
        r#"{"scores":[12,15],"name":"🍁"}"#,
    )
    .unwrap();
    std::os::unix::fs::symlink(gateway.directory.join("notes.txt"), root.join("linked")).unwrap();
    std::fs::hard_link(gateway.directory.join("notes.txt"), root.join("alias")).unwrap();
    let repo = post("repos", json!({"name":"Verification","localPath":root}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let plans = format!("repos/{}/plans", repo["repo"]["id"].as_str().unwrap());
    let create = |gates: Value| {
        let request = post(
            &plans,
            json!({"title":"Check output","tasks":[{"id":"check","title":"Verify output","status":"approved",
            "worker":{"kind":"none"},"resources":{"reads":["proof.txt","report.json","linked","alias"]},"verification":gates,"maxAttempts":1}]}),
        );
        async move {
            let record = request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            format!("plans/{}/runs", record["plan"]["id"].as_str().unwrap())
        }
    };
    for invalid in [
        json!({"kind":"content","path":"../notes.txt","minBytes":1}),
        json!({"kind":"json","path":"report.json","schema":{"$ref":"file:///hidden"}}),
        json!({"kind":"content","path":"proof.txt","matches":"["}),
    ] {
        let runs = create(json!([{"id":"bad","label":"Invalid file rule","check":invalid}])).await;
        let response = post(&runs, json!({})).send().await.unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<Value>().await.unwrap()["issues"][0]["code"],
            "invalid_verification"
        );
    }
    let gates = json!([
        {"id":"text","label":"Content","check":{"kind":"content","path":"./proof.txt","minBytes":8,"contains":["alpha"],"notContains":["missing"],"matches":"^beta$"}},
        {"id":"schema","label":"JSON","check":{"kind":"json","path":"report.json","schema":{"type":"object","required":["name","scores"],
            "properties":{"name":{"type":"string","minLength":2,"maxLength":2},"scores":{"type":"array","minItems":2,"items":{"type":"integer","minimum":10}}}}}},
        {"id":"warn","label":"Optional mismatch","required":false,"check":{"kind":"json","path":"report.json","schema":{"required":["missing"]}}},
        {"id":"link","label":"Symlink","required":false,"check":{"kind":"content","path":"linked","minBytes":1}},
        {"id":"alias","label":"Hardlink","required":false,"check":{"kind":"content","path":"alias","minBytes":1}}
    ]);
    for (expected, checks) in [
        ("passed", gates),
        (
            "failed",
            json!([{"id":"required","label":"Wrong content","check":{"kind":"content","path":"proof.txt","contains":["missing"]}}]),
        ),
    ] {
        let path = create(checks).await;
        let initial = post(&path, json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let run = &initial["run"];
        assert_eq!(run["tasks"][0]["workerLabel"], "none");
        assert_eq!(run["tasks"][0]["tools"], json!([]));
        let path = format!("plan-runs/{}", run["id"].as_str().unwrap());
        let final_run = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let run = get(&path)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if run["run"]["status"] != "running" {
                    break run;
                }
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(final_run["run"]["status"], expected, "{final_run}");
        let attempts = format!("{path}/tasks/check/attempts");
        assert_eq!(
            client
                .get(url(&attempts))
                .bearer_auth(&guest)
                .send()
                .await
                .unwrap()
                .status(),
            404
        );
        let history = get(&attempts)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert!(!history.to_string().contains("never-include-this-line"));
        assert!(!history.to_string().contains("binary-policy-marker"));
        let attempt = &history["attempts"][0];
        assert_eq!(attempt["state"], expected);
        assert_eq!(attempt["result"]["taskId"], "check");
        let verdicts: Vec<_> = attempt["verification"]
            .as_array()
            .unwrap()
            .iter()
            .map(|gate| gate["passed"].as_bool().unwrap())
            .collect();
        if expected == "passed" {
            assert_eq!(verdicts, [true, true, false, false, false]);
        } else {
            assert_eq!(verdicts, [false]);
        }
    }
}
