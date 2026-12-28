use super::{Gateway, register_owner_and_foreign, scratch_dir};
use axum::{
    Json, Router,
    http::{Method, StatusCode, Uri},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::net::TcpListener;

async fn response_json(request: reqwest::RequestBuilder) -> Value {
    request
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

#[tokio::test]
async fn utcp_configured_connections_restore_reviewed_tools_for_the_saved_owner() {
    let dir = scratch_dir("utcp-configured-connections");
    let state = dir.join("state");
    let bootstrap_dir = dir.join("bootstrap");
    std::fs::create_dir(&state).unwrap();
    std::fs::create_dir(&bootstrap_dir).unwrap();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let bootstrap = Gateway::spawn_in(bootstrap_dir, state.clone(), &[]).await;
    let (owner, foreign) = register_owner_and_foreign(&http, &bootstrap.base).await;
    let me = response_json(
        http.get(format!("{}/api/auth/me", bootstrap.base))
            .bearer_auth(&owner),
    )
    .await;
    let owner_id = me["id"].as_str().unwrap();
    drop(bootstrap);

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let mut responses = BTreeMap::new();
    let mut selectors = Vec::new();
    let mut manuals = Vec::new();
    for (id, enabled, current_description) in [
        ("changed", true, "Changed ping"),
        ("disabled", false, "Reviewed ping"),
        ("approved", true, "Reviewed ping"),
    ] {
        let discovery = format!("/{id}/manual");
        let url = format!("{origin}{discovery}");
        let mut tool = json!({
            "description": "Reviewed ping",
            "inputs": {"properties": {}, "type": "object"},
            "name": format!("{id}.ping"),
            "outputs": {},
            "tags": [],
            "tool_call_template": {
                "call_template_type": "http", "http_method": "GET",
                "name": id, "url": format!("{origin}/{id}/ping"),
            },
        });
        // The small descriptor uses the TypeScript canonical field order.
        let digest = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&[&tool]).unwrap())
        );
        tool["name"] = json!("ping");
        tool["description"] = json!(current_description);
        responses.insert(
            discovery,
            json!({
                "utcp_version": "1.0.0", "manual_version": "1.0.0", "tools": [tool],
            }),
        );
        manuals.push(json!({
            "id": id, "name": id, "ownerId": owner_id, "enabled": enabled,
            "approvedToolDigest": digest, "vaultVariables": {},
            "callTemplate": {
                "call_template_type": "http", "http_method": "GET", "name": id, "url": url,
            },
        }));
        selectors.push(json!({
            "id": id, "ownerId": owner_id, "approvedToolDigest": digest, "url": url,
        }));
    }
    let requests = Arc::new(Mutex::new(Vec::new()));
    let recorded = requests.clone();
    let app = Router::new().fallback(move |method: Method, uri: Uri| {
        recorded.lock().unwrap().push(format!("{method} {uri}"));
        let response = responses.get(uri.path()).cloned();
        async move { response.map(Json).ok_or(StatusCode::NOT_FOUND) }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let path = state.join("utcp-manuals.json");
    let saved = json!({"manuals": manuals}).to_string();
    std::fs::write(&path, &saved).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    // Selector order differs from file order.
    selectors.reverse();
    let selector = json!({"manuals": selectors}).to_string();
    let gateway = Gateway::spawn_in(dir, state, &[("JAIT_RUST_UTCP_LOCAL_TOOLS", &selector)]).await;
    let url = |path: &str| format!("{}{path}", gateway.base);
    let session_for = async |token: &str| {
        response_json(
            http.post(url("/api/sessions"))
                .bearer_auth(token)
                .json(&json!({})),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let list_manuals = async |token: &str, session: &str| {
        let response = response_json(
            http.post(url("/api/tools/execute"))
                .bearer_auth(token)
                .json(&json!({
                    "tool": "utcp.list_manuals", "sessionId": session, "input": {"ownerId": owner_id},
                })),
        ).await;
        assert_eq!(response["ok"], true, "{response}");
        response["data"]["manuals"].as_array().unwrap().clone()
    };

    let owner_session = session_for(&owner).await;
    let listed = tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let manuals = list_manuals(&owner, &owner_session).await;
            if manuals
                .iter()
                .any(|row| row["id"] == "approved" && row["toolCount"] == 1)
            {
                break manuals;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("startup did not restore the approved tool");
    let outcomes: Vec<_> = listed
        .iter()
        .map(|row| {
            json!([
                row["id"],
                row["status"],
                row["toolCount"],
                row["reviewRequired"]
            ])
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            json!(["changed", "connected", 0, true]),
            json!(["disabled", "disconnected", 0, false]),
            json!(["approved", "connected", 1, false]),
        ]
    );
    assert!(
        list_manuals(&foreign, &session_for(&foreign).await)
            .await
            .is_empty()
    );

    let visible_tools = async |token: &str| {
        let response = response_json(http.get(url("/api/tools")).bearer_auth(token)).await;
        response["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|tool| tool["source"] == "utcp")
            .map(|tool| tool["name"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(visible_tools(&owner).await, [json!("utcp.approved.ping")]);
    assert!(visible_tools(&foreign).await.is_empty());
    assert_eq!(
        requests.lock().unwrap().as_slice(),
        ["GET /changed/manual", "GET /approved/manual",]
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), saved);
    server.abort();
}
