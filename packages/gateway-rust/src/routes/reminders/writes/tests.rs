use super::*;
use crate::{
    routes::auth::AuthState,
    security::http_auth::{AuthUser, sign_auth_token},
};
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const SECRET: &str = "reminder-route-test-secret-at-least-thirty-two-bytes";

fn fixture() -> ReminderRoutes {
    let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
    crate::db::migrate_database(&db).unwrap();
    db.execute_batch(
        "
        INSERT INTO users(id,username,password_hash,created_at,updated_at)
            VALUES ('owner','alice','test','old','old'),('other','bob','test','old','old');
        INSERT INTO projects(id,user_id,title,root_path,created_at,last_active_at,status)
            VALUES ('p','owner','Project','/project','old','old','active');
        INSERT INTO sessions(id,user_id,created_at,last_active_at)
            VALUES ('s','owner','old','old');
        INSERT INTO reminders(id,user_id,content,created_at,updated_at)
            VALUES ('mine','owner','Original','old','old'),('theirs','other','Private','old','old');
    ",
    )
    .unwrap();
    let mut routes =
        ReminderRoutes::new(AuthState::new(db, SECRET.into()).unwrap()).with_native_projects();
    routes.time = Some("2026-01-01T00:00:00.000Z".into());
    routes
}

async fn request(routes: &ReminderRoutes, id: Option<&str>, body: Value) -> (u16, Value) {
    let builder = match id {
        Some(id) => Request::patch(format!("/api/reminders/{id}")),
        None => Request::post("/api/reminders"),
    };
    send(
        routes,
        builder.header("content-type", "application/json"),
        Body::from(body.to_string()),
    )
    .await
}

async fn delete(routes: &ReminderRoutes, id: &str) -> (u16, Value) {
    send(
        routes,
        Request::delete(format!("/api/reminders/{id}")),
        Body::empty(),
    )
    .await
}

async fn send(
    routes: &ReminderRoutes,
    builder: axum::http::request::Builder,
    body: Body,
) -> (u16, Value) {
    let token = sign_auth_token(
        &AuthUser {
            id: "owner".into(),
            username: "alice".into(),
        },
        SECRET,
    )
    .unwrap();
    let req = builder
        .header("authorization", format!("Bearer {token}"))
        .body(body)
        .unwrap();
    let response = routes.clone().router().oneshot(req).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn rows(routes: &ReminderRoutes) -> Vec<Value> {
    routes.auth.with_database(|db| {
        let mut stmt = db.prepare("SELECT id,user_id,project_id,session_id,content,status,tags,updated_at FROM reminders ORDER BY id")?;
        let rows = stmt.query_map([], |row| {
            let fields = (0..8).map(|i| row.get::<_,Option<String>>(i)).collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(json!(fields))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }).await.unwrap()
}

#[tokio::test]
async fn reminder_targets_recheck_native_project_after_external_lookup() {
    for id in [None, Some("mine")] {
        let mut routes = fixture();
        let before = rows(&routes).await;
        let auth = routes.auth.clone();
        routes.sessions = Some(Arc::new(move |method, args| {
            assert_eq!(method, "getById");
            assert_eq!(args, [json!("external"), json!("owner")]);
            let auth = auth.clone();
            Box::pin(async move {
                auth.with_database(|db| {
                    assert_eq!(
                        db.execute("UPDATE projects SET user_id='other' WHERE id='p'", [])?,
                        1
                    );
                    Ok(())
                })
                .await
                .unwrap();
                Ok(json!({"id":"external"}))
            })
        }));
        let result = request(
            &routes,
            id,
            json!({"content":"Changed","projectId":"p","sessionId":"external"}),
        )
        .await;
        assert_eq!(
            result,
            (
                404,
                json!({"error":"NOT_FOUND","details":"Project not found"})
            )
        );
        assert_eq!(rows(&routes).await, before);
    }
}

#[tokio::test]
async fn reminder_targets_recheck_reminder_before_native_session() {
    let mut routes = fixture();
    let auth = routes.auth.clone();
    routes.projects = Some(Arc::new(move |_, _| {
        let auth = auth.clone();
        Box::pin(async move {
            auth.with_database(|db| {
                db.execute("UPDATE reminders SET user_id='other' WHERE id='mine'", [])?;
                Ok(())
            })
            .await
            .unwrap();
            Ok(json!({"id":"external"}))
        })
    }));
    let result = request(
        &routes,
        Some("mine"),
        json!({"content":"Changed","projectId":"external","sessionId":"missing"}),
    )
    .await;
    assert_eq!(
        result,
        (
            404,
            json!({"error":"NOT_FOUND","details":"Reminder not found"})
        )
    );
    let stored = rows(&routes).await;
    assert_eq!(stored[0][1], "other");
    assert_eq!(stored[0][4], "Original");
    assert_eq!(stored[0][7], "old");
}

#[tokio::test]
async fn reminder_targets_honor_injected_order_denials_and_failures() {
    let mut routes = fixture();
    let calls = Arc::new(Mutex::new(Vec::new()));
    for (name, slot) in [
        ("project", &mut routes.projects),
        ("session", &mut routes.sessions),
    ] {
        let calls = calls.clone();
        *slot = Some(Arc::new(move |method, args| {
            assert_eq!(method, "getById");
            assert_eq!(args[1], "owner");
            calls.lock().unwrap().push(name);
            Box::pin(async move {
                match args[0].as_str().unwrap() {
                    "absent" => Ok(Value::Null),
                    "offline" => Err("fixture unavailable".into()),
                    id => Ok(json!({"id":id})),
                }
            })
        }));
    }
    let before = rows(&routes).await;
    for (id, project, session, status, expected) in [
        ("theirs", "ok", "ok", 404, vec![]),
        ("missing", "ok", "ok", 404, vec![]),
        ("mine", "absent", "ok", 404, vec!["project"]),
        ("mine", "ok", "absent", 404, vec!["project", "session"]),
        ("mine", "ok", "offline", 500, vec!["project", "session"]),
    ] {
        let result = request(
            &routes,
            Some(id),
            json!({"content":"Changed","projectId":project,"sessionId":session}),
        )
        .await;
        assert_eq!(result.0, status);
        assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), expected);
        assert_eq!(rows(&routes).await, before);
    }
    let (status, body) = request(
        &routes,
        Some("mine"),
        json!({"projectId":"external","sessionId":"virtual"}),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["reminder"]["projectId"], "external");
    assert_eq!(body["reminder"]["sessionId"], "virtual");
    assert_eq!(body["reminder"]["updatedAt"], "2026-01-01T00:00:00.000Z");
}

#[tokio::test]
async fn reminder_targets_roll_back_failed_write_and_preserve_omitted_legacy_links() {
    let routes = fixture();
    routes
        .auth
        .with_database(|db| {
            db.execute_batch(
                "UPDATE reminders SET session_id='gone' WHERE id='mine';
            CREATE TRIGGER reject_update AFTER UPDATE ON reminders WHEN NEW.content='rejected'
            BEGIN SELECT RAISE(FAIL,'private fixture'); END;",
            )?;
            Ok(())
        })
        .await
        .unwrap();
    let before = rows(&routes).await;
    let (status, error) = request(
        &routes,
        Some("mine"),
        json!({"content":"rejected","projectId":"p","sessionId":"s"}),
    )
    .await;
    assert_eq!(status, 500);
    assert!(!error.to_string().contains("private fixture"));
    assert_eq!(rows(&routes).await, before);
    let (status, body) = request(&routes, Some("mine"), json!({"content":"accepted"})).await;
    assert_eq!(status, 200);
    assert_eq!(body["reminder"]["sessionId"], "gone");
    assert_eq!(body["reminder"]["content"], "accepted");
}

#[tokio::test]
async fn reminder_targets_check_session_after_an_injected_project_approves() {
    let mut routes = fixture();
    let before = rows(&routes).await;
    let auth = routes.auth.clone();
    routes.projects = Some(Arc::new(move |_, _| {
        let auth = auth.clone();
        Box::pin(async move {
            auth.with_database(|db| {
                assert_eq!(
                    db.execute(
                        "UPDATE sessions SET user_id='other', shared_with_project=1 WHERE id='s'",
                        []
                    )?,
                    1
                );
                Ok(())
            })
            .await
            .unwrap();
            Ok(json!({"id":"external"}))
        })
    }));
    let result = request(
        &routes,
        Some("mine"),
        json!({"content":"Changed","projectId":"external","sessionId":"s"}),
    )
    .await;
    assert_eq!(
        result,
        (
            404,
            json!({"error":"NOT_FOUND","details":"Session not found"})
        )
    );
    assert_eq!(rows(&routes).await, before);
}

#[tokio::test]
async fn reminder_deletion_never_falls_through_after_a_matched_failure() {
    let mut routes = fixture();
    let before = rows(&routes).await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    routes.memory = Some(Arc::new(move |method, args| {
        assert_eq!(method, "forget");
        recorded.lock().unwrap().push(args);
        Box::pin(async { Ok(json!(false)) })
    }));
    for failure in [
        "CREATE TRIGGER blocked BEFORE DELETE ON reminders BEGIN SELECT RAISE(IGNORE); END;",
        "CREATE TRIGGER blocked AFTER DELETE ON reminders BEGIN
         INSERT INTO reminders(id,user_id,content,created_at,updated_at)
         VALUES(OLD.id,'other','changed','new','new'); END;",
        "CREATE TRIGGER blocked AFTER DELETE ON reminders BEGIN SELECT RAISE(FAIL,'private reason'); END;",
    ] {
        routes
            .auth
            .with_database(move |db| {
                db.execute_batch(failure)?;
                Ok(())
            })
            .await
            .unwrap();
        let (status, error) = delete(&routes, "mine").await;
        assert_eq!(status, 500);
        assert!(!error.to_string().contains("private reason"));
        assert!(calls.lock().unwrap().is_empty());
        assert_eq!(rows(&routes).await, before);
        routes
            .auth
            .with_database(|db| {
                db.execute_batch("DROP TRIGGER blocked")?;
                Ok(())
            })
            .await
            .unwrap();
    }
    assert_eq!(delete(&routes, "mine").await, (200, json!({"ok":true})));
    assert!(calls.lock().unwrap().is_empty());
    let missing = delete(&routes, "missing").await;
    assert_eq!(missing.0, 404);
    assert_eq!(delete(&routes, "mine").await, missing);
    assert_eq!(delete(&routes, "theirs").await, missing);
    assert_eq!(
        *calls.lock().unwrap(),
        vec![
            vec![json!("missing"), json!("owner")],
            vec![json!("mine"), json!("owner")],
            vec![json!("theirs"), json!("owner")],
        ]
    );
    assert_eq!(rows(&routes).await, vec![before[1].clone()]);
}

#[tokio::test]
async fn reminder_deletion_rolls_back_late_memory_failure_and_retries() {
    let routes = fixture().with_native_memory();
    routes.auth.with_database(|db| {
        db.execute_batch("INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
            VALUES('mine','project','saved','agent','s','chat','old','old');")?;
        Ok(())
    }).await.unwrap();
    let success = (200, json!({"ok":true}));
    assert_eq!(delete(&routes, "mine").await, success);
    let remaining = rows(&routes).await;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0][0], "theirs");
    for trigger in [
        "CREATE TRIGGER blocked AFTER DELETE ON memories BEGIN SELECT RAISE(FAIL,'private reason'); END;",
        "CREATE TRIGGER blocked AFTER DELETE ON memories BEGIN
         INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at)
         VALUES(OLD.id,'project','replacement','agent','missing','chat','new','new'); END;",
    ] {
        routes
            .auth
            .with_database(move |db| {
                db.execute_batch(trigger)?;
                Ok(())
            })
            .await
            .unwrap();
        let (status, error) = delete(&routes, "mine").await;
        assert_eq!(status, 500);
        assert_eq!(error["message"], "Memory service unavailable");
        assert!(!error.to_string().contains("private reason"));
        routes
            .auth
            .with_database(|db| {
                let saved: String =
                    db.query_row("SELECT content FROM memories WHERE id='mine'", [], |row| {
                        row.get(0)
                    })?;
                assert_eq!(saved, "saved");
                db.execute_batch("DROP TRIGGER blocked")?;
                Ok(())
            })
            .await
            .unwrap();
    }
    assert_eq!(delete(&routes, "mine").await, success);
    assert_eq!(delete(&routes, "mine").await.0, 404);
    assert_eq!(rows(&routes).await, remaining);
}
