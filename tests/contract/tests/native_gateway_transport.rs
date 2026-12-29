//! Crypto startup replacement evidence for the Node-only crypto-polyfill.ts.
//! No Rust polyfill is needed: the canonical JWT implementation is ready before
//! the gateway starts, without a Tokio runtime or global initialization call.
use jait_gateway::security::{http_auth, preview_token};

#[test]
fn native_crypto_is_ready_without_gateway_or_runtime_initialization() {
    // Execute on ordinary OS threads to exercise simultaneous first use. The
    // Rust test harness starts a fresh executable for this focused target.
    let workers: Vec<_> = (0..8)
        .map(|index| {
            std::thread::spawn(move || {
                let user = http_auth::AuthUser {
                    id: format!("crypto-startup-{index}"),
                    username: "資料 🦀".into(),
                };
                let secret = format!("private-test-key-{index}");
                let now = 1_700_000_000;
                let token = http_auth::sign_auth_token_at(&user, &secret, now).unwrap();
                let verified = http_auth::verify_auth_token_at(&token, &secret, now)
                    .expect("HS256 available on first use");
                assert_eq!(verified, user);
                assert!(http_auth::verify_auth_token_at(&token, "wrong-key", now).is_none());
                assert!(
                    http_auth::verify_auth_token_at(&token, &secret, now + 366 * 24 * 60 * 60)
                        .is_none()
                );

                let preview =
                    preview_token::sign_preview_token_at(&user.id, "preview:startup", &secret, now)
                        .unwrap();
                assert_eq!(
                    preview_token::verify_preview_token_at(
                        &preview,
                        "preview:startup",
                        &secret,
                        now
                    )
                    .as_deref(),
                    Some(user.id.as_str())
                );
                assert!(
                    preview_token::verify_preview_token_at(
                        &preview,
                        "preview:foreign",
                        &secret,
                        now
                    )
                    .is_none()
                );
                assert!(
                    preview_token::sign_preview_token_at(&user.id, "preview:startup", "", now)
                        .is_err()
                );
            })
        })
        .collect();
    for worker in workers {
        worker
            .join()
            .expect("crypto worker completes without startup dependency");
    }
}

use jait_gateway::runtime::api_contracts as wire;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

fn round_trip<T: DeserializeOwned + Serialize>(value: Value) {
    let native: T = serde_json::from_value(value.clone()).expect("shared wire fixture decodes");
    assert_eq!(serde_json::to_value(native).unwrap(), value);
}

#[test]
fn shared_api_request_and_response_shapes_preserve_omission_and_null() {
    round_trip::<wire::ProviderInfo>(json!({
        "id":"codex-account","name":"Codex","description":"CLI",
        "available":true,"modes":["supervised","full-access"],
        "auth":{"login":true,"logout":true,"deviceCode":false,"authenticated":null},
        "update":{"currentVersion":"1","latestVersion":"2","updateAvailable":true,"checkedAt":"now"},
        "nodeId":"gateway"
    }));
    round_trip::<wire::ProviderLoginResult>(json!({
        "ok":true,"status":"started","providerId":"codex","message":"Ready",
        "verificationUri":"https://example.invalid","requiresCodeInput":false
    }));
    round_trip::<wire::ProviderLogoutResult>(json!({
        "ok":true,"status":"completed","providerId":"codex","message":"Done"
    }));
    round_trip::<wire::ProviderModelInfo>(json!({
        "id":"model","name":"Model","supportedReasoningEfforts":[
            {"reasoningEffort":"high"},{"reasoningEffort":"low","description":"Fast"}
        ],"pricing":{"promptPerMTok":0.0,"completionPerMTok":2.5}
    }));
    round_trip::<wire::ThreadActivity>(json!({
        "id":"a","threadId":"t","kind":"custom","summary":"summary","payload":null,"createdAt":"now"
    }));
    round_trip::<wire::CreateThreadParams>(json!({
        "title":"Review","providerId":"codex","kind":"delegation",
        "reasoningEffort":null,"skillIds":null,"prBaseBranch":null
    }));
    round_trip::<wire::UpdateThreadParams>(json!({
        "model":null,"workingDirectory":null,"branch":null,"skillIds":[],
        "status":"blocked","prNumber":12.0,"executionNodeId":null,
        "routingPlan":{"intent":"review","reason":"inspect","suggestedSkillIds":[],
                       "topology":"single","routedAt":"now"}
    }));
    round_trip::<wire::PlanTask>(json!({
        "id":"task","title":"Fix","description":"Fix issue","status":"proposed",
        "dependsOn":[],"skillCandidate":false
    }));
    round_trip::<wire::CreateRepoRequest>(json!({"name":"Repo","localPath":"/owned/repo"}));
    round_trip::<wire::UpdateRepoRequest>(json!({"deviceId":null,"strategy":null,"forgeUrl":""}));
    round_trip::<wire::CreateJaitTodoRequest>(json!({
        "message":"Review","dueDate":null,"sourceThreadId":null,"tags":[],
        "status":"in_progress","priority":"high"
    }));
    round_trip::<wire::UpdateJaitTodoRequest>(json!({"message":"","dueDate":null,"status":"done"}));

    // Canonical auth status is reused directly, not independently mirrored.
    let status = wire::ProviderAuthStatus {
        capabilities: jait_gateway::providers::provider_auth::ProviderAuthCapabilities {
            login: true,
            logout: false,
            device_code: true,
        },
        authenticated: None,
        detail: None,
        username: None,
        login_error: None,
    };
    assert_eq!(
        serde_json::to_value(status).unwrap(),
        json!({
            "login":true,"logout":false,"deviceCode":true,"authenticated":null
        })
    );
}

#[test]
fn api_contracts_reject_status_confusion_and_nonnullable_fields() {
    assert!(
        serde_json::from_value::<wire::ProviderLogoutResult>(json!({
            "ok":true,"status":"started","providerId":"p","message":""
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<wire::CreateRepoRequest>(json!({
            "name":"r","localPath":"/r","deviceId":null
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<wire::UpdateThreadParams>(json!({
            "runtimeMode":"guarded"
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<wire::ProviderModelInfo>(json!({
            "id":42,"name":"model"
        }))
        .is_err()
    );
    for value in ["supervised", "full-access"] {
        round_trip::<wire::RuntimeMode>(json!(value));
    }
    assert!(serde_json::from_value::<wire::RuntimeMode>(json!("guarded")).is_err());
    for value in ["draft", "active", "completed", "archived"] {
        round_trip::<wire::PlanStatus>(json!(value));
    }
    for value in ["proposed", "approved", "running", "completed", "skipped"] {
        round_trip::<wire::PlanTaskStatus>(json!(value));
    }
    for value in [
        "idle",
        "running",
        "completed",
        "error",
        "blocked",
        "interrupted",
    ] {
        round_trip::<wire::ThreadStatus>(json!(value));
    }
    assert!(serde_json::from_value::<wire::PlanStatus>(json!("executing")).is_err());
}

fn shared_wire_fixture() -> Value {
    let output = std::process::Command::new("bun")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["--no-env-file", "--no-install", "drivers/sharedwire.ts"])
        .output()
        .expect("run the shared API fixtures");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn login_terminal_and_private_status_match_shared_types() {
    use jait_gateway::providers::provider_auth::{
        AuthResult, DeviceAuthDetails, ProviderAuthCapabilities,
    };
    let ts = shared_wire_fixture();
    let result = AuthResult {
        ok: true,
        status: "started".into(),
        provider_id: "p".into(),
        message: "Ready".into(),
        details: DeviceAuthDetails {
            terminal_id: Some("terminal-1".into()),
            ..Default::default()
        },
        raw_output: None,
    };
    let wire = wire::ProviderLoginResult::try_from(result).unwrap();
    assert_eq!(json!(wire), ts["login"]);
    let mut invalid = ts["login"].clone();
    invalid["terminalId"] = Value::Null;
    assert!(serde_json::from_value::<wire::ProviderLoginResult>(invalid).is_err());

    let mut status = wire::ProviderAuthStatus {
        capabilities: ProviderAuthCapabilities {
            login: true,
            logout: false,
            device_code: false,
        },
        authenticated: None,
        username: None,
        detail: None,
        login_error: Some("Sign-in failed".into()),
    };
    assert!(status.login_finished());
    assert_eq!(json!(status), ts["auth"]);
    assert_eq!(
        json!(wire::ProviderAuthInfo::from(status.clone())),
        ts["picker"]
    );
    status.login_error = Some(String::new());
    assert!(!status.login_finished());
    status.login_error = None;
    status.authenticated = Some(false);
    assert!(!status.login_finished());
    status.authenticated = Some(true);
    assert!(status.login_finished());
    for mode in ts["modes"].as_array().unwrap() {
        round_trip::<wire::RuntimeMode>(mode.clone());
    }
    round_trip::<wire::CreateThreadParams>(ts["create"].clone());
    round_trip::<wire::UpdateThreadParams>(ts["update"].clone());
}

#[test]
fn plan_task_options_survive_shared_wire_and_durable_task_edits() {
    use jait_gateway::services::plans::{CreatePlan, PlanService};
    let ts = shared_wire_fixture();
    let mut task = ts["plan"].clone();
    for worker in ts["workers"].as_array().unwrap() {
        task["worker"] = worker.clone();
        round_trip::<wire::PlanTask>(task.clone());
    }
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE automation_plans(id TEXT PRIMARY KEY,repo_id TEXT,user_id TEXT,title TEXT,status TEXT,tasks TEXT,created_at TEXT,updated_at TEXT)").unwrap();
    let service = PlanService::with_time(&db, "2026-01-01T00:00:00Z");
    let plan = service
        .create(CreatePlan {
            repo_id: "repo".into(),
            title: "Plan".into(),
            user_id: Some("owner".into()),
            tasks: Some(vec![ts["plan"].clone()]),
        })
        .unwrap();
    assert_eq!(plan.tasks[0], ts["plan"]);
    let change = json!({"status":"running"});
    service
        .update_task(&plan.id, "task", change.as_object().unwrap())
        .unwrap()
        .unwrap();
    let stored = PlanService::new(&db).get(&plan.id).unwrap().unwrap();
    let mut expected = ts["plan"].clone();
    expected["status"] = json!("running");
    assert_eq!(stored.tasks[0], expected);
    round_trip::<wire::PlanTask>(stored.tasks[0].clone());
}

#[test]
fn malformed_worker_and_gate_shapes_are_rejected_without_coercion() {
    let ts = shared_wire_fixture();
    for (field, value) in [
        ("worker", json!({"kind":"acp"})),
        ("worker", json!({"kind":"jait","backend":"unknown"})),
        ("worker", json!({"kind":"agent","agentId":null})),
        ("resources", json!({"protectTests":"false"})),
        (
            "verification",
            json!([{"id":"a","label":"A","check":{"kind":"unknown"}}]),
        ),
        (
            "verification",
            json!([{"id":"j","label":"JSON","check":{"kind":"json","path":"p","schema":{"enum":[{}]}}}]),
        ),
        ("tools", json!([true])),
        ("timeoutSeconds", json!(null)),
        ("priority", json!("1")),
        ("maxAttempts", json!(false)),
    ] {
        let mut task = ts["plan"].clone();
        task[field] = value;
        assert!(
            serde_json::from_value::<wire::PlanTask>(task).is_err(),
            "{field}"
        );
    }
}
