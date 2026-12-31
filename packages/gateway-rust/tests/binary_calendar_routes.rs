//! Calendar routes through the production binary.
#[path = "calendar/provider.rs"]
mod provider;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        Self::with_provider("")
    }
    fn with_provider(origin: &str) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-calendar-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_CALENDAR_API_BASE", origin)
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && value["event"] == "gateway.ready"
                {
                    let _ = tx.send(value["address"].as_str().unwrap_or("").to_owned());
                    return;
                }
            }
        });
        let address = match rx.recv_timeout(Duration::from_secs(30)) {
            Ok(address) => address,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("gateway failed to become ready: {error}");
            }
        };
        assert!(address.starts_with("127.0.0.1:"));
        Self {
            child,
            directory,
            base: format!("http://{address}"),
        }
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
struct CalendarClient {
    http: reqwest::Client,
    base: String,
    token: String,
}

impl CalendarClient {
    async fn register(gateway: &Gateway, username: &str, invitation: Option<&Value>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let mut body = json!({"username": username, "password": "calendar-test-pass"});
        if let Some(invitation) = invitation {
            body["invitation"] = invitation.clone();
        }
        let response = calendar_json(
            http.post(format!("{}/api/auth/register", gateway.base))
                .json(&body),
            200,
        )
        .await;
        Self {
            http,
            base: gateway.base.clone(),
            token: response["access_token"].as_str().unwrap().to_owned(),
        }
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token)
    }

    async fn publish(&self, device: &str, name: &str, calendars: Value, events: Value) -> Value {
        let response = calendar_json(
            self.request(reqwest::Method::POST, "/api/calendar/device/sync")
                .json(&json!({
                    "deviceId": device, "deviceName": name, "calendars": calendars, "events": events
                })),
            200,
        )
        .await;
        response["account"].clone()
    }

    async fn accounts(&self) -> Value {
        calendar_json(
            self.request(reqwest::Method::GET, "/api/calendar/accounts"),
            200,
        )
        .await["accounts"]
            .clone()
    }

    fn calendars(&self, account_id: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, "/api/calendar/calendars")
            .query(&[("accountId", account_id)])
    }

    fn events(&self, account_id: &str) -> reqwest::RequestBuilder {
        self.request(reqwest::Method::GET, "/api/calendar/events")
            .query(&[
                ("accountId", account_id),
                ("timeMin", "2030-01-03T00:00:00.000Z"),
                ("timeMax", "2030-01-04T00:00:00.000Z"),
            ])
    }
}

async fn calendar_json(request: reqwest::RequestBuilder, expected_status: u16) -> Value {
    let response = request.send().await.unwrap();
    let url = response.url().clone();
    let status = response.status();
    let text = response.text().await.unwrap();
    assert_eq!(status, expected_status, "{url}: {text}");
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{url} returned invalid JSON: {error}: {text}"))
}

#[tokio::test]
async fn phone_resync_replaces_the_snapshot_and_keeps_the_account() {
    let gateway = Gateway::start();
    let owner = CalendarClient::register(&gateway, "calendar_owner", None).await;
    let first = owner
        .publish(
            "work-phone",
            "Work phone",
            json!([{"id":"archive"}]),
            json!([{
                "id":"old-shift", "calendarId":"archive", "title":"Old shift",
                "start":"2030-01-03T08:00:00.000Z", "end":"2030-01-03T09:00:00.000Z"
            }]),
        )
        .await;
    let id = first["id"].as_str().unwrap();
    let before = calendar_json(owner.events(id), 200).await;
    assert_eq!(before["events"][0]["id"], "old-shift");

    let new_events = json!([{
        "id":"new-shift", "calendarId":"rota", "title":"New shift",
        "start":"2030-01-03T10:00:00.000Z", "end":"2030-01-03T11:00:00.000Z"
    }]);
    let updated = owner
        .publish(
            "work-phone",
            "Renamed phone",
            json!([{"id":"rota"}]),
            new_events.clone(),
        )
        .await;
    assert_eq!(updated["id"], id);
    assert_eq!(updated["createdAt"], first["createdAt"]);
    assert_eq!(updated["displayName"], "Renamed phone");
    assert_eq!(owner.accounts().await, json!([updated]));
    assert_eq!(
        calendar_json(owner.calendars(id), 200).await["calendars"],
        json!([{"id":"rota"}])
    );
    assert_eq!(
        calendar_json(owner.events(id), 200).await["events"],
        new_events
    );

    owner
        .publish("work-phone", "Renamed phone", json!([]), json!([]))
        .await;
    assert_eq!(
        calendar_json(owner.calendars(id), 200).await["calendars"],
        json!([])
    );
    assert_eq!(
        calendar_json(owner.events(id), 200).await["events"],
        json!([])
    );
}

#[tokio::test]
async fn two_users_can_sync_the_same_device_id_without_mixing_calendars() {
    let gateway = Gateway::start();
    let owner = CalendarClient::register(&gateway, "calendar_owner", None).await;
    let invite = calendar_json(
        owner
            .request(reqwest::Method::POST, "/api/auth/invitations")
            .json(&json!({})),
        200,
    )
    .await;
    let guest =
        CalendarClient::register(&gateway, "calendar_guest", Some(&invite["invitation"])).await;

    let first = owner
        .publish("phone", "Work phone", json!([{"id":"work"}]), json!([]))
        .await;
    let second = guest
        .publish(
            "phone",
            "Personal phone",
            json!([{"id":"personal"}]),
            json!([]),
        )
        .await;
    let owner_id = first["id"].as_str().unwrap();
    let guest_id = second["id"].as_str().unwrap();
    assert_ne!(owner_id, guest_id);
    assert_eq!(owner.accounts().await, json!([first]));
    assert_eq!(guest.accounts().await, json!([second]));
    assert_eq!(
        calendar_json(owner.calendars(owner_id), 200).await["calendars"],
        json!([{"id":"work"}])
    );
    assert_eq!(
        calendar_json(guest.calendars(guest_id), 200).await["calendars"],
        json!([{"id":"personal"}])
    );
    for denied_request in [guest.calendars(owner_id), owner.events(guest_id)] {
        let reply = calendar_json(denied_request, 400).await;
        assert!(reply["error"].as_str().unwrap().ends_with("not found."));
    }
}

#[tokio::test]
async fn calendar_search_combines_range_calendar_text_and_limit() {
    let gateway = Gateway::start();
    let owner = CalendarClient::register(&gateway, "calendar_owner", None).await;
    let event = |id, calendar_id, start, end, description, location| {
        json!({
            "id": id, "calendarId": calendar_id, "title": "Shift",
            "start": start, "end": end, "description": description, "location": location
        })
    };
    let overnight = event(
        "overnight",
        "work",
        "2030-01-02T22:00:00.000Z",
        "2030-01-03T04:00:00.000Z",
        "Handoff with the Zürich team",
        "Remote",
    );
    let daytime = event(
        "daytime",
        "work",
        "2030-01-03T08:00:00.000Z",
        "2030-01-03T12:00:00.000Z",
        "Support rotation",
        "Zürich office",
    );
    let account = owner
        .publish(
            "work-phone",
            "Work phone",
            json!([{"id":"work"},{"id":"personal"}]),
            json!([
                daytime,
                overnight,
                event(
                    "outside",
                    "work",
                    "2030-01-05T08:00:00.000Z",
                    "2030-01-05T10:00:00.000Z",
                    "Support",
                    "Zürich"
                ),
                event(
                    "other-calendar",
                    "personal",
                    "2030-01-03T08:00:00.000Z",
                    "2030-01-03T12:00:00.000Z",
                    "Appointment",
                    "Zürich"
                ),
                event(
                    "other-text",
                    "work",
                    "2030-01-03T08:00:00.000Z",
                    "2030-01-03T12:00:00.000Z",
                    "Training",
                    "Remote"
                )
            ]),
        )
        .await;
    let id = account["id"].as_str().unwrap();
    let filtered = || {
        owner
            .events(id)
            .query(&[("calendarId", "work"), ("q", "  ZÜRICH  ")])
    };
    assert_eq!(
        calendar_json(filtered(), 200).await["events"],
        json!([overnight, daytime])
    );
    assert_eq!(
        calendar_json(filtered().query(&[("limit", 1)]), 200).await["events"],
        json!([overnight])
    );
}

#[tokio::test]
async fn calendar_routes_through_the_binary() {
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
            let mut request = client.request(method, target).bearer_auth(token);
            if let Some(body) = body {
                request = request.json(&body);
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let text = response.text().await.unwrap();
            (
                status,
                serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
            )
        }
    };
    use reqwest::Method as M;

    let o = owner.clone();
    let x = other.clone();
    let (st, _) = call(M::GET, "/api/calendar/config".into(), String::new(), None).await;
    assert_eq!(st, 401);

    let (st, b) = call(M::GET, "/api/calendar/config".into(), o.clone(), None).await;
    assert!(st == 200 && b["providers"]["google"] == false, "{b}");
    let (st, _) = call(
        M::POST,
        "/api/calendar/config/google".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    let (st, b) = call(
        M::POST,
        "/api/calendar/config/google".into(),
        o.clone(),
        Some(json!({"clientId":"id","clientSecret":"secret"})),
    )
    .await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let (_, b) = call(M::GET, "/api/calendar/config".into(), o.clone(), None).await;
    assert_eq!(b["providers"]["google"], true, "{b}");
    let (_, b) = call(M::GET, "/api/calendar/config".into(), x.clone(), None).await;
    assert_eq!(b["providers"]["google"], false, "{b}");

    for method in [M::GET, M::HEAD] {
        for token in [Some(&o), Some(&x), None] {
            let mut request = client.request(method.clone(), url("/api/calendar/config"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            let status = if token.is_some() { 200 } else { 401 };
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            assert!(!body.contains("secret"));
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if token.is_some() {
                let data: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(
                    data,
                    json!({
                        "providers": {"google": token == Some(&o)},
                        "redirectUri": url("/api/calendar/oauth/callback")
                    })
                );
            } else {
                assert!(!body.contains("providers"));
                assert!(!body.contains("redirectUri"));
                assert!(!body.contains("/api/calendar/oauth/callback"));
            }
        }
    }

    let (st, b) = call(M::GET, "/api/calendar/accounts".into(), o.clone(), None).await;
    assert!(st == 200 && b["accounts"] == json!([]), "{b}");
    let (st, _) = call(
        M::POST,
        "/api/calendar/device/sync".into(),
        o.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 400);
    // A failed snapshot write must roll back the account.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    db.execute_batch("CREATE TRIGGER reject_snapshot BEFORE INSERT ON device_calendar_snapshots BEGIN SELECT RAISE(ABORT, 'injected failure'); END;").unwrap();
    let (st, _) = call(
        M::POST,
        "/api/calendar/device/sync".into(),
        o.clone(),
        Some(json!({"deviceId":"failed","calendars":[],"events":[]})),
    )
    .await;
    assert_eq!(st, 500);
    let (_, accounts) = call(M::GET, "/api/calendar/accounts".into(), o.clone(), None).await;
    assert_eq!(accounts["accounts"], json!([]));
    db.execute_batch("DROP TRIGGER reject_snapshot").unwrap();

    let (st, b) = call(
        M::POST,
        "/api/calendar/device/sync".into(),
        o.clone(),
        Some(json!({"deviceId":"dev-1","deviceName":"Phone","calendars":[{"id":"work"}],"events":[{"id":"later","calendarId":"work","title":"Planning","start":"2030-01-03T10:00:00.000Z","end":"2030-01-03T11:00:00.000Z"},{"id":"earlier","calendarId":"work","title":"Planning","start":"2030-01-02T10:00:00.000Z","end":"2030-01-02T11:00:00.000Z"}]})),
    )
    .await;
    assert_eq!(st, 200, "{b}");
    let account_id = b["account"]["id"].as_str().unwrap().to_owned();
    let create_tool_session =
        |token: String| call(M::POST, "/api/sessions".into(), token, Some(json!({})));
    let (status, owner_session) = create_tool_session(o.clone()).await;
    assert_eq!(status, 201, "{owner_session}");
    let (status, other_session) = create_tool_session(x.clone()).await;
    assert_eq!(status, 201, "{other_session}");

    let execute_with_consent = |request: reqwest::RequestBuilder, token: String| {
        let pending_url = url("/api/consent/pending");
        let base = gateway.base.clone();
        let client = client.clone();
        async move {
            let approve = async {
                let request = tokio::time::timeout(Duration::from_secs(8), async {
                    loop {
                        let pending: Value = client
                            .get(&pending_url)
                            .bearer_auth(&token)
                            .send()
                            .await
                            .unwrap()
                            .error_for_status()
                            .unwrap()
                            .json()
                            .await
                            .unwrap();
                        if let Some(id) = pending["requests"][0]["id"].as_str() {
                            break id.to_owned();
                        }
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                })
                .await
                .expect("calendar tools must request consent");
                client
                    .post(format!("{base}/api/consent/{request}/approve"))
                    .bearer_auth(token)
                    .json(&json!({}))
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap();
            };
            let (response, ()) = tokio::join!(request.send(), approve);
            response
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let list_tool =
        |token: &str, session: &Value| {
            client.post(url("/api/tools/execute")).bearer_auth(token).json(&json!({
            "tool":"calendar_list", "sessionId":session["id"], "input":{"accountId":account_id},
        }))
        };
    let listed = execute_with_consent(list_tool(&o, &owner_session), o.clone()).await;
    assert_eq!(listed["ok"], true, "{listed}");
    assert_eq!(listed["data"]["calendars"][0]["id"], "work", "{listed}");
    let hidden = execute_with_consent(list_tool(&x, &other_session), x.clone()).await;
    assert_eq!(hidden["ok"], false, "{hidden}");
    assert!(
        hidden["message"]
            .as_str()
            .unwrap_or_default()
            .contains("not found"),
        "{hidden}"
    );

    let events = client
        .post(url("/mcp"))
        .bearer_auth(&o)
        .header("x-jait-session-id", owner_session["id"].as_str().unwrap())
        .json(
            &json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{
                "name":"calendar_events", "arguments":{"accountId":account_id, "calendarId":"work",
                    "timeMin":"2030-01-02T00:00:00.000Z", "timeMax":"2030-01-03T00:00:00.000Z"}
            }}),
        );
    let events = execute_with_consent(events, o.clone()).await;
    assert_eq!(events["result"]["isError"], false, "{events}");
    let result: Value =
        serde_json::from_str(events["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(
        result["data"]["events"].as_array().unwrap().len(),
        1,
        "{result}"
    );
    assert_eq!(result["data"]["events"][0]["id"], "earlier", "{result}");
    db.execute_batch("CREATE TRIGGER reject_snapshot_update BEFORE UPDATE ON device_calendar_snapshots BEGIN SELECT RAISE(ABORT, 'injected failure'); END;").unwrap();
    let (st, _) = call(
        M::POST,
        "/api/calendar/device/sync".into(),
        o.clone(),
        Some(json!({"deviceId":"dev-1","deviceName":"Changed","calendars":[],"events":[]})),
    )
    .await;
    assert_eq!(st, 500);
    let (_, accounts) = call(M::GET, "/api/calendar/accounts".into(), o.clone(), None).await;
    assert_eq!(accounts["accounts"][0]["displayName"], "Phone");
    db.execute_batch("DROP TRIGGER reject_snapshot_update")
        .unwrap();
    let (_, b) = call(M::GET, "/api/calendar/accounts".into(), o.clone(), None).await;
    assert_eq!(b["accounts"].as_array().unwrap().len(), 1, "{b}");
    let (_, b) = call(M::GET, "/api/calendar/accounts".into(), x.clone(), None).await;
    assert_eq!(b["accounts"], json!([]), "{b}");

    for method in [M::GET, M::HEAD] {
        for token in [Some(&o), Some(&x), None] {
            let mut request = client.request(method.clone(), url("/api/calendar/accounts"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            let status = if token.is_some() { 200 } else { 401 };
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if token == Some(&o) {
                let data: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(data["accounts"][0]["displayName"], "Phone");
            } else if token.is_some() {
                let data: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(data["accounts"], json!([]));
            } else {
                assert!(!body.contains("Phone"));
            }
        }
    }

    for method in [M::GET, M::HEAD] {
        for (token, explicit, status) in [
            (Some(&o), false, 200),
            (Some(&x), false, 400),
            (Some(&x), true, 400),
            (None, false, 401),
        ] {
            let mut request = client.request(method.clone(), url("/api/calendar/calendars"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            if explicit {
                request = request.query(&[("accountId", &account_id)]);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if status == 200 {
                let data: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(data["account"]["id"], account_id);
                assert_eq!(data["calendars"], json!([{"id":"work"}]));
            } else {
                assert!(!body.contains("Phone") && !body.contains("work"));
            }
        }
    }

    let (st, b) = call(M::GET, "/api/calendar/calendars".into(), o.clone(), None).await;
    assert_eq!(st, 200);
    assert_eq!(b["calendars"], json!([{"id":"work"}]));
    let (st, b) = call(
        M::GET,
        "/api/calendar/events?timeMin=2030-01-01T00%3A00%3A00Z&timeMax=2030-01-05T00%3A00%3A00Z&calendarId=work&q=planning&limit=1".into(),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200);
    assert_eq!(b["events"].as_array().unwrap().len(), 1);
    assert_eq!(b["events"][0]["id"], "earlier");
    for method in [M::GET, M::HEAD] {
        let start = "2030-01-01T00:00:00Z";
        let end = "2030-01-05T00:00:00Z";
        for (token, until, status) in [
            (Some(&o), end, 200),
            (Some(&o), start, 400),
            (Some(&x), end, 400),
            (None, end, 401),
        ] {
            let mut request = client
                .request(method.clone(), url("/api/calendar/events"))
                .query(&[("timeMin", start), ("timeMax", until), ("limit", "1")]);
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if status == 200 {
                let data: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(data["account"]["id"], account_id);
                assert_eq!(data["events"].as_array().unwrap().len(), 1);
                assert_eq!(data["events"][0]["id"], "earlier");
            } else {
                assert!(!body.contains("Planning") && !body.contains("Phone"));
                if until == start {
                    assert!(body.contains("timeMax must be after timeMin"));
                }
            }
        }
    }

    // The owner's saved client starts a consent flow with PKCE and a state bound to the callback.
    let (st, b) = call(
        M::GET,
        "/api/calendar/connect/google".into(),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{b}");
    let redirect = b["redirectUri"].as_str().unwrap().to_owned();
    assert!(redirect.ends_with("/api/calendar/oauth/callback"), "{b}");
    let auth_url = url::Url::parse(b["authUrl"].as_str().unwrap()).unwrap();
    assert_eq!(auth_url.host_str(), Some("accounts.google.com"), "{b}");
    let params: std::collections::HashMap<String, String> =
        auth_url.query_pairs().into_owned().collect();
    assert_eq!(params["client_id"], "id", "{b}");
    assert_eq!(params["redirect_uri"], redirect, "{b}");
    assert_eq!(params["response_type"], "code", "{b}");
    assert_eq!(params["code_challenge_method"], "S256", "{b}");
    assert_eq!(params["access_type"], "offline", "{b}");
    assert!(params["state"].len() >= 24, "{b}");
    assert!(!params["code_challenge"].is_empty(), "{b}");
    for method in [M::GET, M::HEAD] {
        for (token, status) in [(Some(&o), 200), (Some(&x), 400), (None, 401)] {
            let mut request = client.request(method.clone(), url("/api/calendar/connect/google"));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            let response = request.send().await.unwrap();
            assert_eq!(response.status().as_u16(), status);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            let body = response.text().await.unwrap();
            assert!(!body.contains("secret"));
            if method == M::HEAD {
                assert!(body.is_empty());
            } else if status == 200 {
                let data: Value = serde_json::from_str(&body).unwrap();
                assert_eq!(data["redirectUri"], redirect);
                let link = url::Url::parse(data["authUrl"].as_str().unwrap()).unwrap();
                assert_eq!(link.host_str(), Some("accounts.google.com"));
                let fresh: std::collections::HashMap<String, String> =
                    link.query_pairs().into_owned().collect();
                assert_eq!(fresh["redirect_uri"], redirect);
                assert_eq!(fresh["code_challenge_method"], "S256");
                assert!(!fresh["code_challenge"].is_empty());
                assert!(fresh["state"].len() >= 24);
                assert_ne!(fresh["state"], params["state"]);
            } else {
                assert!(!body.contains("authUrl"));
                assert!(!body.contains("redirectUri"));
                assert!(!body.contains("accounts.google.com"));
                assert!(!body.contains(&params["state"]));
            }
        }
    }
    // The other account saved no credentials, so the same route refuses to start a flow.
    let (st, b) = call(
        M::GET,
        "/api/calendar/connect/google".into(),
        x.clone(),
        None,
    )
    .await;
    assert_eq!(st, 400, "{b}");
    assert!(
        b["error"]
            .as_str()
            .unwrap_or_default()
            .contains("not configured"),
        "{b}"
    );

    for method in [M::GET, M::HEAD] {
        for (query, expected) in [
            ("", "Missing authorization code."),
            (
                "?error=denied&error_description=%3Cdenied%3E",
                "&lt;denied&gt;",
            ),
            (
                "?state=unknown-state&code=unused-code",
                "OAuth state is invalid or expired. Please retry connecting.",
            ),
        ] {
            let response = client
                .request(
                    method.clone(),
                    url(&format!("/api/calendar/oauth/callback{query}")),
                )
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 200);
            assert_eq!(response.headers()["cache-control"], "private, no-store");
            assert_eq!(
                response.headers()["content-type"],
                "text/html; charset=utf-8"
            );
            let body = response.text().await.unwrap();
            if method == M::HEAD {
                assert!(body.is_empty());
            } else {
                assert!(body.contains("Connection failed"));
                assert!(body.contains(expected));
                assert!(!body.contains("<denied>"));
                assert!(!body.contains("unused-code"));
                assert!(!body.contains("unknown-state"));
            }
        }
        let response = client
            .request(
                method.clone(),
                url("/api/calendar/oauth/callback?error=denied"),
            )
            .header("origin", "https://disallowed.invalid")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 403);
        assert_eq!(response.headers()["cache-control"], "private, no-store");
        let body = response.text().await.unwrap();
        if method == M::HEAD {
            assert!(body.is_empty());
        } else {
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&body).unwrap(),
                json!({"error":"ORIGIN_FORBIDDEN"})
            );
        }
    }

    let response = client
        .get(url("/api/calendar/oauth/callback"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(
        response
            .text()
            .await
            .unwrap()
            .contains("Missing authorization code")
    );

    let (st, _) = call(
        M::DELETE,
        format!("/api/calendar/accounts/{account_id}"),
        x.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404);
    let (st, b) = call(
        M::DELETE,
        format!("/api/calendar/accounts/{account_id}"),
        o.clone(),
        None,
    )
    .await;
    assert!(st == 200 && b["ok"] == true, "{b}");
    let (st, _) = call(
        M::DELETE,
        format!("/api/calendar/accounts/{account_id}"),
        o.clone(),
        None,
    )
    .await;
    assert_eq!(st, 404);
}
