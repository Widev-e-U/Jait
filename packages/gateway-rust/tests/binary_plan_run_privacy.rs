//! The isolated gateway must prevent storage of authenticated run views and denials.
#[path = "support/fixture.rs"]
mod fixture;
#[path = "support/private_reads.rs"]
mod private_reads;

use reqwest::header::CACHE_CONTROL;
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{path::Path, process::Command, time::Duration};

fn save_run(directory: &Path) {
    // All Git operations stay in this new checkout. No remote or worker is needed.
    let checkout = directory.join("checkout");
    std::fs::create_dir(&checkout).unwrap();
    for args in [
        &["init", "-b", "main"][..],
        &["commit", "--allow-empty", "-m", "Base"],
    ] {
        let output = Command::new("git")
            .current_dir(&checkout)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", directory)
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
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let db = Connection::open(directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let definition = json!({"order":["first"],"tasks":[{
        "id":"first","title":"Review","dependsOn":[],"maxAttempts":1,
        "claims":{"reads":["notes.txt"],"writes":[]}
    }]});
    db.execute(
        "INSERT INTO automation_repositories (id, name, local_path, user_id, created_at, updated_at)
         SELECT 'repo', 'Local checkout', ?1, id, '2026-01-01', '2026-01-01' FROM users WHERE username = 'owner'",
        [checkout.to_str().unwrap()],
    ).unwrap();
    db.execute(
        "INSERT INTO orchestration_runs (id, repo_id, user_id, title, status, paused, max_workers, definition, created_at, updated_at)
         SELECT 'run', 'repo', id, 'Saved run', 'failed', 1, 1, ?1, '2026-01-01', '2026-01-02' FROM users WHERE username = 'owner'",
        [definition.to_string()],
    ).unwrap();
    db.execute(
        "INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, updated_at)
         VALUES ('run', 'first', 'failed', 1, '2026-01-02')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, outcome, started_at)
         VALUES ('attempt', 'run', 'first', 1, 'failed', ?1, '2026-01-02')",
        [json!({"report":{"summary":"Report"}}).to_string()],
    ).unwrap();
}

#[tokio::test]
async fn plan_run_reads_prevent_storage_without_changing_the_saved_run() {
    let gateway = fixture::Gateway::launch(
        "plan-run-privacy",
        "isolated-plan-run-privacy-secret",
        |_, command| {
            command.env("PATH", std::env::var_os("PATH").unwrap());
        },
    );
    let readers = private_reads::Readers::register(&gateway.base).await;
    save_run(&gateway.directory);
    let list = "/api/plan-runs";
    let detail = "/api/plan-runs/run";
    let attempts = "/api/plan-runs/run/tasks/first/attempts";
    let integration = "/api/plan-runs/run/integration";
    let templates = "/api/plan-templates";
    let before = readers.read(list, &readers.owner, 200).await;
    let run = readers.read(detail, &readers.owner, 200).await;
    assert_eq!(before, json!({"runs":[run["run"]]}));
    assert_eq!(run["run"]["id"], "run");
    assert_eq!(run["run"]["status"], "failed");
    assert_eq!(run["run"]["paused"], true);
    assert_eq!(run["run"]["pendingApprovals"], json!([]));
    let history = readers.read(attempts, &readers.owner, 200).await;
    assert_eq!(history["attempts"][0]["id"], "attempt");
    assert_eq!(history["attempts"][0]["result"]["summary"], "Report");
    let branch = readers.read(integration, &readers.owner, 200).await;
    assert_eq!(branch["integration"]["runId"], "run");
    assert_eq!(branch["integration"]["targetBranch"], "main");
    assert_eq!(branch["integration"]["exists"], false);

    let catalog: Value =
        serde_json::from_str(include_str!("../src/services/plan-templates.json")).unwrap();
    for token in [&readers.owner, &readers.other] {
        assert_eq!(readers.read(templates, token, 200).await, catalog);
    }
    assert_eq!(
        readers.read(list, &readers.other, 200).await,
        json!({"runs":[]})
    );
    for path in [detail, attempts, integration] {
        assert_eq!(
            readers.read(path, &readers.other, 404).await,
            json!({"error":"run not found"})
        );
    }
    for path in [list, detail, attempts, integration, templates] {
        assert_eq!(
            readers.read(path, "", 401).await,
            json!({"detail":"login_required"})
        );
    }
    assert_eq!(
        readers
            .read(
                "/api/plan-runs/run/tasks/missing/attempts",
                &readers.owner,
                404
            )
            .await,
        json!({"error":"task not found"})
    );

    // A read policy must leave the template validation response alone.
    let response = readers
        .client
        .post(format!("{}{templates}/missing/instantiate", gateway.base))
        .bearer_auth(&readers.owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    assert!(!response.headers().contains_key(CACHE_CONTROL));
    assert_eq!(readers.read(list, &readers.owner, 200).await, before);
    assert_eq!(readers.read(attempts, &readers.owner, 200).await, history);
    assert_eq!(readers.read(integration, &readers.owner, 200).await, branch);
}
