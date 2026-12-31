//! Session and project routes through the production binary, isolated by owner.
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch(
            "sessions-projects",
            "isolated-sessions-projects-secret",
            |directory, _| {
                std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
            },
        )
    }
}

#[tokio::test]
async fn session_creation_rejects_repeated_routing_fields() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let registration = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"matrix-owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let counts = || {
        db.query_row(
            "SELECT (SELECT count(*) FROM sessions), (SELECT count(*) FROM projects)",
            [],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
        )
        .unwrap()
    };
    let before = counts();
    let create = |body: &str| {
        client
            .post(format!("{}/api/sessions", gateway.base))
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(body.to_owned())
    };
    for body in [
        r#"{"projectId":null,"projectId":""}"#,
        r#"{"projectPath":"/fixture/first","projectPath":"/fixture/last"}"#,
        r#"{"nodeId":"gateway","nodeId":"gateway"}"#,
        r#"{"nodeId":null,"node\u0049d":"gateway"}"#,
    ] {
        let response = create(body).send().await.unwrap();
        assert_eq!(response.status(), 400, "{body}");
        assert_eq!(
            response.json::<Value>().await.unwrap()["code"],
            "FST_ERR_CTP_INVALID_JSON_BODY"
        );
        assert_eq!(counts(), before);
    }
    let accepted = create(r#"{"projectPath":"/fixture/single","nodeId":"gateway"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status(), 201);
    assert_eq!(counts(), (before.0 + 1, before.1 + 1));
}

#[tokio::test]
async fn sessions_and_projects_are_owned_through_the_binary() {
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
    // Health reflects the real database without requiring authentication.
    let health = client.get(url("/health")).send().await.unwrap();
    assert_eq!(health.status(), 200);
    let health: Value = health.json().await.unwrap();
    assert_eq!(health["healthy"], true);
    assert_eq!(health["hasUsers"], false);
    assert_eq!(health["sessions"], 0);
    assert!(health["schemaVersion"].as_u64().unwrap() > 0);
    let owner = register("owner", None).await;
    let health: Value = client
        .get(url("/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["hasUsers"], true);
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
            let private_read = method == reqwest::Method::GET
                && (path
                    .strip_prefix("/api/projects/")
                    .is_some_and(|id| !id.contains('/'))
                    || path.ends_with("/subtree")
                    || matches!(
                        path.split('?').next(),
                        Some(
                            "/api/sessions"
                                | "/api/projects/last-active"
                                | "/api/projects/archived"
                        )
                    ));
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            if private_read {
                assert_eq!(
                    response.headers()[reqwest::header::CACHE_CONTROL],
                    "private, no-store"
                );
            }
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    // Profile CRUD must remain scoped to the authenticated owner through the binary.
    let unauthenticated = client
        .get(url("/api/assistants/profiles"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), 401);
    let (status, created) = call(
        M::POST,
        "/api/assistants/profiles".into(),
        owner.clone(),
        Some(json!({"name":"Binary assistant", "systemPrompt":"Help", "enabledSkills":["one"]})),
    )
    .await;
    assert_eq!(status, 201, "{created}");
    let profile_id = created["profile"]["id"].as_str().unwrap();
    let path = format!("/api/assistants/profiles/{profile_id}");
    let (status, _) = call(M::GET, path.clone(), other.clone(), None).await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::PATCH,
        path.clone(),
        other.clone(),
        Some(json!({"name":"Stolen"})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, updated) = call(
        M::PATCH,
        path.clone(),
        owner.clone(),
        Some(json!({"name":"Updated"})),
    )
    .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["profile"]["name"], "Updated");
    let (_, profiles) = call(
        M::GET,
        "/api/assistants/profiles".into(),
        owner.clone(),
        None,
    )
    .await;
    assert!(
        profiles["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == profile_id)
    );
    let (status, _) = call(M::DELETE, path.clone(), other.clone(), None).await;
    assert_eq!(status, 404);
    let (status, _) = call(M::DELETE, path.clone(), owner.clone(), None).await;
    assert_eq!(status, 204);
    let (status, _) = call(M::GET, path, owner.clone(), None).await;
    assert_eq!(status, 404);

    // Sessions: create, list, get, patch, archive, delete, all owner-scoped.
    let (status, session) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let id = session["id"].as_str().unwrap().to_owned();
    let health: Value = client
        .get(url("/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health["sessions"], 1);
    let (status, list) = call(M::GET, "/api/sessions".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{list}");
    assert!(list.to_string().contains(&id), "{list}");
    let (status, other_list) = call(M::GET, "/api/sessions".into(), other.clone(), None).await;
    assert_eq!(status, 200);
    assert_eq!(other_list, json!({"sessions": [], "hasMore": false}));
    assert!(!other_list.to_string().contains(&id), "{other_list}");
    let (status, second) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 201, "{second}");
    let (status, page) = call(M::GET, "/api/sessions?limit=1".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{page}");
    assert_eq!(page["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(page["hasMore"], true);
    let first = &page["sessions"][0]["id"];
    assert!(first == &list["sessions"][0]["id"] || first == &second["id"]);
    let detail_path = format!("/api/sessions/{id}");
    for (path, token, expected) in [
        (detail_path.as_str(), Some(&owner), 200),
        (detail_path.as_str(), Some(&other), 404),
        (detail_path.as_str(), None, 401),
        ("/api/sessions/missing-session", Some(&owner), 404),
    ] {
        for method in [M::GET, M::HEAD] {
            let mut request = client.request(method.clone(), url(path));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{path}");
            assert_eq!(
                response.headers()[reqwest::header::CACHE_CONTROL],
                "private, no-store"
            );
            if method == M::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            }
        }
    }
    let (status, got) = call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
    assert_eq!(status, 200, "{got}");
    assert_eq!(got["id"], id.as_str());
    let (status, _) = call(M::GET, format!("/api/sessions/{id}"), other.clone(), None).await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::PATCH,
        format!("/api/sessions/{id}"),
        other.clone(),
        Some(json!({"name":"stolen"})),
    )
    .await;
    assert_eq!(status, 404);
    // Send raw JSON so the client cannot collapse repeated fields before the gateway sees them.
    let patch = |body: &str| {
        client
            .patch(url(&format!("/api/sessions/{id}")))
            .bearer_auth(&owner)
            .header("content-type", "application/json")
            .body(body.to_owned())
    };
    for body in [
        r#"{"name":"First","name":"Last"}"#,
        r#"{"fallbackName":"First","fallbackName":"Last"}"#,
        r#"{"name":"Side effect","nodeId":"absent","node\u0049d":"gateway"}"#,
        r#"{"provider":null,"provider":"jait"}"#,
        r#"{"model":"early","mod\u0065l":"late"}"#,
        r#"{"reasoningEffort":"high","reasoningEffort":"high"}"#,
    ] {
        let response = patch(body).send().await.unwrap();
        assert_eq!(response.status(), 400, "{body}");
        assert_eq!(
            response.json::<Value>().await.unwrap()["code"],
            "FST_ERR_CTP_INVALID_JSON_BODY"
        );
        let (status, saved) =
            call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
        assert_eq!(status, 200);
        assert_eq!(saved, got, "{body}");
    }
    let valid =
        patch(r#"{"name":"Valid","model":"top","metadata":{"model":"nested","model":"ignored"}}"#)
            .send()
            .await
            .unwrap();
    assert_eq!(valid.status(), 200);
    let (status, saved) = call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
    assert_eq!(status, 200);
    assert_eq!(saved["name"], "Valid");
    let metadata: Value = serde_json::from_str(saved["metadata"].as_str().unwrap()).unwrap();
    assert_eq!(metadata["chat"]["model"], "top");
    let (status, patched) = call(
        M::PATCH,
        format!("/api/sessions/{id}"),
        owner.clone(),
        Some(json!({"name":"Renamed"})),
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    let (_, got) = call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
    assert_eq!(got["name"], "Renamed", "{got}");
    let (status, _) = call(
        M::POST,
        format!("/api/sessions/{id}/archive"),
        other.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::DELETE,
        format!("/api/sessions/{id}"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, body) = call(
        M::DELETE,
        format!("/api/sessions/{id}"),
        owner.clone(),
        None,
    )
    .await;
    assert!(status == 200 || status == 204, "{status} {body}");
    // Deletion is soft, as in the Node gateway: the row stays and is marked deleted.
    let (_, got) = call(M::GET, format!("/api/sessions/{id}"), owner.clone(), None).await;
    assert_eq!(got["status"], "deleted", "{got}");

    // Projects: create, list, get, patch, delete, all owner-scoped.
    let (status, project) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title":"Alpha"})),
    )
    .await;
    assert_eq!(status, 201, "{project}");
    let pid = project["id"].as_str().unwrap().to_owned();
    // Creation must validate the parent within the authenticated owner's active tree.
    let (status, rejected) = call(
        M::POST,
        "/api/projects".into(),
        other.clone(),
        Some(json!({"title":"Foreign child", "parentId":pid})),
    )
    .await;
    assert_eq!(status, 400, "{rejected}");
    assert_eq!(rejected["error"], "PARENT_NOT_FOUND");
    let (_, other_projects) = call(M::GET, "/api/projects".into(), other.clone(), None).await;
    assert!(
        !other_projects.to_string().contains("Foreign child"),
        "{other_projects}"
    );
    let mut parent = pid.clone();
    for depth in 2..=5 {
        let (status, child) = call(
            M::POST,
            "/api/projects".into(),
            owner.clone(),
            Some(json!({"title":format!("Depth {depth}"), "parentId":parent})),
        )
        .await;
        assert_eq!(status, 201, "{child}");
        parent = child["id"].as_str().unwrap().to_owned();
    }
    let (status, rejected) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title":"Too deep child", "parentId":parent})),
    )
    .await;
    assert_eq!(status, 400, "{rejected}");
    assert_eq!(rejected["error"], "TOO_DEEP");
    let (_, projects) = call(M::GET, "/api/projects".into(), owner.clone(), None).await;
    assert!(
        !projects.to_string().contains("Too deep child"),
        "{projects}"
    );
    let (status, trace_session) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({"projectId":pid})),
    )
    .await;
    assert_eq!(status, 201, "{trace_session}");
    let trace_id = trace_session["id"].as_str().unwrap();
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute(
            "INSERT INTO messages (id,session_id,role,content,created_at) VALUES
                ('z',?1,'assistant','private-response','2026-01-02'),
                ('a',?1,'user','private-prompt','2026-01-01')",
            [trace_id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agent_threads (id,user_id,session_id,title,provider_id,status,created_at,updated_at)
                SELECT 'assignee-thread',user_id,id,'private-worker','jait','interrupted','2026-01-03','2026-01-05'
                    FROM sessions WHERE id=?1",
            [trace_id],
        ).unwrap();
        db.execute_batch(
            "INSERT INTO agent_thread_activities (id,thread_id,kind,summary,payload,created_at) VALUES
                ('tool-a','assignee-thread','tool.start','private-summary','private-args','2026-01-04')",
        ).unwrap();
    }
    let export = format!("/api/sessions/{trace_id}/trajectory?projectId={pid}");
    assert_eq!(client.get(url(&export)).send().await.unwrap().status(), 401);
    assert_eq!(
        call(M::GET, export.clone(), other.clone(), None).await.0,
        404
    );
    let wrong_project = format!("/api/sessions/{trace_id}/trajectory?projectId={parent}");
    assert_eq!(
        call(M::GET, wrong_project, owner.clone(), None).await.0,
        404
    );
    let response = client
        .get(url(&export))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "application/x-ndjson");
    assert_eq!(response.headers()["cache-control"], "private, no-store");
    let body = response.text().await.unwrap();
    assert!(!body.contains("private-") && !body.contains(trace_id) && !body.contains(&pid));
    let lines: Vec<Value> = body
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines[0]["version"], 1);
    assert_eq!(lines[0]["truncated"], false);
    assert_eq!(lines[0]["runId"].as_str().unwrap().len(), 64);
    assert_eq!(
        &lines[1..],
        &[
            json!({"sequence":1,"type":"user_message"}),
            json!({"sequence":2,"type":"assistant_message"}),
            json!({"sequence":3,"type":"thread_created"}),
            json!({"sequence":4,"type":"tool_call"}),
            json!({"sequence":5,"type":"thread_interrupted"}),
        ]
    );
    let (status, repeated) = call(M::GET, export.clone(), owner.clone(), None).await;
    assert_eq!((status, repeated), (200, Value::String(body)));
    let _ = call(
        M::DELETE,
        format!("/api/sessions/{trace_id}"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(call(M::GET, export, owner.clone(), None).await.0, 404);

    // Opening an existing root reuses its owned project; explicit creation conflicts.
    let root = "/binary-project-root";
    let (status, first) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"rootPath":root, "title":"Original root"})),
    )
    .await;
    assert_eq!(status, 201, "{first}");
    let root_id = first["id"].as_str().unwrap().to_owned();
    let (status, reopened) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"rootPath":root, "title":"Ignored", "parentId":pid})),
    )
    .await;
    assert_eq!(status, 201, "{reopened}");
    assert_eq!(reopened["id"], root_id);
    assert_eq!(reopened["title"], "Original root");
    assert_eq!(reopened["parentId"], pid);
    let (status, conflict) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"rootPath":root, "exclusiveRoot":true})),
    )
    .await;
    assert_eq!(status, 409, "{conflict}");
    assert_eq!(conflict["error"], "ROOT_PATH_IN_USE");
    let (status, foreign_root) = call(
        M::POST,
        "/api/projects".into(),
        other.clone(),
        Some(json!({"rootPath":root})),
    )
    .await;
    assert_eq!(status, 201, "{foreign_root}");
    assert_ne!(foreign_root["id"], root_id);
    let (status, rejected) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"rootPath":root, "parentId":"missing-parent"})),
    )
    .await;
    assert_eq!(status, 400, "{rejected}");
    assert_eq!(
        rejected["details"],
        "Cannot create under parent: PARENT_NOT_FOUND"
    );
    let (_, still_owned) = call(
        M::GET,
        format!("/api/projects/{root_id}"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(still_owned["parentId"], pid);
    let (status, cycle) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"rootPath":root, "parentId":root_id})),
    )
    .await;
    assert_eq!(status, 400, "{cycle}");
    assert_eq!(cycle["error"], "CYCLE");
    let (_, unchanged) = call(
        M::GET,
        format!("/api/projects/{root_id}"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(unchanged["parentId"], pid);
    let (status, empty_node) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"rootPath":root, "nodeId":"", "exclusiveRoot":true})),
    )
    .await;
    assert_eq!(status, 201, "{empty_node}");
    assert_eq!(empty_node["nodeId"], "");
    assert_ne!(empty_node["id"], root_id);
    // Selection is persisted per owner and cannot reference another owner's project.
    let anonymous = client
        .get(url("/api/projects/last-active"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(anonymous.headers()["cache-control"], "private, no-store");
    assert!(!anonymous.text().await.unwrap().contains(&pid));
    let (status, body) = call(
        M::POST,
        "/api/projects/select".into(),
        other.clone(),
        Some(json!({"projectId": pid})),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = call(
        M::POST,
        "/api/projects/select".into(),
        owner.clone(),
        Some(json!({"projectId": pid})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true);
    let (status, selected) = call(
        M::GET,
        "/api/projects/last-active".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{selected}");
    assert_eq!(selected["project"]["id"], pid);
    assert!(selected["session"].is_null(), "{selected}");
    let (status, foreign) = call(
        M::GET,
        "/api/projects/last-active".into(),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{foreign}");
    assert!(foreign["project"].is_null(), "{foreign}");
    assert!(foreign["session"].is_null(), "{foreign}");
    for (token, expected) in [(Some(&owner), 200), (Some(&other), 200), (None, 401)] {
        let mut request = client.head(url("/api/projects/last-active"));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    // Environment snapshots use the same owner-scoped project store through
    // the production composition. Node connectivity is still unimplemented.
    let anonymous = client
        .get(url("/api/environment/snapshot"))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    let (status, snapshot) = call(
        M::GET,
        "/api/environment/snapshot".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{snapshot}");
    let projects = snapshot["snapshot"]["projects"].as_array().unwrap();
    assert!(
        projects
            .iter()
            .any(|p| p["id"] == pid && p["title"] == "Alpha"),
        "{snapshot}"
    );
    let (status, foreign_snapshot) = call(
        M::GET,
        "/api/environment/snapshot".into(),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{foreign_snapshot}");
    assert!(
        !foreign_snapshot["snapshot"]["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == pid),
        "{foreign_snapshot}"
    );
    let (status, list) = call(M::GET, "/api/projects".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{list}");
    assert!(list.to_string().contains(&pid), "{list}");
    let (_, other_list) = call(M::GET, "/api/projects".into(), other.clone(), None).await;
    assert!(!other_list.to_string().contains(&pid), "{other_list}");
    let (status, got) = call(M::GET, format!("/api/projects/{pid}"), owner.clone(), None).await;
    assert_eq!(status, 200, "{got}");
    assert_eq!(got["canManageProject"], true);
    let (status, hidden) = call(M::GET, format!("/api/projects/{pid}"), other.clone(), None).await;
    assert_eq!(status, 404);
    assert!(hidden.get("sessions").is_none());
    let anonymous = client
        .get(url(&format!("/api/projects/{pid}")))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(anonymous.headers()["cache-control"], "private, no-store");
    let hidden: Value = anonymous.json().await.unwrap();
    assert!(hidden.get("sessions").is_none());
    assert!(hidden.get("title").is_none());
    let (status, _) = call(
        M::PATCH,
        format!("/api/projects/{pid}"),
        other.clone(),
        Some(json!({"name":"stolen"})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, patched) = call(
        M::PATCH,
        format!("/api/projects/{pid}"),
        owner.clone(),
        Some(json!({"title":"Beta"})),
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    let (_, got) = call(M::GET, format!("/api/projects/{pid}"), owner.clone(), None).await;
    assert!(got.to_string().contains("Beta"), "{got}");
    // The subtree endpoint must expose only the authenticated owner's hierarchy.
    let (status, subtree) = call(
        M::GET,
        format!("/api/projects/{pid}/subtree"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{subtree}");
    assert_eq!(subtree["projectId"], pid);
    assert_eq!(subtree["descendantCount"], 5);
    assert!(
        subtree["descendantIds"]
            .as_array()
            .unwrap()
            .contains(&json!(root_id))
    );
    assert_eq!(subtree["sessionCount"], 0);
    let (status, _) = call(
        M::GET,
        format!("/api/projects/{pid}/subtree"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let subtree_path = format!("/api/projects/{pid}/subtree");
    let denied = client.get(url(&subtree_path)).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert_eq!(denied.headers()["cache-control"], "private, no-store");
    assert!(!denied.text().await.unwrap().contains("descendantIds"));
    for (token, expected) in [(Some(&owner), 200), (Some(&other), 404), (None, 401)] {
        let mut request = client.head(url(&subtree_path));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    let (status, _) = call(
        M::DELETE,
        format!("/api/projects/{pid}"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, body) = call(
        M::DELETE,
        format!("/api/projects/{pid}"),
        owner.clone(),
        None,
    )
    .await;
    assert!(status == 200 || status == 204, "{status} {body}");
    let (_, list) = call(M::GET, "/api/projects".into(), owner.clone(), None).await;
    assert!(
        !list.to_string().contains("Beta") || list.to_string().contains("deleted"),
        "{list}"
    );
    let (status, archived) =
        call(M::GET, "/api/projects/archived".into(), owner.clone(), None).await;
    assert_eq!(status, 200, "{archived}");
    assert!(
        archived["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == pid)
    );
    let archive_path = "/api/projects/archived";
    let (status, empty) = call(M::GET, archive_path.into(), other.clone(), None).await;
    assert_eq!(status, 200);
    assert_eq!(empty, json!({"projects": []}));
    let denied = client.get(url(archive_path)).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert_eq!(denied.headers()["cache-control"], "private, no-store");
    assert!(!denied.text().await.unwrap().contains(&pid));
    for (token, expected) in [(Some(&owner), 200), (Some(&other), 200), (None, 401)] {
        let mut request = client.head(url(archive_path));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), expected);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    let (status, removed) = call(
        M::DELETE,
        "/api/projects/archived".into(),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{removed}");
    assert_eq!(removed["removed"], 0);
    let (status, foreign_project) = call(
        M::POST,
        "/api/projects".into(),
        other.clone(),
        Some(json!({"title":"Foreign archive"})),
    )
    .await;
    assert_eq!(status, 201, "{foreign_project}");
    let foreign_id = foreign_project["id"].as_str().unwrap();
    let (status, _) = call(
        M::DELETE,
        format!("/api/projects/{foreign_id}"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 204);
    let (_, archived) = call(M::GET, "/api/projects/archived".into(), owner.clone(), None).await;
    assert!(
        archived["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == pid)
    );
    let (status, removed) = call(
        M::DELETE,
        "/api/projects/archived".into(),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{removed}");
    assert!(removed["removed"].as_u64().unwrap() >= 1);
    let (status, deleted) = call(M::GET, format!("/api/projects/{pid}"), owner.clone(), None).await;
    assert_eq!(status, 200, "{deleted}");
    assert_eq!(deleted["status"], "deleted");
    let (_, archived) = call(M::GET, "/api/projects/archived".into(), owner.clone(), None).await;
    assert!(archived["projects"].as_array().unwrap().is_empty());
    let (status, foreign_archived) =
        call(M::GET, "/api/projects/archived".into(), other.clone(), None).await;
    assert_eq!(status, 200, "{foreign_archived}");
    assert!(
        foreign_archived["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == foreign_id)
    );
}

#[tokio::test]
async fn project_list_limit_uses_node_query_semantics_through_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(register.status(), 200);
    let token = register.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    for index in 0..101 {
        let response = client
            .post(url("/api/projects"))
            .bearer_auth(&token)
            .json(&json!({"title": format!("Project {index}")}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
    }
    for (query, expected_count, has_more) in [
        ("?limit=2.9", 2, true),
        ("?limit=3extra", 3, true),
        ("?limit=2&limit=3", 101, false),
        ("?limit=1000", 100, true),
    ] {
        let response = client
            .get(url(&format!("/api/projects{query}")))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(
            body["projects"].as_array().unwrap().len(),
            expected_count,
            "{query}"
        );
        assert_eq!(body["hasMore"], has_more, "{query}");
    }
}
