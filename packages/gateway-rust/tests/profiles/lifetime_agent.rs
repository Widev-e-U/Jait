use super::{Gateway, register_two_users};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::time::Duration;

async fn listed_profiles(client: &reqwest::Client, gateway: &Gateway, token: &str) -> Vec<Value> {
    let list: Value = client
        .get(format!("{}/api/persona-agents", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    list["agents"].as_array().unwrap().clone()
}

fn assert_no_implicit_work_or_approvals(gateway: &Gateway) {
    let db = Connection::open_with_flags(
        gateway.directory.join("gateway.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    for table in [
        "scheduled_jobs",
        "scheduled_job_runs",
        "agent_threads",
        "consent_session_approvals",
        "consent_tool_approvals",
    ] {
        let rows: i64 = db
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(rows, 0, "unexpected rows in {table}");
    }
}

#[tokio::test]
async fn lifetime_agent_profile_survives_restart_without_starting_work() {
    let mut gateway = Gateway::start(&[]);
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, other) = register_two_users(&client, &gateway.base).await;
    let settings = json!({"disabled_tools": ["terminal.run"], "default_agent_sandbox": true});
    let settings_url = format!("{}/api/auth/settings", gateway.base);
    let initial: Value = client
        .patch(settings_url)
        .bearer_auth(&owner)
        .json(&settings)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial["disabled_tools"], settings["disabled_tools"]);
    assert_eq!(
        initial["default_agent_sandbox"],
        settings["default_agent_sandbox"]
    );
    assert_no_implicit_work_or_approvals(&gateway);

    // Edited template text on the same initial draft used by the creation UI.
    let id = "lifetime-agent";
    let profile = json!({
        "name": "Jait Lifetime Agent",
        "role": "Maintenance and release follow-through",
        "persona": "Reconcile pending work and verify releases in the projects I authorize.",
        "avatar": "Nova",
        "providerId": "jait",
        "model": null,
        "reportsToId": null,
        "tasks": [],
        "repositoryIds": [],
        "schedule": {"kind": "adaptive", "rules": ""},
        "notificationChannels": [],
        "notificationEvents": ["task_done", "blocked", "question"],
        "paused": true,
        "updatedAt": "2026-01-01T00:00:00.000Z",
    });
    let profile_url = format!("{}/api/persona-agents/{id}", gateway.base);
    let saved: Value = client
        .put(&profile_url)
        .bearer_auth(&owner)
        .json(&profile)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved["id"], id);
    for field in [
        "name",
        "role",
        "persona",
        "providerId",
        "paused",
        "schedule",
        "tasks",
        "repositoryIds",
    ] {
        assert_eq!(saved[field], profile[field], "{field}");
    }

    let mut changed = profile;
    changed["name"] = json!("Another account's edit");
    let anonymous = client
        .put(&profile_url)
        .json(&changed)
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    let foreign = client
        .put(&profile_url)
        .bearer_auth(&other)
        .json(&changed)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
    assert!(listed_profiles(&client, &gateway, &other).await.is_empty());
    assert_no_implicit_work_or_approvals(&gateway);

    gateway.restart();

    let profiles = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let profiles = listed_profiles(&client, &gateway, &owner).await;
            assert_eq!(profiles.len(), 1);
            if profiles[0]["checkHistory"][0]["trigger"] == "gateway startup" {
                break profiles;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("startup self-check outcome");
    let outcome = &profiles[0]["checkHistory"][0];
    assert_eq!(outcome["status"], "skipped");
    assert_eq!(outcome["summary"], "Scheduled work is paused.");
    for (field, value) in saved.as_object().unwrap() {
        assert_eq!(&profiles[0][field], value, "{field}");
    }
    assert!(listed_profiles(&client, &gateway, &other).await.is_empty());
    let current: Value = client
        .get(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(current["disabled_tools"], settings["disabled_tools"]);
    assert_eq!(
        current["default_agent_sandbox"],
        settings["default_agent_sandbox"]
    );
    assert_no_implicit_work_or_approvals(&gateway);
}
