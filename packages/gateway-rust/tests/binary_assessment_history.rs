//! Store a completed result only. This fixture has no scope or target to run.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use reqwest::{Client, Method, RequestBuilder, header::CACHE_CONTROL};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::time::Duration;

async fn post(request: RequestBuilder, body: Value) -> Value {
    let reply = request.json(&body).send().await.unwrap();
    assert_eq!(reply.status(), 200);
    reply.json().await.unwrap()
}

async fn read(request: RequestBuilder, code: u16, headers_only: bool) -> Option<Value> {
    let reply = request.send().await.unwrap();
    assert_eq!(reply.status(), code, "{}", reply.url());
    let policies = reply.headers().get_all(CACHE_CONTROL);
    let mut values = policies.iter();
    assert_eq!(values.next().unwrap(), "private, no-store");
    assert!(values.next().is_none());
    let bytes = reply.bytes().await.unwrap();
    if headers_only {
        assert!(bytes.is_empty());
        None
    } else {
        Some(serde_json::from_slice(&bytes).unwrap())
    }
}

#[tokio::test]
async fn assessment_history_headers_never_start_work_and_reads_stay_private() {
    let gateway = Gateway::launch("history-reads", "isolated-history-fixture", |_, _| {});
    let base = &gateway.base;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = || client.post(format!("{base}/api/auth/register"));
    let owner = post(
        register(),
        json!({"username":"owner","password":"owner-pass-123"}),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let invite = post(
        client
            .post(format!("{base}/api/auth/invitations"))
            .bearer_auth(token),
        json!({}),
    )
    .await;
    let other = post(
        register(),
        json!({"username":"other","password":"other-pass-123","invitation":invite["invitation"]}),
    )
    .await;
    let second = other["access_token"].as_str().unwrap();
    let operator = owner["user"]["id"].as_str().unwrap();
    let saved = json!({
        "id":"saved","operatorId":operator,"status":"completed","note":"isolated fixture"
    });
    let db = Connection::open_with_flags(
        gateway.directory.join("gateway.sqlite"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )
    .unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "INSERT INTO security_assessment_runs (id,operator_id,started_at,data)
         VALUES ('saved',?1,'2026-01-01T00:00:00Z',?2)",
        params![operator, saved.to_string()],
    )
    .unwrap();
    let assert_unchanged = || {
        let snapshot: (i64, i64, String, String) = db
            .query_row(
                "SELECT (SELECT count(*) FROM security_scopes),
                        (SELECT count(*) FROM security_assessment_runs), started_at, data
                 FROM security_assessment_runs WHERE id='saved' AND operator_id=?1",
                [operator],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            snapshot,
            (0, 1, "2026-01-01T00:00:00Z".into(), saved.to_string())
        );
    };
    assert_unchanged();
    let history = format!("{base}/api/security/assessments");
    for account in [None, Some(second), Some(token)] {
        let own = account == Some(token);
        for suffix in ["", "/saved", "/missing"] {
            let (code, expected) = match (account.is_some(), own, suffix) {
                (false, _, _) => (401, json!({"detail":"login_required"})),
                (true, true, "") => (200, json!({"scopes":[],"runs":[saved]})),
                (true, false, "") => (200, json!({"scopes":[],"runs":[]})),
                (true, true, "/saved") => (200, saved.clone()),
                _ => (404, json!({"error":"Assessment not found"})),
            };
            for method in [Method::HEAD, Method::GET] {
                let mut request = client.request(method.clone(), format!("{history}{suffix}"));
                if let Some(key) = account {
                    request = request.bearer_auth(key);
                }
                let body = read(request, code, method == Method::HEAD).await;
                assert_eq!(body.as_ref(), (method == Method::GET).then_some(&expected));
            }
        }
    }

    // The start branch would reject this nonexistent scope. HEAD must read history.
    read(
        client
            .head(&history)
            .bearer_auth(token)
            .json(&json!({"scopeId":"nonexistent"})),
        200,
        true,
    )
    .await;
    assert_unchanged();
    for (body, error) in [
        (json!({}), "scopeId required"),
        (json!({"scopeId":"nonexistent"}), "Scope not found"),
    ] {
        let rejected = client
            .post(&history)
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 400);
        assert_eq!(
            rejected.json::<Value>().await.unwrap(),
            json!({"error":error})
        );
        assert_unchanged();
    }
}
