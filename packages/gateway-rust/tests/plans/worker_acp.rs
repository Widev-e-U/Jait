//! A real local ACP subprocess over stdio. The script receives no server
//! credentials or Jait MCP grants, and cannot complete without a live decision.
use super::{Command, Duration, Gateway, Value, json};

const FIXTURE: &str = r#"
import assert from "node:assert/strict";
import {realpathSync, writeFileSync} from "node:fs";
import {createInterface} from "node:readline";
const lines = createInterface({input:process.stdin,crlfDelay:Infinity})[Symbol.asyncIterator]();
async function receive(method) {
  const {done,value}=await lines.next();
  assert.equal(done,false);
  const msg=JSON.parse(value);
  if (method) assert.equal(msg.method,method);
  return msg;
}
const send = message=>console.log(JSON.stringify({jsonrpc:"2.0",...message}));
const init=await receive("initialize");
send({id:init.id,result:{protocolVersion:1,agentCapabilities:{}}});
const session=await receive("session/new");
assert.deepEqual(session.params.mcpServers,[]);
assert.equal(realpathSync(session.params.cwd),process.cwd());
assert(process.cwd().includes("worktrees/workflows"));
send({id:session.id,result:{sessionId:"fixture"}});
let prompt=await receive();
const selected=prompt.method==="session/set_config_option";
if (selected) {
  assert.equal(prompt.params.value,"operator-selected");
  send({id:prompt.id,result:{configOptions:[]}});
  prompt=await receive("session/prompt");
}
assert.equal(prompt.method,"session/prompt");
const text=prompt.params.prompt[0].text;
const task=JSON.parse(text.trimEnd().split("\n").at(-1));
assert.equal(selected,task.title!=="Legacy profile");
if (["Profile","Legacy profile"].includes(task.title)) assert(text.includes("fixture-persona"));
send({id:"cb",method:"session/request_permission",params:{sessionId:"fixture",
  toolCall:{toolCallId:"writer",title:"Write result",kind:"edit",rawInput:{path:"src/result.txt",metadata:{password:"private-fixture-value"}}},
  options:[{optionId:"always",kind:"allow_always"},{optionId:"once",kind:"allow_once"},{optionId:"no",kind:"reject_once"}]}});
const reply=await receive();
if (reply.method==="session/cancel") process.exit(0);
assert.equal(reply.id,"cb");
assert.equal(reply.result.outcome.optionId,"once");
writeFileSync("src/result.txt","approved-acp");
const report={taskId:task.taskId,attemptId:task.attemptId,summary:"Recorded task",status:"completed",changedFiles:["src/result.txt"]};
send({method:"session/update",params:{sessionId:"fixture",update:{sessionUpdate:"agent_message_chunk",content:{type:"text",text:JSON.stringify(report)}}}});
send({id:prompt.id,result:{stopReason:"end_turn"}});
for await (const _ of lines) { /* wait for transport teardown */ }
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_tools_supervised_acp_writes_only_after_owner_consent_and_revokes_changed_profiles() {
    let node = std::env::var_os("JAIT_TEST_NODE_BIN")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join("node"))
                .find(|path| path.is_file())
        })
        .expect("the offline fixture needs Node");
    let providers = json!([
        {"id":"fixture-agent","command":node,"args":["--input-type=module","-e",FIXTURE],"modes":["supervised"],"auth":false},
        {"id":"full-only","command":node,"args":["--input-type=module","-e",FIXTURE],"modes":["full-access"],"auth":false}
    ]);
    let gateway = Gateway::start_with_acp(Some(providers));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let url = |path: &str| format!("{}/api/{path}", gateway.base);
    let request = |method: reqwest::Method, path: &str, token: &str, data: Value| {
        let mut req = client.request(method, url(path)).bearer_auth(token);
        if !data.is_null() {
            req = req.json(&data);
        }
        async move {
            let reply = req.send().await.unwrap();
            let status = reply.status().as_u16();
            let body = reply.json::<Value>().await.unwrap();
            (status, body)
        }
    };
    use reqwest::Method as M;
    let write = |path: &str, data: Value| {
        let response = request(M::POST, path, &owner, data);
        async move {
            let (status, result) = response.await;
            assert!((200..300).contains(&status), "{status} {result}");
            result
        }
    };
    let get = |path: &str| {
        let response = request(M::GET, path, &owner, Value::Null);
        async move {
            let (status, result) = response.await;
            assert_eq!(status, 200, "{result}");
            result
        }
    };
    let profile = |id: &str, token: &str, paused: bool| {
        let response = request(
            M::PUT,
            &format!("persona-agents/{id}"),
            token,
            json!({
                "name":"Test operator","persona":"fixture-persona","avatar":"Nova","providerId":"fixture-agent","model":"operator-selected",
                "allowedTools":["file.read"],"repositoryIds":[],"skillIds":[],"paused":paused,
                "schedule":{"kind":"adaptive","rules":""},"notificationChannels":[],"notificationEvents":[]
            }),
        );
        async move {
            let (status, result) = response.await;
            assert!((200..300).contains(&status), "{status} {result}");
        }
    };
    profile("worker", &owner, false).await;
    profile("foreign", &other, false).await;
    profile("legacy-worker", &owner, false).await;
    {
        // Older rows can predate the optional model and approval fields.
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(3)).unwrap();
        let updated = db
            .execute(
                "UPDATE persona_agents
                 SET data = json_remove(data, '$.model', '$.requiresApproval')
                 WHERE id = 'legacy-worker'
                   AND user_id = (SELECT id FROM users WHERE username = 'owner')",
                [],
            )
            .unwrap();
        assert_eq!(updated, 1);
    }
    let root = gateway.directory.join("repo");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/file"), "base").unwrap();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &gateway.directory)
            .current_dir(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{:?}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "-q"]);
    std::fs::write(root.join("sentinel"), "local").unwrap();
    git(&["add", "src", "sentinel"]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@localhost",
        "commit",
        "-qm",
        "base",
    ]);
    let repo = write("repos", json!({"name":"Owned","localPath":root})).await;
    let plans = format!("repos/{}/plans", repo["repo"]["id"].as_str().unwrap());
    for (title, worker, expect) in [
        (
            "foreign",
            json!({"kind":"agent","agentId":"foreign"}),
            "agent_unavailable",
        ),
        (
            "full",
            json!({"kind":"acp","providerId":"full-only"}),
            "agent_unavailable",
        ),
        (
            "injected",
            json!({"kind":"agent","agentId":"worker","base":{"kind":"jait"}}),
            "invalid_worker",
        ),
        (
            "quota",
            json!({"kind":"acp","providerId":"fixture-agent","model":"operator-selected"}),
            "ready",
        ),
        (
            "direct",
            json!({"kind":"acp","providerId":"fixture-agent","model":"operator-selected"}),
            "passed",
        ),
        (
            "Profile",
            json!({"kind":"agent","agentId":"worker"}),
            "passed",
        ),
        (
            "Legacy profile",
            json!({"kind":"agent","agentId":"legacy-worker"}),
            "passed",
        ),
        (
            "cancel",
            json!({"kind":"acp","providerId":"fixture-agent","model":"operator-selected"}),
            "cancelled",
        ),
        (
            "pause",
            json!({"kind":"agent","agentId":"worker"}),
            "interrupted",
        ),
        (
            "paused",
            json!({"kind":"agent","agentId":"worker"}),
            "agent_unavailable",
        ),
    ] {
        let task = json!({"id":"write","title":title,"status":"approved","worker":worker,"resources":{"writes":["src"]},"maxAttempts":1,"timeoutSeconds":45,
            "verification":[{"id":"result","label":"Output","check":{"kind":"content","path":"src/result.txt","contains":["approved-acp"]}}]});
        let mut tasks = vec![task];
        if title == "quota" {
            let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
            db.busy_timeout(Duration::from_secs(3)).unwrap();
            db.execute_batch("INSERT INTO provider_accounts(id,user_id,provider_type,node_id,label,created_at,updated_at)
                SELECT 'quota-fixture',id,'fixture-agent','gateway','fixture','now','now' FROM users WHERE username='owner';
                INSERT INTO provider_usage(account_id,rate_limit_type,provider_type,status,utilization,resets_at,is_using_overage,raw_json,updated_at)
                VALUES ('quota-fixture','monthly','fixture-agent','rejected',1.0,NULL,0,'{}','now');").unwrap();
            tasks.push(json!({"id":"check","title":"Local","status":"approved","worker":{"kind":"none"},
                "resources":{"reads":["sentinel"]},"maxAttempts":1,"verification":[{"id":"local","label":"Local",
                    "check":{"kind":"content","path":"sentinel","contains":["local"]}}]}));
        }
        let plan = write(&plans, json!({"title":"ACP","tasks":tasks})).await;
        let (status, run) = request(
            M::POST,
            &format!("plans/{}/runs", plan["plan"]["id"].as_str().unwrap()),
            &owner,
            json!({}),
        )
        .await;
        if matches!(expect, "agent_unavailable" | "invalid_worker") {
            assert_eq!(status, 400, "{title} {run}");
            assert_eq!(run["issues"][0]["code"], expect, "{run}");
            assert!(
                get("consent/pending").await["requests"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            continue;
        }
        assert_eq!(status, 201, "{title} {run}");
        let id = run["run"]["id"].as_str().unwrap();
        let path = format!("plan-runs/{id}");
        let session = format!("workflow:{id}");
        if title == "quota" {
            tokio::time::timeout(Duration::from_secs(15), async {
                loop {
                    let info = get(&path).await;
                    let tasks = info["run"]["tasks"].as_array().unwrap();
                    let waiting = tasks.iter().find(|t| t["taskId"] == "write").unwrap();
                    assert_eq!(waiting["state"], "ready", "{info}");
                    assert_eq!(waiting["attemptCount"], 0);
                    let check = tasks.iter().find(|t| t["taskId"] == "check").unwrap();
                    if check["state"] == "passed" {
                        break;
                    }
                    assert!(
                        matches!(check["state"].as_str(), Some("ready" | "running")),
                        "{info}"
                    );
                    tokio::time::sleep(Duration::from_millis(32)).await;
                }
            })
            .await
            .unwrap();
            assert!(
                get("consent/pending").await["requests"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
            write(&format!("{path}/cancel"), json!({})).await;
            let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
            db.busy_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(db.execute("UPDATE provider_usage SET resets_at='2001-01-01T00:00:00Z' WHERE account_id='quota-fixture'",[]).unwrap(),1);
            continue;
        }
        let req = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(req) = get("consent/pending").await["requests"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["sessionId"] == session)
                {
                    break req.clone();
                }
                let info = get(&path).await;
                assert_eq!(info["run"]["status"], "running", "{title} {info}");
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(req["toolName"], "acp.fixture-agent");
        assert!(!req.to_string().contains("private-fixture-value"));
        assert!(req["preview"].to_string().contains("src/result.txt"));
        assert_eq!(req["individualApproval"], true);
        let current = get(&path).await;
        let task = &current["run"]["tasks"][0];
        assert_eq!(task["tools"], json!([]));
        assert!(
            task["agentRef"]
                .as_str()
                .unwrap()
                .starts_with("acp:fixture-agent:")
        );
        let worktree = std::path::Path::new(task["worktreeRef"].as_str().unwrap());
        assert!(!worktree.join("src/result.txt").exists());
        if matches!(title, "Profile" | "Legacy profile") {
            assert_eq!(task["workerLabel"], "agent:Test operator");
        }
        let consent = format!("consent/{}", req["id"].as_str().unwrap());
        // TS parity (consent-workflow.test.ts): worker sessions never bulk-approve,
        // so approve-all is not found rather than individually-approval-required.
        assert_eq!(
            request(
                M::POST,
                &format!("{consent}/approve-all"),
                &owner,
                json!({})
            )
            .await
            .0,
            404
        );
        assert!(matches!(
            request(M::POST, &format!("{consent}/approve"), &other, json!({}))
                .await
                .0,
            403 | 404
        ));
        if title == "cancel" {
            let response = write(&format!("{path}/cancel"), json!({})).await;
            assert_eq!(response["run"]["status"], "cancelled");
            tokio::time::timeout(Duration::from_secs(8), async {
                loop {
                    let pending = get("consent/pending").await;
                    if !pending["requests"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|prompt| prompt["id"] == req["id"])
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(32)).await;
                }
            })
            .await
            .expect("cancelled attempt's approval was removed");
        } else {
            if title == "pause" {
                profile("worker", &owner, true).await;
            }
            let (decision, _) =
                request(M::POST, &format!("{consent}/approve"), &owner, json!({})).await;
            assert!(decision == 200 || title == "pause" && decision == 404);
        }
        let final_run = tokio::time::timeout(Duration::from_secs(18), async {
            loop {
                let info = get(&path).await;
                if info["run"]["tasks"][0]["state"] != "running" {
                    break info["run"].clone();
                }
                tokio::time::sleep(Duration::from_millis(32)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            final_run["tasks"][0]["state"], expect,
            "{title} {final_run}"
        );
        assert!(!root.join("src/result.txt").exists());
        if expect == "passed" {
            assert_eq!(
                git(&["show", &format!("jait/wf/{id}/integration:src/result.txt")]),
                "approved-acp"
            );
        } else {
            assert!(!worktree.join("src/result.txt").exists());
            assert!(
                get("consent/pending").await["requests"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        }
    }
}
