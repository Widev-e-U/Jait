//! Reminder requests through the real gateway executable and isolated storage.
use serde_json::{Value, json};
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use std::time::Duration;

const SECRET: &str = "isolated-binary-reminder-test-secret";

impl Gateway {
    fn start() -> Self {
        Self::launch("reminders", SECRET, |_, _| {})
    }
}

#[tokio::test]
async fn reminders_are_isolated_by_owner_through_the_binary() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let base = gateway.base.clone();
    let url = |path: &str| format!("{base}{path}");
    let reminders = url("/api/reminders");
    assert_eq!(client.get(&reminders).send().await.unwrap().status(), 401);
    let owner = client
        .post(url("/api/auth/register"))
        .json(&json!({
            "username":"owner", "password":"owner-pass-123"
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client
        .post(url("/api/auth/register"))
        .json(&json!({
            "username":"other", "password":"other-pass-123", "invitation":invite["invitation"]
        }))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap();

    assert_eq!(
        client
            .post(&reminders)
            .bearer_auth(token)
            .json(&json!({"content":"  "}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let invalid_session = client
        .post(&reminders)
        .bearer_auth(token)
        .json(&json!({"content":"Session reminder", "sessionId":"missing-session"}))
        .send()
        .await
        .unwrap();
    assert_eq!(invalid_session.status(), 404);
    assert_eq!(
        invalid_session.json::<Value>().await.unwrap()["details"],
        "Session not found"
    );
    let created = client
        .post(&reminders)
        .bearer_auth(token)
        .json(&json!({"content":"  Call Alice  "}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let reminder = created.json::<Value>().await.unwrap()["reminder"].clone();
    assert_eq!(reminder["content"], "Call Alice");
    let id = reminder["id"].as_str().unwrap();
    let item = url(&format!("/api/reminders/{id}"));
    let anonymous = client.get(&reminders).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(anonymous.headers()["cache-control"], "private, no-store");
    assert!(!anonymous.text().await.unwrap().contains("Call Alice"));
    for account in [Some(token), Some(other_token), None] {
        let mut request = client.head(&reminders);
        if let Some(bearer) = account {
            request = request.bearer_auth(bearer);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), if account.is_some() { 200 } else { 401 });
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    let list = client
        .get(&reminders)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(list.status(), 200);
    assert_eq!(list.headers()["cache-control"], "private, no-store");
    let list = list.json::<Value>().await.unwrap();
    assert_eq!(list["reminders"].as_array().unwrap().len(), 1);
    let other_list = client
        .get(&reminders)
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(other_list.status(), 200);
    assert_eq!(other_list.headers()["cache-control"], "private, no-store");
    let other_list = other_list.json::<Value>().await.unwrap();
    assert!(other_list["reminders"].as_array().unwrap().is_empty());
    assert_eq!(
        client
            .patch(&item)
            .bearer_auth(other_token)
            .json(&json!({"content":"stolen"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(&item)
            .bearer_auth(other_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    let updated = client
        .patch(&item)
        .bearer_auth(token)
        .json(&json!({"status":"archived"}))
        .send()
        .await
        .unwrap();
    assert_eq!(updated.status(), 200);
    assert_eq!(
        updated.json::<Value>().await.unwrap()["reminder"]["status"],
        "archived"
    );
    let active = client
        .get(&reminders)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(active["reminders"].as_array().unwrap().is_empty());
    let export = client
        .get(url("/api/reminders/export.md"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(export.status(), 200);
    let check_export = |response: &reqwest::Response| {
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert_eq!(
            response.headers()["content-type"],
            "text/markdown; charset=utf-8"
        );
        assert_eq!(
            response.headers()["content-disposition"],
            r#"inline; filename="jait-memory.md""#
        );
    };
    check_export(&export);
    assert!(export.text().await.unwrap().contains("Call Alice"));
    let export_url = url("/api/reminders/export.md");
    let denied = client.get(&export_url).send().await.unwrap();
    assert_eq!(denied.status(), 401);
    assert_eq!(denied.headers()["cache-control"], "private, no-store");
    assert!(!denied.text().await.unwrap().contains("Call Alice"));
    for account in [Some(token), Some(other_token), None] {
        let mut request = client.head(&export_url);
        if let Some(bearer) = account {
            request = request.bearer_auth(bearer);
        }
        let response = request.send().await.unwrap();
        if account.is_some() {
            assert_eq!(response.status(), 200);
            check_export(&response);
        } else {
            assert_eq!(response.status(), 401);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
        }
        assert!(response.bytes().await.unwrap().is_empty());
    }

    // The actual process is stopped and restarted against the same database.
    gateway.restart(SECRET);
    let item = format!("{}/api/reminders/{id}", gateway.base);
    let persisted = client
        .get(format!("{}/api/reminders/export.md", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(persisted.status(), 200);
    check_export(&persisted);
    assert!(persisted.text().await.unwrap().contains("Call Alice"));
    let other_export = client
        .get(format!("{}/api/reminders/export.md", gateway.base))
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(other_export.status(), 200);
    check_export(&other_export);
    assert!(!other_export.text().await.unwrap().contains("Call Alice"));
    assert_eq!(
        client
            .delete(&item)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .delete(&item)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
}

#[tokio::test]
async fn reminder_projects_use_owned_live_project_data() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let invitation = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client.post(url("/api/auth/register")).json(&json!({"username":"other", "password":"other-pass-123", "invitation":invitation["invitation"]})).send().await.unwrap().json::<Value>().await.unwrap();
    let other_token = other["access_token"].as_str().unwrap();
    let create_project = |token: &str, title: &str| {
        client
            .post(url("/api/projects"))
            .bearer_auth(token)
            .json(&json!({"title":title}))
    };
    let owner_project = create_project(token, "Owner project").send().await.unwrap();
    assert_eq!(owner_project.status(), 201);
    let owner_project = owner_project.json::<Value>().await.unwrap();
    let owner_id = owner_project["id"].as_str().unwrap();
    let other_project = create_project(other_token, "Other project")
        .send()
        .await
        .unwrap();
    assert_eq!(other_project.status(), 201);
    let other_project = other_project.json::<Value>().await.unwrap();
    let other_id = other_project["id"].as_str().unwrap();
    let reminders = url("/api/reminders");
    let forbidden = client
        .post(&reminders)
        .bearer_auth(token)
        .json(&json!({"content":"No", "projectId":other_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), 404);
    let created = client
        .post(&reminders)
        .bearer_auth(token)
        .json(&json!({"content":"Project reminder", "projectId":owner_id}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let original = created.json::<Value>().await.unwrap()["reminder"].clone();
    let edit_url = format!("{reminders}/{}", original["id"].as_str().unwrap());
    let edit = |body: Value| {
        let request = client.patch(&edit_url).bearer_auth(token).json(&body);
        async move {
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    seed_source_chat(&db, "owned-link", "owner");
    seed_source_chat(&db, "foreign-link", "other");
    let stored = || {
        db.query_row(
            "SELECT content,project_id,session_id,updated_at FROM reminders WHERE id=?1",
            [original["id"].as_str().unwrap()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .unwrap()
    };
    let before = stored();
    for (field, foreign, kind) in [
        ("projectId", other_id, "Project"),
        ("sessionId", "foreign-link", "Session"),
    ] {
        let mut body = json!({"content":"Changed","projectId":owner_id,"userId":"other"});
        body[field] = json!(foreign);
        let denied = edit(body).await;
        assert_eq!(
            denied,
            (
                404,
                json!({"error":"NOT_FOUND","details":format!("{kind} not found")})
            )
        );
        assert_eq!(edit(json!({(field):"missing"})).await, denied);
        assert_eq!(stored(), before);
    }
    let (status, linked) =
        edit(json!({"projectId":format!(" {owner_id} "),"sessionId":" owned-link "})).await;
    assert_eq!(status, 200);
    assert_eq!(linked["reminder"]["sessionId"], "owned-link");
    assert_eq!(stored().2.as_deref(), Some("owned-link"));
    assert_eq!(
        edit(json!({"content":"Updated"})).await.1["reminder"]["sessionId"],
        "owned-link"
    );
    let (status, cleared) = edit(json!({"sessionId":null,"projectId":" "})).await;
    assert_eq!(status, 200);
    assert!(cleared["reminder"]["sessionId"].is_null());
    assert_eq!(stored().1, None);
    assert_eq!(stored().2, None);
    assert_eq!(edit(json!({"projectId":owner_id})).await.0, 200);
    assert_eq!(stored().1.as_deref(), Some(owner_id));
    drop(db);
    let list = client
        .get(&reminders)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let projects = list["projects"].as_array().unwrap();
    assert_eq!(projects.len(), 1);
    assert_eq!(projects[0]["id"], owner_id);
    assert_eq!(projects[0]["reminderCount"], 1);
    assert!(projects[0]["sessions"].is_array());
    assert_eq!(list["hasMoreProjects"], false);
    let other_list = client
        .get(&reminders)
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other_projects = other_list["projects"].as_array().unwrap();
    assert_eq!(other_projects.len(), 1);
    assert_eq!(other_projects[0]["id"], other_id);
    assert_eq!(other_projects[0]["reminderCount"], 0);

    let providers = client
        .get(url("/api/providers"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let provider = providers["providers"]
        .as_array()
        .or(providers.as_array())
        .and_then(|p| p.first())
        .and_then(|p| p["id"].as_str())
        .expect("fixture provider");
    for (user_token, title) in [(token, "Owner thread"), (other_token, "Other thread")] {
        let session = client
            .post(url("/api/sessions"))
            .bearer_auth(user_token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(session.status(), 201);
        let session = session.json::<Value>().await.unwrap();
        let session_id = session["id"].as_str().unwrap();
        let foreign_token = if user_token == token {
            other_token
        } else {
            token
        };
        let denied = client
            .post(&reminders)
            .bearer_auth(foreign_token)
            .json(&json!({"content":"foreign session", "sessionId":session_id}))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        let created = client
            .post(&reminders)
            .bearer_auth(user_token)
            .json(&json!({"content":title, "sessionId":session_id}))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), 201);
        let filtered = client
            .get(format!("{reminders}?sessionId={session_id}"))
            .bearer_auth(user_token)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(filtered["reminders"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["reminders"][0]["content"], title);
        let thread = client
            .post(url("/api/threads"))
            .bearer_auth(user_token)
            .json(&json!({"title":title, "providerId":provider, "sessionId":session["id"]}))
            .send()
            .await
            .unwrap();
        assert_eq!(thread.status(), 201, "{}", thread.text().await.unwrap());
    }
    for (user_token, title) in [(token, "Owner thread"), (other_token, "Other thread")] {
        let expected = client
            .get(url("/api/threads"))
            .bearer_auth(user_token)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let actual = client
            .get(&reminders)
            .bearer_auth(user_token)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(actual["threads"], expected["threads"]);
        assert_eq!(actual["threads"].as_array().unwrap().len(), 1);
        assert_eq!(actual["threads"][0]["title"], title);
    }
}

fn seed_source_chat(db: &rusqlite::Connection, id: &str, username: &str) {
    let inserted = db
        .execute(
            "INSERT INTO sessions(id,user_id,status,created_at,last_active_at)
         SELECT ?1,id,'active','2026-01-01','2026-01-01' FROM users WHERE username=?2",
            [id, username],
        )
        .unwrap();
    assert_eq!(inserted, 1);
}

/// Engine memories live in the shared `memories` table, as in the Node gateway. The binary
/// lists unexpired ones beside the caller's reminders (only for the unfiltered active view)
/// and `DELETE /api/reminders/:id` forgets one when no reminder has that id.
#[tokio::test]
async fn engine_memories_are_listed_and_forgotten_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap().to_owned();

    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client.post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"other-pass-123", "invitation":invite["invitation"]}))
        .send().await.unwrap().json::<Value>().await.unwrap();
    let other_token = other["access_token"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    seed_source_chat(&db, "chat-session-1", "owner");
    seed_source_chat(&db, "chat-session-2", "other");
    for (id, scope, content, surface, source_id, expires) in [
        (
            "engine-chat",
            "project",
            "Prefers tabs over spaces",
            "chat",
            "chat-session-1",
            None,
        ),
        (
            "engine-web",
            "contact",
            "Imported",
            "web",
            "chat-session-1",
            None,
        ),
        (
            "engine-other",
            "contact",
            "Private",
            "chat",
            "chat-session-2",
            None,
        ),
        (
            "engine-orphan",
            "project",
            "Unknown",
            "chat",
            "missing",
            None,
        ),
        (
            "engine-expired",
            "project",
            "Temporary",
            "chat",
            "chat-session-1",
            Some("2000"),
        ),
        (
            "expired-other",
            "contact",
            "Private",
            "chat",
            "chat-session-2",
            Some("2000"),
        ),
    ] {
        db.execute(
            "INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at) VALUES(?1,?2,?3,'tool',?4,?5,'2026-01-01T00:00:00.000Z','2026-01-02T00:00:00.000Z',?6)",
            rusqlite::params![id, scope, content, source_id, surface, expires],
        )
        .unwrap();
    }
    db.execute_batch(
        "CREATE TRIGGER fail_cleanup BEFORE DELETE ON memories
        WHEN OLD.id='engine-expired' BEGIN SELECT RAISE(ABORT,'private failure'); END;",
    )
    .unwrap();
    let failed = client
        .get(url("/api/reminders"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(failed.status(), 500);
    assert_eq!(failed.headers()["cache-control"], "private, no-store");
    let error = failed.json::<Value>().await.unwrap();
    assert_eq!(error["message"], "Memory service unavailable");
    assert!(!error.to_string().contains("private failure"));
    db.execute_batch("DROP TRIGGER fail_cleanup").unwrap();
    let count = |id: &str| {
        db.query_row("SELECT count(*) FROM memories WHERE id=?1", [id], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(count("engine-expired"), 1);

    let created = client
        .post(url("/api/reminders"))
        .bearer_auth(&token)
        .json(&json!({"content": "Own reminder"}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let created: Value = created.json().await.unwrap();
    let reminder_id = created["reminder"]["id"].as_str().unwrap().to_owned();

    let list = |query: &'static str| {
        let request = client
            .get(url(&format!("/api/reminders{query}")))
            .bearer_auth(&token);
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            response.json::<Value>().await.unwrap()["reminders"]
                .as_array()
                .unwrap()
                .clone()
        }
    };
    let listed = list("").await;
    let ids: Vec<&str> = listed.iter().filter_map(|r| r["id"].as_str()).collect();
    assert_eq!(ids, ["engine-chat", reminder_id.as_str()], "{listed:?}");
    assert_eq!(
        listed[0],
        json!({
            "id": "engine-chat", "kind": "engine", "userId": null, "projectId": null,
            "sessionId": "chat-session-1", "content": "Prefers tabs over spaces",
            "sourceType": "tool", "sourceId": "chat-session-1", "sourceSurface": "chat",
            "status": "active", "tags": "[\"engine-memory\",\"scope:project\"]",
            "usageCount": 0, "lastRetrievedAt": null,
            "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-02T00:00:00.000Z",
        })
    );
    let export = client
        .get(url("/api/reminders/export.md"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(export.status(), 200);
    let markdown = export.text().await.unwrap();
    assert!(markdown.contains("Own reminder"));
    assert!(!markdown.contains("Prefers tabs") && !markdown.contains("Private"));
    assert!(
        list("?projectId=unknown")
            .await
            .iter()
            .all(|r| r["kind"] != "engine")
    );
    // Archived and filtered views never include engine memories.
    assert!(
        list("?status=archived")
            .await
            .iter()
            .all(|r| r["kind"] != "engine")
    );
    assert!(
        list("?sessionId=chat-session-1")
            .await
            .iter()
            .all(|r| r["kind"] != "engine")
    );

    assert_eq!(count("engine-expired"), 0);
    assert_eq!(count("expired-other"), 1);

    let delete = |id: String| {
        let request = client
            .delete(url(&format!("/api/reminders/{id}")))
            .bearer_auth(&token);
        async move {
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    let missing = delete("absent".into()).await;
    assert_eq!(missing.0, 404);
    for id in [
        "engine-web",
        "engine-other",
        "engine-orphan",
        "expired-other",
    ] {
        assert_eq!(delete(id.into()).await, missing);
        assert_eq!(count(id), 1);
    }
    let foreign = client
        .delete(url("/api/reminders/engine-chat"))
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 404);
    assert_eq!(count("engine-chat"), 1);
    // A real reminder wins an ID collision, leaving the memory for the next request.
    db.execute("INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
        VALUES(?1,'project','Collision','tool','chat-session-1','chat','2026','2026')", [&reminder_id]).unwrap();
    for trigger in [
        "CREATE TRIGGER prevent_removal BEFORE DELETE ON reminders BEGIN SELECT RAISE(IGNORE); END;",
        "CREATE TRIGGER prevent_removal AFTER DELETE ON reminders BEGIN SELECT RAISE(FAIL,'private failure'); END;",
    ] {
        db.execute_batch(trigger).unwrap();
        let (status, body) = delete(reminder_id.clone()).await;
        assert_eq!(status, 500);
        assert!(!body.to_string().contains("private failure"));
        let saved: String = db
            .query_row(
                "SELECT content FROM reminders WHERE id=?1",
                [&reminder_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, "Own reminder");
        assert_eq!(count(&reminder_id), 1);
        db.execute_batch("DROP TRIGGER prevent_removal").unwrap();
    }
    assert_eq!(delete(reminder_id.clone()).await, (200, json!({"ok":true})));
    assert_eq!(count(&reminder_id), 1);
    assert_eq!(delete(reminder_id.clone()).await, (200, json!({"ok":true})));
    assert_eq!(count(&reminder_id), 0);
    db.execute_batch(
        "CREATE TRIGGER fail_forget BEFORE DELETE ON memories
        WHEN OLD.id='engine-chat' BEGIN SELECT RAISE(ABORT,'private failure'); END;",
    )
    .unwrap();
    assert_eq!(delete("engine-chat".into()).await, (500, error));
    assert_eq!(count("engine-chat"), 1);
    db.execute_batch(
        "DROP TRIGGER fail_forget;
        CREATE TRIGGER late_failure AFTER DELETE ON memories
        WHEN OLD.id='engine-chat' BEGIN SELECT RAISE(FAIL,'private failure'); END;",
    )
    .unwrap();
    let (status, body) = delete("engine-chat".into()).await;
    assert_eq!(status, 500);
    assert_eq!(body["message"], "Memory service unavailable");
    assert_eq!(count("engine-chat"), 1);
    db.execute_batch("DROP TRIGGER late_failure").unwrap();
    assert_eq!(
        delete("engine-chat".into()).await,
        (200, json!({"ok":true}))
    );
    assert_eq!(delete("engine-chat".into()).await, missing);
    assert_eq!(count("engine-chat"), 0);
    assert!(list("").await.is_empty());
    assert_eq!(count("expired-other"), 1);
}

#[tokio::test]
async fn restart_preserves_memory_schedule_and_account_settings() {
    async fn read(request: reqwest::RequestBuilder) -> Value {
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
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let account = read(
        client
            .post(format!("{}/api/auth/register", gateway.base))
            .json(&json!({"username":"owner","password":"owner-pass-123"})),
    )
    .await;
    let token = account["access_token"].as_str().unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    read(
        client
            .patch(url("/api/auth/settings"))
            .bearer_auth(token)
            .json(&json!({"theme":"dark"})),
    )
    .await;
    let reminder = read(
        client
            .post(url("/api/reminders"))
            .bearer_auth(token)
            .json(&json!({"content":"Review schedule"})),
    )
    .await;
    let job = read(
        client
            .post(url("/api/jobs"))
            .bearer_auth(token)
            .json(&json!({"name":"weekly","cron_expression":"0 3 * * *","enabled":false})),
    )
    .await;
    let path = format!("/api/jobs/{}", job["id"].as_str().unwrap());
    read(
        client
            .patch(url(&path))
            .bearer_auth(token)
            .json(&json!({"cron_expression":"17 4 * * 2","enabled":true})),
    )
    .await;
    // Engine entries are separate from user reminders. Close the fixture connection before restart.
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        seed_source_chat(&db, "fixture", "owner");
        db.execute("INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at) VALUES('restart','project','Tuesday','tool','fixture','chat','2026-01-01T00:00:00.000Z','2026-01-01T00:00:00.000Z')", []).unwrap();
    }
    gateway.restart(SECRET);
    let get = |path: &str| {
        read(
            client
                .get(format!("{}{path}", gateway.base))
                .bearer_auth(token),
        )
    };
    assert_eq!(get("/api/auth/settings").await["theme"], "dark");
    let saved = get(&path).await;
    assert_eq!(saved["id"], job["id"]);
    assert_eq!(saved["name"], "weekly");
    assert_eq!(saved["cron_expression"], "17 4 * * 2");
    assert_eq!(saved["enabled"], true);
    let list = get("/api/reminders").await;
    let rows = list["reminders"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["id"] == reminder["reminder"]["id"] && r["content"] == "Review schedule")
    );
    assert!(rows.iter().any(|r| r["id"] == "restart"
        && r["kind"] == "engine"
        && r["content"] == "Tuesday"
        && r["sessionId"] == "fixture"
        && r["sourceSurface"] == "chat"));
}
