//! Repository routes through the production binary.
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch("move-trust", "isolated-repos-secret", |directory, _| {
            std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        })
    }
}
#[tokio::test]
async fn session_move_trust_and_project_search_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username":name, "password":"owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;
    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let trust_read = method == M::GET && path.starts_with("/api/trust/levels/");
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            if trust_read {
                assert_eq!(response.headers()["cache-control"], "private, no-store");
            }
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    // Session move: validation, ownership, no-op and real move.
    let (_, project) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title":"Searchable Zebra"})),
    )
    .await;
    let pid = project["id"].as_str().unwrap().to_owned();
    let (status, session) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap().to_owned();
    let path = format!("/api/sessions/{id}/move");
    let (status, body) = call(
        M::POST,
        path.clone(),
        owner.clone(),
        Some(json!({"projectId": 5})),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    let (status, _) = call(
        M::POST,
        path.clone(),
        other.clone(),
        Some(json!({"projectId": null})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::POST,
        path.clone(),
        owner.clone(),
        Some(json!({"projectId": "missing"})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, body) = call(
        M::POST,
        path.clone(),
        owner.clone(),
        Some(json!({"projectId": null})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], false, "{body}");

    let (status, settings) = call(
        M::PATCH,
        "/api/auth/settings".into(),
        owner.clone(),
        Some(json!({"selected_model": "account-only-model"})),
    )
    .await;
    assert_eq!(status, 200, "{settings}");
    let state_path = format!("/api/sessions/{id}/state");
    let (status, state) = call(
        M::PATCH,
        state_path.clone(),
        owner.clone(),
        Some(json!({
            "chat.provider": "unregistered-provider",
            "chat.cliModels": {"unregistered-provider": "old-model"},
        })),
    )
    .await;
    assert_eq!(status, 200, "{state}");
    let (status, body) = call(
        M::POST,
        path.clone(),
        owner.clone(),
        Some(json!({"projectId": pid})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["moved"], true, "{body}");
    assert_eq!(body["toProjectId"], pid.as_str(), "{body}");
    let (status, state) = call(M::GET, state_path, owner.clone(), None).await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["chat.provider"], "jait");
    assert_eq!(
        state["chat.cliModels"],
        json!({"unregistered-provider": "old-model", "jait": null}),
        "moving must leave the model unset when the chat has no saved Jait model"
    );
    let (_, listed) = call(
        M::GET,
        format!("/api/projects/{pid}/sessions"),
        owner.clone(),
        None,
    )
    .await;
    assert!(listed.to_string().contains(&id), "{listed}");
    let (_, other_project) = call(
        M::POST,
        "/api/projects".into(),
        other.clone(),
        Some(json!({"title":"Theirs"})),
    )
    .await;
    let opid = other_project["id"].as_str().unwrap().to_owned();
    let (status, _) = call(
        M::POST,
        path.clone(),
        owner.clone(),
        Some(json!({"projectId": opid})),
    )
    .await;
    assert_eq!(status, 404);

    // A repeated destination must neither detach the chat nor file it under a project.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let stored_project = || {
        db.query_row(
            "SELECT project_id FROM sessions WHERE id = ?1",
            [&id],
            |row| row.get::<_, Option<String>>(0),
        )
        .unwrap()
    };
    let move_raw = |body: String| {
        client
            .post(url(&path))
            .bearer_auth(&owner)
            .header("content-type", "application/json")
            .body(body)
    };
    assert_eq!(stored_project().as_deref(), Some(pid.as_str()));
    let detach = format!(r#"{{"projectId":"{pid}","project\u0049d":null}}"#);
    let rejected = move_raw(detach).send().await.unwrap();
    assert_eq!(rejected.status(), 400);
    assert_eq!(
        rejected.json::<Value>().await.unwrap()["code"],
        "FST_ERR_CTP_INVALID_JSON_BODY"
    );
    assert_eq!(stored_project().as_deref(), Some(pid.as_str()));

    let detached = move_raw(r#"{"projectId":null}"#.into())
        .send()
        .await
        .unwrap();
    assert_eq!(detached.status(), 200);
    assert_eq!(stored_project(), None);
    let attach = format!(r#"{{"projectId":null,"projectId":"{pid}"}}"#);
    let rejected = move_raw(attach).send().await.unwrap();
    assert_eq!(rejected.status(), 400);
    assert_eq!(stored_project(), None);

    let nested =
        format!(r#"{{"metadata":{{"projectId":null,"projectId":"ignored"}},"projectId":"{pid}"}}"#);
    let moved = move_raw(nested).send().await.unwrap();
    assert_eq!(moved.status(), 200);
    assert_eq!(stored_project().as_deref(), Some(pid.as_str()));

    // Project search is owner-scoped.
    let (status, found) = call(
        M::GET,
        "/api/projects/search?q=Zebra".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{found}");
    assert!(found.to_string().contains(&pid), "{found}");
    let (_, found) = call(
        M::GET,
        "/api/projects/search?q=Zebra".into(),
        other.clone(),
        None,
    )
    .await;
    assert!(!found.to_string().contains(&pid), "{found}");
    let (_, found) = call(
        M::GET,
        "/api/projects/search?q=".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(found["projects"], json!([]), "{found}");

    for (query, token, expected) in [
        ("q=%20Zebra%20", Some(&owner), 200),
        ("q=Zebra&q=Zebra", Some(&owner), 200),
        ("q=Zebra&%71=Zebra", Some(&owner), 200),
        ("q=%20", Some(&owner), 200),
        ("search=Zebra", Some(&owner), 200),
        ("q=Zebra", None, 401),
    ] {
        for method in [M::GET, M::HEAD] {
            let path = format!("/api/projects/search?{query}");
            let mut request = client.request(method.clone(), url(&path));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            if method == M::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if expected == 200 {
                let body = response.json::<Value>().await.unwrap();
                if query == "q=%20Zebra%20" {
                    assert!(body.to_string().contains(&pid));
                } else {
                    assert_eq!(body, json!({"projects":[],"personalSessions":[]}));
                }
            }
        }
    }

    // Trust level read and reset.
    let detail = "/api/trust/levels/file.write";
    let denied = client.get(url(detail)).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    let denial = denied.json::<Value>().await.unwrap();
    for field in [
        "actionType",
        "approvedCount",
        "revertedCount",
        "currentLevel",
    ] {
        assert!(denial.get(field).is_none());
    }
    assert!(!denial.to_string().contains("file.write"));
    let (status, state) = call(
        M::GET,
        "/api/trust/levels/file.write".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["actionType"], "file.write");
    let (status, state) = call(
        M::POST,
        "/api/trust/levels/file.write/reset".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(
        state,
        json!({"actionType":"file.write","approvedCount":0,"revertedCount":0,"currentLevel":0})
    );
    let (status, updated) = call(M::GET, detail.into(), other, None).await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated, state);
}
