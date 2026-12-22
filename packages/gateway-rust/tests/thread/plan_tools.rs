//! Plan chat tools exercise the composed routes, supervisor, SQLite and Git.
//! No provider is needed for these check-only tasks.
use super::{Chats, Duration, Value, json};
use std::path::Path;

const CREATE: &str = "plan.create";
const START: &str = "plan.run.start";
const APPLY: &str = "plan.run.apply";
const CLEAN: &str = "plan.run.cleanup";

impl Chats {
    async fn read_plan(&self, name: &str, body: Value) -> Value {
        let result = tokio::time::timeout(Duration::from_secs(8), self.start_call(name, &body))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(result["ok"], true, "{name}: {result}");
        result["data"].clone()
    }
    async fn patch_plan(&self, id: &str, patch: Value) {
        self.client
            .patch(self.url(&format!("plans/{id}")))
            .bearer_auth(&self.token)
            .json(&patch)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
    }
    async fn finished_plan(&self, id: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let view = self.read_plan("plan.run.status", json!({"runId":id})).await;
                if view["status"] != "running" {
                    break view;
                }
                tokio::time::sleep(Duration::from_millis(45)).await;
            }
        })
        .await
        .unwrap()
    }
}
fn check_draft() -> Value {
    json!({"title":"Check output","tasks":[{"id":"check","title":"Verify output","worker":{"kind":"none"},
        "resources":{"reads":["report.txt"]},"maxAttempts":1,"verification":[{"id":"report","label":"Report",
        "check":{"kind":"artifact","path":"report.txt"}}]}]})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_tools_draft_requires_owner_approval_before_dispatch_and_scopes_history() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    let templates = h.read_plan("plan.template.list", json!({})).await;
    assert!(
        templates
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == "docs-update")
    );
    h.denied(CREATE, check_draft()).await;
    let repo = h
        .post(
            "repos",
            json!({"name":"Local fixture","localPath":h.gateway.directory}),
        )
        .await;
    let repo_id = repo["repo"]["id"].as_str().unwrap();
    std::fs::write(h.gateway.directory.join("report.txt"), "fixture output").unwrap();
    let mut invalid = check_draft();
    invalid["tasks"][0]["status"] = json!("approved");
    h.denied(CREATE, invalid).await;
    let mut broken = check_draft();
    broken["tasks"][0]["dependsOn"] = json!(["absent"]);
    let bad = h.denied(CREATE, broken).await;
    assert_eq!(
        bad["data"]["issues"][0]["code"], "missing_dependency",
        "{bad}"
    );
    let (review, job) = h.reviewed(CREATE, check_draft()).await;
    assert_eq!(review["preview"]["target"]["repository"]["repoId"], repo_id);
    assert_eq!(h.finish(review, job, false).await["ok"], false);
    assert_eq!(
        h.get(&format!("repos/{repo_id}/plans")).await["plans"],
        json!([])
    );
    let draft = h.approve(CREATE, check_draft()).await;
    assert_eq!(draft["repoId"], repo_id);
    assert_eq!(draft["approvalRequired"], true);
    assert_eq!(draft["plan"]["status"], "draft");
    assert_eq!(draft["plan"]["tasks"][0]["status"], "proposed");
    let id = draft["planId"].as_str().unwrap();
    let start = json!({"planId":id,"maxWorkers":1});
    h.denied(START, start.clone()).await;
    let mut tasks = draft["plan"]["tasks"].clone();
    tasks[0]["status"] = json!("approved");
    h.patch_plan(id, json!({"tasks":tasks})).await;
    let (review, job) = h.reviewed(START, start.clone()).await;
    h.patch_plan(id, json!({"title":"New title"})).await;
    assert_eq!(h.finish(review, job, true).await["ok"], false);
    assert_eq!(h.read_plan("plan.run.list", json!({})).await, json!([]));
    let run = h.approve(START, start).await;
    assert_eq!(run["originSessionId"], h.source());
    assert_eq!(run["maxWorkers"], 1);
    let run_id = run["id"].as_str().unwrap();
    let view = h.finished_plan(run_id).await;
    assert_eq!(view["status"], "passed", "{view}");
    assert_eq!(view["tasks"][0]["workerLabel"], "none");
    assert_eq!(view["tasks"][0]["tools"], json!([]));
    // The registry decorates a top-level object with its page link. It
    // returns list entries as stored. Check the link and the entire run.
    let mut detail = view;
    assert_eq!(
        detail.as_object_mut().unwrap().remove("pageLinks"),
        Some(json!([{"pageId":"chat","title":"Chat","href":"/"}]))
    );
    assert_eq!(
        h.read_plan("plan.run.list", json!({})).await,
        json!([detail])
    );
    let attempts = json!({"runId":run_id,"taskId":"check"});
    assert_eq!(
        h.read_plan("plan.run.attempts", attempts.clone()).await,
        h.get(&format!("plan-runs/{run_id}/tasks/check/attempts"))
            .await["attempts"]
    );
    let invitation = h.post("auth/invitations", json!({})).await;
    let other=h.post("auth/register",json!({"username":"plan-guest","password":"other-test-password","invitation":invitation["invitation"]})).await;
    let token = other["access_token"].as_str().unwrap().to_owned();
    let source = h
        .client
        .post(h.url("sessions"))
        .bearer_auth(&token)
        .json(&json!({"name":"Other"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let guest = Chats { token, source, ..h };
    assert_eq!(guest.read_plan("plan.run.list", json!({})).await, json!([]));
    for tool in [
        "plan.run.status",
        "plan.run.integration",
        APPLY,
        CLEAN,
        "plan.run.cancel",
        "plan.run.resume",
    ] {
        let result = guest.denied(tool, json!({"runId":run_id})).await;
        assert!(!result.to_string().contains("New title"));
    }
    guest.denied("plan.run.attempts", attempts).await;
    guest.denied(START, json!({"planId":id})).await;
    let mut foreign = check_draft();
    foreign["repoId"] = json!(repo_id);
    guest.denied(CREATE, foreign).await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_tools_create_template_draft_with_title_override_in_current_repo() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    let repo = h
        .post(
            "repos",
            json!({"name":"Template fixture","localPath":h.gateway.directory}),
        )
        .await;
    let repo_id = repo["repo"]["id"].as_str().unwrap();
    let input = json!({
        "title": "  Refresh the guide  ",
        "template": {"id":"docs-update","params":{"codeDir":"src","doc":"docs/guide.md"}}
    });
    let missing_param = json!({"template":{"id":"docs-update","params":{"codeDir":"src"}}});
    let rejected = h.denied(CREATE, missing_param).await;
    assert!(rejected["message"].as_str().unwrap().contains("doc"));
    assert_eq!(
        h.get(&format!("repos/{repo_id}/plans")).await["plans"],
        json!([])
    );

    let (review, job) = h.reviewed(CREATE, input).await;
    assert_eq!(review["preview"]["target"]["repository"]["repoId"], repo_id);
    let result = h.finish(review, job, true).await;
    assert_eq!(result["ok"], true, "{result}");
    let draft = &result["data"];
    assert_eq!(draft["repoId"], repo_id);
    assert_eq!(draft["approvalRequired"], true);
    assert_eq!(draft["order"], json!(["update"]));
    assert_eq!(draft["plan"]["title"], "Refresh the guide");
    let task = &draft["plan"]["tasks"][0];
    assert_eq!(task["title"], "Update docs/guide.md");
    assert_eq!(task["status"], "proposed");
    assert_eq!(task["resources"]["reads"], json!(["src"]));
    assert_eq!(task["resources"]["writes"], json!(["docs/guide.md"]));
    assert_eq!(task["verification"][0]["check"]["path"], "docs/guide.md");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_tools_inspect_interrupted_runs_before_retry_or_cancel() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    h.post(
        "repos",
        json!({"name":"Local fixture","localPath":h.gateway.directory}),
    )
    .await;
    std::fs::write(h.gateway.directory.join("report.txt"), "fixture output").unwrap();
    let draft = h.approve(CREATE, check_draft()).await;
    let id = draft["planId"].as_str().unwrap();
    let mut tasks = draft["plan"]["tasks"].clone();
    tasks[0]["status"] = json!("approved");
    h.patch_plan(id, json!({"tasks":tasks})).await;
    let run = h.approve(START, json!({"planId":id})).await;
    let key = run["id"].as_str().unwrap();
    assert_eq!(h.finished_plan(key).await["status"], "passed");
    let interrupt = || {
        let mut db =
            rusqlite::Connection::open(h.gateway.directory.join("gateway.sqlite")).unwrap();
        let tx = db.transaction().unwrap();
        assert_eq!(tx.execute("UPDATE orchestration_runs SET status='interrupted',paused=1,finished_at=NULL WHERE id=?1",[key]).unwrap(),1);
        assert_eq!(tx.execute("UPDATE orchestration_task_runs SET state='interrupted',finished_at=NULL WHERE run_id=?1",[key]).unwrap(),1);
        tx.commit().unwrap();
    };
    interrupt();
    for (tool, path, args) in [
        (APPLY, "apply", json!({"allowPartial":true})),
        (CLEAN, "cleanup", json!({"deleteMergedBranches":true})),
    ] {
        let mut input = args.clone();
        input["runId"] = json!(key);
        h.denied(tool, input).await;
        let response = h
            .client
            .post(h.url(&format!("plan-runs/{key}/{path}")))
            .bearer_auth(&h.token)
            .json(&args)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 409);
        assert!(
            response.json::<Value>().await.unwrap()["error"]
                .as_str()
                .unwrap()
                .contains("workers")
        );
    }
    let retry = json!({"runId":key,"decisions":[{"taskId":"check","decision":"retry","note":"Reviewed interrupted task."}]});
    let (review, job) = h.reviewed("plan.run.resume", retry.clone()).await;
    assert_eq!(review["preview"]["decisions"], retry["decisions"]);
    assert_eq!(h.finish(review, job, false).await["ok"], false);
    assert_eq!(
        h.read_plan("plan.run.status", json!({"runId":key})).await["status"],
        "interrupted"
    );
    h.approve("plan.run.resume", retry).await;
    let view = h.finished_plan(key).await;
    assert_eq!(view["status"], "passed", "{view}");
    assert_eq!(view["tasks"][0]["attemptCount"], 2);
    interrupt();
    let cancelled = h
        .approve(
            "plan.run.cancel",
            json!({"runId":key,"reason":"  Done inspecting  "}),
        )
        .await;
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["error"], "Done inspecting");
    assert_eq!(
        h.get(&format!("plan-runs/{key}")).await["run"]["error"],
        "Done inspecting"
    );
    h.denied("plan.run.cancel", json!({"runId":key,"reason":" "}))
        .await;
}

fn git(path: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .current_dir(path)
        .env_remove("GIT_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", path.join("unused"))
        .args([
            "-c",
            "user.name=Local Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plan_tools_bind_git_approval_to_checkout_and_commits_and_preserve_unmerged_work() {
    let h = Chats::start("http://127.0.0.1:9/v1").await;
    let dir = h.gateway.directory.join("plan-fixture");
    std::fs::create_dir(&dir).unwrap();
    let command = |args: &[&str]| git(&dir, args);
    command(&["init", "-b", "main"]);
    std::fs::write(dir.join("report.txt"), "original").unwrap();
    command(&["add", "report.txt"]);
    command(&["commit", "-m", "base"]);
    let repo = h
        .post(
            "repos",
            json!({"name":"Workflow repository","localPath":dir}),
        )
        .await;
    let mut draft = check_draft();
    draft["repoId"] = repo["repo"]["id"].clone();
    let plan = h.approve(CREATE, draft).await;
    let id = plan["planId"].as_str().unwrap();
    let mut tasks = plan["plan"]["tasks"].clone();
    tasks[0]["status"] = json!("approved");
    h.patch_plan(id, json!({"tasks":tasks})).await;
    let run = h.approve(START, json!({"planId":id})).await;
    let key = run["id"].as_str().unwrap();
    assert_eq!(h.finished_plan(key).await["status"], "passed");
    let input = json!({"runId":key});
    let branch = format!("jait/wf/{key}/integration");
    command(&["checkout", "-b", &branch]);
    std::fs::write(dir.join("report.txt"), "reviewed").unwrap();
    command(&["commit", "-a", "-m", "review"]);
    command(&["checkout", "main"]);
    let snapshot = h.read_plan("plan.run.integration", input.clone()).await;
    assert_eq!(snapshot["changedFiles"], json!(["report.txt"]));
    let (prompt, call) = h.reviewed(APPLY, input.clone()).await;
    assert_eq!(prompt["preview"]["integration"]["head"], snapshot["head"]);
    command(&["checkout", &branch]);
    std::fs::write(dir.join("report.txt"), "later").unwrap();
    command(&["commit", "-a", "-m", "change after review"]);
    command(&["checkout", "main"]);
    assert_eq!(h.finish(prompt, call, true).await["ok"], false);
    assert_eq!(
        std::fs::read_to_string(dir.join("report.txt")).unwrap(),
        "original"
    );
    assert_eq!(h.approve(APPLY, input.clone()).await["merged"], true);
    assert_eq!(
        std::fs::read_to_string(dir.join("report.txt")).unwrap(),
        "later"
    );
    let pending = format!("jait/wf/{key}/unfinished");
    command(&["checkout", "-b", &pending]);
    command(&["commit", "--allow-empty", "-m", "keep"]);
    command(&["checkout", "main"]);
    let cleanup = json!({"runId":key,"deleteMergedBranches":true});
    let (prompt, call) = h.reviewed(CLEAN, cleanup.clone()).await;
    command(&["branch", &format!("jait/wf/{key}/another")]);
    assert_eq!(h.finish(prompt, call, true).await["ok"], false);
    let cleaned = h.approve(CLEAN, cleanup).await;
    assert!(
        cleaned["deletedBranches"]
            .as_array()
            .unwrap()
            .contains(&json!(branch))
    );
    let branches = command(&["branch", "--list", "--format=%(refname:short)"]);
    assert!(branches.lines().any(|b| b == pending));
    assert!(!branches.lines().any(|b| b == branch));
}
