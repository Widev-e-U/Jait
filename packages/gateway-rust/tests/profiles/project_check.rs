//! Exercise the real scheduler and a local stand-in for a registered CLI.
//! The private runner and real provider accounts are never contacted.
use super::*;

#[tokio::test]
async fn persona_self_check_runs_assigned_project_once_after_a_historical_block() {
    let mock = r#"
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1}}\n' "$id" ;;
    *'"method":"session/new"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"review"}}\n' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' "$line" >> "$HOME/check-prompts"
      pwd > "$HOME/check-path"
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"review","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Reviewed the project."}}}}'
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn"}}\n' "$id" ;;
    *) if [ -n "$id" ]; then printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"; fi ;;
  esac
done"#;
    let app = axum::Router::new().fallback(|axum::Json(body): axum::Json<Value>| async move {
        let choice = if body.to_string().contains("Inspect the release notes") {
            "work"
        } else {
            "idle"
        };
        axum::Json(
            json!({"choices":[{"message":{"content":json!({"answers":{"next":{
            "type":"choice","choice":choice,"confidence":0.95
        }}}).to_string()}}]}),
        )
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gateway = Gateway::start(&[
        ("JAIT_PERSONA_SELF_CHECK_INTERVAL_MS", "100".into()),
        ("JAIT_AGENT_AUTONOMY", "1".into()),
        (
            "JAIT_ACP_PROVIDERS",
            json!([{"id":"fake-acp","name":"Project fixture","providerType":"fake-acp",
            "command":"/bin/sh","args":["-c",mock]}])
            .to_string(),
        ),
    ]);
    let root = gateway.directory.join("demo");
    std::fs::create_dir(&root).unwrap();
    for args in [
        vec!["init", "-q", "--initial-branch=main"],
        vec!["commit", "--allow-empty", "-qm", "fixture"],
    ] {
        assert!(
            Command::new("git")
                .current_dir(&root)
                .args([
                    "-c",
                    "user.email=test@example.invalid",
                    "-c",
                    "user.name=Test",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgSign=false"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, _) = register_two_users(&client, &gateway.base).await;
    client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"SYSTEM_ONE_BASE_URL":endpoint}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let project: Value = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"title":"Check fixture","rootPath":root,"nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let uid: String = db
        .query_row("SELECT id FROM users WHERE username='alice'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let tx = db.unchecked_transaction().unwrap();
    tx.execute(
        "INSERT INTO persona_agents VALUES('worker',?1,?2,'v1')",
        rusqlite::params![
            uid,
            json!({
                "name":"Worker","providerId":"fake-acp","allowedTools":[],"paused":false,
                "usesAllSkills":false,"skillIds":["calendar"],
                "schedule":{"kind":"adaptive","rules":"Verify only the existing assignment."}
            })
            .to_string()
        ],
    )
    .unwrap();
    tx.execute("INSERT INTO team_rooms VALUES('room',?1,'worker',?2)",rusqlite::params![uid,json!({
        "id":"room","name":"Work","rootAgentId":"worker","projectPath":root,"projectId":project["id"],
        "goal":{"status":"active","revision":1,"criteria":["Inspect the release notes"],
            "milestones":[{"criterion":0,"ownerId":"worker","status":"active"}]}
    }).to_string()]).unwrap();
    tx.execute("INSERT INTO agent_threads(id,user_id,persona_agent_id,title,provider_id,status,created_at,updated_at)
        VALUES ('old',?1,'worker','Ended','fake-acp','interrupted','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z')",[uid]).unwrap();
    tx.execute("INSERT INTO team_room_deliveries VALUES('stale','room','message','worker','old','blocked',NULL)",[]).unwrap();
    tx.commit().unwrap();
    let result = tokio::time::timeout(Duration::from_secs(20),async {
        loop {
            let ready:bool = db.query_row("SELECT EXISTS(SELECT 1 FROM agent_threads t JOIN sessions s ON t.session_id=s.id
                WHERE t.persona_agent_id='worker' AND t.status='completed' AND t.provider_id='fake-acp' AND t.runtime_mode='supervised'
                  AND t.working_directory=s.project_path AND s.project_id=?1)",[project["id"].as_str().unwrap()],|r|r.get(0)).unwrap();
            if ready { break }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }).await;
    server.abort();
    let rows = db
        .prepare("SELECT status,error FROM agent_threads ORDER BY rowid")
        .unwrap()
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert!(result.is_ok(), "Project check did not finish: {rows:?}");
    assert_eq!(rows.len(), 2);
    let pins: Option<String> = db
        .query_row(
            "SELECT skill_ids FROM agent_threads WHERE persona_agent_id='worker' AND status='completed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(pins.is_none(), "scheduled work inherited legacy skill pins");
    let prompts = std::fs::read_to_string(gateway.directory.join("check-prompts")).unwrap();
    assert_eq!(prompts.lines().count(), 1);
    assert!(prompts.contains("Inspect the release notes"));
    let path = std::fs::read_to_string(gateway.directory.join("check-path")).unwrap();
    assert!(
        path.trim()
            .starts_with(gateway.directory.join("demo-jait-team-").to_str().unwrap())
    );
}

#[tokio::test]
async fn persona_self_check_due_milestone_schedules_one_follow_up_without_a_thread() {
    use rusqlite::{OptionalExtension, params};

    let (observed, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let app = axum::Router::new().fallback(move |axum::Json(body): axum::Json<Value>| {
        let observed = observed.clone();
        async move {
            observed
                .send((chrono::Utc::now().timestamp_millis(), body.to_string()))
                .unwrap();
            let answer = json!({"answers":{"next":{
                "type":"choice", "choice":"wait_1h", "confidence":0.95
            }}});
            axum::Json(json!({"choices":[{"message":{"content":answer.to_string()}}]}))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let gateway = Gateway::start(&[
        ("JAIT_PERSONA_SELF_CHECK_INTERVAL_MS", "3600000".into()),
        ("JAIT_AGENT_AUTONOMY", "1".into()),
    ]);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let (owner, _) = register_two_users(&client, &gateway.base).await;
    client
        .patch(format!("{}/api/auth/settings", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"api_keys":{"SYSTEM_ONE_BASE_URL":endpoint}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let root = gateway.directory.join("review");
    std::fs::create_dir(&root).unwrap();
    let project: Value = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({"title":"Timed review","rootPath":root,"nodeId":"gateway"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let uid: String = db
        .query_row("SELECT id FROM users WHERE username='alice'", [], |r| {
            r.get(0)
        })
        .unwrap();

    // Leave the startup sweep an empty roster throughout registration and setup.
    // Publish the agent, goal and due event together so a partial setup is never visible.
    let tx = db.unchecked_transaction().unwrap();
    let profile = json!({"name":"Keeper","providerId":"fake-acp","allowedTools":[],"paused":false,
        "schedule":{"kind":"adaptive","rules":""}});
    tx.execute(
        "INSERT INTO persona_agents VALUES('keeper',?1,?2,'v1')",
        params![uid, profile.to_string()],
    )
    .unwrap();
    let room = json!({"id":"room","name":"Work","rootAgentId":"keeper",
        "projectPath":root,"projectId":project["id"],
        "goal":{"status":"active","revision":1,"criteria":["Check the next release window"],
            "milestones":[{"criterion":0,"ownerId":"keeper","status":"active"}]}});
    tx.execute(
        "INSERT INTO team_rooms VALUES('room',?1,'keeper',?2)",
        params![uid, room.to_string()],
    )
    .unwrap();
    tx.execute(
        "INSERT INTO agent_project_reviews
            (user_id,agent_id,room_id,goal_revision,token,reason,due_ms,attempts)
         VALUES (?1,'keeper','room',1,'seed','milestone',?2,0)",
        params![uid, chrono::Utc::now().timestamp_millis() - 1],
    )
    .unwrap();
    tx.commit().unwrap();

    let (decided_at, request) = tokio::time::timeout(Duration::from_secs(12), requests.recv())
        .await
        .expect("due review should run before the hourly sweep")
        .unwrap();
    assert!(request.contains("Review reason: milestone"));
    assert!(request.contains("Check the next release window"));
    assert!(request.contains("wait_1h"));
    let due_ms: i64 = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let due = db
                .query_row(
                    "SELECT due_ms FROM agent_project_reviews
                 WHERE user_id=?1 AND agent_id='keeper' AND room_id='room'
                   AND goal_revision=1 AND token NOT IN ('','seed')
                   AND reason='follow-up' AND attempts=0",
                    [&uid],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
                .unwrap();
            if let Some(due) = due {
                break due;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the decision must replace the pending milestone review");
    assert!((due_ms - decided_at - 3_600_000).abs() <= 5_000);
    let counts = db.query_row(
        "SELECT (SELECT COUNT(*) FROM agent_project_reviews), (SELECT COUNT(*) FROM agent_threads)",
        [], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    ).unwrap();
    assert_eq!(counts, (1, 0));
    assert!(requests.try_recv().is_err(), "duplicate review decision");
    server.abort();
}
