//! Session and project routes through the production binary, isolated by owner.
use rusqlite::OptionalExtension;
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch(
            "project-membership",
            "isolated-sessions-projects-secret",
            |directory, _| {
                std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
            },
        )
    }
}

#[tokio::test]
async fn project_membership_is_owner_managed_and_revocable() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |p: &str| format!("{}{p}", gateway.base);
    let owner: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_id = owner["user"]["id"].as_str().unwrap().to_owned();
    let owner = owner["access_token"].as_str().unwrap().to_owned();
    let invitation: Value = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let member: Value = client.post(url("/api/auth/register")).json(&json!({"username":"member","password":"owner-pass-123","invitation":invitation["invitation"]})).send().await.unwrap().json().await.unwrap();
    let member_id = member["user"]["id"].as_str().unwrap().to_owned();
    let member = member["access_token"].as_str().unwrap().to_owned();
    let project: Value = client
        .post(url("/api/projects"))
        .bearer_auth(&owner)
        .json(&json!({"title":"Shared project"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = project["id"].as_str().unwrap();
    let private: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({"projectId":id,"name":"private marker"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let private_id = private["id"].as_str().unwrap();
    {
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        db.execute("INSERT INTO messages(id,session_id,role,content,tool_calls,segments,thinking,created_at) VALUES('fixture-user',?1,'user','hello',NULL,NULL,NULL,'2026-01-01T00:00:00Z')", [private_id]).unwrap();
        db.execute(r#"INSERT INTO messages(id,session_id,role,content,tool_calls,segments,thinking,created_at) VALUES('fixture-assistant',?1,'assistant','answer','[{"secret":"tool-secret"}]','[{"secret":"segment-secret"}]','thinking-secret','2026-01-01T00:00:01Z')"#, [private_id]).unwrap();
        db.execute("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('fixture-system',?1,'system','system-secret','2026-01-01T00:00:02Z')", [private_id]).unwrap();
    }
    let messages_url = url(&format!("/api/sessions/{private_id}/messages"));
    let shared_stream_url = url(&format!("/api/sessions/{private_id}/shared-stream"));
    let project_url = url(&format!("/api/projects/{id}"));
    let members_url = format!("{project_url}/members");
    assert_eq!(
        client
            .get(&project_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&members_url)
            .bearer_auth(&member)
            .json(&json!({"username":"member"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&members_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let check_members = async |token: Option<&str>, status: u16| {
        for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
            let mut request = client.request(method.clone(), &members_url);
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            if method == reqwest::Method::HEAD {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if status != 200 {
                let body: Value = response.json().await.unwrap();
                assert!(body.get("members").is_none());
                assert!(body.get("canManage").is_none());
            }
        }
    };
    check_members(None, 401).await;
    check_members(Some(&member), 404).await;
    let select_url = url("/api/projects/select");
    assert_eq!(
        client
            .post(&select_url)
            .bearer_auth(&member)
            .json(&json!({"projectId": id}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    for username in [" ".to_owned(), "x".repeat(201)] {
        assert_eq!(
            client
                .post(&members_url)
                .bearer_auth(&owner)
                .json(&json!({"username": username}))
                .send()
                .await
                .unwrap()
                .status(),
            400
        );
    }
    assert_eq!(
        client
            .post(&members_url)
            .bearer_auth(&owner)
            .json(&json!({"username": "missing-user"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(format!("{members_url}/{owner_id}"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let added = client
        .post(&members_url)
        .bearer_auth(&owner)
        .json(&json!({"username":"member"}))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), 200);
    let added: Value = added.json().await.unwrap();
    assert_eq!(added["members"].as_array().unwrap().len(), 2);
    assert_eq!(added["canManage"], true);
    let duplicate: Value = client
        .post(&members_url)
        .bearer_auth(&owner)
        .json(&json!({"username": " member "}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(duplicate["members"].as_array().unwrap().len(), 2);
    check_members(Some(&owner), 200).await;
    check_members(Some(&member), 200).await;
    let owner_listing: Value = client
        .get(&members_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(owner_listing["members"].as_array().unwrap().len(), 2);
    assert_eq!(owner_listing["canManage"], true);
    let member_listing: Value = client
        .get(&members_url)
        .bearer_auth(&member)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(member_listing["members"].as_array().unwrap().len(), 2);
    assert_eq!(member_listing["canManage"], false);

    assert!(
        added["members"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["username"] == "member" && m["role"] == "member")
    );
    assert_eq!(
        client
            .post(&select_url)
            .bearer_auth(&member)
            .json(&json!({"projectId": id}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let owner_detail: Value = client
        .get(&project_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner_session = owner_detail["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == private_id)
        .unwrap();
    assert_eq!(owner_session["isOwner"], true);
    assert_eq!(owner_session["canManageShare"], true);

    let detail = client
        .get(&project_url)
        .bearer_auth(&member)
        .send()
        .await
        .unwrap();
    assert_eq!(detail.status(), 200);
    assert_eq!(detail.headers()["cache-control"], "private, no-store");
    let detail: Value = detail.json().await.unwrap();
    assert_eq!(detail["canManageProject"], false);
    assert!(
        detail["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["id"] != private_id)
    );
    let listing: Value = client
        .get(url("/api/projects"))
        .bearer_auth(&member)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!listing.to_string().contains(private_id));
    assert!(
        listing["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == id)
    );
    assert_eq!(
        client
            .get(&shared_stream_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let session_url = url(&format!("/api/sessions/{private_id}"));
    let share_url = format!("{session_url}/share");
    assert_eq!(
        client
            .get(format!("{messages_url}?limit=invalid"))
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&messages_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&session_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .patch(&share_url)
            .bearer_auth(&member)
            .json(&json!({"sharedWithProject":true}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .patch(&share_url)
            .bearer_auth(&owner)
            .json(&json!({"sharedWithProject":"true"}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    check_sharing_choices(&gateway, &client, &owner, &member, private_id).await;
    assert_eq!(
        client
            .patch(&share_url)
            .bearer_auth(&owner)
            .json(&json!({"sharedWithProject":true}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    // A private sibling and a shared session in another project must not leak
    // through any project projection or search result.
    let sibling: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({"projectId":id,"name":"projection needle private"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hidden_project: Value = client
        .post(url("/api/projects"))
        .bearer_auth(&owner)
        .json(&json!({"title":"hidden project"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hidden: Value = client
        .post(url("/api/sessions"))
        .bearer_auth(&owner)
        .json(&json!({"projectId":hidden_project["id"],"name":"projection needle hidden"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let hidden_id = hidden["id"].as_str().unwrap();
    assert_eq!(
        client
            .patch(url(&format!("/api/sessions/{hidden_id}/share")))
            .bearer_auth(&owner)
            .json(&json!({"sharedWithProject":true}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let project_sessions_url = format!("{project_url}/sessions");
    for (token, query, expected, visible) in [
        (Some(&owner), "", 200, true),
        (Some(&member), "", 200, true),
        (Some(&member), "?status=archived", 200, false),
        (Some(&member), "?%73tatus=archived", 200, false),
        (Some(&member), "?status=archived&status=all", 200, true),
        (Some(&member), "?status=archived&%73tatus=all", 200, true),
        (None, "", 401, false),
    ] {
        let path = format!("{project_sessions_url}{query}");
        for head in [false, true] {
            let mut request = if head {
                client.head(&path)
            } else {
                client.get(&path)
            };
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), expected, "{query}");
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            if head {
                assert!(response.bytes().await.unwrap().is_empty());
            } else if expected == 200 {
                let body: Value = response.json().await.unwrap();
                let sessions = body["sessions"].as_array().unwrap();
                assert_eq!(
                    sessions.iter().any(|session| session["id"] == private_id),
                    visible,
                    "{query}"
                );
                assert!(!body.to_string().contains(hidden_id));
            }
        }
    }
    for path in [
        url("/api/projects"),
        url("/api/projects/search?q=private%20marker"),
        project_url.clone(),
        project_sessions_url.clone(),
    ] {
        let result = client.get(&path).bearer_auth(&member).send().await.unwrap();
        assert_eq!(result.status(), 200, "{path}");
        let value: Value = result.json().await.unwrap();
        let sessions = if path.contains("/search?") || path.ends_with("/api/projects") {
            value["projects"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["id"] == id)
                .unwrap()["sessions"]
                .as_array()
                .unwrap()
        } else {
            value["sessions"].as_array().unwrap()
        };
        let visible = sessions
            .iter()
            .find(|s| s["id"] == private_id)
            .expect("shared session visible");
        assert_eq!(visible["sharedWithProject"], true);
        assert_eq!(visible["isOwner"], false);
        assert_eq!(visible["canManageShare"], false);
        assert!(!value.to_string().contains(sibling["id"].as_str().unwrap()));
        assert!(!value.to_string().contains(hidden_id));
    }
    let hidden_search: Value = client
        .get(url("/api/projects/search?q=projection%20needle"))
        .bearer_auth(&member)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!hidden_search.to_string().contains(hidden_id));
    assert!(
        !hidden_search
            .to_string()
            .contains(sibling["id"].as_str().unwrap())
    );
    assert_eq!(
        client
            .get(url(&format!(
                "/api/projects/{}/sessions",
                hidden_project["id"].as_str().unwrap()
            )))
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&project_sessions_url)
            .bearer_auth(&member)
            .json(&json!({"name":"forbidden"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let shared: Value = client
        .get(&session_url)
        .bearer_auth(&member)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(shared["id"], private_id);
    assert_eq!(shared["sharedWithProject"], true);
    assert_eq!(shared["isOwner"], false);
    assert_eq!(shared["canManageShare"], false);
    let shared_messages: Value = client
        .get(&messages_url)
        .bearer_auth(&member)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let visible = shared_messages["messages"].as_array().unwrap();
    assert_eq!(visible.len(), 2);
    assert_eq!(visible[0]["content"], "hello");
    assert_eq!(visible[1]["content"], "answer");
    assert!(visible.iter().all(|message| {
        message
            .as_object()
            .unwrap()
            .keys()
            .all(|key| ["id", "role", "content", "authorUserId"].contains(&key.as_str()))
    }));
    assert!(!shared_messages.to_string().contains("secret"));
    let mut shared_stream = client
        .get(&shared_stream_url)
        .bearer_auth(&member)
        .send()
        .await
        .unwrap();
    assert_eq!(shared_stream.status(), 200);
    assert_eq!(
        shared_stream.headers()["cache-control"],
        "private, no-store, no-cache, no-transform"
    );
    let snapshot = tokio::time::timeout(Duration::from_secs(5), async {
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\n\n") {
            bytes.extend_from_slice(
                &shared_stream
                    .chunk()
                    .await
                    .unwrap()
                    .expect("stream closed before snapshot"),
            );
            assert!(bytes.len() < 1_000_000, "snapshot exceeded test limit");
        }
        String::from_utf8(bytes).unwrap()
    })
    .await
    .unwrap();
    assert!(snapshot.contains("\"type\":\"snapshot\""));
    assert!(snapshot.contains("hello") && snapshot.contains("answer"));
    assert!(!snapshot.contains("secret"));
    let owner_messages: Value = client
        .get(&messages_url)
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(owner_messages.to_string().contains("thinking-secret"));
    assert!(owner_messages.to_string().contains("system-secret"));
    assert_eq!(
        client
            .patch(&session_url)
            .bearer_auth(&member)
            .json(&json!({"name":"unauthorized"}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .patch(&share_url)
            .bearer_auth(&owner)
            .json(&json!({"sharedWithProject":false}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    for path in [
        url("/api/projects"),
        url("/api/projects/search?q=private%20marker"),
        project_url.clone(),
        project_sessions_url.clone(),
    ] {
        let value: Value = client
            .get(path)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            !value.to_string().contains(private_id),
            "unshared session leaked: {value}"
        );
    }
    assert!(
        tokio::time::timeout(Duration::from_secs(4), shared_stream.chunk())
            .await
            .unwrap()
            .unwrap()
            .is_none()
    );
    assert_eq!(
        client
            .get(&shared_stream_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&messages_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&session_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .patch(&share_url)
            .bearer_auth(&owner)
            .json(&json!({"sharedWithProject":true}))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .delete(&project_url)
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        204
    );
    assert_eq!(
        client
            .get(&messages_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&session_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let owner_archived = client
        .get(url("/api/projects?status=archived"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(owner_archived.status(), 200);
    let owner_archived: Value = owner_archived.json().await.unwrap();
    assert!(
        owner_archived["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|project| project["id"] == id),
        "archived project missing from the owner's list: {owner_archived}"
    );
    let member_archived = client
        .get(url("/api/projects?status=archived"))
        .bearer_auth(&member)
        .send()
        .await
        .unwrap();
    assert_eq!(member_archived.status(), 200);
    let member_archived: Value = member_archived.json().await.unwrap();
    assert!(member_archived["projects"].is_array());
    assert!(!member_archived.to_string().contains(id));
    assert_eq!(
        client
            .get(&project_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(format!("{project_url}/restore"))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert_eq!(
        client
            .delete(format!("{members_url}/{member_id}"))
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let membership = || {
        db.query_row(
            "SELECT created_at FROM project_members WHERE project_id=?1 AND user_id=?2",
            [id, &member_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .unwrap()
    };
    let original = membership().expect("member denial should leave the grant intact");
    let remove = || {
        client
            .delete(format!("{members_url}/{member_id}"))
            .bearer_auth(&owner)
            .send()
    };
    for trigger in [
        "CREATE TRIGGER keep_member BEFORE DELETE ON project_members
         BEGIN SELECT RAISE(IGNORE); END;",
        "CREATE TRIGGER keep_member AFTER DELETE ON project_members
         BEGIN INSERT INTO project_members(project_id,user_id,created_at)
         VALUES(OLD.project_id,OLD.user_id,'restored'); END;",
        "CREATE TRIGGER keep_member AFTER DELETE ON project_members
         BEGIN SELECT RAISE(FAIL,'private membership details'); END;",
    ] {
        db.execute_batch(trigger).unwrap();
        let reply = remove().await.unwrap();
        assert_eq!(reply.status(), 500);
        assert_eq!(
            reply.json::<Value>().await.unwrap(),
            json!({"error":"INTERNAL_ERROR","details":"Database operation failed"})
        );
        assert_eq!(membership().as_ref(), Some(&original));
        db.execute_batch("DROP TRIGGER keep_member").unwrap();
    }
    for _ in 0..2 {
        assert_eq!(remove().await.unwrap().status(), 204);
        check_members(Some(&member), 404).await;
        assert_eq!(membership(), None);
    }
    assert_eq!(
        client
            .post(&select_url)
            .bearer_auth(&member)
            .json(&json!({"projectId": id}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    for path in [
        url("/api/projects"),
        url("/api/projects/search?q=private%20marker"),
    ] {
        let value: Value = client
            .get(path)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(
            !value.to_string().contains(private_id),
            "revoked membership leaked: {value}"
        );
    }
    for method in [reqwest::Method::GET, reqwest::Method::HEAD] {
        let response = client
            .request(method.clone(), &project_sessions_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        if method == reqwest::Method::HEAD {
            assert!(response.bytes().await.unwrap().is_empty());
        }
    }
    assert_eq!(
        client
            .get(&messages_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&session_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .get(&project_url)
            .bearer_auth(&member)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
}

async fn check_sharing_choices(
    gateway: &Gateway,
    client: &reqwest::Client,
    owner: &str,
    member: &str,
    id: &str,
) {
    let url = format!("{}/api/sessions/{id}", gateway.base);
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    // Send raw JSON so serialization cannot collapse the repeated keys.
    for (body, status, shared) in [
        (
            r#"{"sharedWithProject":false,"sharedWithProject":true}"#,
            400_u16,
            false,
        ),
        (
            r#"{"sharedWithProject":true,"sharedWithProject":true}"#,
            400,
            false,
        ),
        (
            r#"{"metadata":{"sharedWithProject":false},"sharedWithProject":true}"#,
            200,
            true,
        ),
        (
            r#"{"sharedWithProject":true,"sharedWithProje\u0063t":false}"#,
            400,
            true,
        ),
        (r#"{"sharedWithProject":false}"#, 200, false),
    ] {
        let reply = client
            .patch(format!("{url}/share"))
            .bearer_auth(owner)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), status, "{body}");
        let result = reply.json::<Value>().await.unwrap();
        if status == 400 {
            assert_eq!(result["code"], "FST_ERR_CTP_INVALID_JSON_BODY");
        } else {
            assert_eq!(result["sharedWithProject"], shared);
        }
        let stored: bool = db
            .query_row(
                "SELECT shared_with_project FROM sessions WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, shared, "{body}");
        let view = client.get(&url).bearer_auth(member).send().await.unwrap();
        assert_eq!(view.status(), if shared { 200 } else { 404 }, "{body}");
    }
}

#[tokio::test]
async fn session_creation_persists_runtime_preference_atomically() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner: Value = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let project: Value = client
        .post(url("/api/projects"))
        .bearer_auth(owner)
        .json(&json!({"title":"Runtime preferences"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap();
    let paths = [
        "/api/sessions".to_owned(),
        format!("/api/projects/{project_id}/sessions"),
    ];
    for path in &paths {
        for (request, expected) in [
            (json!({"runtimeMode":"supervised"}), json!("supervised")),
            (json!({"runtimeMode":"full-access"}), json!("full-access")),
            (json!({"runtimeMode":"unknown"}), Value::Null),
            (json!({"runtimeMode":{"name":"supervised"}}), Value::Null),
            (
                json!({"chat":{"runtimeMode":"supervised"}}),
                json!("supervised"),
            ),
            (
                json!({"chat":{"runtimeMode":"full-access"}}),
                json!("full-access"),
            ),
            (json!({"chat":{"runtimeMode":"unknown"}}), Value::Null),
            (json!({"chat":{"runtimeMode":123}}), Value::Null),
            (
                json!({"chat":{"runtimeMode":{"name":"supervised"}}}),
                Value::Null,
            ),
            (json!({}), Value::Null),
        ] {
            let response = client
                .post(url(path))
                .bearer_auth(owner)
                .json(&request)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 201, "{path}: {request}");
            let session: Value = response.json().await.unwrap();
            let id = session["id"].as_str().unwrap();
            let state: Value = client
                .get(url(&format!("/api/sessions/{id}/state")))
                .bearer_auth(owner)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            if expected.is_null() {
                assert!(state.get("chat.providerRuntimeMode").is_none(), "{state}");
            } else {
                assert_eq!(state["chat.providerRuntimeMode"], expected, "{path}");
            }
            if expected == "full-access" {
                // A full-access turn is no longer refused at the route; with no provider
                // configured it fails later, never with the retired posture refusal.
                let send = client
                    .post(url("/api/chat"))
                    .bearer_auth(owner)
                    .json(
                        &json!({"sessionId":id,"content":"should not run","runtimeMode":expected}),
                    )
                    .send()
                    .await
                    .unwrap();
                let status = send.status();
                let body = send.text().await.unwrap();
                assert!(
                    !(status == 400 && body.contains("RUNTIME_MODE_UNSUPPORTED")),
                    "{path}: {status} {body}"
                );
                // An invalid posture is still refused before any work starts.
                let invalid = client
                    .post(url("/api/chat"))
                    .bearer_auth(owner)
                    .json(&json!({
                        "sessionId": id,
                        "content": "should not run",
                        "runtimeMode": "unknown"
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(invalid.status(), 400, "{path}");
            }
        }
    }

    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_runtime_preference BEFORE INSERT ON session_state
         WHEN NEW.key = 'chat.providerRuntimeMode'
         BEGIN SELECT RAISE(ABORT, 'fixture state write failed'); END;",
    )
    .unwrap();
    for path in &paths {
        let response = client
            .post(url(path))
            .bearer_auth(owner)
            .json(&json!({"runtimeMode":"supervised","name":"rollback runtime preference"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 500, "{path}");
    }
    let count: u32 = db
        .query_row(
            "SELECT COUNT(*) FROM sessions WHERE name = 'rollback runtime preference'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}
