use super::*;
use crate::{
    security::http_auth::{AuthUser, sign_auth_token},
    services::{
        background_command_monitor::BackgroundCommandMonitor,
        machines::tests::{db, enroll, ssh},
        user_secrets::UserSecretService,
    },
};
use axum::body::{Body, to_bytes};
use tower::ServiceExt;

const KEY: &str = "route-test-secret-at-least-thirty-two-bytes";

async fn send(app: &Router, owner: &str, path: &str, payload: Option<Value>) -> (u16, Value) {
    let mut builder = if payload.is_some() {
        axum::http::Request::post(path).header(header::CONTENT_TYPE, "application/json")
    } else {
        axum::http::Request::get(path)
    };
    if !owner.is_empty() {
        let token = sign_auth_token(
            &AuthUser {
                id: owner.to_owned(),
                username: owner.to_owned(),
            },
            KEY,
        )
        .unwrap();
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let req = builder
        .body(Body::from(
            payload.map(|v| v.to_string()).unwrap_or_default(),
        ))
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    if status == 200 && (path.starts_with("/api/machines") || path == "/api/secrets") {
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
    }
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let content = String::from_utf8_lossy(&bytes);
    assert!(!content.contains("private-fixture"));
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn machine_routes_authenticate_then_require_exact_owner_version_and_confirmation() {
    let gateway = Machines::new(
        auth::AuthState::new(db(), KEY.into()).unwrap(),
        UserSecretService::new("example"),
        Default::default(),
        BackgroundCommandMonitor::new(),
    );
    let app = router(gateway);
    let list = "/api/machines";
    let action = "/api/machines/actions";
    assert_eq!(send(&app, "", list, None).await.0, 401);
    let mut v = enroll(ssh());
    v["loginPassword"] = json!("private-fixture-ssh");
    v["adminPassword"] = json!("private-fixture-admin");
    v["config"]["policy"]["enabled"] = json!(false);
    assert_eq!(send(&app, "b", list, Some(v.clone())).await.0, 409);
    let mut invalid = v.clone();
    invalid["unknown"] = json!("private-fixture-hidden");
    assert_eq!(send(&app, "a", list, Some(invalid)).await.0, 400);
    let (status, saved) = send(&app, "a", list, Some(v)).await;
    assert_eq!(status, 200, "{saved}");
    let m = &send(&app, "a", list, None).await.1["machines"][0];
    assert_eq!(m["hasAdminPassword"], true);
    assert_eq!(m["hasLoginPassword"], true);
    assert_eq!(m["reason"], "Paused");
    assert_eq!(send(&app, "b", list, None).await.1["machines"], json!([]));
    let mut cmd = json!({"action":"maintain","version":saved["version"],"id":saved["id"],
        "maintenance":{"operation":"prepare","profile":"basics"},"confirm":false});
    assert_eq!(send(&app, "a", action, Some(cmd.clone())).await.0, 400);
    cmd["confirm"] = json!(true);
    // Disabled enrollment cannot reach a transport, even with owner confirmation.
    assert_eq!(send(&app, "a", action, Some(cmd)).await.0, 409);
    let forget = json!({"action":"forget","version":saved["version"],"id":saved["id"]});
    assert_eq!(send(&app, "b", action, Some(forget.clone())).await.0, 404);
    assert_eq!(send(&app, "a", action, Some(forget.clone())).await.0, 200);
    assert_eq!(send(&app, "a", action, Some(forget)).await.0, 404);
    assert_eq!(send(&app, "a", list, None).await.1["machines"], json!([]));
}

#[tokio::test]
async fn password_changes_stay_with_one_project_and_stale_edits_cannot_replace_them() {
    use crate::services::machines::{ADMIN, LOGIN};
    let auth = auth::AuthState::new(db(), KEY.into()).unwrap();
    let vault = UserSecretService::new("route-rotation-test");
    let app = router(Machines::new(
        auth.clone(),
        vault.clone(),
        Default::default(),
        BackgroundCommandMonitor::new(),
    ));
    let path = "/api/machines";
    let save = |value| send(&app, "a", path, Some(value));
    let mut entry = enroll(ssh());
    entry["config"]["policy"]["enabled"] = json!(false);
    entry["loginPassword"] = json!("private-fixture-login");
    entry["adminPassword"] = json!("private-fixture-admin");
    let (status, first) = save(entry.clone()).await;
    assert_eq!(status, 200);
    let mut other = entry.clone();
    other["config"]["projectId"] = json!("two");
    other["config"]["directory"] = json!("/srv/other");
    let (status, second) = save(other).await;
    assert_eq!(status, 200);
    assert_ne!(first["id"], second["id"]);

    let mut edit = json!({
        "id":first["id"], "version":first["version"], "config":entry["config"],
        "loginPassword":"private-fixture-replacement"
    });
    let (status, changed) = save(edit.clone()).await;
    assert_eq!(status, 200);
    assert_ne!(first["version"], changed["version"]);
    edit.as_object_mut().unwrap().remove("loginPassword");
    edit["clearAdmin"] = json!(true);
    assert_eq!(save(edit.clone()).await.0, 409);
    let listed = send(&app, "a", path, None).await.1;
    let machines = listed["machines"].as_array().unwrap();
    assert_eq!(machines.len(), 2);
    assert!(machines.iter().all(|m| m["hasAdminPassword"] == true));

    edit["version"] = changed["version"].clone();
    assert_eq!(save(edit).await.0, 200);
    auth.with_database(move |db| {
        let read = |record: &Value, kind: &str| {
            vault.machine_value(db, "a", kind, record["id"].as_str().unwrap())
        };
        assert_eq!(
            read(&first, LOGIN)?.as_deref(),
            Some("private-fixture-replacement")
        );
        assert!(read(&first, ADMIN)?.is_none());
        assert_eq!(
            read(&second, LOGIN)?.as_deref(),
            Some("private-fixture-login")
        );
        assert_eq!(
            read(&second, ADMIN)?.as_deref(),
            Some("private-fixture-admin")
        );
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn machine_credentials_cannot_be_submitted_to_generic_terminal_prompts() {
    use crate::{
        routes::secrets::SecretRoutes,
        services::input_requests::{SecretInput, SecretInputService},
    };
    let auth = auth::AuthState::new(db(), KEY.into()).unwrap();
    let vault = UserSecretService::new("test-machine-secret");
    let inputs = SecretInputService::default();
    let app = router(Machines::new(
        auth.clone(),
        vault.clone(),
        Default::default(),
        BackgroundCommandMonitor::new(),
    ))
    .merge(
        SecretRoutes {
            auth,
            secret_input: inputs.clone(),
            user_secrets: Some(vault),
        }
        .router(),
    );
    let mut entry = enroll(ssh());
    entry["config"]["policy"]["enabled"] = json!(false);
    entry["loginPassword"] = json!("private-fixture-login");
    entry["adminPassword"] = json!("private-fixture-admin");
    let (status, saved) = send(&app, "a", "/api/machines", Some(entry)).await;
    assert_eq!(status, 200);
    let list = "/api/secrets";
    assert_eq!(send(&app, "b", list, None).await.1["secrets"], json!([]));
    let (_, records) = send(&app, "a", list, None).await;
    let records = records["secrets"].as_array().unwrap();
    assert_eq!(records.len(), 2);
    for metadata in records {
        assert_eq!(metadata["key"], saved["id"]);
        assert!(metadata.get("value").is_none());
        let prompt = inputs
            .request_secret(SecretInput {
                session_id: "a-chat".into(),
                user_id: Some("a".into()),
                requested_by: Some("terminal.run".into()),
                title: "Terminal input required".into(),
                prompt: "Password:".into(),
                secret_type: Some(metadata["type"].as_str().unwrap().to_owned()),
                secret_key: Some(metadata["key"].as_str().unwrap().to_owned()),
                saved_secret_id: Some(metadata["id"].as_str().unwrap().to_owned()),
                ..Default::default()
            })
            .unwrap();
        let path = format!("/api/secrets/requests/{}/submit", prompt.id);
        let saved = Some(json!({"useSaved":true}));
        assert_eq!(send(&app, "b", &path, saved.clone()).await.0, 404);
        assert_eq!(send(&app, "a", &path, saved).await.0, 400);
        assert!(inputs.cancel(&prompt.id, Some("a")));
        assert!(prompt.result.await.unwrap().is_none());
    }
    // Ordinary terminal credentials keep their explicit, request-bound reuse.
    let (status, generic) = send(&app, "a", list, Some(json!({
        "key":"ordinary","label":"A terminal prompt","type":"terminal-password","value":"private-fixture-terminal"
    }))).await;
    assert_eq!(status, 201);
    let prompt = inputs
        .request_secret(SecretInput {
            session_id: "a-chat".into(),
            user_id: Some("a".into()),
            requested_by: Some("terminal.run".into()),
            title: "Terminal input required".into(),
            prompt: "Password:".into(),
            secret_type: Some("terminal-password".into()),
            secret_key: Some("ordinary".into()),
            saved_secret_id: Some(generic["secret"]["id"].as_str().unwrap().to_owned()),
            ..Default::default()
        })
        .unwrap();
    let path = format!("/api/secrets/requests/{}/submit", prompt.id);
    assert_eq!(
        send(&app, "a", &path, Some(json!({"useSaved":true})))
            .await
            .0,
        200
    );
    assert!(prompt.result.await.unwrap() == Some(json!("private-fixture-terminal")));
}
