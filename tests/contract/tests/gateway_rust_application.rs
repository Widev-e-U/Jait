#[path = "../src/internal_driver.rs"]
mod internal_driver;

use jait_gateway::{
    config::GatewayConfig,
    db,
    runtime::application::{Application, ApplicationConfig},
    security::http_auth,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::oneshot;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}
fn work() -> PathBuf {
    let path = root()
        .join(".jait/artifacts/gateway-rust/application/native")
        .join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&path).unwrap();
    path
}
fn config(path: &Path) -> ApplicationConfig {
    ApplicationConfig {
        database_path: path.join("application.sqlite"),
        project_root: path.to_path_buf(),
        jwt_secret: "application-fixture-secret".into(),
        cors_origin: String::new(),
        auth_origin: None,
        auth_oidc: None,
        health: None,
        web_root: None,
    }
}
async fn start(path: &Path) -> (String, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let app = Application::bind(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        config(path),
    )
    .await
    .unwrap();
    serve_application(app)
}

fn serve_application(
    app: Application,
) -> (String, oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
    let base = format!("http://{}", app.local_addr().unwrap());
    let (send, receive) = oneshot::channel();
    let task = tokio::spawn(async {
        app.serve(async {
            let _ = receive.await;
        })
        .await
        .unwrap();
    });
    (base, send, task)
}

#[tokio::test]
async fn authenticated_manual_ollama_refresh_reloads_the_local_catalogue() {
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        routing::{get, post},
    };
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(Vec::new()));
    let daemon = Router::new()
        .route("/api/me", post(|| async { StatusCode::UNAUTHORIZED }))
        .route(
            "/api/tags",
            get({
                let calls = calls.clone();
                move |headers: HeaderMap| async move {
                    let refreshed = headers
                        .get("cache-control")
                        .is_some_and(|value| value == "no-cache");
                    calls.lock().unwrap().push(refreshed);
                    let name = if refreshed { "fresh" } else { "cached" };
                    Json(json!({"models":[{"name":name}]}))
                }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let daemon_url = format!("http://{}", listener.local_addr().unwrap());
    let daemon_task = tokio::spawn(async move { axum::serve(listener, daemon).await.unwrap() });
    let (base, stop, task) = start(&work()).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registration: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"models-owner","password":"models-fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let instances = json!([
        {"id":"daemon","type":"ollama","name":"Local","baseUrl":daemon_url},
    ])
    .to_string();
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"JAIT_BACKEND_INSTANCES":instances}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let url = format!("{base}/api/providers/jait/models");
    assert_eq!(
        client
            .get(format!("{url}?refresh=true"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    for (query, expected) in [
        ("", "cached"),
        ("?refresh=TRUE", "cached"),
        ("?refresh=false&refresh=true", "cached"),
        ("?refresh=true", "fresh"),
        ("", "fresh"),
    ] {
        let response = client
            .get(format!("{url}{query}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body: Value = response.json().await.unwrap();
        let id = format!("jait://ollama/daemon/{expected}");
        assert!(
            body["models"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["id"] == id),
            "{query}: {body}"
        );
    }
    assert_eq!(*calls.lock().unwrap(), [false, true]);
    stop.send(()).unwrap();
    task.await.unwrap();
    daemon_task.abort();
}

#[tokio::test]
async fn chat_usage_history_matches_typescript_for_retained_and_legacy_rows() {
    use chrono::{DateTime, Days, Months, NaiveDate, Utc};
    use std::time::SystemTime;

    let directory = work();
    let (base, stop, task) = start(&directory).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registration: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"usage-owner","password":"usage-fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let owner = http_auth::verify_auth_token(token, "application-fixture-secret")
        .unwrap()
        .id;
    let today = DateTime::<Utc>::from(SystemTime::now()).date_naive();
    let recent = format!("{}T12:00:00.000Z", today - Days::new(1));
    let older = format!("{}T12:00:00.000Z", today - Days::new(40));
    let summary = r#"{"usageSummary":{"totalTokens":30,"cost":{"currency":"USD","amount":0.125,"basis":"configured-rates"},"ignored":"\ud800"},"rounds":[{"metrics":{"totalTokens":1000}}]}"#;
    let legacy = r#"{"rounds":[{"metrics":{"promptTokens":"0x0b","completionTokens":[7],"tokenUsageEstimated":"false"}},{"metrics":{"totalTokens":1e309,"promptTokens":500,"completionTokens":500}},{"metrics":{"promptTokens":true,"completionTokens":"0b100"}}]}"#;
    let rows = [
        (
            "summary",
            owner.as_str(),
            "assistant",
            recent.as_str(),
            summary,
        ),
        (
            "legacy",
            owner.as_str(),
            "assistant",
            recent.as_str(),
            legacy,
        ),
        (
            "older",
            owner.as_str(),
            "assistant",
            older.as_str(),
            summary,
        ),
        ("invalid", owner.as_str(), "assistant", recent.as_str(), "{"),
        (
            "user-message",
            owner.as_str(),
            "user",
            recent.as_str(),
            summary,
        ),
        (
            "foreign",
            "foreign-owner",
            "assistant",
            recent.as_str(),
            summary,
        ),
        (
            "future",
            owner.as_str(),
            "assistant",
            "2999-01-01T00:00:00.000Z",
            summary,
        ),
    ];
    {
        let db = db::open_database(&config(&directory).database_path).unwrap();
        for (id, row_owner, role, at, flow) in rows {
            db.execute(
                "INSERT OR IGNORE INTO sessions (id, user_id, created_at, last_active_at) VALUES (?1, ?1, ?2, ?2)",
                rusqlite::params![row_owner, at],
            ).unwrap();
            db.execute(
                "INSERT INTO messages (id, session_id, role, content, created_at, context_flow) VALUES (?1, ?2, ?3, '', ?4, ?5)",
                rusqlite::params![id, row_owner, role, at, flow],
            ).unwrap();
        }
    }
    for period in ["month", "year"] {
        let response = client
            .get(format!("{base}/api/chat/usage?period={period}"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200, "{period}");
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let native: Value = response.json().await.unwrap();
        let native_buckets = native["buckets"].as_array().unwrap();
        let last = native_buckets.last().unwrap()["date"].as_str().unwrap();
        let mut last_day = NaiveDate::parse_from_str(last, "%Y-%m-%d").unwrap();
        // Every fixture predates the request or is in the year 2999. Fix the
        // reference clock at the end of the last bucket even across midnight.
        if period == "year" {
            last_day = last_day + Months::new(1) - Days::new(1);
        }
        let calls = json!({"version": 1, "calls": [{
            "op": "nativechatusage.history",
            "period": period,
            "user": owner,
            "now": format!("{last_day}T23:59:59.999Z"),
            "rows": rows,
        }]});
        let reference_work = work();
        let reference = tokio::task::spawn_blocking(move || {
            internal_driver::call(&root(), &reference_work, calls, &|| false).unwrap()[0].clone()
        })
        .await
        .unwrap();
        let reference_buckets = reference["buckets"].as_array().unwrap();
        assert_eq!(native_buckets.len(), reference_buckets.len());
        for (bucket, expected) in native_buckets.iter().zip(reference_buckets) {
            assert_eq!(bucket["date"], expected["date"]);
            for field in ["reportedTokens", "estimatedTokens"] {
                assert_eq!(
                    bucket[field].as_f64().unwrap(),
                    expected[field].as_f64().unwrap(),
                    "{period} {field} {bucket}"
                );
            }
        }
        assert_eq!(native["trackedReplies"], reference["trackedReplies"]);
        assert_eq!(
            native["trackedReplies"],
            if period == "month" { 2 } else { 3 }
        );
        assert_eq!(native["costs"], reference["costs"]);
    }
    stop.send(()).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn direct_chat_claim_keeps_same_text_queued_for_another_persona() {
    let queue = json!([
        {"id":"plain","content":" same text ","held":true},
        {"id":"persona","content":"same text","held":true,"personaAgentId":"saved-agent"},
        {"id":"null-persona","content":"same text","held":true,"personaAgentId":null},
        {"id":"empty-persona","content":"same text","held":true,"personaAgentId":""},
        {"id":"invalid-persona","content":"same text","held":true,"personaAgentId":42},
        {"id":"other-text","content":"different text","held":true},
    ]);
    compare_direct_chat_claim(queue).await;
}

#[tokio::test]
async fn chat_queue_reserves_the_first_string_content_entry_for_each_nonempty_id() {
    let queue = json!([
        {"id":"blank-first","content":" \t ","held":true},
        {"id":"blank-first","content":"later duplicate must not survive","held":true},
        {"id":"invalid-first","content":42,"held":true},
        {"id":"invalid-first","content":"first string content survives","held":true},
        {"id":"valid-first","content":"original","held":true},
        {"id":"valid-first","content":"replacement","held":true},
        {"id":"","content":"empty id one","held":true},
        {"id":"","content":"empty id two","held":true},
        {"id":"plain","content":"same text","held":true},
    ]);
    compare_direct_chat_claim(queue).await;
}

async fn compare_direct_chat_claim(queue: Value) {
    let driver_queue = queue.clone();
    let driver_work = work();
    let expected = tokio::task::spawn_blocking(move || {
        internal_driver::call(
            &root(),
            &driver_work,
            json!({"version":1,"calls":[{"op":"nativechatqueue.claim","queue":driver_queue,"content":"same text"}]}),
            &|| false,
        )
        .unwrap()[0]
            .clone()
    })
    .await
    .unwrap();

    let model_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", model_listener.local_addr().unwrap());
    let model = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(|| async {
            (
                [("content-type", "text/event-stream")],
                format!(
                    "data: {}\n\ndata: [DONE]\n\n",
                    json!({"choices":[{"delta":{"content":"Queue fixture answered."},"finish_reason":"stop"}]})
                ),
            )
        }),
    );
    let (model_stop, model_stopped) = oneshot::channel();
    let model_task = tokio::spawn(async move {
        axum::serve(model_listener, model)
            .with_graceful_shutdown(async {
                let _ = model_stopped.await;
            })
            .await
            .unwrap();
    });
    let native_work = work();
    let app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        config(&native_work),
    )
    .await
    .unwrap();
    let base = format!("http://{}", app.local_addr().unwrap());
    let (shutdown, stopped) = oneshot::channel();
    let task = tokio::spawn(async move {
        app.serve(async {
            let _ = stopped.await;
        })
        .await
        .unwrap();
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registration = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"queue-owner","password":"queue-fixture-password"}))
        .send()
        .await
        .unwrap();
    assert_eq!(registration.status(), 200);
    let registration: Value = registration.json().await.unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let settings = client.patch(format!("{base}/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base,"OPENAI_API_KEY":"queue-fixture-key"},"selected_model":"queue-fixture-model"}))
        .send().await.unwrap();
    assert_eq!(settings.status(), 200);
    let session = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"Queue identity"}))
        .send()
        .await
        .unwrap();
    assert_eq!(session.status(), 201);
    let session: Value = session.json().await.unwrap();
    let id = session["id"].as_str().unwrap();
    let state = client
        .patch(format!("{base}/api/sessions/{id}/state"))
        .bearer_auth(token)
        .json(&json!({"queued_messages":queue}))
        .send()
        .await
        .unwrap();
    assert_eq!(state.status(), 200);
    let sent = client.post(format!("{base}/api/chat"))
        .bearer_auth(token)
        .json(&json!({"sessionId":id,"content":"same text","provider":"jait","model":"queue-fixture-model"}))
        .send().await.unwrap();
    let status = sent.status().as_u16();
    let body = sent.text().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("Queue fixture answered."), "{body}");
    let state = client
        .get(format!("{base}/api/sessions/{id}/state"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(state.status(), 200);
    let state: Value = state.json().await.unwrap();
    let queue: Vec<Value> = state["queued_messages"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|entry| {
                    json!({
                        "id":entry["id"],"content":entry["content"],
                        "personaAgentId":entry.get("personaAgentId").unwrap_or(&Value::Null),
                        "held":entry["held"]==true,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let key = "chat.consumedQueueIds";
    assert!(
        state.get(key).is_none(),
        "consumption markers are server state"
    );
    let consumed = {
        let db = db::open_database(&config(&native_work).database_path).unwrap();
        jait_gateway::services::json_state::SessionStateService::new(&db)
            .get(id, Some(&[key.to_owned()]))
            .unwrap()
            .remove(key)
            .unwrap_or_else(|| json!([]))
    };
    let actual = json!({"status":status,"queue":queue,"consumed":consumed});
    shutdown.send(()).unwrap();
    task.await.unwrap();
    model_stop.send(()).unwrap();
    model_task.await.unwrap();
    assert_eq!(actual, expected);
}

fn normalize(value: &mut Value, ids: &mut HashMap<String, String>) {
    match value {
        Value::Object(fields) => {
            if let Some(uptime) = fields.remove("uptime") {
                assert!(uptime.is_u64());
            }
            for (key, value) in fields {
                if key == "access_token" {
                    assert!(
                        http_auth::verify_auth_token(
                            value.as_str().unwrap(),
                            "application-fixture-secret"
                        )
                        .is_some()
                    );
                    *value = json!("<token>");
                } else {
                    normalize(value, ids);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                normalize(value, ids);
            }
        }
        Value::String(text) => {
            if let Some(cookie) = text.strip_prefix("jait_token=") {
                let (token, rest) = cookie.split_once(';').unwrap();
                assert!(
                    http_auth::verify_auth_token(token, "application-fixture-secret").is_some()
                );
                *text = format!("jait_token=<token>;{rest}");
            } else if uuid::Uuid::parse_str(text).is_ok() {
                let next = format!("<id-{}>", ids.len());
                *text = ids.entry(text.clone()).or_insert(next).clone();
            } else if chrono::DateTime::parse_from_rfc3339(text).is_ok() {
                *text = "<time>".into();
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn persistent_account_session_restart_and_live_health_match_typescript() {
    let phases = json!([
        [
            {"method":"GET","path":"/health"},
            {"method":"GET","path":"/api/sessions"},
            {"method":"POST","path":"/api/auth/register","body":{"username":"alice","password":"short"}},
            {"method":"POST","path":"/api/auth/register","body":{"username":"alice","password":"fixture password"}},
            {"method":"GET","path":"/api/auth/me","cookie":true},
            {"method":"POST","path":"/api/sessions","auth":true,"body":{"name":"Native workflow"}},
            {"method":"GET","path":"/health"},
            {"method":"GET","path":"/api/sessions?status=active","auth":true}
        ],
        [
            {"method":"GET","path":"/health"},
            {"method":"GET","path":"/api/auth/me","cookie":true},
            {"method":"POST","path":"/api/auth/login","body":{"username":"alice","password":"wrong password"}},
            {"method":"POST","path":"/api/auth/login","body":{"username":"alice","password":"fixture password"}},
            {"method":"GET","path":"/api/sessions/$session","auth":true},
            {"method":"DELETE","path":"/api/sessions/$session","auth":true},
            {"method":"GET","path":"/health"},
            {"method":"GET","path":"/api/sessions?status=active","auth":true}
        ]
    ]);
    let driver_work = work();
    let input = json!({"version":1,"calls":[{"op":"nativeapplication.lifecycle","phases":phases}]});
    let mut reference = tokio::task::spawn_blocking(move || {
        internal_driver::call(&root(), &driver_work, input, &|| false).unwrap()[0].clone()
    })
    .await
    .unwrap();
    let native_work = work();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .unwrap();
    let mut token = String::new();
    let mut cookie = String::new();
    let mut session = String::new();
    let mut results = vec![];
    for phase in phases.as_array().unwrap() {
        let (base, shutdown, task) = start(&native_work).await;
        for step in phase.as_array().unwrap() {
            let method =
                reqwest::Method::from_bytes(step["method"].as_str().unwrap().as_bytes()).unwrap();
            let path = step["path"].as_str().unwrap().replace("$session", &session);
            let mut request = client
                .request(method, format!("{base}{path}"))
                .header("host", "fixture.local")
                .header("connection", "close");
            if step["auth"] == true {
                request = request.bearer_auth(&token);
            }
            if step["cookie"] == true {
                request = request.header("cookie", &cookie);
            }
            if let Some(body) = step.get("body") {
                request = request.json(body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let cookies: Vec<String> = response
                .headers()
                .get_all("set-cookie")
                .iter()
                .map(|value| value.to_str().unwrap().to_owned())
                .collect();
            if let Some(value) = cookies.first() {
                cookie = value.split(';').next().unwrap().into();
            }
            let raw = response.text().await.unwrap();
            let body: Value = serde_json::from_str(&raw).unwrap_or(json!(raw));
            if let Some(value) = body["access_token"].as_str() {
                token = value.into();
            }
            if status == 201 {
                session = body["id"].as_str().unwrap().into();
            }
            results.push(json!({"status":status,"body":body,"cookies":cookies}));
        }
        shutdown.send(()).unwrap();
        task.await.unwrap();
    }
    // Health follows live writes and persistent restart; deleted sessions are not active.
    assert_eq!(results[0]["body"]["hasUsers"], false);
    assert_eq!(results[6]["body"]["sessions"], 1);
    assert_eq!(results[8]["body"]["sessions"], 1);
    assert_eq!(results[8]["body"]["hasUsers"], true);
    assert_eq!(results[14]["body"]["sessions"], 0);
    let mut native = json!(results);
    normalize(&mut native, &mut HashMap::new());
    normalize(&mut reference, &mut HashMap::new());
    fs::write(
        native_work.join("normalized-native.json"),
        serde_json::to_vec_pretty(&native).unwrap(),
    )
    .unwrap();
    fs::write(
        native_work.join("normalized-reference.json"),
        serde_json::to_vec_pretty(&reference).unwrap(),
    )
    .unwrap();
    assert_eq!(native, reference);
    // Reopen the actual native database through the production TypeScript services.
    let reopen_work = work();
    let reopen_request = json!({"version":1,"calls":[{
        "op":"nativeapplication.reopen","database":native_work.join("application.sqlite")
    }]});
    let reopened = tokio::task::spawn_blocking(move || {
        internal_driver::call(&root(), &reopen_work, reopen_request, &|| false).unwrap()[0].clone()
    })
    .await
    .unwrap();
    assert_eq!(
        reopened,
        json!({"users":1,"username":"alice","active":0,
        "sessions":[{"status":"deleted","name":"Native workflow"}]})
    );
}

#[tokio::test]
async fn invalid_configuration_cannot_create_state_or_bind_publicly() {
    let directory = work();
    let invalid = directory.join("not-created").join("application.sqlite");
    let mut settings = config(&directory);
    settings.database_path = invalid.clone();
    settings.jwt_secret = " \t".into();
    assert!(
        Application::bind(GatewayConfig::default(), settings)
            .await
            .is_err()
    );
    assert!(!invalid.exists());
    let mut settings = config(&directory);
    settings.database_path = invalid.clone();
    assert!(
        Application::bind(
            GatewayConfig {
                address: "0.0.0.0:0".parse().unwrap(),
                allow_non_loopback: false,
            },
            settings
        )
        .await
        .is_err()
    );
    assert!(!invalid.exists());
    for fields in [
        vec![("JAIT_RUST_APPLICATION", "yes")],
        vec![("JAIT_RUST_APPLICATION", "1")],
        vec![
            ("JAIT_RUST_APPLICATION", "1"),
            ("JAIT_RUST_DB", "relative.sqlite"),
        ],
    ] {
        assert!(
            ApplicationConfig::from_lookup(|key| fields
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string()))
            .is_err()
        );
    }
    assert!(ApplicationConfig::from_lookup(|_| None).unwrap().is_none());
    // Disabled mode ignores credentials and paths rather than opening host defaults.
    assert!(
        ApplicationConfig::from_lookup(|key| (key == "JWT_SECRET").then(|| "unused".into()))
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn storage_failure_reports_unhealthy_without_leaking_database_error() {
    let directory = work();
    let (base, shutdown, task) = start(&directory).await;
    let db = db::open_database(&directory.join("application.sqlite")).unwrap();
    db.execute_batch("DROP TABLE sessions").unwrap();
    let response = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap()
        .get(format!("{base}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"healthy":false})
    );
    drop(db);
    shutdown.send(()).unwrap();
    task.await.unwrap();
}

#[tokio::test]
async fn native_history_tool_previews_match_typescript_and_keep_full_details() {
    let directory = work();
    let app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        config(&directory),
    )
    .await
    .unwrap();
    let (base, stop, task) = serve_application(app);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registration: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"history-owner","password":"history-fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let created_session = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({"name":"History fixture"}))
        .send()
        .await
        .unwrap();
    let status = created_session.status().as_u16();
    let session: Value = created_session.json().await.unwrap();
    assert_eq!(status, 201, "{session}");
    let session = session["id"].as_str().unwrap();
    let bulky = "🌱 output\n".repeat(450);
    let calls = json!([
        {"callId":"large","status":"success","tool":"Run \u{feff}mcp__jait__example_export",
         "args":{"arguments":{"path":"report.txt","body":bulky}},"streamingOutput":bulky,"streamingArgs":bulky,
         "data":{"privateBody":bulky,"destinationLinks":[{"href":"/threads","label":"Threads"}]}},
        {"callId":"near-limit","status":"success","tool":"terminal.run","output":"a".repeat(4070)},
        {"callId":"within-limit","status":"success","tool":"terminal.run","output":"a".repeat(4066)},
        {"callId":"wrapper","status":"success","tool":"provider_tool",
         "args":{"server":"\u{feff}jait\u{feff}","tool":"browser_snapshot"},"output":bulky},
        {"callId":"image","status":"success","tool":"file.read",
         "args":{"arguments":{"path":"capture.webp\u{feff}next"}},"output":bulky},
        {"callId":"edit","status":"success","tool":"mcp__jait__file_patch",
         "args":{"path":"src/main.rs","old_string":bulky,"new_string":"replacement"},"output":bulky},
        {"callId":"pending","status":"pending","tool":"terminal.run","output":bulky},
        {"callId":"wrapped-command","status":"success","tool":"execute",
         "args":{"ServerName":"jait_core","ToolName":"jait_terminal",
                 "Arguments":{"command":format!("echo start && {bulky}"),"terminalId":"term-1"}},"output":bulky},
        {"callId":"wrapped-todo","status":"success","tool":"execute",
         "args":{"ServerName":"jait_core","ToolName":"todo",
                 "Arguments":{"todoList":[{"id":1,"title":bulky,"status":"in-progress"}]}},"output":bulky},
    ]);
    {
        let db = db::open_database(&config(&directory).database_path).unwrap();
        let created = "2026-07-14T11:00:00.000Z";
        db.execute("INSERT INTO messages(id,session_id,role,content,tool_calls,created_at) VALUES ('history-row',?1,'assistant','Output',?2,?3)",
            rusqlite::params![session,calls.to_string(),created]).unwrap();
    }
    let url = format!("{base}/api/sessions/{session}/messages");
    let response = client
        .get(&url)
        .bearer_auth(token)
        .header("Accept", "application/vnd.jait.chat-history-summary+json")
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    let summary: Value = response.json().await.unwrap();
    assert_eq!(status, 200, "{summary}");
    assert_eq!(headers["cache-control"], "private, no-store");
    let work_dir = work();
    // Keep the full-size tools, including both threshold cases. Each reference
    // request has a 64 KiB limit and the summaries are independent.
    let groups = calls.as_array().unwrap().clone();
    let expected = tokio::task::spawn_blocking(move || {
        let mut previews = Vec::new();
        for (index, group) in groups.chunks(4).enumerate() {
            let step =
                json!({"version":1,"calls":[{"op":"nativehistory.toolPreview","tools":group}]});
            let batch =
                internal_driver::call(&root(), &work_dir.join(index.to_string()), step, &|| false)
                    .unwrap();
            let results = batch[0].as_array().unwrap();
            assert_eq!(results.len(), group.len());
            previews.extend_from_slice(results);
        }
        Value::Array(previews)
    })
    .await
    .unwrap();
    let tool_calls = &summary["messages"][0]["toolCalls"];
    assert_eq!(
        tool_calls.as_array().unwrap().len(),
        expected.as_array().unwrap().len()
    );
    for (actual, expected) in tool_calls
        .as_array()
        .unwrap()
        .iter()
        .zip(expected.as_array().unwrap())
    {
        assert_eq!(actual["callId"], expected["callId"]);
        for field in [
            "args",
            "output",
            "data",
            "streamingOutput",
            "streamingArgs",
            "detailsDeferred",
        ] {
            assert_eq!(
                actual.get(field),
                expected.get(field),
                "{} field {field}",
                expected["callId"]
            );
        }
    }
    assert_eq!(tool_calls[1]["detailsDeferred"], true);
    assert_eq!(tool_calls[2]["detailsDeferred"], true);
    let detail_url = format!("{url}/history-row/tool-call?callId=large");
    let response = client
        .get(&detail_url)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let detail: Value = response.json().await.unwrap();
    assert_eq!(detail["toolCall"], calls[0]);
    assert_eq!(client.get(&detail_url).send().await.unwrap().status(), 401);
    stop.send(()).unwrap();
    task.await.unwrap();
}

#[test]
fn recorded_changes_match_reference_and_expose_public_field_names_only() {
    use jait_gateway::services::audit::AuditWriter;

    let db = db::open_database(Path::new(":memory:")).unwrap();
    db::migrate_database(&db).unwrap();
    let seventy = format!("a{}", "1".repeat(64));
    let long_field = format!("a{}", "1".repeat(63));
    let effect = format!(
        r#"{{"kind":"old","kind":"jait-change","fields":["label","api_keys","{long_field}","label"],"private":"\ud800"}}"#
    );
    let inputs = [
        ("valid", "session", "tool.result", "completed", effect),
        (
            "empty",
            "session",
            "tool.result",
            "completed",
            r#"{"kind":"jait-change","fields":[]}"#.to_owned(),
        ),
        (
            "other-session",
            "another",
            "tool.result",
            "completed",
            r#"{"kind":"jait-change","fields":["token"]}"#.to_owned(),
        ),
        (
            "type",
            "session",
            "tool.call",
            "completed",
            r#"{"kind":"jait-change","fields":["token"]}"#.to_owned(),
        ),
        (
            "status",
            "session",
            "tool.result",
            "failed",
            r#"{"kind":"jait-change","fields":["token"]}"#.to_owned(),
        ),
        (
            "field-case",
            "session",
            "tool.result",
            "completed",
            r#"{"kind":"jait-change","fields":["Label"]}"#.to_owned(),
        ),
        (
            "field-newline",
            "session",
            "tool.result",
            "completed",
            r#"{"kind":"jait-change","fields":["label\n"]}"#.to_owned(),
        ),
        (
            "field-size",
            "session",
            "tool.result",
            "completed",
            json!({"kind":"jait-change","fields":[seventy]}).to_string(),
        ),
        (
            "field-integer",
            "session",
            "tool.result",
            "completed",
            r#"{"kind":"jait-change","fields":[12]}"#.to_owned(),
        ),
        (
            "missing-fields",
            "session",
            "tool.result",
            "completed",
            r#"{"kind":"jait-change"}"#.to_owned(),
        ),
        (
            "corrupt",
            "session",
            "tool.result",
            "completed",
            "{".to_owned(),
        ),
    ];
    let timestamp = "2026-12-01T04:05:06.789Z";
    let mut setup = String::new();
    let mut steps = Vec::new();
    for (id, session, action, status, effect) in &inputs {
        let tool = (*id != "empty").then_some("settings.update");
        let query = "INSERT INTO audit_log (id,timestamp,session_id,action_id,action_type,status,tool_name,side_effects) VALUES (?1,?2,?3,?1,?4,?5,?6,?7)";
        db.execute(
            query,
            rusqlite::params![id, timestamp, session, action, status, tool, effect],
        )
        .unwrap();
        // All literals here come from the disposable fixture, including the JSON text.
        let quoted_effect = effect.replace('\'', "''");
        let tool = tool.map_or("NULL", |_| "'settings.update'");
        setup.push_str(&format!("INSERT INTO audit_log (id,timestamp,session_id,action_id,action_type,status,tool_name,side_effects) VALUES ('{id}','{timestamp}','{session}','{id}','{action}','{status}',{tool},'{quoted_effect}');"));
        steps.push(json!({"op":"change","sessionId":"session","id":id}));
    }
    steps.push(json!({"op":"change","sessionId":"another","id":"valid"}));
    let call = json!({"op":"nativeaudit.run","seed":setup,"steps":steps});
    let expected = internal_driver::call(
        &root(),
        &work(),
        json!({"version":1,"calls":[call]}),
        &|| false,
    )
    .unwrap()[0]
        .clone();
    let writer = AuditWriter::new(&db);
    let actual = steps
        .iter()
        .map(|step| {
            let result = writer
                .get_recorded_change(
                    step["sessionId"].as_str().unwrap(),
                    step["id"].as_str().unwrap(),
                )
                .unwrap();
            serde_json::to_value(result).unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(json!(actual), expected["results"]);
    assert_eq!(
        actual[0],
        json!({"tool":"settings.update","timestamp":timestamp,"fields":["label","api_keys",long_field,"label"]})
    );
    assert_eq!(
        actual[1],
        json!({"tool":null,"timestamp":timestamp,"fields":[]})
    );
    assert!(actual[2..].iter().all(Value::is_null));
}

#[tokio::test]
async fn decision_tool_uses_owned_settings_and_pools_repeated_calls_through_http() {
    use axum::{Json, Router, http::HeaderMap, routing::post};
    use std::sync::{Arc, Mutex};

    let calls = Arc::new(Mutex::new(Vec::new()));
    let model = Router::new().route(
        "/v1/chat/completions",
        post({
            let calls = Arc::clone(&calls);
            move |headers: HeaderMap, Json(body): Json<Value>| async move {
                let allowed = headers
                    .get("authorization")
                    .is_some_and(|h| h == "Bearer decision-test-key");
                calls.lock().unwrap().push((allowed, body));
                let answers = json!({"answers":{"q":{"type":"noul","noul":0.75}}});
                Json(json!({"choices":[{"message":{"content":answers.to_string()}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let (base, stop, task) = start(&work()).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let auth: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"decision-owner","password":"decision-fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = auth["access_token"].as_str().unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let input = json!({"tool":"decision.evaluate","sessionId":session["id"],"input":{
        "state":"Two independent examples agree","questions":[{"id":"q","type":"noul","instructions":"Is the evidence consistent?"}]
    }});
    let call = || {
        client
            .post(format!("{base}/api/tools/execute"))
            .bearer_auth(token)
            .json(&input)
            .send()
    };
    let first: Value = call()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first["data"]["code"], "not_configured", "{first}");
    assert!(calls.lock().unwrap().is_empty());
    let settings = client.patch(format!("{base}/api/auth/settings")).bearer_auth(token).json(&json!({"api_keys":{
        "SYSTEM_ONE_BASE_URL":endpoint,"SYSTEM_ONE_MODEL":"decision-fixture","SYSTEM_ONE_API_KEY":"decision-test-key",
    }})).send().await.unwrap();
    assert_eq!(settings.status(), 200);
    for _ in 0..2 {
        let result: Value = call()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["data"]["model"], "decision-fixture");
        assert_eq!(result["data"]["answers"]["q"]["noul"], 0.75);
    }
    {
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert!(recorded[0].0);
        assert_eq!(recorded[0].1["model"], "decision-fixture");
        assert!(
            recorded[0].1["messages"]
                .to_string()
                .contains("Two independent examples agree")
        );
    }
    let invite: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let guest: Value = client.post(format!("{base}/api/auth/register")).json(&json!({
        "username":"decision-guest","password":"guest-fixture-password","invitation":invite["invitation"],
    })).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let guest_token = guest["access_token"].as_str().unwrap();
    let foreign = client
        .post(format!("{base}/api/tools/execute"))
        .bearer_auth(guest_token)
        .json(&input)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
    let guest_session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(guest_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut guest_input = input.clone();
    guest_input["sessionId"] = guest_session["id"].clone();
    let unconfigured: Value = client
        .post(format!("{base}/api/tools/execute"))
        .bearer_auth(guest_token)
        .json(&guest_input)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        unconfigured["data"]["code"], "not_configured",
        "{unconfigured}"
    );
    assert_eq!(calls.lock().unwrap().len(), 1);
    client
        .patch(format!("{base}/api/auth/settings"))
        .bearer_auth(token)
        .json(&json!({"disabled_tools":["decision.evaluate"]}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let denied: Value = call()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(denied.to_string().contains("disabled"));
    assert_eq!(calls.lock().unwrap().len(), 1);
    stop.send(()).unwrap();
    task.await.unwrap();
    model_task.abort();
}

#[tokio::test]
async fn chat_reuses_provider_catalogue_limits_without_a_chat_path_probe() {
    use axum::{
        Json, Router,
        response::IntoResponse,
        routing::{get, post},
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    let catalogues = Arc::new(AtomicUsize::new(0));
    let requests = Arc::new(AtomicUsize::new(0));
    let model = Router::new()
        .route("/v1/models", get({
            let catalogues = Arc::clone(&catalogues);
            move || async move {
                catalogues.fetch_add(1, Ordering::SeqCst);
                Json(json!({"data":[{"id":"fixture-model","context_length":256000,"max_model_len":131072}]}))
            }
        }))
        .route("/v1/chat/completions", post({
          let requests = Arc::clone(&requests);
          move |Json(body): Json<Value>| {
            let requests = Arc::clone(&requests);
            async move {
            if body["stream"] == true && requests.fetch_add(1, Ordering::SeqCst) == 0 {
                return (axum::http::StatusCode::UNPROCESSABLE_ENTITY, Json(json!({"error":{
                    "message":"Maximum model context length is 65,536. The prompt contains 98,304 input tokens."
                }}))).into_response();
            }
            if body["stream"] == true {
                ([ ("content-type", "text/event-stream") ], concat!(
                   "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"A fixture answer.\"},\"finish_reason\":\"stop\"}]}\n\n",
                   "data: [DONE]\n\n"
                )).into_response()
            } else {
                Json(json!({"choices":[{"message":{"content":"Fixture complete"}}]})).into_response()
            }
          }
        }}));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let directory = work();
    let app = Application::bind_with_settings_chat(
        GatewayConfig {
            address: "127.0.0.1:0".parse().unwrap(),
            allow_non_loopback: false,
        },
        config(&directory),
    )
    .await
    .unwrap();
    let (base, stop, task) = serve_application(app);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let auth: Value = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({"username":"catalogue-owner","password":"catalogue-fixture-password"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = auth["access_token"].as_str().unwrap();
    client.patch(format!("{base}/api/auth/settings")).bearer_auth(token).json(&json!({
        "api_keys":{"OPENAI_BASE_URL":endpoint,"OPENAI_API_KEY":"catalogue-fixture-key"}, "selected_model":"fixture-model",
    })).send().await.unwrap().error_for_status().unwrap();
    let session: Value = client
        .post(format!("{base}/api/sessions"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let list: Value = client
        .get(format!("{base}/api/providers/jait/models"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        list["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == "fixture-model"),
        "{list}"
    );
    // Both windows must fit the current system prompt and tool definitions
    // before the model can reject the first request with its actual limit.
    for (content, limit) in [
        ("Use the configured model", 131_072),
        ("Use the observed limit", 65_536),
    ] {
        let stream = client
            .post(format!("{base}/api/chat"))
            .bearer_auth(token)
            .json(&json!({
                "sessionId":session["id"],"content":content,
            }))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap();
        let usage = stream
            .lines()
            .filter_map(|line| line.strip_prefix("data: "))
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|frame| frame["type"] == "context_usage")
            .unwrap_or_else(|| panic!("{stream}"));
        assert_eq!(usage["limit"], limit, "{stream}");
        assert_eq!(
            stream.contains("A fixture answer."),
            limit == 65_536,
            "{stream}"
        );
        if limit == 131_072 {
            let id = session["id"].as_str().unwrap();
            let history: Value = client
                .get(format!("{base}/api/sessions/{id}/messages"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(history["messages"][0]["content"], content, "{history}");
            assert_eq!(
                history["messages"][1]["segments"][0]["type"], "error",
                "{history}"
            );
        }
    }
    assert_eq!(catalogues.load(Ordering::SeqCst), 1);
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    stop.send(()).unwrap();
    task.await.unwrap();
    model_task.abort();
}
