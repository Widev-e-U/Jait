//! Black-box checks that routers are served by the composed application binary path.
use jait_gateway::config::GatewayConfig;
use jait_gateway::runtime::application::{Application, ApplicationConfig};
use std::time::Duration;

async fn start() -> (
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
    std::path::PathBuf,
) {
    start_with_web(false).await
}

async fn start_with_web(
    web: bool,
) -> (
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
    std::path::PathBuf,
) {
    start_seeded(web, |_| {}).await
}

async fn start_seeded(
    web: bool,
    seed: impl FnOnce(&std::path::Path),
) -> (
    String,
    tokio::sync::oneshot::Sender<()>,
    tokio::task::JoinHandle<()>,
    std::path::PathBuf,
) {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/mounts")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    seed(&dir);
    let web_root = web.then(|| {
        let root = dir.join("web");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("index.html"), "<html>jait-ui</html>").unwrap();
        std::fs::write(root.join("assets/app.js"), "console.log(1)").unwrap();
        root
    });
    let mut app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        ApplicationConfig {
            database_path: dir.join("gateway.sqlite"),
            project_root: dir.clone(),
            jwt_secret: "mount-secret".into(),
            cors_origin: String::new(),
            auth_origin: None,
            auth_oidc: None,
            web_root,
            health: None,
        },
    )
    .await
    .unwrap();
    app.mount_websocket(
        jait_gateway::ws::WsHubConfig::default(),
        std::num::NonZeroUsize::new(8).unwrap(),
        Duration::from_secs(5),
    )
    .unwrap();
    let base = format!("http://{}", app.local_addr().unwrap());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        app.serve(async move {
            let _ = stopped.await;
        })
        .await
        .unwrap();
    });
    (base, stop, task, dir)
}

async fn token(client: &reqwest::Client, base: &str) -> String {
    let r: serde_json::Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&serde_json::json!({"username":"mounter","password":"correct-horse-1"}))
        // password hashing is slow when every test in the file registers at once
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r["access_token"]
        .as_str()
        .unwrap_or_else(|| panic!("no token: {r}"))
        .to_owned()
}

#[cfg(unix)]
#[tokio::test]
async fn scheduler_shutdown_cancels_running_command_and_stops_descendant_effects() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let job = client.post(format!("{base}/api/jobs"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "name":"shutdown fixture","cron_expression":"* * * * *","enabled":false,
            "payload":{"command":"terminal.run","args":{"command":
                "sh -c 'printf started > scheduler-started; while [ ! -f scheduler-release ]; do sleep 0.05; done; printf orphan > scheduler-orphan' & wait"
            }},
        }))
        .send().await.unwrap();
    assert_eq!(job.status(), 201);
    let job: serde_json::Value = job.json().await.unwrap();
    let job_id = job["id"].as_str().unwrap().to_owned();
    let trigger = {
        let (client, base, token, id) =
            (client.clone(), base.clone(), token.clone(), job_id.clone());
        tokio::spawn(async move {
            let response = client
                .post(format!("{base}/api/jobs/{id}/trigger"))
                .bearer_auth(token)
                .json(&serde_json::json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            response.json::<serde_json::Value>().await.unwrap()
        })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while !dir.join("scheduler-started").is_file() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    let result = trigger.await.unwrap();
    assert_eq!(result["status"], "failed", "{result}");
    assert_eq!(result["error"], "Cancelled", "{result}");
    let connection = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    let status: String = connection
        .query_row(
            "SELECT status FROM scheduled_job_runs WHERE job_id=?1",
            [&job_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(status, "failed");
    drop(connection);
    std::fs::write(dir.join("scheduler-release"), "released").unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !dir.join("scheduler-orphan").exists(),
        "a descendant survived scheduler shutdown"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn scheduler_startup_reconciles_interrupted_runs_without_rearming_one_offs() {
    let mut jobs = Vec::new();
    let (base, stop, task, dir) = start_seeded(false, |dir| {
        let connection = jait_gateway::db::open_database(&dir.join("gateway.sqlite")).unwrap();
        jait_gateway::db::migrate_database(&connection).unwrap();
        let owner = jait_gateway::services::users::UserService::new(&connection)
            .create_user("recovery-owner", "recovery-password-123").unwrap();
        let root = dir.to_string_lossy();
        let repository = jait_gateway::scheduler::service::SchedulerRepository {
            db: &connection, now_ms: 0, project_root: &root,
        };
        for (name, once) in [("one-off", true), ("periodic", false)] {
            let job = repository.create(jait_gateway::scheduler::service::CreateJob {
                user_id: Some(owner.id.clone()), name: name.into(), cron: "* * * * *".into(),
                tool_name: "file.list".into(),
                input: Some(serde_json::json!({"path":".","__jaitJobMeta":{"once":once}})),
                session_id: None, project_root: None, enabled: None, approve_execution: false,
            }).unwrap();
            connection.execute(
                "INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,started_at) VALUES(?1,?2,'running','schedule','1970-01-01T00:00:00.000Z')",
                rusqlite::params![format!("interrupted-{name}"), job.id],
            ).unwrap();
            jobs.push((job.id, once));
        }
    }).await;
    let client = reqwest::Client::new();
    let login = client
        .post(format!("{base}/api/auth/login"))
        .json(&serde_json::json!({"username":"recovery-owner","password":"recovery-password-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(login.status(), 200);
    let login: serde_json::Value = login.json().await.unwrap();
    let token = login["access_token"].as_str().unwrap();
    for (id, once) in jobs {
        let job = client
            .get(format!("{base}/api/jobs/{id}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(job.status(), 200);
        let job: serde_json::Value = job.json().await.unwrap();
        assert_eq!(job["enabled"], !once, "{job}");
        let runs = client
            .get(format!("{base}/api/jobs/{id}/runs"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(runs.status(), 200);
        let runs: serde_json::Value = runs.json().await.unwrap();
        assert_eq!(runs["total"], 1);
        assert_eq!(runs["items"][0]["status"], "failed");
        assert!(
            runs["items"][0]["error"]
                .as_str()
                .unwrap()
                .contains("verify effects before retrying")
        );
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn scheduler_recovery_failure_rolls_back_and_releases_database_ownership() {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/mounts")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let dir = dir.canonicalize().unwrap();
    let database = dir.join("gateway.sqlite");
    let connection = jait_gateway::db::open_database(&database).unwrap();
    jait_gateway::db::migrate_database(&connection).unwrap();
    let root = dir.to_string_lossy();
    let repository = jait_gateway::scheduler::service::SchedulerRepository {
        db: &connection,
        now_ms: 0,
        project_root: &root,
    };
    let job = repository
        .create(jait_gateway::scheduler::service::CreateJob {
            user_id: None,
            name: "rollback fixture".into(),
            cron: "* * * * *".into(),
            tool_name: "file.list".into(),
            input: Some(serde_json::json!({"__jaitJobMeta":{"once":true}})),
            session_id: None,
            project_root: None,
            enabled: None,
            approve_execution: false,
        })
        .unwrap();
    connection.execute(
        "INSERT INTO scheduled_job_runs(id,job_id,status,triggered_by,started_at) VALUES('unfinished',?1,'running','schedule','1970-01-01T00:00:00.000Z')",
        [&job.id],
    ).unwrap();
    connection.execute_batch(
        "CREATE TRIGGER reject_recovery BEFORE UPDATE ON scheduled_job_runs BEGIN SELECT RAISE(FAIL,'recovery rejected'); END;",
    ).unwrap();
    drop(connection);
    let configuration = || ApplicationConfig {
        database_path: database.clone(),
        project_root: dir.clone(),
        jwt_secret: "mount-secret".into(),
        cors_origin: String::new(),
        auth_origin: None,
        auth_oidc: None,
        web_root: None,
        health: None,
    };
    let listener = || GatewayConfig {
        address: "127.0.0.1:0".parse().unwrap(),
        allow_non_loopback: false,
    };
    let failed = Application::bind_with_settings_chat(listener(), configuration()).await;
    assert!(
        failed
            .err()
            .unwrap()
            .to_string()
            .contains("recovery rejected")
    );
    let connection = rusqlite::Connection::open(&database).unwrap();
    let enabled: bool = connection
        .query_row(
            "SELECT enabled FROM scheduled_jobs WHERE id=?1",
            [&job.id],
            |row| row.get(0),
        )
        .unwrap();
    assert!(enabled, "failed recovery must roll back disabling the job");
    connection
        .execute_batch("DROP TRIGGER reject_recovery")
        .unwrap();
    drop(connection);
    let app = Application::bind_with_settings_chat(listener(), configuration())
        .await
        .unwrap();
    app.serve(async {}).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn threads_and_reminders_are_served_and_authenticated() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    for path in ["/api/threads", "/api/reminders"] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth, not 404");
    }
    let token = token(&client, &base).await;
    for path in ["/api/threads", "/api/reminders"] {
        let ok = client
            .get(format!("{base}{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200, "{path}");
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn thread_create_needs_a_visible_provider_and_an_owned_session() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/threads");
    let anon = client
        .post(&url)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let post = |body: serde_json::Value| {
        let (client, url, token) = (client.clone(), url.clone(), token.clone());
        async move {
            client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };
    // no provider requested and none chosen on a chat: never guessed
    assert_eq!(post(serde_json::json!({})).await.status(), 400);
    assert_eq!(
        post(serde_json::json!({"providerId": "no-such-provider"}))
            .await
            .status(),
        400
    );
    assert_eq!(
        post(serde_json::json!({"providerId": "jait", "sessionId": "not-mine"}))
            .await
            .status(),
        404
    );
    assert_eq!(
        post(serde_json::json!({"providerId": "jait", "personaAgentId": "missing"}))
            .await
            .status(),
        400
    );
    let created = post(serde_json::json!({
        "providerId": "jait", "title": "T", "skillIds": [" a ", "a", "b"], "runtimeMode": "supervised"
    }))
    .await;
    assert_eq!(created.status(), 201);
    let thread: serde_json::Value = created.json().await.unwrap();
    assert_eq!(thread["status"], "idle");
    assert_eq!(thread["providerId"], "jait");
    assert!(
        thread.get("runtimeMode").is_none(),
        "ThreadInfo omits runtimeMode: {thread}"
    );
    assert_eq!(thread["skillIds"], serde_json::json!(["a", "b"]));
    let fetched: serde_json::Value = client
        .get(format!("{url}/{}", thread["id"].as_str().unwrap()))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["title"], "T");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn filesystem_and_secrets_are_served_and_authenticated() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    for path in ["/api/filesystem/roots", "/api/secrets"] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth, not 404");
    }
    let token = token(&client, &base).await;
    let roots = client
        .get(format!("{base}/api/filesystem/roots"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(roots.status(), 200);
    let secrets = client
        .get(format!("{base}/api/secrets"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(secrets.status(), 200);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn git_plans_proposals_and_repositories_are_served_and_authenticated() {
    let (base, shutdown, task, _dir) = start().await;
    let client = reqwest::Client::new();
    let token = token(&client, &base).await;
    for path in ["/api/repos"] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path}");
        let ok = client
            .get(format!("{base}{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200, "{path}");
    }
    for path in ["/api/git/status", "/api/git/branches"] {
        let anon = client
            .post(format!("{base}{path}"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{path}");
    }
    let anon = client
        .get(format!("{base}/api/repos/x/plans"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let anon = client
        .get(format!("{base}/api/repos/x/proposals"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let _ = shutdown.send(());
    let _ = task.await;
}

#[tokio::test]
async fn profiles_and_questions_are_served_and_authenticated() {
    let (base, shutdown, task, _dir) = start().await;
    let client = reqwest::Client::new();
    let token = token(&client, &base).await;
    for path in ["/api/assistants/profiles", "/api/user-questions/requests"] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path}");
        let ok = client
            .get(format!("{base}{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200, "{path}");
    }
    let _ = shutdown.send(());
    let _ = task.await;
}

#[tokio::test]
async fn web_ui_is_served_with_spa_fallback_and_api_stays_json() {
    let (base, stop, task, dir) = start_with_web(true).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let root = client.get(format!("{base}/")).send().await.unwrap();
    assert_eq!(root.status(), 200);
    assert!(root.text().await.unwrap().contains("jait-ui"));
    let asset = client
        .get(format!("{base}/assets/app.js"))
        .send()
        .await
        .unwrap();
    assert_eq!(asset.status(), 200);
    assert_eq!(asset.text().await.unwrap(), "console.log(1)");
    let spa = client
        .get(format!("{base}/projects/abc"))
        .send()
        .await
        .unwrap();
    assert_eq!(spa.status(), 200);
    assert!(spa.text().await.unwrap().contains("jait-ui"));
    let api = client
        .get(format!("{base}/api/does-not-exist"))
        .send()
        .await
        .unwrap();
    assert_eq!(api.status(), 404);
    assert!(api.text().await.unwrap().contains("Not Found"));
    let traversal = client
        .get(format!("{base}/..%2f..%2fgateway.sqlite"))
        .send()
        .await
        .unwrap();
    assert!(!traversal.text().await.unwrap().contains("SQLite"));
    let _ = stop.send(());
    task.await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn non_loopback_bind_requires_the_explicit_flag() {
    let lookup = |host: &'static str, flag: Option<&'static str>| {
        move |k: &str| match k {
            "JAIT_RUST_HOST" => Some(host.to_owned()),
            "JAIT_RUST_ALLOW_NON_LOOPBACK" => flag.map(str::to_owned),
            _ => None,
        }
    };
    assert!(GatewayConfig::from_lookup(lookup("0.0.0.0", None)).is_err());
    assert!(GatewayConfig::from_lookup(lookup("0.0.0.0", Some("maybe"))).is_err());
    let cfg = GatewayConfig::from_lookup(lookup("0.0.0.0", Some("1"))).unwrap();
    assert!(cfg.allow_non_loopback);
    let dir = std::env::temp_dir().join(format!("jait-mounts-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let mk = |allow: bool| {
        (
            GatewayConfig {
                address: "0.0.0.0:0".parse().unwrap(),
                allow_non_loopback: allow,
            },
            ApplicationConfig {
                database_path: dir.join("gateway.sqlite"),
                project_root: dir.clone(),
                jwt_secret: "mount-secret".into(),
                cors_origin: String::new(),
                auth_origin: None,
                auth_oidc: None,
                web_root: None,
                health: None,
            },
        )
    };
    let (l, a) = mk(false);
    assert!(Application::bind_with_settings_chat(l, a).await.is_err());
    let (l, a) = mk(true);
    let app = Application::bind_with_settings_chat(l, a).await.unwrap();
    assert!(!app.local_addr().unwrap().ip().is_loopback());
    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn code_graph_and_update_are_served_and_authenticated() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    for path in [
        "/api/code-graph",
        "/api/code-graph/snapshot",
        "/api/update/changelog",
    ] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth, not 404");
    }
    let anon = client
        .post(format!("{base}/api/update/apply"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let graph = client
        .get(format!("{base}/api/code-graph"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    let status = graph.status();
    let body = graph.text().await.unwrap();
    assert!(
        status != 404 && status != 401 && !status.is_server_error(),
        "code-graph: {status} {body}"
    );
    let apply = client
        .post(format!("{base}/api/update/apply"))
        .bearer_auth(&token)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body("{")
        .send()
        .await
        .unwrap();
    assert_eq!(apply.status(), 400);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn environment_and_calendar_are_served_and_authenticated() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        // The snapshot waits for provider availability checks, including subprocesses.
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    for path in [
        "/api/environment/snapshot",
        "/api/calendar/config",
        "/api/calendar/accounts",
    ] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth, not 404");
    }
    let token = token(&client, &base).await;
    for path in [
        "/api/environment/snapshot",
        "/api/calendar/config",
        "/api/calendar/accounts",
    ] {
        let ok = client
            .get(format!("{base}{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        let status = ok.status();
        let body = ok.text().await.unwrap();
        assert_eq!(status, 200, "{path}: {body}");
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn voice_is_served_and_authenticated() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    // Node parity: the 501 probe precedes auth, so without a configured STT transport this is 501.
    let anonymous = client
        .post(format!("{base}/api/voice/transcribe-audio"))
        .send()
        .await
        .unwrap();
    assert!([401, 501].contains(&anonymous.status().as_u16()));
    let token = token(&client, &base).await;
    let unconfigured = client
        .post(format!("{base}/api/voice/transcribe-audio"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    // Empty audio is rejected (400) when the operator env configured a provider, else 501.
    assert!([400, 501].contains(&unconfigured.status().as_u16()));
    let state = client
        .get(format!("{base}/api/voice/state/s1"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(state.status(), 200);
    let blank = client
        .post(format!("{base}/api/voice/speak"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"text": "   "}))
        .send()
        .await
        .unwrap();
    assert_eq!(blank.status(), 400);
    let spoken = client
        .post(format!("{base}/api/voice/speak"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"text": "hello there"}))
        .send()
        .await
        .unwrap();
    let status = spoken.status().as_u16();
    let body = spoken.text().await.unwrap();
    assert!(
        status != 404 && status != 401 && status < 500,
        "voice/speak: {status} {body}"
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn projects_search_and_graphrag_prepare_are_authenticated_and_scoped() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client
        .get(format!("{base}/api/projects/search?q=x"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let anon = client
        .post(format!("{base}/api/code-graph/graphrag/prepare"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let blank: serde_json::Value = client
        .get(format!("{base}/api/projects/search?q="))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(blank["projects"].as_array().unwrap().is_empty());
    let created = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title":"findable-alpha","rootPath": dir.to_str().unwrap()}))
        .send()
        .await
        .unwrap();
    assert!(created.status().is_success(), "{}", created.status());
    let found: serde_json::Value = client
        .get(format!("{base}/api/projects/search?q=findable"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(found["projects"].as_array().unwrap().len(), 1);
    let none: serde_json::Value = client
        .get(format!("{base}/api/projects/search?q=zzz-nothing"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(none["projects"].as_array().unwrap().is_empty());
    // a root outside the caller's projects is never prepared
    let outside = client
        .post(format!("{base}/api/code-graph/graphrag/prepare"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"workspaceRoot": "/etc"}))
        .send()
        .await
        .unwrap();
    let status = outside.status().as_u16();
    let body = outside.text().await.unwrap();
    assert!(
        [400, 403, 404, 409, 503].contains(&status),
        "graphrag/prepare outside projects: {status} {body}"
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn skills_are_discovered_toggled_and_authenticated() {
    let (base, stop, task, dir) = start_seeded(false, |dir| {
        let skill = dir.join(".jait/skills/demo");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\nname: Demo\ndescription: A demo skill\n---\nBody\n",
        )
        .unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/skills"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let token = token(&client, &base).await;
    let list: serde_json::Value = client
        .get(format!("{base}/api/skills"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let demo = list
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "demo")
        .unwrap_or_else(|| panic!("demo skill missing: {list}"));
    assert_eq!(demo["source"], "project");
    assert_eq!(demo["enabled"], true);
    let toggled: serde_json::Value = client
        .patch(format!("{base}/api/skills/demo"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"enabled": false}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(toggled["enabled"], false);
    let missing = client
        .patch(format!("{base}/api/skills/nope"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"enabled": true}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// Minimal OpenAI-compatible streaming endpoint; records the bearer key it was called with.
async fn fake_openai() -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<(String, serde_json::Value)>>>,
) {
    use axum::{Router, http::HeaderMap, response::IntoResponse, routing::post};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, body: axum::Json<serde_json::Value>| {
            let log = log.clone();
            async move {
                let auth = headers
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_owned();
                // Completion notifications use a separate, non-streaming model request.
                if body.0["stream"] == false {
                    return axum::Json(serde_json::json!({
                        "choices": [{"message": {"content": "Completed the fixture task"}, "finish_reason": "stop"}],
                    })).into_response();
                }
                log.lock().unwrap().push((auth, body.0));
                let sse = concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"hello from \"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"the fake model\"},\"finish_reason\":\"stop\"}]}\n\n",
                    "data: [DONE]\n\n"
                );
                ([("content-type", "text/event-stream")], sse).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_turn_runs_on_the_users_saved_openai_compatible_settings() {
    let (model_base, seen) = fake_openai().await;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    // No model selected: the turn must fail instead of choosing a default for the user.
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap().to_owned();
    let no_model = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"sessionId": session_id, "content": "hi"}))
        .send()
        .await
        .unwrap();
    assert_ne!(no_model.status(), 200);
    assert!(seen.lock().unwrap().is_empty());
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "user-key"},
            "selected_model": "test-model"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let reply = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"sessionId": session_id, "content": "hi"}))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 200);
    let body = reply.text().await.unwrap();
    assert!(body.contains("hello from"), "{body}");
    assert!(body.contains("\"type\":\"done\""), "{body}");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "Bearer user-key");
    assert_eq!(calls[0].1["model"], "test-model");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// Fake model: the first streaming request asks for `file.read`; later streaming requests
/// echo the tool result. The request log records the streaming turn.
async fn fake_tool_model() -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
) {
    fake_model_calling("file_read", serde_json::json!({"path": "notes.txt"})).await
}

async fn fake_model_calling(
    tool: &'static str,
    arguments: serde_json::Value,
) -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<serde_json::Value>>>,
) {
    use axum::{Json, Router, response::IntoResponse, routing::post};
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |body: axum::Json<serde_json::Value>| {
            let log = log.clone();
            let arguments = arguments.clone();
            async move {
                if body.0["model"] == "loop-monitor" {
                    log.lock().unwrap().push(body.0);
                    return Json(serde_json::json!({"choices":[{"message":{"content":{
                        "answers":{"progress":{"type":"choice","choice":"progress","confidence":0.95}}
                    }}}]})).into_response();
                }
                if body.0["stream"] == false {
                    return Json(serde_json::json!({"choices":[{"message":{"content":"Tool completed"}}]}))
                        .into_response();
                }
                let tool_text = body.0["messages"]
                    .as_array()
                    .and_then(|m| m.iter().rev().find(|m| m["role"] == "tool"))
                    .map(|m| m["content"].to_string());
                log.lock().unwrap().push(body.0.clone());
                let sse = match tool_text {
                    None => format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":tool,"arguments":arguments.to_string()}}]},"finish_reason":"tool_calls"}]})
                    ),
                    Some(t) => format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        serde_json::json!({"choices":[{"delta":{"content":format!("tool said: {t}")},"finish_reason":"stop"}]})
                    ),
                };
                ([("content-type", "text/event-stream")], sse).into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, seen)
}

#[tokio::test]
async fn settings_chat_resumes_a_saved_loop_with_its_recorded_native_selection() {
    use serde_json::{Value, json};

    let (model_base, seen) = fake_model_calling("loop_status", json!({})).await;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&json!({"api_keys": {
            "JAIT_CHAT_PROVIDER": "acp",
            "OPENAI_BASE_URL": model_base,
            "OPENAI_API_KEY": "model-fixture-key"
        }}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    client
        .patch(format!("{base}/api/sessions/{id}/state"))
        .bearer_auth(&token)
        .json(&json!({"chat.provider": "jait", "chat.cliModels": {"jait": "chat-model"}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let metadata = json!({"loop": {
        "id": "saved-goal", "goal": "Verify work", "criteria": ["Pass the check"],
        "status": "paused", "iteration": 0, "revision": 1, "checkedIteration": -1,
        "maxTurns": 1, "summary": "", "nextMessage": "Read the saved verification notes",
        "evidence": [], "updatedAt": "2026-01-01T00:00:00.000Z"
    }});
    {
        let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
        assert_eq!(
            db.execute(
                "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
                rusqlite::params![metadata.to_string(), id],
            )
            .unwrap(),
            1
        );
    }
    let url = format!("{base}/api/sessions/{id}/loop");
    let resumed: Value = client
        .post(&url)
        .bearer_auth(&token)
        .json(&json!({"action": "resume"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["loop"]["status"], "running", "{resumed}");
    let finished = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let state: Value = client
                .get(&url)
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if state["loop"]["status"] != "running" {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("the saved loop should finish its one-turn budget");
    assert_eq!(finished["loop"]["status"], "paused", "{finished}");
    assert_eq!(
        finished["loop"]["iteration"].as_f64(),
        Some(1.0),
        "{finished}"
    );
    {
        let calls = seen.lock().unwrap();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[0]["model"], "chat-model");
        assert!(
            calls[0]["messages"]
                .to_string()
                .contains("Read the saved verification notes")
        );
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn settings_chat_dispatches_saved_loop_check_to_the_owners_monitor() {
    settings_chat_saved_loop_checkpoint("continue", 1).await;
}

#[tokio::test]
async fn settings_chat_rejects_waiting_without_a_pending_question() {
    settings_chat_saved_loop_checkpoint("waiting", 1).await;
}

#[tokio::test]
async fn settings_chat_rejects_finishing_the_last_milestone_on_continue() {
    settings_chat_saved_loop_checkpoint("continue", 2).await;
}

async fn settings_chat_saved_loop_checkpoint(outcome: &str, completed_milestones: usize) {
    use serde_json::{Value, json};

    let (model_base, seen) = fake_model_calling(
        "loop_check",
        json!({
            "revision": 1,
            "outcome": outcome,
            "completedMilestones": completed_milestones,
            "summary": "Verified progress",
            "nextMessage": "Finish the current task",
        }),
    )
    .await;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&json!({
            "api_keys": {
                "OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "model-fixture-key",
                "SYSTEM_ONE_BASE_URL": model_base, "SYSTEM_ONE_MODEL": "loop-monitor"
            },
            "selected_model": "chat-model",
            "disabled_tools": ["loop.status"]
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    let metadata = json!({"loop": {
        "id": "saved-goal", "goal": "Verify work", "criteria": ["Pass the check"],
        "milestones": ["Implement", "Verify"], "completedMilestones": 0,
        "status": "running", "iteration": 1, "revision": 1, "checkedIteration": 0,
        "summary": "", "nextMessage": "", "evidence": [], "updatedAt": "2026-01-01T00:00:00.000Z",
        "checks": [{"id":"hidden", "command":"printf private-check-marker", "hidden":true,"source":"user"}]
    }});
    assert_eq!(
        db.execute(
            "UPDATE sessions SET metadata = ?1 WHERE id = ?2",
            rusqlite::params![metadata.to_string(), session_id],
        )
        .unwrap(),
        1
    );
    let body = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&token)
        .json(&json!({"sessionId": session_id, "content": "Check the saved loop"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!body.contains("private-check-marker"));
    let calls = seen.lock().unwrap().clone();
    let tools = calls[0]["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == "loop_check")
    );
    assert!(
        !tools
            .iter()
            .any(|tool| tool["function"]["name"] == "loop_status")
    );
    let check = tools
        .iter()
        .find(|tool| tool["function"]["name"] == "loop_check")
        .unwrap();
    assert_eq!(
        check["function"]["parameters"]["properties"]["completedMilestones"]["type"],
        "integer"
    );
    assert!(!json!(calls).to_string().contains("private-check-marker"));
    let saved: String = db
        .query_row(
            "SELECT metadata FROM sessions WHERE id = ?1",
            [session_id],
            |row| row.get(0),
        )
        .unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    let denial = match (outcome, completed_milestones) {
        ("waiting", _) => Some("Waiting requires a pending user.ask"),
        ("continue", 2) => Some("Finishing the last milestone requires outcome=complete"),
        _ => None,
    };
    if let Some(denial) = denial {
        assert!(body.contains(denial), "{body}");
        assert_eq!(calls.len(), 2);
        let saved_loop = &saved["loop"];
        let original_loop = &metadata["loop"];
        for field in [
            "id",
            "goal",
            "criteria",
            "milestones",
            "completedMilestones",
            "status",
            "checkedIteration",
            "summary",
            "evidence",
        ] {
            assert_eq!(saved_loop[field], original_loop[field], "{field}");
        }
        assert!(saved_loop.get("monitor").is_none());
        assert_eq!(saved_loop["iteration"], 2);
        assert_eq!(saved_loop["revision"], 2);
        assert_eq!(saved_loop["uncheckedTurns"], 1);
        assert_ne!(saved_loop["nextMessage"], original_loop["nextMessage"]);
        assert_ne!(saved_loop["updatedAt"], original_loop["updatedAt"]);
        assert!(saved_loop["lastTurnDurationMs"].is_number());
        assert!(
            saved_loop["lastTurnSummary"]
                .as_str()
                .unwrap()
                .contains(denial)
        );
    } else {
        assert!(body.contains("Loop checked"), "{body}");
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[1]["model"], "loop-monitor");
        assert_eq!(saved["loop"]["summary"], "Verified progress");
        assert_eq!(saved["loop"]["completedMilestones"], completed_milestones);
        assert_eq!(saved["loop"]["milestones"], metadata["loop"]["milestones"]);
        assert_eq!(saved["loop"]["monitor"]["progress"], "progress");
    }
    assert_eq!(saved["loop"]["checks"], metadata["loop"]["checks"]);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn settings_chat_creates_checked_goal_on_a_fresh_chat() {
    use serde_json::{Value, json};

    let (model_base, seen) = fake_model_calling(
        "loop_goal",
        json!({
            "goal": "Verify the change",
            "criteria": ["tests pass"],
            "checks": [{ "command": "true", "criterion": 0 }],
        }),
    )
    .await;
    let (base, stop, task, dir) = start().await;
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    std::fs::write(dir.join("tests/original.txt"), "baseline\n").unwrap();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&json!({
            "api_keys": {
                "OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "model-fixture-key"
            },
            "selected_model": "chat-model"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        // projectPath links the session to a gateway project (as the web client does),
        // which authorizes pinning the workspace for the protected-file guard.
        .json(&json!({"projectPath": dir.to_str().unwrap()}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap();
    let body = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&token)
        .json(&json!({"sessionId": session_id, "content": "Start a checked goal loop"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(body.contains("Loop goal set"), "{body}");
    let calls = seen.lock().unwrap().clone();
    let tools = calls[0]["tools"].as_array().unwrap();
    assert!(
        tools
            .iter()
            .any(|tool| tool["function"]["name"] == "loop_goal")
    );
    let has = |request: &Value, name: &str| {
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == name)
    };
    assert!(has(&calls[0], "loop_status"));
    assert!(has(&calls[0], "file_patch"));
    assert!(!has(&calls[0], "jait_link"));
    for control in ["loop_check", "loop_progress", "loop_pause", "loop_resume"] {
        assert!(!has(&calls[0], control), "premature {control}");
        assert!(has(&calls[1], control), "missing {control} after creation");
    }
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    let saved: String = db
        .query_row(
            "SELECT metadata FROM sessions WHERE id = ?1",
            [session_id],
            |row| row.get(0),
        )
        .unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["loop"]["checks"][0]["command"], "true", "{saved}");
    assert_eq!(saved["loop"]["checks"][0]["source"], "agent");
    assert_eq!(saved["loop"]["checks"][0]["criterion"], 0);
    assert_eq!(saved["loop"]["workspaceRoot"], dir.to_str().unwrap());
    assert!(
        saved["loop"]["guard"]["digest"]
            .as_str()
            .is_some_and(|d| !d.is_empty()),
        "{saved}"
    );
    assert!(
        saved["loop"]["guard"]["count"]
            .as_u64()
            .is_some_and(|count| count >= 1),
        "{saved}"
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn disabled_tool_is_not_advertised_or_executed_by_settings_chat() {
    let (model_base, seen) = fake_tool_model().await;
    let (base, stop, task, dir) = start_seeded(false, |d| {
        std::fs::write(d.join("notes.txt"), "disabled-secret-marker").unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "k"},
            "selected_model": "m", "disabled_tools": ["file.read"]
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let reply = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"sessionId": session["id"], "content": "read notes"}))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 200);
    let body = reply.text().await.unwrap();
    assert!(!body.contains("disabled-secret-marker"), "{body}");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        !calls[0]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["function"]["name"] == "file_read")
    );
    assert!(calls[1].to_string().contains("not advertised"));
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_turn_reads_a_project_file_through_the_consent_executor() {
    let (model_base, seen) = fake_tool_model().await;
    let (base, stop, task, dir) = start_seeded(false, |d| {
        std::fs::write(d.join("notes.txt"), "secret-marker-42").unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "k"},
            "selected_model": "m"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let reply = client
        .post(format!("{base}/api/chat"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"sessionId": session["id"], "content": "read notes"}))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 200);
    let body = reply.text().await.unwrap();
    assert!(body.contains("secret-marker-42"), "{body}");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[0]["tools"][0]["function"]["name"], "file_read");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn chat_write_waits_for_consent_then_applies_or_leaves_the_file() {
    let (model_base, seen) = fake_model_calling(
        "file_write",
        serde_json::json!({"path": "notes.txt", "content": "rewritten"}),
    )
    .await;
    let (base, stop, task, dir) = start_seeded(false, |d| {
        std::fs::write(d.join("notes.txt"), "original").unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "k"},
            "selected_model": "m"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    for (action, expected) in [("reject", "original"), ("approve", "rewritten")] {
        let session: serde_json::Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let turn = {
            let (client, base, token) = (client.clone(), base.clone(), token.clone());
            let body = serde_json::json!({"sessionId": session["id"], "content": "rewrite notes"});
            tokio::spawn(async move {
                client
                    .post(format!("{base}/api/chat"))
                    .bearer_auth(&token)
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
            })
        };
        let mut pending = None;
        for _ in 0..100 {
            let listed: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                pending = Some(first.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let pending = pending.expect("write must wait for consent");
        assert_eq!(pending["toolName"], "file.write");
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
            "original",
            "file must not change before approval"
        );
        let decided = client
            .post(format!(
                "{base}/api/consent/{}/{action}",
                pending["id"].as_str().unwrap()
            ))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(decided.status(), 200);
        tokio::time::timeout(Duration::from_secs(20), turn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
            expected,
            "after {action}"
        );
    }
    assert!(seen.lock().unwrap().len() >= 2);
    // Without a token the consent queue is not readable.
    let anonymous = client
        .get(format!("{base}/api/consent/pending"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn chat_lists_without_consent_and_patch_waits_for_approval() {
    for (tool, arguments, consent) in [
        ("file_list", serde_json::json!({"path": "."}), false),
        (
            "file_patch",
            serde_json::json!({"path": "notes.txt", "search": "original", "replace": "patched"}),
            true,
        ),
    ] {
        let (model_base, seen) = fake_model_calling(tool, arguments).await;
        let (base, stop, task, dir) = start_seeded(false, |d| {
            std::fs::write(d.join("notes.txt"), "original text").unwrap();
            std::fs::create_dir(d.join("subdir")).unwrap();
        })
        .await;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let token = token(&client, &base).await;
        let saved = client
            .patch(format!("{base}/api/auth/settings"))
            .bearer_auth(&token)
            .json(&serde_json::json!({
                "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "k"},
                "selected_model": "m"
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(saved.status(), 200);
        let session: serde_json::Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let turn = {
            let (client, base, token) = (client.clone(), base.clone(), token.clone());
            let body = serde_json::json!({"sessionId": session["id"], "content": "go"});
            tokio::spawn(async move {
                client
                    .post(format!("{base}/api/chat"))
                    .bearer_auth(&token)
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
            })
        };
        if consent {
            let mut pending = None;
            for _ in 0..100 {
                let listed: serde_json::Value = client
                    .get(format!("{base}/api/consent/pending"))
                    .bearer_auth(&token)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                    pending = Some(first.clone());
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let pending = pending.expect("patch must wait for consent");
            assert_eq!(pending["toolName"], "file.patch");
            assert_eq!(
                std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
                "original text",
                "file must not change before approval"
            );
            let decided = client
                .post(format!(
                    "{base}/api/consent/{}/approve",
                    pending["id"].as_str().unwrap()
                ))
                .bearer_auth(&token)
                .json(&serde_json::json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(decided.status(), 200);
        }
        let text = tokio::time::timeout(Duration::from_secs(20), turn)
            .await
            .unwrap()
            .unwrap();
        if consent {
            assert_eq!(
                std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
                "patched text"
            );
        } else {
            assert!(
                text.contains("notes.txt") && text.contains("subdir"),
                "{text}"
            );
        }
        assert!(seen.lock().unwrap().len() >= 2);
        stop.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }
}

#[tokio::test]
async fn chat_terminal_command_waits_for_consent_then_runs_or_never_starts() {
    let (model_base, seen) = fake_model_calling(
        "terminal_run",
        serde_json::json!({"command": "printf ran > marker.txt"}),
    )
    .await;
    let (base, stop, task, dir) = start_seeded(false, |d| {
        let _ = d;
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "k"},
            "selected_model": "m"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    for (action, expected) in [("reject", false), ("approve", true)] {
        let session: serde_json::Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let turn = {
            let (client, base, token) = (client.clone(), base.clone(), token.clone());
            let body = serde_json::json!({"sessionId": session["id"], "content": "rewrite notes"});
            tokio::spawn(async move {
                client
                    .post(format!("{base}/api/chat"))
                    .bearer_auth(&token)
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
            })
        };
        let mut pending = None;
        for _ in 0..100 {
            let listed: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                pending = Some(first.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let pending = pending.expect("write must wait for consent");
        assert_eq!(pending["toolName"], "terminal.run");
        assert!(
            !dir.join("marker.txt").exists(),
            "command must not start before approval"
        );
        let decided = client
            .post(format!(
                "{base}/api/consent/{}/{action}",
                pending["id"].as_str().unwrap()
            ))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(decided.status(), 200);
        tokio::time::timeout(Duration::from_secs(20), turn)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(dir.join("marker.txt").exists(), expected, "after {action}");
    }
    assert!(seen.lock().unwrap().len() >= 2);
    // Without a token the consent queue is not readable.
    let anonymous = client
        .get(format!("{base}/api/consent/pending"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn acp_chat_turn_routes_agent_permission_through_consent() {
    let script = r#"read a; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read b; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'
read c
printf '%s\n' '{"jsonrpc":"2.0","id":"cb","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{"title":"Delete everything"},"options":[{"optionId":"yes","name":"Allow","kind":"allow_once"},{"optionId":"no","name":"Reject","kind":"reject_once"}]}}'
read d
case "$d" in *'"yes"'*) word=approved;; *) word=denied;; esac
printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"agent %s"}}}}\n' "$word"
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
read keep"#;
    // SAFETY: only this test sets the operator ACP variables, before the app is built.
    unsafe {
        std::env::set_var("JAIT_ACP_COMMAND", "/bin/sh");
        std::env::set_var(
            "JAIT_ACP_ARGS",
            serde_json::json!(["-c", script]).to_string(),
        );
    }
    let (base, stop, task, dir) = start_seeded(false, |_| {}).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    // Without the opt-in the ACP agent is never used, and selecting it needs no model.
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"api_keys": {"JAIT_CHAT_PROVIDER": "acp"}}))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    for (action, expected) in [("reject", "agent denied"), ("approve", "agent approved")] {
        let session: serde_json::Value = client
            .post(format!("{base}/api/sessions"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let turn = {
            let (client, base, token) = (client.clone(), base.clone(), token.clone());
            let body = serde_json::json!({"sessionId": session["id"], "content": "go"});
            tokio::spawn(async move {
                client
                    .post(format!("{base}/api/chat"))
                    .bearer_auth(&token)
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
            })
        };
        let mut pending = None;
        for _ in 0..100 {
            let listed: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                pending = Some(first.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let Some(pending) = pending else {
            let body = tokio::time::timeout(Duration::from_secs(5), turn).await;
            panic!("the agent's permission request must reach consent: {body:?}");
        };
        assert_eq!(pending["toolName"], "Delete everything");
        let decided = client
            .post(format!(
                "{base}/api/consent/{}/{action}",
                pending["id"].as_str().unwrap()
            ))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(decided.status(), 200);
        let streamed = tokio::time::timeout(Duration::from_secs(20), turn)
            .await
            .unwrap()
            .unwrap();
        assert!(streamed.contains(expected), "{action}: {streamed}");
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

/// Minimal WebSocket client over the gateway's own frame codec.
struct WsClient(tokio::net::TcpStream);

impl WsClient {
    async fn connect(base: &str, token: &str) -> Self {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let host = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
        let request = format!(
            "GET /ws?token={token} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"));
        Self(stream)
    }

    async fn send(&mut self, message: serde_json::Value) {
        jait_gateway::ws::write_client_frame(
            &mut self.0,
            jait_gateway::ws::OpCode::Text,
            message.to_string().as_bytes(),
            [1, 2, 3, 4],
        )
        .await
        .unwrap();
    }

    /// Next text message, or None if nothing arrives within `wait`.
    async fn next(&mut self, wait: Duration) -> Option<serde_json::Value> {
        use jait_gateway::ws::{OpCode, read_frame, write_client_frame};
        tokio::time::timeout(wait, async {
            loop {
                let frame = read_frame(&mut self.0, 1 << 20).await.unwrap()?;
                match frame.opcode {
                    OpCode::Text => return serde_json::from_str(frame.text()?).ok(),
                    OpCode::Ping => {
                        write_client_frame(&mut self.0, OpCode::Pong, &frame.payload, [1, 2, 3, 4])
                            .await
                            .unwrap()
                    }
                    OpCode::Pong => {}
                    _ => return None,
                }
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn until(&mut self, kind: &str, wait: Duration) -> Option<serde_json::Value> {
        let deadline = tokio::time::Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            let message = self.next(left).await?;
            if message["type"] == kind {
                return Some(message);
            }
        }
        None
    }
}

#[tokio::test]
async fn consent_test_client_answers_ping_before_reading_event() {
    use jait_gateway::ws::{OpCode, encode_frame, read_frame};
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stream = tokio::net::TcpStream::connect(listener.local_addr().unwrap())
        .await
        .unwrap();
    let (mut server, _) = listener.accept().await.unwrap();
    let peer = tokio::spawn(async move {
        server
            .write_all(&encode_frame(OpCode::Ping, b"check"))
            .await
            .unwrap();
        let pong = read_frame(&mut server, 1024).await.unwrap().unwrap();
        assert_eq!(pong.opcode, OpCode::Pong);
        assert_eq!(pong.payload, b"check");
        server
            .write_all(&encode_frame(
                OpCode::Text,
                br#"{"type":"consent.required"}"#,
            ))
            .await
            .unwrap();
    });
    let mut client = WsClient(stream);
    assert_eq!(
        client
            .until("consent.required", Duration::from_secs(5))
            .await
            .unwrap()["type"],
        "consent.required"
    );
    peer.await.unwrap();
}

#[tokio::test]
async fn consent_prompts_reach_session_owners_but_not_other_users() {
    let (model_base, _seen) = fake_model_calling(
        "terminal_run",
        serde_json::json!({"command": "printf ran > marker.txt"}),
    )
    .await;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "k"},
            "selected_model": "m"
        }))
        .send()
        .await
        .unwrap();
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let invite: serde_json::Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: serde_json::Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&serde_json::json!({"username":"other-consent-user", "password":"correct-horse-2", "invitation":invite["invitation"]}))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().expect("other user token");
    let mut foreign = WsClient::connect(&base, other_token).await;
    let foreign_ready = foreign
        .until("session.created", Duration::from_secs(5))
        .await
        .expect("foreign socket must be admitted before the prompt");
    assert_eq!(foreign_ready["payload"]["authenticated"], true);
    let mut bound = WsClient::connect(&base, &token).await;
    bound
        .send(serde_json::json!({"type":"subscribe","sessionId":session["id"]}))
        .await;
    assert!(
        bound
            .until("session.created", Duration::from_secs(5))
            .await
            .is_some()
    );
    // Authenticated as the same user but never bound to the session.
    let mut unbound = WsClient::connect(&base, &token).await;
    // HTTP 101 only completes the upgrade; wait for identity admission before starting the turn.
    let unbound_ready = unbound
        .until("session.created", Duration::from_secs(5))
        .await
        .expect("owner socket must be admitted before the prompt");
    assert_eq!(unbound_ready["payload"]["authenticated"], true);
    let turn = {
        let (client, base, token) = (client.clone(), base.clone(), token.clone());
        let body = serde_json::json!({"sessionId": session["id"], "content": "run it"});
        tokio::spawn(async move {
            client
                .post(format!("{base}/api/chat"))
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        })
    };
    let required = bound
        .until("consent.required", Duration::from_secs(15))
        .await
        .expect("bound client must be told about the pending consent");
    assert_eq!(required["payload"]["toolName"], "terminal.run");
    assert_eq!(required["sessionId"], session["id"]);
    let owner_required = unbound
        .until("consent.required", Duration::from_secs(5))
        .await
        .expect("owner viewing another session must receive background approvals");
    assert_eq!(owner_required, required);
    assert!(
        foreign
            .until("consent.required", Duration::from_millis(300))
            .await
            .is_none(),
        "another user's socket must not receive the owner's prompt"
    );
    let id = required["payload"]["id"].as_str().unwrap().to_owned();
    let decided = client
        .post(format!("{base}/api/consent/{id}/reject"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(decided.status(), 200);
    let resolved = bound
        .until("consent.resolved", Duration::from_secs(10))
        .await
        .expect("bound client must see the decision");
    assert_eq!(resolved["payload"]["requestId"], id);
    assert_eq!(resolved["payload"]["approved"], false);
    let owner_resolved = unbound
        .until("consent.resolved", Duration::from_secs(5))
        .await
        .expect("owner must receive the resolution");
    assert_eq!(owner_resolved, resolved);
    assert!(
        foreign
            .until("consent.resolved", Duration::from_millis(300))
            .await
            .is_none(),
        "another user's socket must not receive the owner's resolution"
    );
    let _ = tokio::time::timeout(Duration::from_secs(20), turn).await;
    assert!(!dir.join("marker.txt").exists());
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn providers_list_the_registered_acp_adapters() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client
        .get(format!("{base}/api/providers"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let ok = client
        .get(format!("{base}/api/providers"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    let status = ok.status();
    let body = ok.text().await.unwrap();
    assert_eq!(status, 200, "{body}");
    let payload: serde_json::Value = serde_json::from_str(&body).unwrap();
    let ids: Vec<&str> = payload["providers"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["id"].as_str())
        .collect();
    assert!(ids.contains(&"jait"), "jait missing: {body}");
    assert!(ids.contains(&"pi"), "pi missing: {body}");
    for unconnected in ["codex", "claude-code", "muse"] {
        assert!(
            !ids.contains(&unconnected),
            "unconnected auth-required provider {unconnected} should not be globally listed: {body}"
        );
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn provider_settings_persist_through_the_real_store() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/provider-usage/ollama/session");
    let anon = client
        .post(&url)
        .json(&serde_json::json!({"session": null}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let key_url = format!("{base}/api/provider-usage/ollama/api-key");
    let payload = serde_json::json!({"apiKey": " "});
    let anonymous_key = client.post(&key_url).json(&payload).send().await.unwrap();
    assert_eq!(anonymous_key.status(), 401);
    let invalid_key = client
        .post(&key_url)
        .bearer_auth(&token)
        .json(&payload)
        .send()
        .await
        .unwrap();
    assert_eq!(invalid_key.status(), 400);
    assert_eq!(
        invalid_key.json::<serde_json::Value>().await.unwrap()["error"],
        "Enter an Ollama Cloud API key."
    );
    for (payload, expected) in [
        (serde_json::json!({}), "Enter an Ollama browser session."),
        (
            serde_json::json!({"session": "bad;cookie"}),
            "Enter only the Ollama __Secure-session cookie value.",
        ),
    ] {
        let response = client
            .post(&url)
            .bearer_auth(&token)
            .json(&payload)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["error"],
            expected
        );
    }
    let cleared = client
        .post(&url)
        .bearer_auth(&token)
        .json(&serde_json::json!({"session": null}))
        .send()
        .await
        .unwrap();
    let status = cleared.status();
    let body = cleared.text().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("\"ok\":true"), "{body}");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn provider_accounts_and_usage_are_served_from_the_database() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    for path in ["/api/provider-accounts", "/api/provider-usage"] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path}");
    }
    let token = token(&client, &base).await;
    let accounts = client
        .get(format!("{base}/api/provider-accounts"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    let status = accounts.status();
    let body: serde_json::Value = accounts.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["accounts"], serde_json::json!([]));
    let usage = client
        .get(format!("{base}/api/provider-usage"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    let status = usage.status();
    let body: serde_json::Value = usage.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["usage"], serde_json::json!([]));
    let summary = client
        .get(format!("{base}/api/provider-usage/summary"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    let status = summary.status();
    let body: serde_json::Value = summary.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert!(body.is_object(), "{body}");
    let missing = client
        .delete(format!("{base}/api/provider-accounts/nope"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn maintenance_runs_are_served_and_execution_needs_consent() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client
        .get(format!("{base}/api/maintenance/runs"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let list = client
        .get(format!("{base}/api/maintenance/runs"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(list.status(), 200);
    let missing = client
        .get(format!("{base}/api/maintenance/runs/none"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let run = client
        .post(format!("{base}/api/maintenance/run"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"repoId": "none"}))
        .send()
        .await
        .unwrap();
    assert_eq!(run.status(), 500);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

// The catalogue check lives in binary_jobs_routes, which can isolate the
// child process's ACP configuration from the developer's installed adapters.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jobs_are_created_listed_and_removed() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client.get(format!("{base}/api/jobs")).send().await.unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let created = client
        .post(format!("{base}/api/jobs"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"name":"nightly","cron_expression":"0 3 * * *","job_type":"system_job","tool_name":"gateway.status"}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let created: serde_json::Value = created.json().await.unwrap();
    let id = created["id"].as_str().expect("job id").to_string();
    let list: serde_json::Value = client
        .get(format!("{base}/api/jobs"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(list.to_string().contains(&id));
    let deleted = client
        .delete(format!("{base}/api/jobs/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert!(deleted.status().is_success());
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

// The native channel host bridges sync channel reads with `block_in_place`,
// which needs the multi-threaded runtime the production binary uses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn channels_are_authenticated_and_report_unconfigured_telegram() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client
        .get(format!("{base}/api/channels"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let list: serde_json::Value = client
        .get(format!("{base}/api/channels"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // The native channel connectors (msteams, telegram, whatsapp) are registered and
    // report `stopped` until configured/started.
    let items = list.as_array().expect("channels array");
    let ids: Vec<&str> = items
        .iter()
        .filter_map(|c| c.get("id").and_then(serde_json::Value::as_str))
        .collect();
    assert_eq!(ids, vec!["msteams", "telegram", "whatsapp"]);
    let telegram = items.iter().find(|c| c["id"] == "telegram").unwrap();
    assert_eq!(
        telegram,
        &serde_json::json!({
            "id": "telegram", "label": "Telegram", "status": "stopped",
            "enabled": false, "config": {"tokenSet": false},
            "expiresAt": null, "link": null, "qr": null
        })
    );
    let status = client
        .get(format!("{base}/api/channels/telegram/status"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let status: serde_json::Value = status.json().await.unwrap();
    assert_eq!(status["id"], "telegram");
    assert_eq!(status["status"], "stopped");
    assert_eq!(status["config"]["tokenSet"], false);
    let unknown = client
        .get(format!("{base}/api/channels/unknown/status"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 404);
    // Like Node's TelegramConnector, starting without a bot token never
    // connects: it answers 200 with the connector's `error` status.
    let start_channel = client
        .post(format!("{base}/api/channels/telegram/start"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(start_channel.status(), 200);
    let started: serde_json::Value = start_channel.json().await.unwrap();
    assert_eq!(started["ok"], true, "{started}");
    assert_eq!(started["status"], "error", "{started}");
    assert!(
        started["error"]
            .as_str()
            .is_some_and(|error| error.contains("No bot token configured")),
        "{started}"
    );
    let unknown_start = client
        .post(format!("{base}/api/channels/unknown/start"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown_start.status(), 400);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn plugins_require_authentication_and_reject_unknown_ids() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client
        .get(format!("{base}/api/plugins"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let list: serde_json::Value = client
        .get(format!("{base}/api/plugins"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let plugins = list.as_array().expect("plugin list must be an array");
    let missing_id = format!("missing-{}", uuid::Uuid::new_v4());
    assert!(plugins.iter().all(|plugin| plugin["id"] != missing_id));
    let missing = client
        .get(format!("{base}/api/plugins/{missing_id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let enable = client
        .post(format!("{base}/api/plugins/{missing_id}/enable"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(enable.status(), 400);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn pull_requests_are_authenticated_and_owner_scoped() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/repos/missing/pull-requests");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let missing = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(missing.status(), 404);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn hooks_require_the_secret_token_and_fail_closed_without_a_runtime() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for path in ["/hooks/wake", "/hooks/agent"] {
        let r = client
            .post(format!("{base}{path}"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{path} without a token");
        let r = client
            .post(format!("{base}{path}"))
            .header("x-hook-token", "wrong")
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "{path} with a wrong token");
    }
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn email_is_authenticated_and_lists_no_accounts() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon = client
        .get(format!("{base}/api/email/accounts"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let r = client
        .get(format!("{base}/api/email/accounts"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "{}", r.text().await.unwrap());
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn trust_levels_are_authenticated_and_listed() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon = client
        .get(format!("{base}/api/trust/levels"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let ok = client
        .get(format!("{base}/api/trust/levels"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    let body: serde_json::Value = ok.json().await.unwrap();
    assert!(body["levels"].is_array(), "{body}");
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn read_routes_require_login_and_answer_for_the_caller() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    // (path, status for a logged-in caller)
    let paths = [
        ("/api/auth/me", 200),
        ("/api/auth/settings/env-status", 200),
        ("/api/consent/count", 200),
        ("/api/consent/policy", 200),
        ("/api/consent/pending/missing-session", 404),
        ("/api/consent/missing-consent", 404),
        ("/api/calendar/calendars", 400),
        ("/api/calendar/events", 400),
        ("/api/email/config", 200),
        ("/api/filesystem/browse", 200),
    ];
    for (path, _) in paths {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth");
    }
    let token = token(&client, &base).await;
    for (path, expected) in paths {
        let r = client
            .get(format!("{base}{path}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), expected, "{path}");
    }
    let me: serde_json::Value = client
        .get(format!("{base}/api/auth/me"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(me["username"], "mounter");
    let count: serde_json::Value = client
        .get(format!("{base}/api/consent/count"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(count["count"], 0);
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn tool_settings_list_and_disable_persist_for_the_caller() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let url = format!("{base}/api/auth/settings/tools");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .patch(&url)
            .json(&serde_json::json!({"disabled_tools": []}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let token = token(&client, &base).await;
    let get = || async {
        client
            .get(&url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json::<serde_json::Value>()
            .await
            .unwrap()
    };
    let listed = get().await;
    let tools = listed["tools"].as_array().expect("tools array");
    assert!(tools.iter().any(|t| t["name"] == "file.read"));
    assert!(tools.iter().all(|t| t["enabled"] == true));
    let bad = client
        .patch(&url)
        .bearer_auth(&token)
        .json(&serde_json::json!({"disabled_tools": "file.read"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);
    let patched = client
        .patch(&url)
        .bearer_auth(&token)
        .json(&serde_json::json!({"disabled_tools": ["file.read"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status(), 200);
    let after = get().await;
    let read = after["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "file.read")
        .unwrap();
    // core tools are locked and cannot be disabled; anything else must now be off
    assert_eq!(read["enabled"], read["locked"]);
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn tools_list_and_execute_need_login_and_an_owned_session() {
    let (base, stop, task, dir) = start_seeded(false, |d| {
        std::fs::write(d.join("notes.txt"), "tool-marker-7").unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/tools"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(format!("{base}/api/tools/execute"))
            .json(&serde_json::json!({"tool": "file.read"}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let token = token(&client, &base).await;
    let listed: serde_json::Value = client
        .get(format!("{base}/api/tools"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(
        names.contains(&"file.read") && names.contains(&"terminal.run"),
        "{listed}"
    );
    let exec = |body: serde_json::Value| {
        let (client, base, token) = (client.clone(), base.clone(), token.clone());
        async move {
            client
                .post(format!("{base}/api/tools/execute"))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };
    assert_eq!(exec(serde_json::json!({})).await.status(), 400);
    assert_eq!(
        exec(serde_json::json!({"tool": "file.read"}))
            .await
            .status(),
        400
    );
    assert_eq!(
        exec(serde_json::json!({"tool": "file.read", "sessionId": "nope"}))
            .await
            .status(),
        404
    );
    assert_eq!(
        exec(serde_json::json!({"tool": "file.read", "sessionId": "x", "nodeId": "other"}))
            .await
            .status(),
        503
    );
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ok = exec(serde_json::json!({
        "tool": "file.read", "sessionId": session["id"], "input": {"path": "notes.txt"}
    }))
    .await;
    assert_eq!(ok.status(), 200);
    let body: serde_json::Value = ok.json().await.unwrap();
    assert!(body.to_string().contains("tool-marker-7"), "{body}");

    let updated = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"disabled_tools": ["file.read"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    let denied: serde_json::Value = exec(serde_json::json!({
        "tool": "file.read", "sessionId": session["id"], "input": {"path": "notes.txt"}
    }))
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(denied.to_string().contains("disabled"), "{denied}");
    assert!(!denied.to_string().contains("tool-marker-7"), "{denied}");

    let updated = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"disabled_tools": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    let restored: serde_json::Value = exec(serde_json::json!({
        "tool": "file.read", "sessionId": session["id"], "input": {"path": "notes.txt"}
    }))
    .await
    .json()
    .await
    .unwrap();
    assert!(restored.to_string().contains("tool-marker-7"), "{restored}");

    let escape = exec(serde_json::json!({
        "tool": "file.read", "sessionId": session["id"], "input": {"path": "../../etc/passwd"}
    }))
    .await;
    let escape: serde_json::Value = escape.json().await.unwrap();
    assert_eq!(escape["ok"], false, "{escape}");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn surfaces_list_is_authenticated_and_owner_scoped() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon = client
        .get(format!("{base}/api/surfaces"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let made = client
        .post(format!("{base}/api/terminals"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    let made_status = made.status();
    let ok = client
        .get(format!("{base}/api/surfaces"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    let body: serde_json::Value = ok.json().await.unwrap();
    assert!(body["surfaces"].is_array(), "{body}");
    assert!(body["registeredTypes"].is_array(), "{body}");
    if made_status.is_success() {
        assert!(!body["surfaces"].as_array().unwrap().is_empty(), "{body}");
    }
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn agent_control_halts_resumes_and_reports_idle_stop() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon = client
        .get(format!("{base}/api/agent-control"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let halt: serde_json::Value = client
        .post(format!("{base}/api/agent-control/halt"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"reason":"test"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    // Node `routes/agent-control.test.ts`: an idle halt reports a numeric
    // `stopped` count and `stopError: null` once the real stopper is wired.
    assert_eq!(halt["state"]["halted"], true, "{halt}");
    assert_eq!(halt["state"]["reason"], "test", "{halt}");
    assert_eq!(halt["stopped"], 0, "{halt}");
    assert!(halt["stopError"].is_null(), "{halt}");
    let resumed: serde_json::Value = client
        .post(format!("{base}/api/agent-control/resume"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["state"]["halted"], false, "{resumed}");
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn github_apps_are_authenticated_and_fail_closed() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon = client
        .get(format!("{base}/api/github-apps"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let list: serde_json::Value = client
        .get(format!("{base}/api/github-apps"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["configured"], 0, "{list}");
    let hook = client
        .post(format!("{base}/api/github/apps/webhook"))
        .json(&serde_json::json!({"zen":"x"}))
        .send()
        .await
        .unwrap();
    assert!(
        hook.status().is_client_error() || hook.status().is_server_error(),
        "{}",
        hook.status()
    );
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn preview_is_authenticated_and_fails_closed_without_a_backend() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/preview/session/missing");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let missing = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert!(matches!(missing.status().as_u16(), 404 | 503));
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn screen_share_requires_auth_and_returns_the_node_capture_placeholder() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/screen-share/state");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let state = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(state.status(), 200);
    let capture_url = format!("{base}/api/screen-share/capture");
    assert_eq!(
        client.post(&capture_url).send().await.unwrap().status(),
        401
    );
    let capture = client
        .post(&capture_url)
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(capture.status(), 200);
    let body: serde_json::Value = capture.json().await.unwrap();
    assert_eq!(body["ok"], true);
    assert_eq!(body["capture"]["mimeType"], "image/png");
    assert_eq!(body["capture"]["data"], "screen-capture-placeholder");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn network_is_authenticated_and_scans_need_a_scope() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/network/interfaces");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let ok = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(ok.status(), 200);
    let nodes = client
        .get(format!("{base}/api/network/nodes"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(nodes.status(), 200);
    let scan = client
        .post(format!("{base}/api/network/scan"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert!(
        scan.status().is_client_error(),
        "scan without scope: {}",
        scan.status()
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn projects_are_created_archived_restored_and_purged_for_their_owner() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let anon = client
        .get(format!("{base}/api/projects"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let created = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title": "Parity"}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let project: serde_json::Value = created.json().await.unwrap();
    let id = project["id"].as_str().expect("project id").to_owned();

    let fetched = client
        .get(format!("{base}/api/projects/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(fetched.status(), 200);

    let archived = client
        .delete(format!("{base}/api/projects/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    // Node answers 204 with no body, and the web client accepts any 2xx.
    // The archived listing below verifies the archive itself.
    assert_eq!(archived.status(), 204);
    assert!(archived.bytes().await.unwrap().is_empty());

    let list: serde_json::Value = client
        .get(format!("{base}/api/projects/archived"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(list.to_string().contains(&id), "{list}");

    let restored = client
        .post(format!("{base}/api/projects/{id}/restore"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(restored.status(), 200);

    client
        .delete(format!("{base}/api/projects/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    let purged = client
        .delete(format!("{base}/api/projects/archived"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(purged.status(), 200);
    let body: serde_json::Value = purged.json().await.unwrap();
    assert_eq!(body["removed"], 1, "{body}");
    let after: serde_json::Value = client
        .get(format!("{base}/api/projects/archived"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!after.to_string().contains(&id), "{after}");

    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn node_credentials_are_issued_and_revoked_for_owned_nodes_only() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let id = "node-a";
    let url = format!("{base}/api/nodes/{id}/credential");
    assert_eq!(client.post(&url).send().await.unwrap().status(), 401);
    assert_eq!(client.delete(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    // Unknown node: 404 for both verbs.
    assert_eq!(
        client
            .post(&url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(&url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    {
        let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
        let now = "2026-01-01T00:00:00.000Z";
        db.execute(
            "INSERT INTO nodes(node_id,user_id,name,first_seen_at,last_seen_at,created_at,updated_at) \
             VALUES('node-a',(SELECT id FROM users LIMIT 1),'a',?1,?1,?1,?1), \
             ('node-b','someone-else','b',?1,?1,?1,?1)",
            [now],
        )
        .unwrap();
    }
    let issued: serde_json::Value = client
        .post(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        issued["credential"]
            .as_str()
            .is_some_and(|c| c.starts_with("jait-node-")),
        "{issued}"
    );
    // Another user's node is indistinguishable from a missing one.
    let other = format!("{base}/api/nodes/node-b/credential");
    assert_eq!(
        client
            .post(&other)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(&other)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let revoked: serde_json::Value = client
        .delete(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(revoked["ok"], true);
    {
        let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
        let left: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM node_credentials WHERE node_id='node-a'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(left, 0);
    }
    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn project_hierarchy_sessions_and_state_are_owner_scoped() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let make = |title: &'static str| {
        let client = client.clone();
        let base = base.clone();
        let token = token.clone();
        async move {
            let created: serde_json::Value = client
                .post(format!("{base}/api/projects"))
                .bearer_auth(&token)
                .json(&serde_json::json!({ "title": title }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            created["id"].as_str().expect("project id").to_owned()
        }
    };
    let parent = make("Parent").await;
    let child = make("Child").await;

    for suffix in ["move", "restore", "sessions", "state", "subtree"] {
        let anon = client
            .post(format!("{base}/api/projects/{parent}/{suffix}"))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{suffix} without a token");
    }
    let missing = client
        .post(format!("{base}/api/projects/nope/move"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "parentId": parent }))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    let moved = client
        .post(format!("{base}/api/projects/{child}/move"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "parentId": parent }))
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), 200);
    let moved: serde_json::Value = moved.json().await.unwrap();
    assert_eq!(moved["parentId"], serde_json::json!(parent), "{moved}");

    let cycle = client
        .post(format!("{base}/api/projects/{parent}/move"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "parentId": child }))
        .send()
        .await
        .unwrap();
    assert_eq!(cycle.status(), 400);
    let cycle: serde_json::Value = cycle.json().await.unwrap();
    assert_eq!(cycle["error"], "CYCLE", "{cycle}");

    let subtree: serde_json::Value = client
        .get(format!("{base}/api/projects/{parent}/subtree"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        subtree["descendantIds"],
        serde_json::json!([child]),
        "{subtree}"
    );
    assert_eq!(subtree["descendantCount"], 1);

    let not_archived = client
        .post(format!("{base}/api/projects/{parent}/restore"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(not_archived.status(), 400);

    let created = client
        .post(format!("{base}/api/projects/{parent}/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "name": "Planning" }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let session: serde_json::Value = created.json().await.unwrap();
    let listed: serde_json::Value = client
        .get(format!("{base}/api/projects/{parent}/sessions"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        listed.to_string().contains(session["id"].as_str().unwrap()),
        "{listed}"
    );

    let patched = client
        .patch(format!("{base}/api/projects/{parent}/state"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "layout": "split" }))
        .send()
        .await
        .unwrap();
    assert_eq!(patched.status(), 200);
    let state: serde_json::Value = client
        .get(format!("{base}/api/projects/{parent}/state"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(state["layout"], "split", "{state}");
    let bad = client
        .patch(format!("{base}/api/projects/{parent}/state"))
        .bearer_auth(&token)
        .json(&serde_json::json!([1, 2]))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), 400);

    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn mobile_routes_register_devices_and_guard_consents_by_owner() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let discovery = client
        .get(format!("{base}/api/mobile/discovery"))
        .send()
        .await
        .unwrap();
    assert_eq!(discovery.status(), 200);
    let registered = client
        .post(format!("{base}/api/mobile/devices/register"))
        .json(&serde_json::json!({"id":"phone-1","name":"Phone","platform":"mobile"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 401);
    let token = token(&client, &base).await;
    let registered = client
        .post(format!("{base}/api/mobile/devices/register"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"id":"phone-1","name":"Phone","platform":"mobile"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), 200);
    let anon_beat = client
        .post(format!("{base}/api/mobile/devices/phone-1/heartbeat"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon_beat.status(), 401);
    let anon_list = client
        .get(format!("{base}/api/mobile/devices"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon_list.status(), 401);
    let beat = client
        .post(format!("{base}/api/mobile/devices/phone-1/heartbeat"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(beat.status(), 200);
    let missing = client
        .post(format!("{base}/api/mobile/devices/ghost/heartbeat"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let listed: serde_json::Value = client
        .get(format!("{base}/api/mobile/devices"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["devices"][0]["id"], "phone-1", "{listed}");

    let anon = client
        .get(format!("{base}/api/mobile/consent/pending"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let pending: serde_json::Value = client
        .get(format!("{base}/api/mobile/consent/pending"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(pending["requests"], serde_json::json!([]), "{pending}");
    for verb in ["approve", "reject"] {
        let unknown = client
            .post(format!("{base}/api/mobile/consent/nope/{verb}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(unknown.status(), 404, "{verb}");
    }

    drop(stop);
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn security_assessments_require_auth_and_reject_unscoped_runs() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let list = format!("{base}/api/security/assessments");
    assert_eq!(client.get(&list).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let ok = client.get(&list).bearer_auth(&token).send().await.unwrap();
    assert_eq!(ok.status(), 200, "{:?}", ok.text().await);
    let no_scope = client
        .post(&list)
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(no_scope.status(), 400);
    let filesystem = client
        .post(format!("{base}/api/security/scopes"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"paths":["/etc"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        filesystem.status(),
        400,
        "path scope needs an owned project session"
    );
    let unknown = client
        .get(format!("{base}/api/security/assessments/nope"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 404);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn security_workbench_is_authenticated_and_refuses_unavailable_engines() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/security/workbench");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let history = client.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(history.status(), 200);
    let engines: serde_json::Value = client
        .get(format!("{base}/api/security/engines"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        engines.to_string().len() < 200,
        "no engines expected: {engines}"
    );
    let unknown = client
        .get(format!("{base}/api/security/checks/nope"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert!(unknown.status().is_client_error(), "{}", unknown.status());
    let run = client
        .post(format!("{base}/api/security/checks"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"kind":"http","target":"http://127.0.0.1:1"}))
        .send()
        .await
        .unwrap();
    assert!(
        !run.status().is_success(),
        "check must not run: {}",
        run.status()
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn mcp_requires_login_lists_project_tools_and_needs_an_owned_session() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let list = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
    let anon = client
        .post(format!("{base}/mcp"))
        .json(&list)
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let ok = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&token)
        .header("accept", "application/json, text/event-stream")
        .json(&list)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    let text = ok.text().await.unwrap();
    for name in [
        "file_read",
        "file_write",
        "file_list",
        "file_patch",
        "terminal_run",
    ] {
        assert!(text.contains(&format!("\"{name}\"")), "{name}: {text}");
    }
    let call = serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"terminal_run","arguments":{"command":"echo hi"}}});
    let denied = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&token)
        .header("accept", "application/json, text/event-stream")
        .json(&call)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(denied.contains("requires a sessionId"), "{denied}");
    assert!(!denied.contains("hi\\n"), "{denied}");
    let foreign = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&token)
        .header("x-jait-session-id", "not-my-session")
        .header("accept", "application/json, text/event-stream")
        .json(&call)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn mcp_file_write_waits_for_consent_on_an_owned_session() {
    let (base, stop, task, dir) = start_seeded(false, |d| {
        std::fs::write(d.join("notes.txt"), "original").unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for (action, expected) in [("reject", "original"), ("approve", "via-mcp")] {
        let call = {
            let (client, base, token) = (client.clone(), base.clone(), token.clone());
            let session_id = session["id"].as_str().unwrap().to_string();
            let body = serde_json::json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"file_write","arguments":{"path":"notes.txt","content":"via-mcp"}}});
            tokio::spawn(async move {
                client
                    .post(format!("{base}/mcp"))
                    .bearer_auth(&token)
                    .header("x-jait-session-id", session_id)
                    .header("accept", "application/json, text/event-stream")
                    .json(&body)
                    .send()
                    .await
                    .unwrap()
                    .text()
                    .await
                    .unwrap()
            })
        };
        let mut pending = None;
        for _ in 0..100 {
            let listed: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                pending = Some(first.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let pending = pending.expect("mcp write must wait for consent");
        assert_eq!(pending["toolName"], "file.write");
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
            "original",
            "file must not change before a decision"
        );
        let decided = client
            .post(format!(
                "{base}/api/consent/{}/{action}",
                pending["id"].as_str().unwrap()
            ))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(decided.status(), 200);
        tokio::time::timeout(Duration::from_secs(20), call)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("notes.txt")).unwrap(),
            expected,
            "after {action}"
        );
    }
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn browser_devtools_refuse_without_a_browser_host() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let url = format!("{base}/api/preview/devtools");
    let body = serde_json::json!({"sessionId":"s1"});
    assert_eq!(
        client.post(&url).json(&body).send().await.unwrap().status(),
        401
    );
    let token = token(&client, &base).await;
    let created = client
        .post(&url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 404);
    let forged = client
        .get(format!(
            "{base}/preview/bogus/devtools/grant/devtools_app.html"
        ))
        .send()
        .await
        .unwrap();
    assert!(forged.status().is_client_error(), "{}", forged.status());
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn project_files_are_served_for_the_owner_and_stay_inside_the_root() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let root = dir.join("proj-files");
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.txt"), "alpha-marker").unwrap();
    let outside = dir.join("outside-secret");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("secret.txt"), "top-secret").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();

    let anon = client
        .get(format!("{base}/api/project/list"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401, "project files need login");

    let token = token(&client, &base).await;
    let created: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title": "Files", "rootPath": root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["id"].as_str().expect("project id").to_owned();
    let q = |route: &str, path: &str| {
        client
            .get(format!(
                "{base}/api/project/{route}?{}",
                url::form_urlencoded::Serializer::new(String::new())
                    .append_pair("projectId", &id)
                    .append_pair("path", path)
                    .finish()
            ))
            .bearer_auth(&token)
    };

    let list: serde_json::Value = q("list", "src").send().await.unwrap().json().await.unwrap();
    assert_eq!(
        list,
        serde_json::json!({"path": "src", "entries": ["a.txt"]})
    );
    let read: serde_json::Value = q("read", "src/a.txt")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(read["content"], "alpha-marker");
    let stat: serde_json::Value = q("stat", "src/a.txt")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stat["isFile"], true);

    // lexical escape and a symlink inside the project that leads outside are both refused
    for path in ["../outside-secret/secret.txt", "link/secret.txt", "link"] {
        let r = q("read", path).send().await.unwrap();
        assert_eq!(r.status(), 400, "{path} must be refused");
    }
    let through_link = client
        .post(format!("{base}/api/project/write"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"projectId": id, "path": "link/new.txt", "content": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(through_link.status(), 400);
    assert!(
        !outside.join("new.txt").exists(),
        "write must not leave the project"
    );

    let wrote = client
        .post(format!("{base}/api/project/write"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"projectId": id, "path": "src/b.txt", "content": "beta"}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrote.status(), 200);
    assert_eq!(
        std::fs::read_to_string(root.join("src/b.txt")).unwrap(),
        "beta"
    );

    // create / rename / move / delete stay inside the root and never touch the root itself
    let post = |route: &str, body: serde_json::Value| {
        let mut body = body;
        body["projectId"] = serde_json::json!(id);
        client
            .post(format!("{base}{route}"))
            .bearer_auth(&token)
            .json(&body)
    };
    let status = |r: reqwest::Response| r.status().as_u16();
    assert_eq!(
        status(
            post(
                "/api/project/create-directory",
                serde_json::json!({"path": "made/deep"})
            )
            .send()
            .await
            .unwrap()
        ),
        200
    );
    assert!(root.join("made/deep").is_dir());
    assert_eq!(
        status(
            post(
                "/api/project/create-file",
                serde_json::json!({"path": "made/f.txt", "content": "hi"})
            )
            .send()
            .await
            .unwrap()
        ),
        200
    );
    assert_eq!(
        std::fs::read_to_string(root.join("made/f.txt")).unwrap(),
        "hi"
    );
    assert_eq!(
        status(
            post(
                "/api/project/create-file",
                serde_json::json!({"path": "made/f.txt"})
            )
            .send()
            .await
            .unwrap()
        ),
        400,
        "no overwrite"
    );
    assert_eq!(
        status(
            post(
                "/api/project/create-file",
                serde_json::json!({"path": "link/c.txt"})
            )
            .send()
            .await
            .unwrap()
        ),
        400
    );
    assert!(!outside.join("c.txt").exists());
    assert_eq!(
        status(
            post(
                "/api/project/rename",
                serde_json::json!({"path": "made/f.txt", "name": "g.txt"})
            )
            .send()
            .await
            .unwrap()
        ),
        200
    );
    assert!(root.join("made/g.txt").is_file());
    for name in ["../escaped.txt", "x/y.txt", "..", ""] {
        let r = post(
            "/api/project/rename",
            serde_json::json!({"path": "made/g.txt", "name": name}),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(status(r), 400, "rename to {name:?} must be refused");
    }
    assert!(root.join("made/g.txt").is_file());
    assert!(!dir.join("proj-files/../escaped.txt").exists());
    assert_eq!(
        status(
            post(
                "/api/project/move",
                serde_json::json!({"path": "made/g.txt", "directory": "src"})
            )
            .send()
            .await
            .unwrap()
        ),
        200
    );
    assert!(root.join("src/g.txt").is_file());
    assert_eq!(
        status(
            post(
                "/api/project/move",
                serde_json::json!({"path": "src/g.txt", "directory": "link"})
            )
            .send()
            .await
            .unwrap()
        ),
        400
    );
    assert!(root.join("src/g.txt").is_file());
    for path in ["", ".", "link/secret.txt"] {
        let r = post("/api/project/delete", serde_json::json!({"path": path}))
            .send()
            .await
            .unwrap();
        assert_eq!(status(r), 400, "delete of {path:?} must be refused");
    }
    assert!(root.join("src/a.txt").is_file() && outside.join("secret.txt").is_file());
    assert_eq!(
        status(
            post("/api/project/delete", serde_json::json!({"path": "made"}))
                .send()
                .await
                .unwrap()
        ),
        200
    );
    assert!(!root.join("made").exists());
    let found: serde_json::Value = client
        .get(format!(
            "{base}/api/project/search?projectId={id}&query=alpha-marker"
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(found.to_string().contains("alpha-marker"), "{found}");

    let download = |query: String, bearer: String| {
        let client = client.clone();
        let base = base.clone();
        let id = id.clone();
        async move {
            client
                .get(format!(
                    "{base}/api/project/download?projectId={id}&{query}"
                ))
                .bearer_auth(bearer)
                .send()
                .await
                .unwrap()
        }
    };
    let ok = download("path=src/a.txt".into(), token.clone()).await;
    assert_eq!(ok.status(), 200);
    assert_eq!(ok.headers()["content-type"], "application/octet-stream");
    assert_eq!(ok.headers()["x-content-type-options"], "nosniff");
    assert!(
        ok.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .contains("filename*=UTF-8''a.txt")
    );
    assert!(ok.text().await.unwrap().contains("alpha-marker"));
    assert_eq!(download("".into(), token.clone()).await.status(), 400);
    assert_eq!(
        download("path=src".into(), token.clone()).await.status(),
        400
    );
    for escape in ["../outside.txt", "link/secret.txt"] {
        assert_eq!(
            download(format!("path={escape}"), token.clone())
                .await
                .status(),
            403,
            "{escape}"
        );
    }
    let no_auth = client
        .get(format!(
            "{base}/api/project/download?projectId={id}&path=src/a.txt"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(no_auth.status(), 401);

    // another user cannot reach this project's files
    let invite: serde_json::Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: serde_json::Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&serde_json::json!({"username":"intruder","password":"correct-horse-2","invitation":invite["invitation"]}))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other_token = other["access_token"]
        .as_str()
        .unwrap_or_else(|| panic!("no second token: {other}"))
        .to_owned();
    let stolen = client
        .get(format!(
            "{base}/api/project/read?projectId={id}&path=src/a.txt"
        ))
        .bearer_auth(&other_token)
        .send()
        .await
        .unwrap();
    assert!(
        stolen.status() == 404 || stolen.status() == 403,
        "got {}",
        stolen.status()
    );

    let _ = stop.send(());
    let _ = task.await;
}

#[tokio::test]
async fn git_generation_uses_saved_model_through_composed_application() {
    let (model_base, seen) = fake_openai().await;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let root = dir.join("generation-project");
    std::fs::create_dir_all(&root).unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(root.join("fixture.txt"), "composed-generation-fixture\n").unwrap();
    assert!(
        std::process::Command::new("git")
            .current_dir(&root)
            .args(["add", "fixture.txt"])
            .status()
            .unwrap()
            .success()
    );
    let created = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title":"Generation", "rootPath":root}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let settings = client.patch(format!("{base}/api/auth/settings")).bearer_auth(&token)
        .json(&serde_json::json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"user-key"},"selected_model":"fixture-model"})).send().await.unwrap();
    assert_eq!(settings.status(), 200);
    let response = client
        .post(format!("{base}/api/git/generate-commit-message"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"cwd":root}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response.json::<serde_json::Value>().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["message"], "hello from the fake model");
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "Bearer user-key");
    assert_eq!(calls[0].1["model"], "fixture-model");
    assert!(
        calls[0].1["messages"][1]["content"]
            .as_str()
            .unwrap()
            .contains("+composed-generation-fixture")
    );
    // Unsupported provider selection must not silently use the saved model.
    let unsupported = client
        .post(format!("{base}/api/git/generate-commit-message"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"cwd":root,"provider":"claude"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unsupported.status(), 501);
    assert_eq!(seen.lock().unwrap().len(), 1);

    // Provider errors must not expose the upstream response or credentials.
    let failing = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(|| async {
            (
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "secret upstream detail",
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let failing_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let failing_task = tokio::spawn(async move { axum::serve(listener, failing).await.unwrap() });
    let settings = client.patch(format!("{base}/api/auth/settings")).bearer_auth(&token)
        .json(&serde_json::json!({"api_keys":{"OPENAI_BASE_URL":failing_base,"OPENAI_API_KEY":"user-key"},"selected_model":"fixture-model"})).send().await.unwrap();
    assert_eq!(settings.status(), 200);
    let failure = client
        .post(format!("{base}/api/git/generate-commit-message"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"cwd":root}))
        .send()
        .await
        .unwrap();
    assert_eq!(failure.status(), 502);
    assert_eq!(
        failure.json::<serde_json::Value>().await.unwrap(),
        serde_json::json!({"error":"Commit message generation failed"})
    );
    failing_task.abort();

    // A disconnected HTTP client should release its stalled model request.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stalled_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let stalled_task = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 4096];
        let mut request = Vec::new();
        while !request.windows(4).any(|v| v == b"\r\n\r\n") {
            let n = socket.read(&mut buffer).await.unwrap();
            assert_ne!(n, 0);
            request.extend_from_slice(&buffer[..n]);
        }
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        let _ = ready_tx.send(());
        while socket.read(&mut buffer).await.unwrap() != 0 {}
    });
    let settings = client.patch(format!("{base}/api/auth/settings")).bearer_auth(&token)
        .json(&serde_json::json!({"api_keys":{"OPENAI_BASE_URL":stalled_base,"OPENAI_API_KEY":"user-key"},"selected_model":"fixture-model"})).send().await.unwrap();
    assert_eq!(settings.status(), 200);
    let request = tokio::spawn({
        let client = client.clone();
        let url = format!("{base}/api/git/generate-commit-message");
        let token = token.clone();
        let root = root.clone();
        async move {
            client
                .post(url)
                .bearer_auth(token)
                .json(&serde_json::json!({"cwd":root}))
                .send()
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(5), ready_rx)
        .await
        .unwrap()
        .unwrap();
    assert!(
        !request.is_finished(),
        "gateway request finished before cancellation"
    );
    assert!(
        !stalled_task.is_finished(),
        "model connection closed before cancellation"
    );
    request.abort();
    tokio::time::timeout(Duration::from_secs(5), stalled_task)
        .await
        .expect("model connection remained open after client disconnect")
        .unwrap();
    let _ = stop.send(());
    let _ = task.await;
}

#[tokio::test(flavor = "multi_thread")]
async fn git_routes_run_local_operations_only_inside_the_callers_projects() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let root = dir.join("git-proj");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let created: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title": "G", "rootPath": root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(created["id"].is_string(), "{created}");
    let call = |path: &'static str, body: serde_json::Value| {
        let client = client.clone();
        let token = token.clone();
        let url = format!("{base}{path}");
        async move {
            let r = client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            (
                status,
                r.json::<serde_json::Value>().await.unwrap_or_default(),
            )
        }
    };
    let cwd = serde_json::json!({"cwd": root});

    let (s, b) = call("/api/git/init", cwd.clone()).await;
    assert_eq!(s, 200, "{b}");
    let (s, b) = call("/api/git/generate-commit-message", cwd.clone()).await;
    assert_eq!(s, 400, "empty repository must not contact a model: {b}");
    let (s, b) = call(
        "/api/git/generate-commit-message",
        serde_json::json!({"cwd": dir}),
    )
    .await;
    assert_eq!(s, 403, "generation must enforce project ownership: {b}");
    let (s, b) = call(
        "/api/git/identity",
        serde_json::json!({"cwd": root, "name": "  T  ", "email": "  t@example.com  "}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["name"], "T");
    assert_eq!(b["email"], "t@example.com");
    let (s, b) = call(
        "/api/git/identity",
        serde_json::json!({"cwd": root, "name": "Other", "email": "  "}),
    )
    .await;
    assert_eq!(s, 400, "{b}");
    assert_eq!(b["error"], "Both name and email are required");
    let (s, b) = call(
        "/api/git/identity",
        serde_json::json!({"cwd": root, "name": " ", "email": " "}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["name"], "T");
    assert_eq!(b["email"], "t@example.com");

    std::fs::write(root.join("a.txt"), "one\n").unwrap();
    let (s, b) = call(
        "/api/git/stage",
        serde_json::json!({"cwd": root, "paths": ["a.txt"]}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let (s, b) = call("/api/git/status", cwd.clone()).await;
    assert!(s == 200 && b.to_string().contains("a.txt"), "{b}");
    let (s, b) = call("/api/git/diff-stats", cwd.clone()).await;
    assert_eq!(s, 200, "{b}");
    let (s, b) = call(
        "/api/git/unstage",
        serde_json::json!({"cwd": root, "paths": ["a.txt"]}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let (s, b) = call(
        "/api/git/file-diffs",
        serde_json::json!({"cwd": root, "paths": ["a.txt"]}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let (s, b) = call(
        "/api/git/discard",
        serde_json::json!({"cwd": root, "paths": ["a.txt"]}),
    )
    .await;
    assert!(s == 200 || s == 500, "{s} {b}");

    // stacked action: local commit works, no-op reports no changes, push is refused
    std::fs::write(root.join("b.txt"), "two\n").unwrap();
    let (s, b) = call(
        "/api/git/run-stacked-action",
        serde_json::json!({"cwd": root, "action": "commit", "commitMessage": "feat: add b"}),
    )
    .await;
    assert!(
        s == 200
            && b["commit"]["status"] == "created"
            && b["commit"]["subject"] == "feat: add b"
            && b["push"]["status"] == "skipped_not_requested",
        "{s} {b}"
    );
    let log = std::process::Command::new("git")
        .args(["log", "-1", "--format=%s"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&log.stdout).trim(), "feat: add b");
    let (s, b) = call(
        "/api/git/run-stacked-action",
        serde_json::json!({"cwd": root, "action": "commit"}),
    )
    .await;
    assert!(
        s == 200 && b["commit"]["status"] == "skipped_no_changes",
        "{s} {b}"
    );
    // A staged version and a later worktree edit must remain distinct.
    std::fs::write(root.join("b.txt"), "staged\n").unwrap();
    let (s, b) = call(
        "/api/git/stage",
        serde_json::json!({"cwd": root, "paths": ["b.txt"]}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    std::fs::write(root.join("b.txt"), "unstaged\n").unwrap();
    let (s, b) = call(
        "/api/git/run-stacked-action",
        serde_json::json!({"cwd": root, "action": "commit", "commitMessage": "staged only"}),
    )
    .await;
    assert!(s == 200 && b["commit"]["status"] == "created", "{s} {b}");
    let committed = std::process::Command::new("git")
        .args(["show", "HEAD:b.txt"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(committed.status.success());
    assert_eq!(committed.stdout, b"staged\n");
    assert_eq!(std::fs::read(root.join("b.txt")).unwrap(), b"unstaged\n");

    let (s, _) = call(
        "/api/git/run-stacked-action",
        serde_json::json!({"cwd": root, "action": "nope"}),
    )
    .await;
    assert_eq!(s, 400);
    let (s, b) = call(
        "/api/git/run-stacked-action",
        serde_json::json!({"cwd": root, "action": "commit_push_pr"}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["commit"]["status"], "created", "{b}");
    assert_eq!(b["push"]["status"], "skipped_no_remote", "{b}");

    // network, worktree and a repository that is not the caller's project are all refused
    assert!(
        std::process::Command::new("git")
            .args(["remote", "add", "origin", "https://example.invalid/x.git"])
            .current_dir(&root)
            .status()
            .unwrap()
            .success()
    );
    for path in ["/api/git/remove-worktree"] {
        let (s, b) = call(
            path,
            serde_json::json!({"cwd": root, "path": root.join("wt")}),
        )
        .await;
        assert!(s >= 400, "{path} must not act: {s} {b}");
    }
    let (s, b) = call("/api/git/sync", cwd.clone()).await;
    assert!(
        s == 200 && b["pull"]["status"] == "skipped_no_upstream",
        "{b}"
    );
    std::fs::write(root.join("c.txt"), "three\n").unwrap();
    let head = || {
        let output = std::process::Command::new("git")
            .args(["rev-parse", "HEAD"])
            .current_dir(&root)
            .output()
            .unwrap();
        assert!(output.status.success());
        output.stdout
    };
    let previous_head = head();
    let push = tokio::spawn(call(
        "/api/git/run-stacked-action",
        serde_json::json!({"cwd": root, "action": "commit_push", "commitMessage": "feat: add c"}),
    ));
    let request = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let pending: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(request) = pending["requests"].as_array().unwrap().first() {
                break request.clone();
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("stacked push must request fetch consent before attempting a commit");
    assert_eq!(request["toolName"], "git.fetch", "{request}");
    let id = request["id"].as_str().unwrap();
    client
        .post(format!("{base}/api/consent/{id}/reject"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (s, b) = push.await.unwrap();
    assert_eq!(s, 403, "{b}");
    assert_eq!(head(), previous_head);
    let (s, _) = call("/api/git/status", serde_json::json!({"cwd": dir})).await;
    assert_eq!(s, 403, "a directory that is not a project root");
    let (s, _) = call(
        "/api/git/status",
        serde_json::json!({"cwd": root.join("sub")}),
    )
    .await;
    assert!(s == 403 || s == 400);

    let _ = stop.send(());
    let _ = task.await;
}

#[tokio::test]
async fn git_fetch_needs_the_owners_consent_for_each_destination() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let root = dir.join("net-proj");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let created: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title": "N", "rootPath": root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(created["id"].is_string(), "{created}");
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success(),
            "git {args:?}"
        );
    };
    git(&["init", "-q"]);
    git(&["remote", "add", "origin", "https://example.invalid/x.git"]);

    let fetch = || {
        let (client, token, url, root) = (
            client.clone(),
            token.clone(),
            format!("{base}/api/git/fetch"),
            root.clone(),
        );
        tokio::spawn(async move {
            let r = client
                .post(url)
                .bearer_auth(token)
                .json(&serde_json::json!({"cwd": root}))
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            (status, r.text().await.unwrap_or_default())
        })
    };
    let pending = || async {
        for _ in 0..100 {
            let listed: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                return Some(first.clone());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        None
    };
    let decide = |id: String, action: &'static str| {
        let (client, token, base) = (client.clone(), token.clone(), base.clone());
        async move {
            client
                .post(format!("{base}/api/consent/{id}/{action}"))
                .bearer_auth(token)
                .json(&serde_json::json!({}))
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };

    // Nothing runs until the owner decides, and a rejection leaves no grant behind.
    let rejected = fetch();
    let Some(request) = pending().await else {
        let early = tokio::time::timeout(Duration::from_secs(2), rejected).await;
        panic!("no consent prompt for the destination; fetch answered {early:?}");
    };
    assert_eq!(request["toolName"], "git.fetch", "{request}");
    assert!(
        request["summary"]
            .as_str()
            .unwrap()
            .contains("example.invalid:443"),
        "{request}"
    );
    assert_eq!(
        decide(request["id"].as_str().unwrap().into(), "reject").await,
        200
    );
    let (s, body) = rejected.await.unwrap();
    assert_eq!(s, 403, "{body}");
    assert!(body.contains("not approved"), "{body}");

    // An approval lets git run (the host does not resolve, so git itself fails), and the
    // same destination is not asked again while the grant is active.
    let approved = fetch();
    let request = pending().await.expect("a second prompt after a rejection");
    assert_eq!(
        decide(request["id"].as_str().unwrap().into(), "approve").await,
        200
    );
    let (s, body) = approved.await.unwrap();
    assert_eq!(
        s, 500,
        "git must have run and failed on the network: {body}"
    );
    assert!(
        !body.contains("not authorized") && !body.contains("not approved"),
        "{body}"
    );
    let again = fetch();
    let (s, body) = again.await.unwrap();
    assert_eq!(s, 500, "{body}");
    let listed: serde_json::Value = client
        .get(format!("{base}/api/consent/pending"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        listed["requests"].as_array().unwrap().is_empty(),
        "{listed}"
    );

    // A different destination needs its own approval; non-https and proxied remotes never get one.
    git(&[
        "remote",
        "set-url",
        "origin",
        "ssh://git@example.invalid/x.git",
    ]);
    let (s, body) = fetch().await.unwrap();
    assert_eq!(s, 403, "{body}");
    assert!(body.contains("https"), "{body}");
    git(&[
        "remote",
        "set-url",
        "origin",
        "https://example.invalid/x.git",
    ]);
    git(&["config", "http.proxy", "http://127.0.0.1:9"]);
    let (s, body) = fetch().await.unwrap();
    assert_eq!(s, 403, "{body}");
    assert!(body.contains("not allowed"), "{body}");
    git(&["config", "--unset", "http.proxy"]);
    git(&[
        "remote",
        "set-url",
        "origin",
        "https://other.example.invalid/x.git",
    ]);
    let other = fetch();
    let request = pending().await.expect("a prompt for the new destination");
    assert!(
        request["summary"]
            .as_str()
            .unwrap()
            .contains("other.example.invalid:443"),
        "{request}"
    );
    assert_eq!(
        decide(request["id"].as_str().unwrap().into(), "reject").await,
        200
    );
    assert_eq!(other.await.unwrap().0, 403);

    let _ = stop.send(());
    let _ = task.await;
}

#[tokio::test]
async fn git_forge_routes_are_authenticated_and_github_calls_need_consent() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    for path in [
        "/api/git/gh-status",
        "/api/git/gh-auth",
        "/api/git/forge-status",
        "/api/git/forge-auth",
        "/api/git/pr-checks",
        "/api/git/forge-pr-checks",
    ] {
        let anon = client
            .post(format!("{base}{path}"))
            .json(&serde_json::json!({"cwd": "/"}))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth");
    }
    let token = token(&client, &base).await;
    let root = dir.join("forge-proj");
    std::fs::create_dir_all(&root).unwrap();
    let root = root.canonicalize().unwrap();
    let created: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title": "F", "rootPath": root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(created["id"].is_string(), "{created}");
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success(),
            "git {args:?}"
        );
    };
    git(&["init", "-q"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/octo/repo.git",
    ]);
    let post = |path: &'static str, body: serde_json::Value| {
        let (client, token, url) = (
            client.clone(),
            token.clone(),
            format!("{base}/api/git/{path}"),
        );
        tokio::spawn(async move {
            let r = client
                .post(url)
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            let text = r.text().await.unwrap_or_default();
            (
                status,
                serde_json::from_str::<serde_json::Value>(&text).unwrap_or_default(),
                text,
            )
        })
    };

    // Only a project the caller owns is reachable.
    let (s, _, text) = post("forge-status", serde_json::json!({"cwd": dir}))
        .await
        .unwrap();
    assert_eq!(s, 403, "{text}");
    assert_eq!(
        post("pr-checks", serde_json::json!({"cwd": root}))
            .await
            .unwrap()
            .0,
        400,
        "a branch is required"
    );
    assert_eq!(
        post("gh-auth", serde_json::json!({"cwd": root}))
            .await
            .unwrap()
            .0,
        400,
        "a token is required"
    );

    // Providers other than github.com are reported, never contacted.
    git(&[
        "remote",
        "set-url",
        "origin",
        "https://gitlab.com/octo/repo.git",
    ]);
    let (s, body, text) = post("forge-status", serde_json::json!({"cwd": root}))
        .await
        .unwrap();
    assert_eq!(s, 200, "{text}");
    assert_eq!(body["provider"], "gitlab", "{text}");
    assert_eq!(body["authenticated"], false, "{text}");
    let (s, _, text) = post("forge-auth", serde_json::json!({"cwd": root, "token": "t"}))
        .await
        .unwrap();
    assert_eq!(s, 400, "{text}");
    git(&[
        "remote",
        "set-url",
        "origin",
        "https://github.com/octo/repo.git",
    ]);

    // Without a stored token nothing leaves the machine and no prompt is raised.
    let (s, body, text) = post("forge-status", serde_json::json!({"cwd": root}))
        .await
        .unwrap();
    assert_eq!(s, 200, "{text}");
    assert_eq!(body["provider"], "github", "{text}");
    assert_eq!(body["authenticated"], false, "{text}");
    let (s, _, text) = post(
        "pr-checks",
        serde_json::json!({"cwd": root, "branch": "main"}),
    )
    .await
    .unwrap();
    assert_eq!(s, 401, "{text}");

    // Authenticating contacts github.com, so the owner is asked first; a rejection stops it.
    let attempt = post(
        "gh-auth",
        serde_json::json!({"cwd": root, "token": "ghp_example"}),
    );
    let request = {
        let mut found = None;
        for _ in 0..100 {
            let listed: serde_json::Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
                found = Some(first.clone());
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        found
    };
    let Some(request) = request else {
        let early = tokio::time::timeout(Duration::from_secs(2), attempt).await;
        panic!("no consent prompt for github.com; gh-auth answered {early:?}");
    };
    assert_eq!(request["toolName"], "git.forge", "{request}");
    assert!(
        request["summary"]
            .as_str()
            .unwrap()
            .contains("github.com:443"),
        "{request}"
    );
    let decided = client
        .post(format!(
            "{base}/api/consent/{}/reject",
            request["id"].as_str().unwrap()
        ))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(decided.status().as_u16(), 200);
    let (s, _, text) = attempt.await.unwrap();
    assert_eq!(s, 403, "{text}");
    assert!(text.contains("not approved"), "{text}");
    assert!(
        !text.contains("ghp_example"),
        "the token must never be echoed: {text}"
    );

    let _ = stop.send(());
    let _ = task.await;
}

#[tokio::test]
async fn team_rooms_are_stored_per_user_and_authenticated() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    for (method, path) in [("GET", "/api/team-rooms"), ("POST", "/api/team-rooms")] {
        let anon = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{path} must require auth");
    }
    let token = token(&client, &base).await;
    let empty: serde_json::Value = client
        .get(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(empty["rooms"].as_array().unwrap().is_empty());
    let invalid = client
        .post(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"name": ""}))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    let missing = client
        .get(format!("{base}/api/team-rooms/no-such-room"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let bad_message = client
        .post(format!("{base}/api/team-rooms/no-such-room/messages"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": "hi", "clientKey": "k1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_message.status(), 400);
    // Keep room tests independent of the host's installed provider adapters.
    let agent_id = "lead";
    let profile = serde_json::json!({
        "id": agent_id, "name": "Lead", "persona": "Help the owner", "avatar": "Nova", "providerId": "jait",
        "requiresApproval": false, "paused": false, "repositoryIds": [], "skillIds": [],
        "allowedTools": [], "schedule": { "kind": "adaptive", "rules": "" },
        "notificationChannels": [], "notificationEvents": []
    });
    let inserted = jait_gateway::db::open_database(&dir.join("gateway.sqlite"))
        .unwrap()
        .execute(
            "INSERT INTO persona_agents (id,user_id,data,updated_at)
             SELECT ?1,id,?2,'now' FROM users WHERE username='mounter'",
            rusqlite::params![agent_id, profile.to_string()],
        )
        .unwrap();
    assert_eq!(inserted, 1);
    let rejected = client
        .post(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"agentId": agent_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(rejected.status(), 400);
    let created = client
        .post(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"name":"Work", "memberIds":[agent_id]}))
        .send()
        .await
        .unwrap();
    let status = created.status();
    let body: serde_json::Value = created.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    let room = body["room"]["id"].as_str().unwrap().to_owned();
    let listed: serde_json::Value = client
        .get(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["rooms"].as_array().unwrap().len(), 1);
    let detail: serde_json::Value = client
        .get(format!("{base}/api/team-rooms/{room}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["room"]["id"], room.as_str());
    let posted = client
        .post(format!("{base}/api/team-rooms/{room}/messages"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": "hello team", "clientKey": "k1"}))
        .send()
        .await
        .unwrap();
    assert_eq!(posted.status(), 201);
    let detail: serde_json::Value = client
        .get(format!("{base}/api/team-rooms/{room}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["content"] == "hello team")
    );
    let template = &detail["messages"][0];
    let first = template["id"].as_str().unwrap();
    {
        let db = jait_gateway::db::open_database(&dir.join("gateway.sqlite")).unwrap();
        assert_eq!(db.execute(
            "UPDATE team_room_deliveries SET status='running' WHERE room_id=?1 AND message_id=?2",
            rusqlite::params![room, first],
        ).unwrap(), 1);
        // Insertions deliberately disagree with the order of the IDs.
        for id in ["page-z", "page-a", "page-c"] {
            let mut message = template.clone();
            message["id"] = serde_json::json!(id);
            message["content"] = serde_json::json!(id);
            db.execute(
                "INSERT INTO team_room_messages (id,room_id,client_key,data) VALUES (?1,?2,?1,?3)",
                rusqlite::params![id, room, message.to_string()],
            )
            .unwrap();
            db.execute(
                "INSERT INTO team_room_deliveries (id,room_id,message_id,agent_id,session_id,status)
                 VALUES (?1,?2,?3,?4,?1,'completed')",
                rusqlite::params![format!("delivery-{id}"), room, id, agent_id],
            ).unwrap();
        }
    }
    for (query, expected, has_more, expected_deliveries) in [
        (
            "limit=2.9",
            vec!["page-a", "page-c"],
            true,
            vec![first, "page-a", "page-c"],
        ),
        (
            "limit=0x2&before=page-a",
            vec![first, "page-z"],
            false,
            vec![first, "page-z"],
        ),
        ("limit=2&before=absent", vec![], false, vec![first]),
    ] {
        let page: serde_json::Value = client
            .get(format!("{base}/api/team-rooms/{room}?{query}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(page["hasMore"], has_more, "{query}");
        let field = |key: &str, name: &str| {
            page[key]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row[name].as_str().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(field("messages", "id"), expected, "{query}");
        assert_eq!(
            field("deliveries", "messageId"),
            expected_deliveries,
            "{query}"
        );
    }
    // The room still has a running delivery and cannot be deleted.
    let refused = client
        .delete(format!("{base}/api/team-rooms/{room}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 400);
    let refused_body: serde_json::Value = refused.json().await.unwrap();
    assert!(
        refused_body["error"]
            .as_str()
            .unwrap_or_default()
            .contains("queued or running"),
        "{refused_body}"
    );
    let missing_delete = client
        .delete(format!("{base}/api/team-rooms/no-such-room"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing_delete.status(), 404);
    // A fresh room with no pending deliveries deletes cleanly.
    let created2 = client
        .post(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"name": "Second", "memberIds": [agent_id]}))
        .send()
        .await
        .unwrap();
    let status2 = created2.status();
    let body2: serde_json::Value = created2.json().await.unwrap();
    assert_eq!(status2, 200, "{body2}");
    let room2 = body2["room"]["id"].as_str().unwrap().to_owned();
    let anon_delete = client
        .delete(format!("{base}/api/team-rooms/{room2}"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon_delete.status(), 401);
    let deleted = client
        .delete(format!("{base}/api/team-rooms/{room2}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);
    assert_eq!(deleted.text().await.unwrap(), "");
    let gone = client
        .get(format!("{base}/api/team-rooms/{room2}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(gone.status(), 404);
    let relisted: serde_json::Value = client
        .get(format!("{base}/api/team-rooms"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(relisted["rooms"].as_array().unwrap().len(), 1);
    let redeleted = client
        .delete(format!("{base}/api/team-rooms/{room2}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(redeleted.status(), 404);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn voice_assistant_status_and_streaming_sessions_are_served() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let anonymous_status = client
        .get(format!("{base}/api/voice-assistant/status"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous_status.status(), 401);
    let token = token(&client, &base).await;
    let status = client
        .get(format!("{base}/api/voice-assistant/status"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(status.status(), 200);
    let status: serde_json::Value = status.json().await.unwrap();
    assert!(status["available"].is_boolean());
    assert!(status["model"].is_string() && status["voice"].is_string());
    let anon = client
        .get(format!("{base}/api/sessions/streaming"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let streaming: serde_json::Value = client
        .get(format!("{base}/api/sessions/streaming"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(streaming["sessionIds"], serde_json::json!([]));
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn session_runtime_reports_idle_for_owned_sessions_only() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let anon = client
        .get(format!("{base}/api/sessions/{id}/runtime"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let runtime: serde_json::Value = client
        .get(format!("{base}/api/sessions/{id}/runtime"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(runtime["running"], false);
    assert!(runtime["startedAt"].is_null());
    let missing = client
        .get(format!("{base}/api/sessions/nosuchsession/runtime"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn project_undo_backup_and_apply_diff_restore_pre_write_state() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let root = dir.join("proj-undo");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "orig").unwrap();
    let anon = client
        .post(format!("{base}/api/project/undo"))
        .json(&serde_json::json!({"path": "a.txt"}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401, "undo needs login");
    let token = token(&client, &base).await;
    let created: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"title": "Undo", "rootPath": root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["id"].as_str().expect("project id").to_owned();
    let post = |route: &str, mut body: serde_json::Value| {
        body["projectId"] = serde_json::json!(id);
        client
            .post(format!("{base}{route}"))
            .bearer_auth(&token)
            .json(&body)
    };

    let none = post("/api/project/undo", serde_json::json!({"path": "a.txt"}))
        .send()
        .await
        .unwrap();
    assert_eq!(none.status(), 404, "no backup before any write");

    for content in ["first", "second"] {
        post(
            "/api/project/write",
            serde_json::json!({"path": "a.txt", "content": content}),
        )
        .send()
        .await
        .unwrap();
    }
    post(
        "/api/project/write",
        serde_json::json!({"path": "new.txt", "content": "n"}),
    )
    .send()
    .await
    .unwrap();
    let backup: serde_json::Value = client
        .get(format!(
            "{base}/api/project/backup?projectId={id}&path=a.txt"
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        backup["originalContent"], "orig",
        "only the first version is kept"
    );
    assert_eq!(backup["currentContent"], "second");

    let undone: serde_json::Value = post(
        "/api/project/undo-all",
        serde_json::json!({"paths": ["a.txt", "new.txt", "../escape.txt"]}),
    )
    .send()
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(undone["results"][0]["restored"], true);
    assert_eq!(undone["results"][1]["restored"], true);
    assert_eq!(undone["results"][2]["restored"], false);
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "orig");
    assert!(
        !root.join("new.txt").exists(),
        "new file is removed on undo"
    );

    let escape = post(
        "/api/project/apply-diff",
        serde_json::json!({"path": "../escape.txt", "content": "x"}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(escape.status(), 400);
    assert!(!dir.join("escape.txt").exists());

    let applied = post(
        "/api/project/apply-diff",
        serde_json::json!({"path": "a.txt", "content": "merged"}),
    )
    .send()
    .await
    .unwrap();
    assert_eq!(applied.status(), 200);
    assert_eq!(
        std::fs::read_to_string(root.join("a.txt")).unwrap(),
        "merged"
    );
    let after = post("/api/project/undo", serde_json::json!({"path": "a.txt"}))
        .send()
        .await
        .unwrap();
    assert_eq!(after.status(), 404, "apply-diff clears the backup");

    let _ = stop.send(());
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn session_loop_is_read_and_controlled_only_by_its_owner() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let anon = client
        .get(format!("{base}/api/sessions/{id}/loop"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let body: serde_json::Value = client
        .get(format!("{base}/api/sessions/{id}/loop"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(body["loop"].is_null());
    let missing = client
        .get(format!("{base}/api/sessions/nosuchsession/loop"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    let control = |session: &str, body: serde_json::Value| {
        client
            .post(format!("{base}/api/sessions/{session}/loop"))
            .bearer_auth(&token)
            .json(&body)
            .send()
    };
    let anon = client
        .post(format!("{base}/api/sessions/{id}/loop"))
        .json(&serde_json::json!({"action": "pause"}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let missing = control("nosuchsession", serde_json::json!({"action": "invalid"}))
        .await
        .unwrap();
    assert_eq!(
        missing.status(),
        404,
        "ownership is answered before validation"
    );
    let invalid = control(id, serde_json::json!({"action": "invalid"}))
        .await
        .unwrap();
    assert_eq!(invalid.status(), 400);
    let no_goal = control(id, serde_json::json!({"action": "pause"}))
        .await
        .unwrap();
    assert_eq!(no_goal.status(), 409, "no loop goal to pause");

    {
        let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
        jait_gateway::services::chat_loops::ChatLoopService::new(&db, Default::default())
            .goal(
                id,
                Some(&serde_json::json!("ship it")),
                Some(&serde_json::json!(["tests pass"])),
                None,
            )
            .unwrap();
    }
    let mut ws = WsClient::connect(&base, &token).await;
    // The connection and subscription each emit session.created. Consume the
    // initial event first so the next one proves the subscription is bound.
    let connected = ws
        .until("session.created", Duration::from_secs(5))
        .await
        .expect("WebSocket connection acknowledged");
    assert_eq!(connected["payload"]["authenticated"], true);
    ws.send(serde_json::json!({"type":"subscribe", "sessionId":id}))
        .await;
    let subscribed = ws
        .until("session.created", Duration::from_secs(5))
        .await
        .expect("session subscription acknowledged");
    assert_eq!(subscribed["payload"]["subscribed"], true);
    assert_eq!(subscribed["sessionId"], id);
    let paused: serde_json::Value = control(id, serde_json::json!({"action": "pause"}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(paused["loop"]["status"], "paused");
    let updated = ws
        .until("chat.updated", Duration::from_secs(5))
        .await
        .expect("pause broadcasts chat.updated to the owner");
    assert_eq!(updated["payload"]["session"]["id"], id);
    let resumed: serde_json::Value = control(id, serde_json::json!({"action": "resume"}))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(resumed["loop"]["status"], "running");
    assert_eq!(resumed["loop"]["stalledChecks"], 0.0);
    let persisted: serde_json::Value = client
        .get(format!("{base}/api/sessions/{id}/loop"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(persisted["loop"]["status"], "running");
    assert_eq!(persisted["loop"]["goal"], "ship it");
    let stopped: serde_json::Value = control(id, serde_json::json!({"action": "stop"}))
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["loop"]["status"], "stopped");
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn session_fork_creates_a_new_owned_branch() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    let anon = client
        .post(format!("{base}/api/sessions/{id}/fork"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let forked = client
        .post(format!("{base}/api/sessions/{id}/fork"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(forked.status(), 201);
    let branch: serde_json::Value = forked.json().await.unwrap();
    assert_ne!(branch["id"].as_str().unwrap(), id);
    let fetched = client
        .get(format!(
            "{base}/api/sessions/{}",
            branch["id"].as_str().unwrap()
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(fetched.status(), 200);
    let missing = client
        .post(format!("{base}/api/sessions/nosuchsession/fork"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn thread_stop_and_interrupt_respect_ownership_and_session_state() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let created: serde_json::Value = client
        .post(format!("{base}/api/threads"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"providerId": "jait"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap();
    for action in ["stop", "interrupt"] {
        let anon = client
            .post(format!("{base}/api/threads/{id}/{action}"))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401);
        let missing = client
            .post(format!("{base}/api/threads/nope/{action}"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 404);
    }
    // no provider session: interrupt is a conflict, stop records the interruption
    let interrupt = client
        .post(format!("{base}/api/threads/{id}/interrupt"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(interrupt.status(), 409);
    let stopped = client
        .post(format!("{base}/api/threads/{id}/stop"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(stopped.status(), 200);
    let fetched: serde_json::Value = client
        .get(format!("{base}/api/threads/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(fetched["status"], "interrupted");
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn thread_start_send_and_resume_run_real_turns_on_the_thread_session() {
    let (model_base, seen) = fake_openai().await;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let saved = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "api_keys": {"OPENAI_BASE_URL": model_base, "OPENAI_API_KEY": "user-key"},
            "selected_model": "test-model"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(saved.status(), 200);
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let session_id = session["id"].as_str().unwrap().to_owned();
    let create = |body: serde_json::Value| {
        let (client, base, token) = (client.clone(), base.clone(), token.clone());
        async move {
            let created: serde_json::Value = client
                .post(format!("{base}/api/threads"))
                .bearer_auth(&token)
                .json(&body)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            created["id"].as_str().unwrap().to_owned()
        }
    };
    let thread = create(serde_json::json!({"providerId": "jait", "sessionId": session_id})).await;
    let orphan = create(serde_json::json!({"providerId": "jait"})).await;
    let post = |path: String, body: serde_json::Value, auth: bool| {
        let (client, token) = (client.clone(), token.clone());
        async move {
            let request = client.post(path).json(&body);
            let request = if auth {
                request.bearer_auth(token)
            } else {
                request
            };
            request.send().await.unwrap()
        }
    };
    let status_of = |id: String| {
        let (client, base, token) = (client.clone(), base.clone(), token.clone());
        async move {
            let thread: serde_json::Value = client
                .get(format!("{base}/api/threads/{id}"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            thread["status"].as_str().unwrap_or_default().to_owned()
        }
    };
    let wait_for = |id: String, want: &'static str| async move {
        for _ in 0..100 {
            if status_of(id.clone()).await == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("thread never reached {want}");
    };

    for action in ["start", "send", "resume"] {
        let url = format!("{base}/api/threads/{thread}/{action}");
        assert_eq!(
            post(url, serde_json::json!({"message": "hi"}), false)
                .await
                .status(),
            401
        );
        let url = format!("{base}/api/threads/nope/{action}");
        assert_eq!(
            post(url, serde_json::json!({"message": "hi"}), true)
                .await
                .status(),
            404
        );
    }
    let url = format!("{base}/api/threads/{thread}/start");
    assert_eq!(
        post(url, serde_json::json!({"message": "  "}), true)
            .await
            .status(),
        400
    );
    let url = format!("{base}/api/threads/{orphan}/start");
    assert_eq!(
        post(url, serde_json::json!({"message": "hi"}), true)
            .await
            .status(),
        409
    );
    // nothing stopped or failed yet, so there is nothing to resume
    let url = format!("{base}/api/threads/{thread}/resume");
    assert_eq!(post(url, serde_json::json!({}), true).await.status(), 409);

    let url = format!("{base}/api/threads/{thread}/start");
    let started = post(url, serde_json::json!({"message": "hi"}), true).await;
    assert_eq!(started.status(), 200);
    wait_for(thread.clone(), "completed").await;
    let url = format!("{base}/api/threads/{thread}/send");
    assert_eq!(
        post(url, serde_json::json!({"message": "again"}), true)
            .await
            .status(),
        200
    );
    wait_for(thread.clone(), "completed").await;
    let activities: serde_json::Value = client
        .get(format!("{base}/api/threads/{thread}/activities"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let texts = activities["activities"].as_array().unwrap();
    assert!(
        texts.iter().any(|a| a["payload"]["content"] == "hi"),
        "{activities}"
    );
    assert!(
        texts.iter().any(|a| a["payload"]["content"] == "again"),
        "{activities}"
    );

    // a stopped thread resumes with the saved history
    let stopped = post(
        format!("{base}/api/threads/{thread}/stop"),
        serde_json::json!({}),
        true,
    )
    .await;
    assert_eq!(stopped.status(), 200);
    assert_eq!(status_of(thread.clone()).await, "interrupted");
    let url = format!("{base}/api/threads/{thread}/resume");
    assert_eq!(post(url, serde_json::json!({}), true).await.status(), 200);
    wait_for(thread.clone(), "completed").await;
    let calls = seen.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert!(
        calls[2]
            .1
            .to_string()
            .contains("Continue the interrupted task")
    );

    // steering needs a running turn: auth, ownership, validation and the idle conflict
    let url = format!("{base}/api/threads/{thread}/steer");
    let steer = |url: String, body: serde_json::Value, auth: bool| post(url, body, auth);
    assert_eq!(
        steer(url.clone(), serde_json::json!({"message": "x"}), false)
            .await
            .status(),
        401
    );
    let missing = format!("{base}/api/threads/nope/steer");
    assert_eq!(
        steer(missing, serde_json::json!({"message": "x"}), true)
            .await
            .status(),
        404
    );
    assert_eq!(
        steer(url.clone(), serde_json::json!({"message": " "}), true)
            .await
            .status(),
        400
    );
    assert_eq!(
        steer(url, serde_json::json!({"message": "change course"}), true)
            .await
            .status(),
        409
    );

    // approval: auth, ownership, validation, then the built-in provider has no approval channel
    let approve_url = format!("{base}/api/threads/{thread}/approve");
    let decision = serde_json::json!({"requestId": "r1", "approved": true});
    assert_eq!(
        post(approve_url.clone(), decision.clone(), false)
            .await
            .status(),
        401
    );
    assert_eq!(
        post(
            format!("{base}/api/threads/nope/approve"),
            decision.clone(),
            true
        )
        .await
        .status(),
        404
    );
    assert_eq!(
        post(
            approve_url.clone(),
            serde_json::json!({"requestId": "r1"}),
            true
        )
        .await
        .status(),
        400
    );
    assert_eq!(post(approve_url, decision, true).await.status(), 409);
    assert_eq!(seen.lock().unwrap().len(), 3);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn session_plan_and_prewarm_respect_auth_and_ownership() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap();
    assert_eq!(
        client
            .get(format!("{base}/api/sessions/{id}/plan"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let plan = client
        .get(format!("{base}/api/sessions/{id}/plan"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(plan.status(), 404);
    let body: serde_json::Value = plan.json().await.unwrap();
    assert_eq!(body["details"], "No pending plan for this session");
    let reject = client
        .post(format!("{base}/api/sessions/{id}/plan/reject"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(reject.status(), 404);
    let execute = client
        .post(format!("{base}/api/sessions/{id}/plan/execute"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(execute.status(), 404);
    let body: serde_json::Value = execute.json().await.unwrap();
    assert_eq!(body["details"], "No pending plan for this session");
    let missing = client
        .get(format!("{base}/api/sessions/nope/plan"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    let prewarm = |body: serde_json::Value| {
        let request = client
            .post(format!("{base}/api/chat/prewarm"))
            .bearer_auth(&token)
            .json(&body);
        async move { request.send().await.unwrap() }
    };
    assert_eq!(prewarm(serde_json::json!({})).await.status(), 400);
    let skipped = prewarm(serde_json::json!({"sessionId": id, "provider": "jait"})).await;
    assert_eq!(skipped.status(), 200);
    let skipped: serde_json::Value = skipped.json().await.unwrap();
    assert_eq!(skipped["reason"], "not-a-cli-provider");
    assert_eq!(
        prewarm(serde_json::json!({"sessionId": "nope", "provider": "codex"}))
            .await
            .status(),
        404
    );
    let warm: serde_json::Value =
        prewarm(serde_json::json!({"sessionId": id, "provider": "codex"}))
            .await
            .json()
            .await
            .unwrap();
    assert_eq!(warm["status"], "skipped");
    let anon = client
        .post(format!("{base}/api/chat/prewarm"))
        .json(&serde_json::json!({"sessionId": id}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn consent_routes_are_owner_scoped_and_toggle_session_approve_all() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for path in [
        "/api/consent/policy",
        "/api/consent/pending",
        "/api/consent/count",
        "/api/consent/nope",
        "/api/consent/pending/nope",
    ] {
        let anon = client.get(format!("{base}{path}")).send().await.unwrap();
        assert_eq!(anon.status(), 401, "{path}");
    }
    let token = token(&client, &base).await;
    let get = |path: String| {
        let request = client.get(format!("{base}{path}")).bearer_auth(&token);
        async move { request.send().await.unwrap() }
    };
    let policy: serde_json::Value = get("/api/consent/policy".into())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(policy["unknownToolsRequireConsent"], true, "{policy}");
    let pending: serde_json::Value = get("/api/consent/pending".into())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(pending["requests"], serde_json::json!([]), "{pending}");
    let count: serde_json::Value = get("/api/consent/count".into()).await.json().await.unwrap();
    assert_eq!(count["count"], 0, "{count}");
    assert_eq!(get("/api/consent/nope".into()).await.status(), 404);
    // a session the caller does not own is invisible, not an empty list
    assert_eq!(get("/api/consent/pending/nope".into()).await.status(), 404);
    assert_eq!(
        get("/api/consent/pending/nope/approve-all".into())
            .await
            .status(),
        404
    );
    for action in ["approve", "reject", "approve-all"] {
        let unknown = client
            .post(format!("{base}/api/consent/nope/{action}"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(unknown.status(), 404, "{action}");
    }
    let foreign = client
        .post(format!("{base}/api/consent/pending/nope/approve-all"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
    let trust: serde_json::Value = get("/api/trust".into()).await.json().await.unwrap();
    assert!(trust["message"].is_string(), "{trust}");

    let session: serde_json::Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = session["id"].as_str().unwrap().to_owned();
    let own: serde_json::Value = get(format!("/api/consent/pending/{id}"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(own["requests"], serde_json::json!([]), "{own}");
    let url = format!("{base}/api/consent/pending/{id}/approve-all");
    let state = |value: serde_json::Value| async move { value["approveAllEnabled"].clone() };
    let off: serde_json::Value = get(format!("/api/consent/pending/{id}/approve-all"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(state(off).await, false);
    let on: serde_json::Value = client
        .post(&url)
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(on["approveAllEnabled"], true, "{on}");
    assert_eq!(on["approvedCount"], 0, "{on}");
    let enabled: serde_json::Value = get(format!("/api/consent/pending/{id}/approve-all"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(state(enabled).await, true);
    let cleared: serde_json::Value = client
        .delete(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cleared["approveAllEnabled"], false, "{cleared}");
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn session_lifecycle_routes_archive_move_view_and_keep_state() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for (method, path) in [
        ("GET", "/api/sessions/last-active"),
        ("GET", "/api/tools/sessions.list"),
        ("GET", "/api/tools/sessions.status"),
        ("GET", "/api/sessions/x/state"),
        ("POST", "/api/sessions/x/archive"),
        ("POST", "/api/sessions/x/viewed"),
        ("POST", "/api/sessions/x/move"),
        ("POST", "/api/sessions/x/generate-title"),
    ] {
        let anon = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{method} {path}");
    }
    let token = token(&client, &base).await;
    let send = |method: &str, path: String, body: serde_json::Value| {
        let request = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .bearer_auth(&token)
            .json(&body);
        async move { request.send().await.unwrap() }
    };
    let none: serde_json::Value = send(
        "GET",
        "/api/sessions/last-active".into(),
        serde_json::json!(null),
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(none["session"].is_null(), "{none}");
    let made = send(
        "POST",
        "/api/sessions".into(),
        serde_json::json!({"name": "lifecycle", "projectPath": dir.to_string_lossy()}),
    )
    .await;
    assert_eq!(made.status(), 201);
    let session: serde_json::Value = made.json().await.unwrap();
    let id = session["id"].as_str().unwrap().to_owned();
    let project = session["projectId"]
        .as_str()
        .expect("project created")
        .to_owned();

    let last: serde_json::Value = send(
        "GET",
        "/api/sessions/last-active".into(),
        serde_json::json!(null),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(last["session"]["id"], id, "{last}");
    let listed: serde_json::Value = send(
        "GET",
        "/api/tools/sessions.list".into(),
        serde_json::json!(null),
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(listed["sessions"].to_string().contains(&id), "{listed}");
    let status_url = |sid: &str| format!("/api/tools/sessions.status?sessionId={sid}");
    let status = send("GET", status_url(&id), serde_json::json!(null)).await;
    assert_eq!(status.status(), 200);
    assert_eq!(
        send("GET", status_url("nope"), serde_json::json!(null))
            .await
            .status(),
        404
    );
    assert_eq!(
        send(
            "GET",
            "/api/tools/sessions.status".into(),
            serde_json::json!(null)
        )
        .await
        .status(),
        400
    );

    let viewed: serde_json::Value = send(
        "POST",
        format!("/api/sessions/{id}/viewed"),
        serde_json::json!({}),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(viewed["ok"], true, "{viewed}");
    let bad_stamp = send(
        "POST",
        format!("/api/sessions/{id}/viewed"),
        serde_json::json!({"lastActiveAt": "not a date"}),
    )
    .await;
    assert_eq!(bad_stamp.status(), 400);

    let patched = send(
        "PATCH",
        format!("/api/sessions/{id}/state"),
        serde_json::json!({"draft": "hello", "tab": 2}),
    )
    .await;
    assert_eq!(patched.status(), 200);
    let state: serde_json::Value = send(
        "GET",
        format!("/api/sessions/{id}/state"),
        serde_json::json!(null),
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(state.to_string().contains("hello"), "{state}");
    let only_tab: serde_json::Value = send(
        "GET",
        format!("/api/sessions/{id}/state?keys=tab"),
        serde_json::json!(null),
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(!only_tab.to_string().contains("hello"), "{only_tab}");
    assert_eq!(
        send(
            "PATCH",
            format!("/api/sessions/{id}/state"),
            serde_json::json!([1])
        )
        .await
        .status(),
        400
    );
    assert_eq!(
        send(
            "GET",
            "/api/sessions/nope/state".into(),
            serde_json::json!(null)
        )
        .await
        .status(),
        404
    );

    // moving to the project it is already in is a no-op; a malformed or foreign target is refused
    let same: serde_json::Value = send(
        "POST",
        format!("/api/sessions/{id}/move"),
        serde_json::json!({"projectId": project}),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(same["moved"], false, "{same}");
    let to_chat: serde_json::Value = send(
        "POST",
        format!("/api/sessions/{id}/move"),
        serde_json::json!({"projectId": null}),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(to_chat["moved"], true, "{to_chat}");
    assert!(to_chat["toProjectId"].is_null(), "{to_chat}");
    assert_eq!(
        send(
            "POST",
            format!("/api/sessions/{id}/move"),
            serde_json::json!({"projectId": 7})
        )
        .await
        .status(),
        400
    );
    assert_eq!(
        send(
            "POST",
            format!("/api/sessions/{id}/move"),
            serde_json::json!({"projectId": "nope"})
        )
        .await
        .status(),
        404
    );
    assert_eq!(
        send(
            "POST",
            "/api/sessions/nope/move".into(),
            serde_json::json!({"projectId": null})
        )
        .await
        .status(),
        404
    );

    // no title transport is configured, so a missing session is the only deterministic answer here
    assert_eq!(
        send(
            "POST",
            "/api/sessions/nope/generate-title".into(),
            serde_json::json!({"prompt": "hi"})
        )
        .await
        .status(),
        404
    );

    let archived: serde_json::Value = send(
        "POST",
        format!("/api/sessions/{id}/archive"),
        serde_json::json!({}),
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(archived["status"], "archived", "{archived}");
    assert_eq!(
        send(
            "POST",
            "/api/sessions/nope/archive".into(),
            serde_json::json!({})
        )
        .await
        .status(),
        404
    );
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn terminal_routes_are_owner_scoped_and_validate_input() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for (method, path) in [
        ("GET", "/api/terminals/shells"),
        ("GET", "/api/terminals/term-x"),
        ("DELETE", "/api/terminals/term-x"),
        ("POST", "/api/terminals/term-x/write"),
        ("POST", "/api/terminals/term-x/resize"),
        ("POST", "/api/terminals/term-x/execute"),
    ] {
        let anon = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{method} {path}");
    }
    let token = token(&client, &base).await;
    let send = |method: &str, path: String, body: serde_json::Value| {
        let request = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .bearer_auth(&token)
            .json(&body);
        async move { request.send().await.unwrap() }
    };
    let shells: serde_json::Value = send(
        "GET",
        "/api/terminals/shells".into(),
        serde_json::json!(null),
    )
    .await
    .json()
    .await
    .unwrap();
    assert!(shells["shells"].is_array(), "{shells}");
    for (method, path) in [
        ("GET", "/api/terminals/term-x"),
        ("DELETE", "/api/terminals/term-x"),
        ("POST", "/api/terminals/term-x/write"),
        ("POST", "/api/terminals/term-x/resize"),
    ] {
        let missing = send(method, path.into(), serde_json::json!({"data": "x"})).await;
        assert_eq!(missing.status(), 404, "{method} {path}");
    }
    let blank = send(
        "POST",
        "/api/terminals/term-x/execute".into(),
        serde_json::json!({"command": "   "}),
    )
    .await;
    assert_eq!(blank.status(), 400);
    let unknown = send(
        "POST",
        "/api/terminals/term-x/execute".into(),
        serde_json::json!({"command": "echo hi"}),
    )
    .await;
    assert_eq!(unknown.status(), 404);

    let made = send("POST", "/api/terminals".into(), serde_json::json!({})).await;
    if made.status() == 201 {
        let term: serde_json::Value = made.json().await.unwrap();
        let id = term["id"].as_str().unwrap().to_owned();
        assert_eq!(
            send(
                "GET",
                format!("/api/terminals/{id}"),
                serde_json::json!(null)
            )
            .await
            .status(),
            200
        );
        let write = send(
            "POST",
            format!("/api/terminals/{id}/write"),
            serde_json::json!({"data": "\n"}),
        )
        .await;
        assert_eq!(write.status(), 200);
        let resized: serde_json::Value = send(
            "POST",
            format!("/api/terminals/{id}/resize"),
            serde_json::json!({"cols": 100, "rows": 30}),
        )
        .await
        .json()
        .await
        .unwrap();
        assert_eq!(resized["ok"], true, "{resized}");
        // a second account must not see, drive or stop the first account's terminal
        let invite: serde_json::Value = client
            .post(format!("{base}/api/auth/invitations"))
            .bearer_auth(&token)
            .json(&serde_json::json!({}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let other: serde_json::Value = client
            .post(format!("{base}/api/auth/register"))
            .json(&serde_json::json!({"username": "intruder", "password": "correct-horse-2", "invitation": invite["invitation"]}))
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let other = other["access_token"]
            .as_str()
            .unwrap_or_else(|| panic!("no second token: {other}"))
            .to_owned();
        for (method, path) in [
            ("GET", format!("/api/terminals/{id}")),
            ("POST", format!("/api/terminals/{id}/write")),
            ("DELETE", format!("/api/terminals/{id}")),
        ] {
            let denied = client
                .request(method.parse().unwrap(), format!("{base}{path}"))
                .bearer_auth(&other)
                .json(&serde_json::json!({"data": "x"}))
                .send()
                .await
                .unwrap();
            assert_eq!(denied.status(), 404, "{method} {path}");
        }
        let stopped = send(
            "DELETE",
            format!("/api/terminals/{id}"),
            serde_json::json!(null),
        )
        .await;
        assert_eq!(stopped.status(), 200);
        assert_eq!(
            send(
                "GET",
                format!("/api/terminals/{id}"),
                serde_json::json!(null)
            )
            .await
            .status(),
            404
        );
    }
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

async fn call(
    client: &reqwest::Client,
    base: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: serde_json::Value,
) -> (u16, serde_json::Value) {
    let mut request = client.request(method.parse().unwrap(), format!("{base}{path}"));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    if !body.is_null() {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or_default())
}

#[tokio::test]
async fn repo_todo_proposal_and_plan_routes_validate_and_isolate_owners() {
    use serde_json::json;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for (method, path) in [
        ("GET", "/api/repos/x/todos"),
        ("POST", "/api/repos/x/todos"),
        ("PATCH", "/api/jait-todos/x"),
        ("DELETE", "/api/jait-todos/x"),
        ("PATCH", "/api/repo-proposals/x"),
        ("GET", "/api/plans/x"),
        ("PATCH", "/api/plans/x"),
        ("DELETE", "/api/plans/x"),
        ("POST", "/api/plans/x/generate"),
        ("POST", "/api/plans/x/start"),
        ("POST", "/api/plans/x/tasks/t/start"),
        ("PATCH", "/api/repos/x"),
        ("DELETE", "/api/repos/x"),
    ] {
        let (status, _) = call(&client, &base, None, method, path, json!(null)).await;
        assert_eq!(status, 401, "{method} {path}");
    }
    let owner = token(&client, &base).await;
    let intruder = second_token(&client, &base, &owner).await;
    let owner = Some(owner.as_str());
    let intruder = Some(intruder.as_str());
    let local = dir.join("repo-under-test");
    std::fs::create_dir_all(&local).unwrap();
    let (status, repo) = call(
        &client,
        &base,
        owner,
        "POST",
        "/api/repos",
        json!({"name":"under-test","localPath":local.to_string_lossy()}),
    )
    .await;
    assert_eq!(status, 200, "{repo}");
    let repo_id = repo["repo"]["id"].as_str().unwrap().to_owned();

    // Todos.
    let todos = format!("/api/repos/{repo_id}/todos");
    let (status, _) = call(
        &client,
        &base,
        owner,
        "POST",
        &todos,
        json!({"message":"  "}),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &client,
        &base,
        intruder,
        "POST",
        &todos,
        json!({"message":"x"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(&client, &base, intruder, "GET", &todos, json!(null)).await;
    assert_eq!(status, 404);
    let (status, created) = call(
        &client,
        &base,
        owner,
        "POST",
        &todos,
        json!({"message":"ship it","priority":"high","tags":[" A ","a","B"],"dueDate":"2030-01-02"}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let todo = &created["todo"];
    assert_eq!(todo["priority"], "high");
    let todo_id = todo["id"].as_str().unwrap().to_owned();
    let (_, listed) = call(&client, &base, owner, "GET", &todos, json!(null)).await;
    assert_eq!(listed["todos"].as_array().unwrap().len(), 1);
    let item = format!("/api/jait-todos/{todo_id}");
    for body in [
        json!({"message":""}),
        json!({"status":"bogus"}),
        json!({"priority":"urgent"}),
    ] {
        let (status, _) = call(&client, &base, owner, "PATCH", &item, body).await;
        assert_eq!(status, 400);
    }
    let (status, _) = call(
        &client,
        &base,
        intruder,
        "PATCH",
        &item,
        json!({"status":"done"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(&client, &base, intruder, "DELETE", &item, json!(null)).await;
    assert_eq!(status, 404);
    let (status, patched) = call(
        &client,
        &base,
        owner,
        "PATCH",
        &item,
        json!({"status":"done"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(patched["todo"]["status"], "done");
    let (status, _) = call(&client, &base, owner, "DELETE", &item, json!(null)).await;
    assert_eq!(status, 200);
    let (status, _) = call(&client, &base, owner, "DELETE", &item, json!(null)).await;
    assert_eq!(status, 404);

    // Legacy proposal aliases.
    let proposals = format!("/api/repos/{repo_id}/proposals");
    let (status, created) = call(
        &client,
        &base,
        owner,
        "POST",
        &proposals,
        json!({"message":"idea"}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let proposal_id = created["proposal"]["id"].as_str().unwrap().to_owned();
    let alias = format!("/api/repo-proposals/{proposal_id}");
    let (status, _) = call(
        &client,
        &base,
        intruder,
        "PATCH",
        &alias,
        json!({"status":"done"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, patched) = call(
        &client,
        &base,
        owner,
        "PATCH",
        &alias,
        json!({"status":"in_progress"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(patched["proposal"]["status"], "in_progress");
    let (status, _) = call(&client, &base, owner, "DELETE", &alias, json!(null)).await;
    assert_eq!(status, 200);

    // Plans.
    let plans = format!("/api/repos/{repo_id}/plans");
    let (status, _) = call(
        &client,
        &base,
        intruder,
        "POST",
        &plans,
        json!({"title":"x"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, created) = call(
        &client,
        &base,
        owner,
        "POST",
        &plans,
        json!({"title":"Launch"}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let plan_id = created["plan"]["id"].as_str().unwrap().to_owned();
    let plan = format!("/api/plans/{plan_id}");
    let (status, got) = call(&client, &base, owner, "GET", &plan, json!(null)).await;
    assert_eq!(status, 200);
    assert_eq!(got["plan"]["title"], "Launch");
    for (method, path) in [
        ("GET", plan.clone()),
        ("PATCH", plan.clone()),
        ("DELETE", plan.clone()),
        ("POST", format!("{plan}/generate")),
        ("POST", format!("{plan}/start")),
        ("POST", format!("{plan}/tasks/t/start")),
    ] {
        let (status, _) = call(&client, &base, intruder, method, &path, json!({})).await;
        assert_eq!(status, 404, "{method} {path}");
    }
    let (status, patched) = call(
        &client,
        &base,
        owner,
        "PATCH",
        &plan,
        json!({"title":"Launch 2","status":"bogus"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(patched["plan"]["title"], "Launch 2");
    assert_ne!(patched["plan"]["status"], "bogus");
    let (status, _) = call(
        &client,
        &base,
        owner,
        "POST",
        &format!("{plan}/start"),
        json!({}),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &client,
        &base,
        owner,
        "POST",
        &format!("{plan}/tasks/nope/start"),
        json!({}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(&client, &base, owner, "DELETE", &plan, json!(null)).await;
    assert_eq!(status, 200);
    let (status, _) = call(&client, &base, owner, "GET", &plan, json!(null)).await;
    assert_eq!(status, 404);

    // Repo item routes.
    let repo_path = format!("/api/repos/{repo_id}");
    let (status, _) = call(
        &client,
        &base,
        intruder,
        "PATCH",
        &repo_path,
        json!({"name":"mine"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(&client, &base, intruder, "DELETE", &repo_path, json!(null)).await;
    assert_eq!(status, 404);
    let (status, renamed) = call(
        &client,
        &base,
        owner,
        "PATCH",
        &repo_path,
        json!({"name":"renamed"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(renamed["repo"]["name"], "renamed");
    let (status, _) = call(&client, &base, owner, "DELETE", &repo_path, json!(null)).await;
    assert_eq!(status, 200);
    let (status, _) = call(&client, &base, owner, "DELETE", &repo_path, json!(null)).await;
    assert_eq!(status, 404);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn session_context_flow_and_sub_agent_routes_read_persisted_rows() {
    use serde_json::json;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for path in [
        "/api/sessions/s/messages/0/context-flow",
        "/api/sessions/s/sub-agents/a",
    ] {
        let (status, _) = call(&client, &base, None, "GET", path, json!(null)).await;
        assert_eq!(status, 401, "{path}");
    }
    let owner = token(&client, &base).await;
    let intruder = second_token(&client, &base, &owner).await;
    let (status, created) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        "/api/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let session = created["id"].as_str().unwrap().to_owned();
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    let flow = json!({"rounds":[{"n":1}]}).to_string();
    for (id, role, content, calls, flow, at) in [
        (
            "m1",
            "user",
            "hi",
            None::<&str>,
            None::<&str>,
            "2030-01-01T00:00:01Z",
        ),
        ("m2", "assistant", "", None, None, "2030-01-01T00:00:02Z"),
        (
            "m3",
            "assistant",
            "hello",
            None,
            Some(flow.as_str()),
            "2030-01-01T00:00:03Z",
        ),
    ] {
        db.execute(
            "INSERT INTO messages(id, session_id, role, content, tool_calls, context_flow, created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            rusqlite::params![id, session, role, content, calls, flow, at],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO sub_agent_history(sub_agent_id, session_id, message_id, rounds, duration_ms, content, created_at) VALUES('sa1', ?1, 'm3', 2, 40, '\"done\"', '2030-01-01T00:00:04Z')",
        [&session],
    )
    .unwrap();
    drop(db);
    let flow_path = |i: &str| format!("/api/sessions/{session}/messages/{i}/context-flow");
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &flow_path("0"),
        json!(null),
    )
    .await;
    assert_eq!((status, &body["contextFlow"]), (200, &json!(null)));
    // The empty assistant placeholder is not visible, so index 1 is "hello".
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &flow_path("1"),
        json!(null),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["contextFlow"]["rounds"][0]["n"], 1);
    for (path, expected) in [
        (flow_path("2"), 404),
        (flow_path("-1"), 400),
        (flow_path("abc"), 400),
    ] {
        let (status, _) = call(&client, &base, Some(&owner), "GET", &path, json!(null)).await;
        assert_eq!(status, expected, "{path}");
    }
    let (status, _) = call(
        &client,
        &base,
        Some(&intruder),
        "GET",
        &flow_path("1"),
        json!(null),
    )
    .await;
    assert_eq!(status, 404);
    let sub = |id: &str| format!("/api/sessions/{session}/sub-agents/{id}");
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &sub("sa1"),
        json!(null),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["subAgent"]["content"], "done");
    assert_eq!(body["subAgent"]["rounds"], 2);
    assert_eq!(body["subAgent"]["messageId"], "m3");
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "GET",
        &sub("nope"),
        json!(null),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        &client,
        &base,
        Some(&intruder),
        "GET",
        &sub("sa1"),
        json!(null),
    )
    .await;
    assert_eq!(status, 404);
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn session_approve_steer_and_trajectory_routes_enforce_ownership() {
    use serde_json::json;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for (method, path) in [
        ("POST", "/api/sessions/s/approve"),
        ("POST", "/api/sessions/s/steer"),
        ("GET", "/api/sessions/s/trajectory"),
    ] {
        let (status, _) = call(&client, &base, None, method, path, json!({})).await;
        assert_eq!(status, 401, "{path}");
    }
    let owner = token(&client, &base).await;
    let intruder = second_token(&client, &base, &owner).await;
    let (status, created) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        "/api/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let session = created["id"].as_str().unwrap().to_owned();
    let approve = format!("/api/sessions/{session}/approve");
    let steer = format!("/api/sessions/{session}/steer");
    let (status, _) = call(&client, &base, Some(&owner), "POST", &approve, json!({})).await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &approve,
        json!({"requestId":"r"}),
    )
    .await;
    assert_eq!(status, 409);
    let (status, _) = call(
        &client,
        &base,
        Some(&intruder),
        "POST",
        &approve,
        json!({"requestId":"r"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &steer,
        json!({"message":" "}),
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &steer,
        json!({"message":"go"}),
    )
    .await;
    assert_eq!(status, 409, "no active turn");
    let (status, _) = call(
        &client,
        &base,
        Some(&intruder),
        "POST",
        &steer,
        json!({"message":"go"}),
    )
    .await;
    assert_eq!(status, 404);
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    db.execute(
        "INSERT INTO session_events(session_id, log_id, type, payload, created_at) VALUES(?1, 1, 'rust.chat.stream', '{\"type\":\"token\",\"text\":\"hi\"}', 1700000000000), (?1, 2, 'rust.chat.stream', '{\"type\":\"token\",\"text\":\"again\"}', 1700000000001)",
        [&session],
    )
    .unwrap();
    drop(db);
    let trajectory = format!("{base}/api/sessions/{session}/trajectory");
    let denied = client
        .get(&trajectory)
        .bearer_auth(&intruder)
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
    let missing_export = client
        .get(format!("{trajectory}?projectId=missing-project"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(missing_export.status(), 404);
    let mut live = client
        .get(&trajectory)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(live.status(), 200);
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), live.chunk())
        .await
        .expect("replayed chunk")
        .unwrap()
        .expect("chunk");
    let text = String::from_utf8_lossy(&chunk);
    assert!(text.contains("\"trajectory_event\""), "{text}");
    assert!(text.contains("\"replay\":true"), "{text}");
    assert!(text.contains("\"log_id\":1"), "{text}");
    drop(live);

    let mut resumed = client
        .get(format!("{trajectory}?after=1"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(resumed.status(), 200);
    let chunk = tokio::time::timeout(Duration::from_secs(5), resumed.chunk())
        .await
        .expect("resumed chunk")
        .unwrap()
        .expect("chunk");
    let text = String::from_utf8_lossy(&chunk);
    assert!(text.contains("\"log_id\":2"), "{text}");
    assert!(!text.contains("\"log_id\":1"), "{text}");
    drop(resumed);
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn session_retry_tool_route_enforces_auth_ownership_and_records() {
    use serde_json::json;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let (status, _) = call(
        &client,
        &base,
        None,
        "POST",
        "/api/sessions/s/retry-tool",
        json!({"callId":"c"}),
    )
    .await;
    assert_eq!(status, 401);
    let owner = token(&client, &base).await;
    let intruder = second_token(&client, &base, &owner).await;
    let (status, created) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        "/api/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let path = format!(
        "/api/sessions/{}/retry-tool",
        created["id"].as_str().unwrap()
    );
    let (status, _) = call(
        &client,
        &base,
        Some(&intruder),
        "POST",
        &path,
        json!({"callId":"c"}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(&client, &base, Some(&owner), "POST", &path, json!({})).await;
    assert_eq!(status, 400);
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &path,
        json!({"callId":"c"}),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(body["details"], "No tool calls recorded for this session");
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn session_restart_from_truncates_persisted_messages() {
    use serde_json::json;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let (status, _) = call(
        &client,
        &base,
        None,
        "POST",
        "/api/sessions/s/restart-from",
        json!({}),
    )
    .await;
    assert_eq!(status, 401);
    let owner = token(&client, &base).await;
    let intruder = second_token(&client, &base, &owner).await;
    let (status, created) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        "/api/sessions",
        json!({}),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let session = created["id"].as_str().unwrap().to_owned();
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    for (id, role, content, at) in [
        ("r1", "user", "first", "2030-01-01T00:00:01Z"),
        ("r2", "assistant", "answer one", "2030-01-01T00:00:02Z"),
        ("r3", "user", "second", "2030-01-01T00:00:03Z"),
        ("r4", "assistant", "answer two", "2030-01-01T00:00:04Z"),
    ] {
        db.execute(
            "INSERT INTO messages(id, session_id, role, content, created_at) VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![id, session, role, content, at],
        )
        .unwrap();
    }
    let count = || -> i64 {
        db.query_row(
            "SELECT COUNT(*) FROM messages WHERE session_id = ?1",
            [&session],
            |row| row.get(0),
        )
        .unwrap()
    };
    let path = format!("/api/sessions/{session}/restart-from");
    let (status, _) = call(&client, &base, Some(&owner), "POST", &path, json!({})).await;
    assert_eq!(status, 400);
    let (status, _) = call(
        &client,
        &base,
        Some(&intruder),
        "POST",
        &path,
        json!({"messageIndex":2}),
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(count(), 4, "intruder must not delete");
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &path,
        json!({"messageIndex":9}),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &path,
        json!({"messageIndex":2,"expectedContent":"stale"}),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(count(), 4);
    // Index 3 is an assistant row, so it falls back to the preceding user row (index 2).
    let (status, body) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &path,
        json!({"messageIndex":3,"expectedContent":"second"}),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["streaming"], false);
    assert_eq!(body["messages"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(count(), 2);
    let (status, _) = call(
        &client,
        &base,
        Some(&owner),
        "POST",
        &path,
        json!({"messageFromEnd":0}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(count(), 0);
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn user_question_routes_validate_and_report_missing_requests() {
    use serde_json::json;
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for path in [
        "/api/user-questions/requests/q/submit",
        "/api/user-questions/requests/q/cancel",
    ] {
        let (status, _) = call(&client, &base, None, "POST", path, json!({})).await;
        assert_eq!(status, 401, "{path}");
    }
    let owner = token(&client, &base).await;
    let owner = Some(owner.as_str());
    let (status, listed) = call(
        &client,
        &base,
        owner,
        "GET",
        "/api/user-questions/requests",
        json!(null),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(listed["requests"], json!([]));
    let (status, body) = call(
        &client,
        &base,
        owner,
        "POST",
        "/api/user-questions/requests/q/submit",
        json!({}),
    )
    .await;
    assert_eq!(status, 400);
    assert_eq!(body, json!({"error":"answers object is required"}));
    let (status, body) = call(
        &client,
        &base,
        owner,
        "POST",
        "/api/user-questions/requests/q/submit",
        json!({"answers":{"0":{"selected":["a"]}}}),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(body, json!({"error":"Question request already resolved"}));
    let (status, body) = call(
        &client,
        &base,
        owner,
        "POST",
        "/api/user-questions/requests/q/cancel",
        json!({}),
    )
    .await;
    assert_eq!(status, 409);
    assert_eq!(body, json!({"error":"Question request already resolved"}));
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

async fn second_token(client: &reqwest::Client, base: &str, owner: &str) -> String {
    let invite: serde_json::Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: serde_json::Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&serde_json::json!({"username":"intruder","password":"correct-horse-2","invitation":invite["invitation"]}))
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    other["access_token"]
        .as_str()
        .unwrap_or_else(|| panic!("no second token: {other}"))
        .to_owned()
}

#[tokio::test]
async fn reminder_item_routes_validate_and_isolate_owners() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    for (method, path) in [
        ("PATCH", "/api/reminders/x"),
        ("DELETE", "/api/reminders/x"),
        ("GET", "/api/reminders/export.md"),
    ] {
        let anon = client
            .request(method.parse().unwrap(), format!("{base}{path}"))
            .send()
            .await
            .unwrap();
        assert_eq!(anon.status(), 401, "{method} {path}");
    }
    let token = token(&client, &base).await;
    let blank = client
        .post(format!("{base}/api/reminders"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": "   "}))
        .send()
        .await
        .unwrap();
    assert_eq!(blank.status(), 400);
    let created: serde_json::Value = client
        .post(format!("{base}/api/reminders"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": "remember-the-milk-marker"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["reminder"]["id"].as_str().unwrap().to_owned();

    let export = client
        .get(format!("{base}/api/reminders/export.md"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(export.status(), 200);
    assert!(
        export
            .headers()
            .get("content-type")
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("text/markdown")
    );
    assert!(
        export
            .text()
            .await
            .unwrap()
            .contains("remember-the-milk-marker")
    );

    let other = second_token(&client, &base, &token).await;
    let foreign_export = client
        .get(format!("{base}/api/reminders/export.md"))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!foreign_export.contains("remember-the-milk-marker"));
    for method in ["PATCH", "DELETE"] {
        let denied = client
            .request(
                method.parse().unwrap(),
                format!("{base}/api/reminders/{id}"),
            )
            .bearer_auth(&other)
            .json(&serde_json::json!({"content": "hijack"}))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404, "{method}");
    }

    let empty = client
        .patch(format!("{base}/api/reminders/{id}"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": " "}))
        .send()
        .await
        .unwrap();
    assert_eq!(empty.status(), 400);
    let bad_status = client
        .patch(format!("{base}/api/reminders/{id}"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"status": "bogus"}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_status.status(), 400);
    let patched: serde_json::Value = client
        .patch(format!("{base}/api/reminders/{id}"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": "edited-marker", "status": "archived"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["reminder"]["content"], "edited-marker", "{patched}");
    assert_eq!(patched["reminder"]["status"], "archived", "{patched}");
    let missing = client
        .patch(format!("{base}/api/reminders/nope"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"content": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    let deleted = client
        .delete(format!("{base}/api/reminders/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    let again = client
        .delete(format!("{base}/api/reminders/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), 404);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn trust_level_item_routes_need_login_and_reset_state() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon_get = client
        .get(format!("{base}/api/trust/levels/file.write"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon_get.status(), 401);
    let anon_reset = client
        .post(format!("{base}/api/trust/levels/file.write/reset"))
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(anon_reset.status(), 401);
    let token = token(&client, &base).await;
    let level = client
        .get(format!("{base}/api/trust/levels/file.write"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(level.status(), 200);
    let level: serde_json::Value = level.json().await.unwrap();
    assert!(level.is_object(), "{level}");
    let reset = client
        .post(format!("{base}/api/trust/levels/file.write/reset"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(reset.status(), 200);
    let reset: serde_json::Value = reset.json().await.unwrap();
    assert!(reset.is_object(), "{reset}");
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn assistant_profile_item_routes_validate_and_isolate_owners() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let anon = client
        .get(format!("{base}/api/assistants/profiles/x"))
        .send()
        .await
        .unwrap();
    assert_eq!(anon.status(), 401);
    let token = token(&client, &base).await;
    let nameless = client
        .post(format!("{base}/api/assistants/profiles"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"name": "  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(nameless.status(), 400);
    let created: serde_json::Value = client
        .post(format!("{base}/api/assistants/profiles"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"name": "Reviewer", "runtimeMode": "bogus"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = created["profile"]["id"].as_str().unwrap().to_owned();
    assert_eq!(created["profile"]["name"], "Reviewer", "{created}");
    assert!(created["profile"]["runtimeMode"].is_null(), "{created}");

    let got: serde_json::Value = client
        .get(format!("{base}/api/assistants/profiles/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(got["profile"]["id"], id.as_str());

    let other = second_token(&client, &base, &token).await;
    for method in ["GET", "PATCH", "DELETE"] {
        let denied = client
            .request(
                method.parse().unwrap(),
                format!("{base}/api/assistants/profiles/{id}"),
            )
            .bearer_auth(&other)
            .json(&serde_json::json!({"name": "hijack"}))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404, "{method}");
    }

    let patched: serde_json::Value = client
        .patch(format!("{base}/api/assistants/profiles/{id}"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"description": "d", "runtimeMode": "supervised"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["profile"]["runtimeMode"], "supervised", "{patched}");
    assert_eq!(patched["profile"]["name"], "Reviewer", "{patched}");
    let missing = client
        .patch(format!("{base}/api/assistants/profiles/nope"))
        .bearer_auth(&token)
        .json(&serde_json::json!({"description": "x"}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    let deleted = client
        .delete(format!("{base}/api/assistants/profiles/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 204);
    let again = client
        .delete(format!("{base}/api/assistants/profiles/{id}"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), 404);
    let _ = stop.send(());
    let _ = task.await;
    drop(dir);
}

#[tokio::test]
async fn project_repository_rejects_assignment_if_ownership_changes_during_update() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let owner = token(&client, &base).await;
    let root = dir.join("assignment-race");
    std::fs::create_dir_all(&root).unwrap();
    let project: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"title":"Race", "rootPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo: serde_json::Value = client
        .post(format!("{base}/api/repos"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"name":"Race", "localPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER change_project_owner AFTER UPDATE OF metadata ON projects BEGIN UPDATE projects SET user_id = NULL WHERE id = NEW.id; END;").unwrap();
    let result = client
        .post(format!(
            "{base}/api/projects/{}/repository",
            project["id"].as_str().unwrap()
        ))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":repo["repo"]["id"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 404);
    let body: serde_json::Value = result.json().await.unwrap();
    assert_eq!(body["error"], "PROJECT_NOT_FOUND");
    let unchanged: serde_json::Value = client
        .get(format!(
            "{base}/api/projects/{}",
            project["id"].as_str().unwrap()
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(unchanged["id"], project["id"]);
    let metadata: Option<String> = db
        .query_row(
            "SELECT metadata FROM projects WHERE id = ?1",
            [project["id"].as_str().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        !metadata
            .as_deref()
            .unwrap_or_default()
            .contains("repositoryId")
    );
    drop(db);
    stop.send(()).unwrap();
    task.await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn project_repository_does_not_discover_remote_node_on_gateway() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let owner = token(&client, &base).await;
    let root = dir.join("remote-project");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let project: serde_json::Value = client.post(format!("{base}/api/projects"))
        .bearer_auth(&owner).json(&serde_json::json!({"title":"Remote", "rootPath":root.to_string_lossy(), "nodeId":"remote-node"}))
        .send().await.unwrap().json().await.unwrap();
    let repo: serde_json::Value = client
        .post(format!("{base}/api/repos"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"name":"Local", "localPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(repo["repo"]["id"].is_string());
    let result = client
        .post(format!(
            "{base}/api/projects/{}/repository",
            project["id"].as_str().unwrap()
        ))
        .bearer_auth(&owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(result.status(), 503);
    let body: serde_json::Value = result.json().await.unwrap();
    assert_eq!(body["error"], "SURFACE_UNAVAILABLE");
    let unchanged: serde_json::Value = client
        .get(format!(
            "{base}/api/projects/{}",
            project["id"].as_str().unwrap()
        ))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !unchanged["metadata"]
            .as_str()
            .unwrap_or_default()
            .contains("repositoryId")
    );
    stop.send(()).unwrap();
    task.await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn project_repository_propagates_existing_lookup_failure() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let owner = token(&client, &base).await;
    let root = dir.join("lookup-failure");
    std::fs::create_dir_all(&root).unwrap();
    let project: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"title":"Lookup failure", "rootPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo: serde_json::Value = client
        .post(format!("{base}/api/repos"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"name":"Lookup failure", "localPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let url = format!(
        "{base}/api/projects/{}/repository",
        project["id"].as_str().unwrap()
    );
    let assigned = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":repo["repo"]["id"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(assigned.status(), 200);

    // With no .git, swallowing the lookup failure would return PROJECT_NOT_GIT.
    let db = rusqlite::Connection::open(dir.join("gateway.sqlite")).unwrap();
    db.execute("DROP TABLE automation_repositories", [])
        .unwrap();
    let failed = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(failed.status(), 500);
    let body: serde_json::Value = failed.json().await.unwrap();
    assert_eq!(body["error"], "INTERNAL_ERROR");
    drop(db);
    stop.send(()).unwrap();
    task.await.unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn project_repository_reconciles_gateway_device() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let owner = token(&client, &base).await;
    let root = dir.join("reconcile-repo");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    let project: serde_json::Value = client.post(format!("{base}/api/projects"))
        .bearer_auth(&owner).json(&serde_json::json!({"title":"Reconcile", "rootPath":root.to_string_lossy(), "nodeId":"gateway"}))
        .send().await.unwrap().json().await.unwrap();
    let repo: serde_json::Value = client.post(format!("{base}/api/repos"))
        .bearer_auth(&owner).json(&serde_json::json!({"name":"Reconcile", "localPath":root.to_string_lossy(), "deviceId":"remote"}))
        .send().await.unwrap().json().await.unwrap();
    let mut socket = WsClient::connect(&base, &owner).await;
    socket
        .send(serde_json::json!({"type":"subscribe", "sessionId":"missing"}))
        .await;
    assert!(socket.next(Duration::from_secs(5)).await.is_some());
    let id = project["id"].as_str().unwrap();
    let assigned: serde_json::Value = client
        .post(format!("{base}/api/projects/{id}/repository"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":repo["repo"]["id"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(assigned["assigned"], true);
    assert!(assigned["repo"]["deviceId"].is_null());
    let event = socket
        .until("repo.updated", Duration::from_secs(5))
        .await
        .expect("reconciliation event");
    assert_eq!(event["payload"]["repo"]["id"], repo["repo"]["id"]);
    assert!(event["payload"]["repo"]["deviceId"].is_null());

    let discovery_root = dir.join("existing-path");
    std::fs::create_dir_all(discovery_root.join(".git")).unwrap();
    let existing_repo: serde_json::Value = client
        .post(format!("{base}/api/repos"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"name":"Existing", "localPath":discovery_root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let discovered_project: serde_json::Value = client.post(format!("{base}/api/projects"))
        .bearer_auth(&owner).json(&serde_json::json!({"title":"Existing path", "rootPath":discovery_root.to_string_lossy(), "nodeId":"gateway"}))
        .send().await.unwrap().json().await.unwrap();
    let discovered_id = discovered_project["id"].as_str().unwrap();
    let discovered: serde_json::Value = client
        .post(format!("{base}/api/projects/{discovered_id}/repository"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(discovered["repo"]["id"], existing_repo["repo"]["id"]);
    assert_eq!(discovered["assigned"], true);
    assert_eq!(discovered["created"], false);

    let other_root = dir.join("different-root");
    std::fs::create_dir_all(other_root.join(".git")).unwrap();
    let other_project: serde_json::Value = client.post(format!("{base}/api/projects"))
        .bearer_auth(&owner).json(&serde_json::json!({"title":"Different root", "rootPath":other_root.to_string_lossy(), "nodeId":"gateway"}))
        .send().await.unwrap().json().await.unwrap();
    let remote_repo: serde_json::Value = client.post(format!("{base}/api/repos"))
        .bearer_auth(&owner).json(&serde_json::json!({"name":"Remote", "localPath":root.to_string_lossy(), "deviceId":"remote"}))
        .send().await.unwrap().json().await.unwrap();
    let other_id = other_project["id"].as_str().unwrap();
    let different: serde_json::Value = client
        .post(format!("{base}/api/projects/{other_id}/repository"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":remote_repo["repo"]["id"]}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(different["repo"]["deviceId"], "remote");
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[tokio::test]
async fn project_repository_rejects_non_file_git_metadata() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let owner = token(&client, &base).await;
    let root = dir.join("s");
    std::fs::create_dir_all(&root).unwrap();
    #[cfg(target_os = "linux")]
    let _socket = {
        use std::os::fd::AsRawFd;

        // Bind in the fixture directory even when the checkout path exceeds sun_path.
        let root_fd = std::fs::File::open(&root).unwrap();
        let socket_path = format!("/proc/self/fd/{}/.git", root_fd.as_raw_fd());
        std::os::unix::net::UnixListener::bind(socket_path).unwrap()
    };
    #[cfg(not(target_os = "linux"))]
    let _socket = std::os::unix::net::UnixListener::bind(root.join(".git")).unwrap();
    let project: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"title":"Socket metadata", "rootPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let response = client
        .post(format!("{base}/api/projects/{id}/repository"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 400);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["error"], "PROJECT_NOT_GIT");
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn project_repository_assignment_enforces_ownership_and_is_idempotent() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::new();
    let owner = token(&client, &base).await;
    let other = second_token(&client, &base, &owner).await;
    let project: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"title":"Assignment"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let root = dir.join("assignment-repo");
    std::fs::create_dir_all(&root).unwrap();
    let repo: serde_json::Value = client
        .post(format!("{base}/api/repos"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"name":"Assignment", "localPath":root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let repo_id = repo["repo"]["id"].as_str().unwrap();
    let other_root = dir.join("other-repo");
    std::fs::create_dir_all(&other_root).unwrap();
    let foreign: serde_json::Value = client
        .post(format!("{base}/api/repos"))
        .bearer_auth(&other)
        .json(&serde_json::json!({"name":"Foreign", "localPath":other_root.to_string_lossy()}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let url = format!("{base}/api/projects/{id}/repository");
    let cross_owner = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":foreign["repo"]["id"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(cross_owner.status(), 404);
    let discovery_root = dir.join("discovery-pending");
    std::fs::create_dir_all(discovery_root.join(".git")).unwrap();
    let discovery_project: serde_json::Value = client
        .post(format!("{base}/api/projects"))
        .bearer_auth(&owner)
        .json(
            &serde_json::json!({"title":"Discovery", "rootPath":discovery_root.to_string_lossy()}),
        )
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let discovery = client
        .post(format!(
            "{base}/api/projects/{}/repository",
            discovery_project["id"].as_str().unwrap()
        ))
        .bearer_auth(&owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(
        discovery.status(),
        503,
        "unfinished discovery must fail closed"
    );
    let mut owner_ws = WsClient::connect(&base, &owner).await;
    let mut other_ws = WsClient::connect(&base, &other).await;
    for socket in [&mut owner_ws, &mut other_ws] {
        socket
            .send(serde_json::json!({"type":"subscribe", "sessionId":"missing"}))
            .await;
        assert!(socket.next(Duration::from_secs(5)).await.is_some());
    }

    let denied = client
        .post(&url)
        .bearer_auth(&other)
        .json(&serde_json::json!({"repoId":repo_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), 404);
    let assigned = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":repo_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(assigned.status(), 200);
    let assigned: serde_json::Value = assigned.json().await.unwrap();
    assert_eq!(assigned["assigned"], true);
    let event = owner_ws
        .until("repo.updated", Duration::from_secs(5))
        .await
        .expect("owner receives repository update");
    assert_eq!(event["payload"]["repo"]["id"], repo_id);
    assert!(
        other_ws
            .until("repo.updated", Duration::from_millis(250))
            .await
            .is_none(),
        "other user must not receive repository details"
    );
    let repeated: serde_json::Value = client
        .post(&url)
        .bearer_auth(&owner)
        .json(&serde_json::json!({"repoId":repo_id}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(repeated["skipped"], true);
    let deleted = client
        .delete(format!("{base}/api/repos/{repo_id}"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);
    let event = owner_ws
        .until("repo.deleted", Duration::from_secs(5))
        .await
        .expect("owner receives repository deletion");
    assert_eq!(event["payload"]["repoId"], repo_id);
    assert!(
        other_ws
            .until("repo.deleted", Duration::from_millis(250))
            .await
            .is_none()
    );
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn question_requests_are_mounted_and_require_authentication() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let url = format!("{base}/api/user-questions/requests");
    assert_eq!(client.get(&url).send().await.unwrap().status(), 401);
    let token = token(&client, &base).await;
    let response = client.get(&url).bearer_auth(token).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let body: serde_json::Value = response.json().await.unwrap();
    assert_eq!(body["requests"], serde_json::json!([]));
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn websocket_session_subscribe_requires_owned_session() {
    let (base, stop, task, dir) = start().await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = token(&client, &base).await;
    let response = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(&token)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert!(response.status().is_success());
    let session: serde_json::Value = response.json().await.unwrap();
    let id = session["id"].as_str().unwrap();
    let mut socket = WsClient::connect(&base, &token).await;
    socket
        .send(serde_json::json!({"type":"subscribe", "sessionId":"not-owned-or-present"}))
        .await;
    let denied = socket.until("error", Duration::from_secs(5)).await.unwrap();
    assert_eq!(denied["payload"]["code"], "SESSION_FORBIDDEN");
    socket
        .send(serde_json::json!({"type":"subscribe", "sessionId":id}))
        .await;
    let accepted = socket
        .until("session.created", Duration::from_secs(5))
        .await
        .unwrap();
    assert_eq!(accepted["sessionId"], id);
    assert_eq!(accepted["payload"]["subscribed"], true);
    drop(socket);
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn mcp_enforces_each_owners_live_disabled_tool_settings() {
    let (base, stop, task, dir) = start_seeded(false, |dir| {
        std::fs::write(dir.join("policy.txt"), "mcp-policy-marker").unwrap();
    })
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let owner = token(&client, &base).await;
    let invite: serde_json::Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other: serde_json::Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&serde_json::json!({"username":"mcp-other", "password":"correct-horse-2", "invitation":invite["invitation"]}))
        .timeout(Duration::from_secs(60))
        .send().await.unwrap().json().await.unwrap();
    let other = other["access_token"].as_str().expect("other token");
    let make_session = |token: &str| {
        let (client, base, token) = (client.clone(), base.clone(), token.to_string());
        async move {
            let session: serde_json::Value = client
                .post(format!("{base}/api/sessions"))
                .bearer_auth(token)
                .json(&serde_json::json!({}))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            session["id"].as_str().expect("session id").to_owned()
        }
    };
    let owner_session = make_session(&owner).await;
    let other_session = make_session(other).await;
    let list = |token: &str| {
        let (client, base, token) = (client.clone(), base.clone(), token.to_string());
        async move {
            client
                .post(format!("{base}/mcp"))
                .bearer_auth(token)
                .header("accept", "application/json, text/event-stream")
                .json(&serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap()
        }
    };
    assert!(list(&owner).await.contains("\"file_read\""));
    let invoke = |token: &str, session: &str| {
        let (client, base, token, session) = (
            client.clone(),
            base.clone(),
            token.to_string(),
            session.to_string(),
        );
        async move {
            client.post(format!("{base}/mcp"))
                .bearer_auth(token).header("x-jait-session-id", session)
                .header("accept", "application/json, text/event-stream")
                .json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"file_read","arguments":{"path":"policy.txt"}}}))
                .send().await.unwrap()
        }
    };
    assert!(
        invoke(&owner, &owner_session)
            .await
            .text()
            .await
            .unwrap()
            .contains("mcp-policy-marker")
    );
    let updated = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"disabled_tools":["file.read"]}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    let owner_list = list(&owner).await;
    assert!(!owner_list.contains("\"file_read\""), "{owner_list}");
    assert!(owner_list.contains("\"file_list\""), "{owner_list}");
    assert!(list(other).await.contains("\"file_read\""));
    let denied = invoke(&owner, &owner_session).await.text().await.unwrap();
    // Hidden tools must be indistinguishable from unknown tools. Dispatch
    // resolves from the same caller-filtered catalogue as tools/list.
    let denial: serde_json::Value = serde_json::from_str(&denied).unwrap();
    assert_eq!(denial["result"]["isError"], true);
    assert_eq!(
        denial["result"]["content"][0]["text"],
        "Unknown tool: file.read"
    );
    assert!(!denied.contains("mcp-policy-marker"), "{denied}");
    assert!(
        invoke(other, &other_session)
            .await
            .text()
            .await
            .unwrap()
            .contains("mcp-policy-marker")
    );
    assert_eq!(invoke(other, &owner_session).await.status(), 404);
    let updated = client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(&owner)
        .json(&serde_json::json!({"disabled_tools":[]}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    assert!(list(&owner).await.contains("\"file_read\""));
    assert!(
        invoke(&owner, &owner_session)
            .await
            .text()
            .await
            .unwrap()
            .contains("mcp-policy-marker")
    );
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    let _ = std::fs::remove_dir_all(dir);
}
