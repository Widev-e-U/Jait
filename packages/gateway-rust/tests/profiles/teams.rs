//! Exercise the actual sign-in state machine with two owners, a private
//! viewer host and a loopback Graph provider. No real accounts are used.
use super::{Gateway, register_two_users};
use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, Method, Uri},
};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Client;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex},
    time::Duration,
};
use url::Url;

const REAUTH: &str = "/api/messenger/bridge-reauth/teams";
const ACCOUNT: &str = "8:orgid:00000000-0000-4000-8000-000000000001";
const TENANT: &str = "00000000-0000-4000-8000-000000000002";
const HOST: &str = r#"
set -eu
while [ ! -e "$HOME/connected" ]; do sleep 0.05; done
if [ -n "${JAIT_TEAMS_ACCOUNT_ID:-}" ]; then
  printf '{"state":"connected","accountId":"%s","tenantId":"%s"}\n' "$JAIT_TEAMS_ACCOUNT_ID" "$JAIT_TEAMS_TENANT_ID"
else
  printf '%s' "${JAIT_TEAMS_SIGN_IN_EMAIL:-}" > "$HOME/hint"
  printf '{"state":"connected"}\n'
fi"#;
const BROWSER: &str = r#"
set -eu
printf '%s' "$JAIT_SIGN_IN_URL" > "$HOME/$JAIT_PROFILE_SETUP.url"
printf '%s' "$JAIT_PROFILE_EPHEMERAL" > "$HOME/$JAIT_PROFILE_SETUP.ephemeral"
if [ "$JAIT_PROFILE_SETUP" = teams ]; then
  printf '{"containerName":"login","novncPort":45111}'
elif [ "$JAIT_PROFILE_SETUP" = teams-calendar ]; then
  printf '{"containerName":"calendar","novncPort":45112}'
else
  exit 1
fi"#;

type Exchange = Arc<Mutex<Vec<(String, String)>>>;
async fn graph(
    State(grants): State<Exchange>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> Json<Value> {
    if uri.path() == "/login.microsoftonline.com/common/oauth2/v2.0/token" {
        assert_eq!(method, Method::POST);
        let form: HashMap<_, _> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        assert_eq!(form["client_id"], "fixture");
        assert_eq!(form["client_secret"], "fixture-secret");
        assert_eq!(form["code"], "fixture-code");
        assert_eq!(form["grant_type"], "authorization_code");
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
        grants
            .lock()
            .unwrap()
            .push((challenge, form["redirect_uri"].clone()));
        return Json(json!({"access_token":"sample","refresh_token":"future","expires_in":3600}));
    }
    assert_eq!(method, Method::GET);
    assert_eq!(headers["authorization"], "Bearer sample");
    assert_eq!(headers["prefer"], r#"outlook.timezone="UTC""#);
    Json(match uri.path() {
        "/graph.microsoft.com/v1.0/me" => json!({"mail":"CALENDAR@example.test"}),
        "/graph.microsoft.com/v1.0/me/calendar" => json!({"id":"primary"}),
        "/graph.microsoft.com/v1.0/me/calendarView" => json!({"value":[{
            "id":"confirmation","subject":"Project meeting","start":{"dateTime":"2028-07-02T12:00:00"},
            "end":{"dateTime":"2028-07-02T12:30:00"}
        }]}),
        path => panic!("unexpected Graph request {path}"),
    })
}

async fn value(request: reqwest::RequestBuilder) -> Value {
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

async fn wait_for(http: &Client, login: &str, user: &str, phase: &str) -> Value {
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let state = value(http.get(login).bearer_auth(user)).await;
            if state["phase"] == phase {
                return state;
            }
            assert_ne!(state["phase"], "error", "{state}");
            assert_ne!(state["phase"], "done", "{state}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing login phase {phase}"))
}

fn oauth(gateway: &Gateway) -> HashMap<String, String> {
    let auth = fs::read_to_string(gateway.directory.join("teams-calendar.url")).unwrap();
    let url = Url::parse(&auth).unwrap();
    assert_eq!(
        url.origin().ascii_serialization(),
        "https://login.microsoftonline.com"
    );
    assert_eq!(url.path(), "/common/oauth2/v2.0/authorize");
    let fields: HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(fields["scope"], "offline_access User.Read Calendars.Read");
    assert_eq!(fields["code_challenge_method"], "S256");
    assert!(fields["state"].starts_with("teams-calendar."));
    assert_eq!(
        fields["redirect_uri"],
        format!(
            "{}/api/email/oauth/callback",
            gateway.base.replace("127.0.0.1", "localhost")
        )
    );
    assert!(!fields.contains_key("client_secret"));
    fields
}

async fn callback(http: &Client, gateway: &Gateway, state: &str, success: bool) -> String {
    let mut url = Url::parse(&format!("{}/api/email/oauth/callback", gateway.base)).unwrap();
    url.query_pairs_mut().append_pair("state", state);
    if success {
        url.query_pairs_mut().append_pair("code", "fixture-code");
    } else {
        url.query_pairs_mut().append_pair("error", "access_denied");
    }
    let response = http.get(url).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    response.text().await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn teams_calendar_sign_in_through_the_binary() {
    let grants = Exchange::default();
    let api = Router::new().fallback(graph).with_state(grants.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, api).await.unwrap() });
    let gateway = Gateway::start(&[
        ("JAIT_TEAMS_REAUTH_CMD", HOST.into()),
        ("JAIT_TEAMS_REMOVE_CMD", r#"cat > "$HOME/removed""#.into()),
        ("JAIT_TEAMS_REAUTH_POLL_INTERVAL_MS", "40".into()),
        ("JAIT_BROWSER_PROFILE_SETUP_CMD", BROWSER.into()),
        (
            "JAIT_BROWSER_PROFILE_STOP_CMD",
            r#"while [ ! -e "$HOME/release-close" ]; do sleep 0.05; done
printf '%s\n' "$JAIT_PROFILE_CONTAINER" >> "$HOME/closed""#
                .into(),
        ),
        ("JAIT_CALENDAR_API_BASE", format!("http://{address}")),
        ("OUTLOOK_OAUTH_CLIENT_ID", "fixture".into()),
        ("OUTLOOK_OAUTH_CLIENT_SECRET", "fixture-secret".into()),
    ]);
    let http = Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let (alice, bob) = register_two_users(&http, &gateway.base).await;
    let login = format!("{}{REAUTH}", gateway.base);
    let read = |name: &str| fs::read_to_string(gateway.directory.join(name)).unwrap();
    let start = || {
        http.post(&login)
            .bearer_auth(&alice)
            .json(&json!({"signInEmail":"alice@example.test"}))
    };
    let get = |path: &str, user: &str| {
        http.get(format!("{}{path}", gateway.base))
            .bearer_auth(user)
    };
    assert_eq!(http.post(&login).send().await.unwrap().status(), 401);
    let initial = value(start().header("x-forwarded-host", "outside.test")).await;
    assert_eq!(initial["phase"], "starting");
    let running = wait_for(&http, &login, &alice, "waiting_login").await;
    assert_eq!(
        running["liveViewUrl"],
        "/noVNC/vnc_lite.html?path=api/live-view/45111/websockify"
    );
    assert_eq!(value(start()).await["startedAt"], initial["startedAt"]);
    assert_eq!(read("teams.url"), "https://teams.microsoft.com/");
    assert_eq!(read("teams.ephemeral"), "1");
    assert_eq!(value(get(REAUTH, &bob)).await["phase"], "idle");
    assert!(value(get("/api/browser-profiles", &alice)).await["setup"].is_null());
    assert!(!gateway.directory.join("teams-calendar.url").exists());
    fs::write(gateway.directory.join("connected"), "yes").unwrap();
    let closing = wait_for(&http, &login, &alice, "applying").await;
    assert!(closing["liveViewUrl"].is_null());
    let retired = value(
        http.post(format!("{login}/passkey"))
            .bearer_auth(&alice)
            .json(&json!({"startedAt":initial["startedAt"]})),
    )
    .await;
    assert_eq!(retired["status"], "closed");
    assert!(!gateway.directory.join("teams-calendar.url").exists());
    fs::write(gateway.directory.join("release-close"), "yes").unwrap();
    let consent = wait_for(&http, &login, &alice, "calendar").await;
    assert_eq!(
        consent["liveViewUrl"],
        "/noVNC/vnc_lite.html?path=api/live-view/45112/websockify"
    );
    assert_eq!(read("closed"), "login\n");
    assert_eq!(read("hint"), "alice@example.test");
    assert_eq!(read("teams-calendar.ephemeral"), "1");
    let fields = oauth(&gateway);
    assert_eq!(fields["login_hint"], "alice@example.test");
    for user in [&alice, &bob] {
        let public = value(get(REAUTH, user)).await.to_string();
        assert!(!public.contains("teams-calendar."));
        assert!(!public.contains("alice@example.test"));
    }
    assert_eq!(
        callback(&http, &gateway, &fields["state"], true).await,
        "Calendar connected."
    );
    assert_eq!(
        callback(&http, &gateway, &fields["state"], true).await,
        "Calendar access was not granted."
    );
    let done = wait_for(&http, &login, &alice, "done").await;
    assert_eq!(done["calendarConnected"], true);
    assert!(done["liveViewUrl"].is_null());
    assert_eq!(read("closed"), "login\ncalendar\n");
    let accounts = value(get("/api/calendar/accounts", &alice)).await;
    assert_eq!(accounts["accounts"][0]["email"], "calendar@example.test");
    assert_eq!(accounts["accounts"][0]["provider"], "microsoft");
    assert!(!accounts.to_string().contains("sample"));
    assert_eq!(
        value(get("/api/calendar/accounts", &bob)).await["accounts"],
        json!([])
    );
    let events = value(get(
        "/api/calendar/events?timeMin=2028-07-01T00%3A00%3A00Z&timeMax=2028-07-09T00%3A00%3A00Z",
        &alice,
    ))
    .await;
    assert_eq!(events["events"][0]["title"], "Project meeting", "{events}");

    // Failures and cancellation consume the state even for a second sign-in.
    for cancel in [false, true] {
        assert_eq!(value(start()).await["phase"], "starting");
        wait_for(&http, &login, &alice, "calendar").await;
        let retry = oauth(&gateway);
        assert_ne!(retry["state"], fields["state"]);
        if cancel {
            assert_eq!(
                value(http.delete(&login).bearer_auth(&alice)).await["phase"],
                "idle"
            );
        } else {
            assert_eq!(
                callback(&http, &gateway, &retry["state"], false).await,
                "Calendar access was not granted."
            );
            assert_eq!(
                wait_for(&http, &login, &alice, "done").await["calendarConnected"],
                false
            );
        }
        assert_eq!(
            callback(&http, &gateway, &retry["state"], true).await,
            "Calendar access was not granted."
        );
    }
    assert_eq!(
        &*grants.lock().unwrap(),
        &[(
            fields["code_challenge"].clone(),
            fields["redirect_uri"].clone()
        )]
    );
    tokio::time::timeout(Duration::from_secs(6), async {
        while read("closed").lines().count() < 6 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();

    let guest = json!({"accountId":ACCOUNT,"tenantId":TENANT});
    value(http.post(&login).bearer_auth(&alice).json(&guest)).await;
    let guest = wait_for(&http, &login, &alice, "done").await;
    assert!(guest["calendarConnected"].is_null());
    assert_eq!(
        read("teams.url"),
        format!("https://teams.microsoft.com/v2/?tenantId={TENANT}")
    );
    assert_eq!(read("closed").lines().count(), 7);
    let remove = format!(
        "{}/api/messenger/bridge-accounts/teams?id={ACCOUNT}",
        gateway.base
    );
    assert_eq!(
        http.delete(format!("{remove}&id=duplicate"))
            .bearer_auth(&alice)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert!(!gateway.directory.join("removed").exists());
    value(http.delete(remove).bearer_auth(&alice)).await;
    assert_eq!(read("removed"), ACCOUNT);
    server.abort();
}

#[tokio::test]
async fn teams_calendar_requires_a_confirmed_bridge_login() {
    for command in [
        "",
        "printf '{\"state\":\"error\",\"detail\":\"private value\"}'",
        "printf '{\"state\":\"connected\"}'",
    ] {
        let gateway = Gateway::start(&[("JAIT_TEAMS_REAUTH_CMD", command.into())]);
        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();
        let (alice, _bob) = register_two_users(&http, &gateway.base).await;
        let url = format!("{}{REAUTH}", gateway.base);
        let start = value(
            http.post(&url)
                .bearer_auth(&alice)
                .json(&json!({"accountId":ACCOUNT,"tenantId":TENANT})),
        )
        .await;
        let result = if command.is_empty() {
            start
        } else {
            wait_for(&http, &url, &alice, "error").await
        };
        assert_eq!(result["phase"], "error");
        assert!(!result.to_string().contains("private value"));
        assert!(result["liveViewUrl"].is_null());
    }
}
