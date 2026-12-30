use super::Gateway;
use jait_gateway::{
    db::{apply_migrations_through, schema_version},
    services::users::UserService,
};
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use std::{path::Path, time::Duration};

fn seed_legacy_profiles(
    database: &Path,
    updated: &str,
    password: &str,
) -> [(&'static str, &'static str, String, Value); 2] {
    let db = Connection::open(database).unwrap();
    apply_migrations_through(&db, 103).unwrap();
    assert_eq!(schema_version(&db), 103);

    [("boot-editor", "editor"), ("boot-reviewer", "reviewer")].map(|(username, id)| {
        let user = UserService::new(&db)
            .create_user(username, password)
            .unwrap();
        let mut profile = json!({
            "name": id,
            "persona": "Help the owner",
            "avatar": "Nova",
            "providerId": "jait",
            "requiresApproval": false,
            "paused": true,
            "repositoryIds": [],
            "schedule": {"kind": "adaptive", "rules": ""},
            "notificationChannels": [],
            "notificationEvents": [],
        });
        profile["tasks"] = json!([{"id": id, "prompt": format!("Prepare the {id} briefing")}]);
        profile["skillIds"] = json!(["email"]);
        profile["usesAllSkills"] = json!(false);
        profile["allowedTools"] = json!(["todo"]);
        db.execute(
            "INSERT INTO persona_agents (id, user_id, data, updated_at) VALUES (?, ?, ?, ?)",
            params![id, user.id, profile.to_string(), updated],
        )
        .unwrap();
        profile["skillIds"] = json!([]);
        profile["usesAllSkills"] = json!(true);
        profile["allowedTools"] = json!([]);
        (username, id, user.id, profile)
    })
}

#[tokio::test]
async fn persona_profile_migration_preserves_tasks_and_owner_scope_through_the_binary() {
    let updated = "2026-01-01T00:00:00.000Z";
    let password = "MigrationFixture123!";
    let (gw, profiles) = Gateway::start_with_database(&[], |database| {
        seed_legacy_profiles(database, updated, password)
    });
    let database = gw.directory.join("gateway.sqlite");
    let db = Connection::open_with_flags(&database, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let migration: String = db
        .query_row("SELECT name FROM _migrations WHERE id = 104", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(migration, "inherit_agent_settings");

    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    for (username, id, owner, profile) in profiles {
        let (stored_owner, data, timestamp): (String, String, String) = db
            .query_row(
                "SELECT user_id, data, updated_at FROM persona_agents WHERE id = ?",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(stored_owner, owner);
        assert_eq!(timestamp, updated);
        assert_eq!(serde_json::from_str::<Value>(&data).unwrap(), profile);

        let login: Value = http
            .post(format!("{}/api/auth/login", gw.base))
            .json(&json!({"username": username, "password": password}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let response: Value = http
            .get(format!("{}/api/persona-agents", gw.base))
            .bearer_auth(login["access_token"].as_str().unwrap())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let agents = response["agents"].as_array().unwrap();
        assert_eq!(agents.len(), 1, "{response}");
        let agent = &agents[0];
        assert_eq!(agent["id"], id);
        assert_eq!(agent["userId"], owner);
        for field in ["tasks", "skillIds", "usesAllSkills", "allowedTools"] {
            assert_eq!(agent[field], profile[field]);
        }
    }
}

#[tokio::test]
async fn stored_diagnostics_are_ignored_and_live_history_is_owner_scoped() {
    use jait_gateway::services::persona_profiles;

    let password = "DiagnosticsFixture123!";
    let (gw, profiles) = Gateway::start_with_database(&[], |database| {
        let profiles = seed_legacy_profiles(database, "2026-01-01T00:00:00.000Z", password);
        let db = Connection::open(database).unwrap();
        apply_migrations_through(&db, 104).unwrap();
        for (_, id, _, _) in &profiles {
            db.execute(
                "UPDATE persona_agents SET data=json_patch(data,?1) WHERE id=?2",
                params![
                    json!({"checkHistory":[{"at":99}],"activeTasks":99,"liveState":"stale"})
                        .to_string(),
                    id
                ],
            )
            .unwrap();
        }
        profiles
    });
    // The startup sweep records a skipped check even for paused profiles.
    // Seed after both outcomes so the ten newest checks are deterministic.
    {
        let mut db = Connection::open_with_flags(
            gw.directory.join("gateway.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_WRITE,
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let ready: i64 = db
                    .query_row(
                        "SELECT COUNT(DISTINCT p.id) FROM persona_agents p
                     JOIN agent_check_history h ON h.agent_id=p.id AND h.user_id=p.user_id
                     WHERE json_extract(h.outcome,'$.trigger')='gateway startup'
                     AND json_extract(h.outcome,'$.status')='skipped'",
                        [],
                        |row| row.get(0),
                    )
                    .unwrap();
                if ready == 2 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("both paused agents should record startup checks");
        let tx = db.transaction().unwrap();
        for (index, (_, id, owner, _)) in profiles.iter().enumerate() {
            for at in 0..=12 {
                let user = if at == 12 {
                    &profiles[1 - index].2
                } else {
                    owner
                };
                tx.execute(
                    "INSERT INTO agent_check_history(user_id,agent_id,outcome) VALUES(?,?,?)",
                    params![user, id, json!({"at":at,"agent":id}).to_string()],
                )
                .unwrap();
            }
        }
        tx.commit().unwrap();
    }
    let db = Connection::open_with_flags(
        gw.directory.join("gateway.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    for (index, (username, id, owner, profile)) in profiles.iter().enumerate() {
        let stored = || {
            db.query_row("SELECT data FROM persona_agents WHERE id=?", [id], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
        };
        let before = stored();
        assert_eq!(
            serde_json::from_str::<Value>(&before).unwrap()["checkHistory"][0]["at"],
            99
        );
        let raw = persona_profiles::select(&db, id, owner).unwrap().unwrap();
        assert_eq!(raw["tasks"], profile["tasks"]);
        for key in ["checkHistory", "activeTasks", "liveState"] {
            assert!(raw.get(key).is_none(), "{key}");
        }
        assert_eq!(persona_profiles::list(&db, owner).unwrap(), vec![raw]);
        assert!(
            persona_profiles::select(&db, id, &profiles[1 - index].2)
                .unwrap()
                .is_none()
        );

        let login: Value = http
            .post(format!("{}/api/auth/login", gw.base))
            .json(&json!({"username":username,"password":password}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let response: Value = http
            .get(format!("{}/api/persona-agents", gw.base))
            .bearer_auth(login["access_token"].as_str().unwrap())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        let agents = response["agents"].as_array().unwrap();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0]["id"], *id);
        assert_eq!(agents[0]["userId"], owner.as_str());
        let expected: Vec<_> = (2..12)
            .rev()
            .map(|at| json!({"at":at,"agent":id}))
            .collect();
        assert_eq!(agents[0]["checkHistory"], json!(expected));
        assert_eq!(agents[0]["activeTasks"], 0);
        assert_eq!(agents[0]["liveState"], "idle");
        assert_eq!(stored(), before);
    }
}
