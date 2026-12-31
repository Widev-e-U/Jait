//! Mobile device and mobile consent routes through the production binary.
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use serde_json::{Value, json};
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch("mobile-routes", "isolated-repos-secret", |directory, _| {
            std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        })
    }
}
#[tokio::test]
async fn mobile_routes_through_the_binary() {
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
    // Update checks must reject anonymous requests before reaching their backend.
    for path in [
        "/api/update/check",
        "/api/update/changelog",
        "/api/mobile-update/check",
    ] {
        let response = client.get(url(path)).send().await.unwrap();
        assert_eq!(response.status(), 401, "anonymous access to {path}");
    }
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
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            if path == "/api/mobile/consent/pending" || path == "/api/mobile/devices" {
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

    let receipt_path = "/api/mobile/notifications/read";
    let exact = json!({"id":"attention:original"});
    let response = client
        .post(url(receipt_path))
        .json(&exact)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    for invalid in [
        json!({"id":""}),
        json!({"id":7}),
        json!({"id":"x","sessionId":null}),
        json!({"id":"😀".repeat(257)}),
        json!({"id":"x","sessionId":"😀".repeat(129)}),
    ] {
        let (status, body) = call(M::POST, receipt_path.into(), owner.clone(), Some(invalid)).await;
        assert_eq!(
            (status, body),
            (400, json!({"error":"Invalid notification identity"}))
        );
    }

    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username='owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let scope = format!("notifications:{owner_id}");
    let now = chrono::Utc::now().timestamp_millis();
    let deliveries = json!([
        {"id":"attention:original","createdAt":now,"external":true},
        {"id":"thread:newer","createdAt":now,"notification":{"id":"thread:newer","title":"Unread"}},
        {"id":"thread:expired","createdAt":now - 8 * 24 * 60 * 60 * 1000_i64,"external":true}
    ]);
    db.execute("INSERT INTO session_state(session_id,key,value,updated_at) VALUES(?1,'notification.delivery',?2,datetime('now'))",
        [&scope, &deliveries.to_string()]).unwrap();
    let read_deliveries = || {
        let text: String = db.query_row("SELECT value FROM session_state WHERE session_id=?1 AND key='notification.delivery'", [&scope], |row| row.get(0)).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()
    };
    for (token, body) in [
        (&other, exact.clone()),
        (&owner, json!({"id":"thread:expired"})),
        (
            &owner,
            json!({"id":"attention:original","sessionId":"unknown"}),
        ),
    ] {
        let (status, body) = call(M::POST, receipt_path.into(), token.clone(), Some(body)).await;
        assert_eq!((status, body), (204, json!("")));
        assert_eq!(read_deliveries(), deliveries);
    }
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::{Message, client::IntoClientRequest};
    let ws_url = format!("{}/ws", gateway.base.replacen("http://", "ws://", 1));
    let snapshot = |token: &str| {
        let mut request = ws_url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert("Authorization", format!("Bearer {token}").parse().unwrap());
        async move {
            let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
            socket
                .send(Message::Text(
                    json!({"type":"resource.subscribe","payload":{"resource":"root:/chat-notifications"}})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let message = socket.next().await.unwrap().unwrap();
                    if let Message::Text(text) = message {
                        let event: Value = serde_json::from_str(&text).unwrap();
                        if event["type"] == "notification.snapshot" {
                            break event["payload"].clone();
                        }
                    }
                }
            })
            .await
            .expect("notification snapshot timed out")
        }
    };
    assert_eq!(
        snapshot(&other).await,
        json!({"notifications":[],"deliveries":[]})
    );
    assert_eq!(
        snapshot(&owner).await,
        json!({"notifications":[],"deliveries":[deliveries[1]]})
    );
    let mut request = ws_url.as_str().into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Authorization", format!("Bearer {owner}").parse().unwrap());
    let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    // The upgrade can complete before the gateway binds the socket to the user.
    let message = tokio::time::timeout(Duration::from_secs(5), socket.next())
        .await
        .expect("WebSocket identity admission timed out")
        .unwrap()
        .unwrap();
    let admitted: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
    assert_eq!(admitted["type"], "session.created", "{admitted}");
    assert_eq!(admitted["payload"]["authenticated"], true, "{admitted}");
    let cleared = json!([{"id":"attention:original","createdAt":now}, deliveries[1]]);
    for _ in 0..2 {
        let (status, body) = call(
            M::POST,
            receipt_path.into(),
            owner.clone(),
            Some(exact.clone()),
        )
        .await;
        assert_eq!((status, body), (204, json!("")));
        assert_eq!(read_deliveries(), cleared);
    }
    for id in ["attention:original", "thread:newer"] {
        if id == "thread:newer" {
            socket
                .send(Message::Text(
                    json!({"type":"notification.read","payload":{"id":id}})
                        .to_string()
                        .into(),
                ))
                .await
                .unwrap();
        }
        let event = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let message = socket.next().await.unwrap().unwrap();
                if let Message::Text(text) = message {
                    let event: Value = serde_json::from_str(&text).unwrap();
                    if event["type"] == "notification.cleared" {
                        break event;
                    }
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(event["sessionId"], "");
        assert_eq!(
            event["payload"],
            json!({"id":id,"sessionId":"","replaceId":id,"read":true})
        );
    }
    assert_eq!(
        read_deliveries(),
        json!([cleared[0], {"id":"thread:newer","createdAt":now}])
    );
    drop(socket);
    assert_eq!(
        snapshot(&owner).await,
        json!({"notifications":[],"deliveries":[cleared[0],{"id":"thread:newer","createdAt":now}]})
    );
    drop(db);

    let mut ids = Vec::new();
    for token in [&owner, &owner, &other] {
        let response = client
            .post(url("/api/sessions"))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 201);
        ids.push(
            response.json::<Value>().await.unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute(
        "UPDATE sessions SET status='archived' WHERE id=?1",
        [&ids[1]],
    )
    .unwrap();
    drop(db);
    let sessions_path = "/api/mobile/os-tool/sessions";
    let anonymous = client.get(url(sessions_path)).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(anonymous.headers()["cache-control"], "private, no-store");
    for token in [Some(&owner), Some(&other), None] {
        let mut request = client.head(url(sessions_path));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), if token.is_some() { 200 } else { 401 });
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    for (token, expected) in [(&owner, &ids[0]), (&other, &ids[2])] {
        let response = client
            .get(url(sessions_path))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let body: Value = response.json().await.unwrap();
        let rows = body["sessions"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{body}");
        assert_eq!(rows[0]["id"], *expected);
        let regular: Value = client
            .get(url("/api/sessions?status=active"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(body["sessions"], regular["sessions"]);
    }

    let (st, b) = call(M::GET, "/api/mobile/devices".into(), owner.clone(), None).await;
    assert!(st == 200 && b["devices"] == json!([]), "{b}");
    let r = client.get(url("/api/mobile/devices")).send().await.unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(r.headers()["cache-control"], "private, no-store");
    let device_head = |token: Option<&String>| {
        let mut request = client.head(url("/api/mobile/devices"));
        let status = if let Some(token) = token {
            request = request.bearer_auth(token);
            200
        } else {
            401
        };
        async move {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            assert!(response.bytes().await.unwrap().is_empty());
        }
    };
    device_head(None).await;
    device_head(Some(&owner)).await;
    let (st, _) = call(
        M::POST,
        "/api/mobile/devices/register".into(),
        owner.clone(),
        Some(json!({"id":"d1"})),
    )
    .await;
    assert_eq!(st, 400);
    let reg = json!({"id":"d1","name":"Phone","platform":"mobile","capabilities":["push"]});
    let (st, b) = call(
        M::POST,
        "/api/mobile/devices/register".into(),
        owner.clone(),
        Some(reg),
    )
    .await;
    assert!(
        st == 200 && b["ok"] == true && b["device"]["id"] == "d1",
        "{b}"
    );
    let (st, b) = call(M::GET, "/api/mobile/devices".into(), owner.clone(), None).await;
    assert!(
        st == 200 && b["devices"].as_array().unwrap().len() == 1,
        "{b}"
    );
    assert_eq!(b["devices"][0]["id"], "d1");
    device_head(Some(&owner)).await;
    let (st, b) = call(
        M::POST,
        "/api/mobile/devices/d1/heartbeat".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert!(st == 200 && b["device"]["id"] == "d1", "{b}");
    let (st, _) = call(
        M::POST,
        "/api/mobile/devices/nope/heartbeat".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 404);
    let r = client
        .post(url("/api/mobile/devices/d1/heartbeat"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    let (st, b) = call(
        M::GET,
        "/api/mobile/consent/pending".into(),
        owner.clone(),
        None,
    )
    .await;
    assert!(st == 200 && b["requests"] == json!([]), "{b}");
    let r = client
        .get(url("/api/mobile/consent/pending"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    assert_eq!(r.headers()["cache-control"], "private, no-store");
    let pending = "/api/mobile/consent/pending";
    let (st, b) = call(M::GET, pending.into(), other.clone(), None).await;
    assert!(st == 200 && b["requests"] == json!([]), "{b}");
    for token in [Some(&owner), Some(&other), None] {
        let mut request = client.head(url(pending));
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), if token.is_some() { 200 } else { 401 });
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        assert!(response.bytes().await.unwrap().is_empty());
    }
    for action in ["approve", "reject"] {
        let (st, _) = call(
            M::POST,
            format!("/api/mobile/consent/nope/{action}"),
            owner.clone(),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, 404, "{action}");
        let (st, _) = call(
            M::POST,
            format!("/api/mobile/consent/nope/{action}"),
            other.clone(),
            Some(json!({})),
        )
        .await;
        assert_eq!(st, 404, "{action}");
    }
}

/// Push registrations are stored per user through device registration, listed, tested and
/// removed only by their owner. Morning and evening routines are the caller's scheduler jobs:
/// a PUT creates one, a second PUT updates the same job, and other users never see it.
#[tokio::test]
async fn push_devices_and_routines_are_owner_scoped_through_the_binary() {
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
    let call = |method: reqwest::Method, path: &str, token: &str, body: Option<Value>| {
        let listing = matches!(path, "/api/mobile/push-devices" | "/api/mobile/routines");
        let mut request = client.request(method, url(path));
        if !token.is_empty() {
            request = request.bearer_auth(token);
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        async move {
            let response = request.send().await.unwrap();
            if listing {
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
    for (method, path) in [
        (M::GET, "/api/mobile/push-devices"),
        (M::DELETE, "/api/mobile/push-devices/phone"),
        (M::POST, "/api/mobile/push-devices/test"),
        (M::GET, "/api/mobile/routines"),
        (M::PUT, "/api/mobile/routines/morning"),
        (M::POST, "/api/mobile/devices/register"),
    ] {
        let (status, _) = call(method.clone(), path, "", Some(json!({}))).await;
        assert_eq!(status, 401, "{method} {path}");
    }

    // No registrations yet: the list is empty and a test push has no target.
    let (status, body) = call(M::GET, "/api/mobile/push-devices", &owner, None).await;
    assert_eq!((status, body), (200, json!({"devices": []})));
    let (status, body) = call(
        M::POST,
        "/api/mobile/push-devices/test",
        &owner,
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (status, &body["error"]),
        (404, &json!("No push devices registered for this user")),
        "{body}"
    );

    for (token, id, push) in [
        (&owner, "phone", "token-a"),
        (&owner, "watch", "token-b"),
        (&other, "tablet", "token-c"),
    ] {
        let (status, body) = call(
            M::POST,
            "/api/mobile/devices/register",
            token,
            Some(json!({"id": id, "name": id, "platform": "mobile", "pushToken": push})),
        )
        .await;
        assert_eq!(status, 200, "{body}");
    }
    for (token, expected) in [(owner.as_str(), 200), (other.as_str(), 200), ("", 401)] {
        let (status, body) = call(M::HEAD, "/api/mobile/push-devices", token, None).await;
        assert_eq!((status, body), (expected, json!("")));
    }
    let devices = |token: &'static str| {
        let call = &call;
        async move {
            let (status, body) = call(M::GET, "/api/mobile/push-devices", token, None).await;
            assert_eq!(status, 200, "{body}");
            assert_eq!(body.as_object().unwrap().len(), 1);
            for device in body["devices"].as_array().unwrap() {
                assert_eq!(device, &json!({"deviceId": device["deviceId"]}));
            }
            let mut ids: Vec<String> = body["devices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| d["deviceId"].as_str().unwrap().to_owned())
                .collect();
            ids.sort();
            ids
        }
    };
    let owner_token: &'static str = Box::leak(owner.clone().into_boxed_str());
    let other_token: &'static str = Box::leak(other.clone().into_boxed_str());
    assert_eq!(devices(owner_token).await, ["phone", "watch"]);
    assert_eq!(devices(other_token).await, ["tablet"]);

    // Re-registering a token on another device moves it rather than duplicating it.
    let (status, _) = call(
        M::POST,
        "/api/mobile/devices/register",
        &owner,
        Some(
            json!({"id": "phone-2", "name": "phone", "platform": "mobile", "pushToken": "token-a"}),
        ),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(devices(owner_token).await, ["phone-2", "watch"]);

    let (status, body) = call(
        M::POST,
        "/api/mobile/push-devices/test",
        &owner,
        Some(json!({"message": "hi"})),
    )
    .await;
    assert_eq!((status, body), (200, json!({"ok": true, "devices": 2})));
    let (status, body) = call(M::DELETE, "/api/mobile/push-devices/watch", &other, None).await;
    assert_eq!(
        (status, &body["error"]),
        (404, &json!("Push device not found")),
        "{body}"
    );
    let (status, body) = call(M::DELETE, "/api/mobile/push-devices/watch", &owner, None).await;
    assert_eq!((status, body), (200, json!({"ok": true})));
    assert_eq!(devices(owner_token).await, ["phone-2"]);
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    let stored: Vec<(String, String)> = db
        .prepare("SELECT device_id, user_id FROM mobile_push_registrations ORDER BY device_id")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(stored.len(), 2, "{stored:?}");

    // Routines.
    for (token, expected) in [(owner.as_str(), 200), (other.as_str(), 200), ("", 401)] {
        let (status, body) = call(M::HEAD, "/api/mobile/routines", token, None).await;
        assert_eq!((status, body), (expected, json!("")));
    }
    let (status, body) = call(M::GET, "/api/mobile/routines", &owner, None).await;
    assert_eq!((status, body), (200, json!({"routines": []})));
    for (kind, body, error) in [
        ("noon", json!({}), "Invalid routine kind"),
        ("morning", json!({"time": "25:00"}), "time must be HH:mm"),
        (
            "morning",
            json!({"timeZone": "Mars/Base"}),
            "Invalid timeZone",
        ),
    ] {
        let (status, reply) = call(
            M::PUT,
            &format!("/api/mobile/routines/{kind}"),
            &owner,
            Some(body),
        )
        .await;
        assert_eq!((status, &reply["error"]), (400, &json!(error)), "{reply}");
    }
    let (status, created) = call(
        M::PUT,
        "/api/mobile/routines/morning",
        &owner,
        Some(json!({"time": "06:45", "timeZone": "Europe/Berlin"})),
    )
    .await;
    assert_eq!(status, 200, "{created}");
    let routine = &created["routine"];
    assert_eq!(routine["name"], "Daily morning routine", "{created}");
    assert_eq!(routine["cron"], "45 06 * * *", "{created}");
    assert_eq!(routine["toolName"], "thread.control", "{created}");
    assert_eq!(routine["enabled"], true, "{created}");
    assert_eq!(
        routine["input"]["__jaitJobMeta"]["routineKind"], "morning",
        "{created}"
    );
    assert_eq!(
        routine["input"]["__jaitJobMeta"]["timeZone"], "Europe/Berlin",
        "{created}"
    );
    let routine_id = routine["id"].as_str().unwrap().to_owned();

    for zone in ["Europe//Berlin", "../Europe/Berlin", "Mars/Base"] {
        let (status, reply) = call(
            M::PUT,
            "/api/mobile/routines/morning",
            &owner,
            Some(json!({"time": "03:00", "timeZone": zone})),
        )
        .await;
        assert_eq!((status, &reply["error"]), (400, &json!("Invalid timeZone")));
    }
    let (status, unchanged) = call(M::GET, "/api/mobile/routines", &owner, None).await;
    assert_eq!(status, 200);
    let saved = &unchanged["routines"][0];
    assert_eq!(saved["id"], routine_id.as_str());
    assert_eq!(saved["cron"], "45 06 * * *");
    assert_eq!(saved["input"]["__jaitJobMeta"]["timeZone"], "Europe/Berlin");

    let (status, updated) = call(
        M::PUT,
        "/api/mobile/routines/morning",
        &owner,
        Some(json!({"time": "07:30", "enabled": false})),
    )
    .await;
    assert_eq!(status, 200, "{updated}");
    assert_eq!(updated["routine"]["id"], routine_id.as_str(), "{updated}");
    assert_eq!(updated["routine"]["cron"], "30 07 * * *", "{updated}");
    assert_eq!(updated["routine"]["enabled"], false, "{updated}");
    assert_eq!(
        updated["routine"]["input"]["__jaitJobMeta"]["timeZone"],
        "UTC"
    );

    let (status, listed) = call(M::GET, "/api/mobile/routines", &owner, None).await;
    assert_eq!(status, 200);
    let routines = listed["routines"].as_array().unwrap();
    assert_eq!(routines.len(), 1, "{listed}");
    assert_eq!(routines[0]["id"], routine_id.as_str());
    // The routine is an ordinary job of its owner, invisible to other users.
    let (status, jobs) = call(M::GET, "/api/jobs", &owner, None).await;
    assert_eq!(status, 200, "{jobs}");
    assert!(jobs.to_string().contains(&routine_id), "{jobs}");
    let (status, listed) = call(M::GET, "/api/mobile/routines", &other, None).await;
    assert_eq!(status, 200);
    assert_eq!(listed, json!({"routines": []}));
    let (_, jobs) = call(M::GET, "/api/jobs", &other, None).await;
    assert!(!jobs.to_string().contains(&routine_id), "{jobs}");
}
