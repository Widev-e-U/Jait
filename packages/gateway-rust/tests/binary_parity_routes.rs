//! Black-box production binary tests for browser profiles, Teams passkey & calendar
//! authorization, and per-user consent tool approvals.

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
    fn start(extra_env: &[(&str, String)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-parity-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("HOME", &directory)
            .env("JAIT_STATE_DIR", directory.join("state"))
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-parity-routes-secret")
            .env("HOOK_SECRET", "isolated-parity-hook-secret")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().unwrap();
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

async fn register_owner(client: &reqwest::Client, base: &str, username: &str) -> String {
    let resp = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": username,
            "password": format!("{username}-password-12345"),
        }))
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let body: Value = resp.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    body["access_token"].as_str().unwrap().to_owned()
}

async fn register_invited(
    client: &reqwest::Client,
    base: &str,
    owner_token: &str,
    username: &str,
) -> String {
    let invite: Value = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let resp = client
        .post(format!("{base}/api/auth/register"))
        .json(&json!({
            "username": username,
            "password": format!("{username}-password-12345"),
            "invitation": invite["invitation"],
        }))
        .send()
        .await
        .unwrap();
    let status = resp.status().as_u16();
    let body: Value = resp.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    body["access_token"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn browser_profiles_routes_are_owner_scoped_and_validated_through_the_binary() {
    let gw = Gateway::start(&[]);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let alice = register_owner(&client, &gw.base, "alice").await;
    let bob = register_invited(&client, &gw.base, &alice, "bob").await;

    let unauth = client
        .get(format!("{}/api/browser-profiles", gw.base))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    let initial = client
        .get(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap();
    assert_eq!(initial.status().as_u16(), 200);
    assert_eq!(
        initial
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let initial_body: Value = initial.json().await.unwrap();
    assert_eq!(
        initial_body,
        json!({"profiles": [], "agents": null, "teams": null, "setup": null})
    );

    let bad = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"action": "create", "name": "   "}))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status().as_u16(), 400);

    let created = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"action": "create", "name": "Work"}))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status().as_u16(), 200);
    let created_body: Value = created.json().await.unwrap();
    let id = created_body["profiles"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Case-insensitive duplicate name rejected with 409.
    let dup = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"action": "create", "name": "work"}))
        .send()
        .await
        .unwrap();
    assert_eq!(dup.status().as_u16(), 409);

    // Other user sees isolated profile list and cannot select alice's profile.
    let bob_list: Value = client
        .get(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&bob)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bob_list["profiles"], json!([]));
    let bob_select = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&bob)
        .json(&json!({"action": "select", "target": "agents", "id": id}))
        .send()
        .await
        .unwrap();
    assert_eq!(bob_select.status().as_u16(), 409);

    let selected: Value = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"action": "select", "target": "teams", "id": id}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(selected["teams"], json!(id));

    let renamed: Value = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"action": "rename", "id": id, "name": "Office"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(renamed["profiles"][0]["name"], json!("Office"));

    // Open with no container runtime on PATH fails cleanly with 503 and leaves profile unbusy.
    let open_failed = client
        .post(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"action": "open", "id": id}))
        .send()
        .await
        .unwrap();
    assert_eq!(open_failed.status().as_u16(), 503);

    let after: Value = client
        .get(format!("{}/api/browser-profiles", gw.base))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(after["profiles"][0].get("busy").is_none());
    assert_eq!(after["setup"], Value::Null);
}

#[tokio::test]
async fn teams_passkey_and_calendar_authorization_work_through_the_binary() {
    let signal_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-parity-routes-tests")
        .join(format!("signal-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&signal_dir).unwrap();
    let signal_file = signal_dir.join("done.flag");
    let gw = Gateway::start(&[
        ("JAIT_TEAMS_REAUTH_POLL_INTERVAL_MS", "25".into()),
        (
            "JAIT_TEAMS_REAUTH_SIGNAL_FILE",
            signal_file.to_string_lossy().into_owned(),
        ),
    ]);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let alice = register_owner(&client, &gw.base, "alice").await;
    let bob = register_invited(&client, &gw.base, &alice, "bob").await;

    // Passkey requires auth and strict schema.
    assert_eq!(
        client
            .post(format!(
                "{}/api/messenger/bridge-reauth/teams/passkey",
                gw.base
            ))
            .json(&json!({"startedAt": "2026-01-01T00:00:00.000Z"}))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        401
    );
    assert_eq!(
        client
            .post(format!(
                "{}/api/messenger/bridge-reauth/teams/passkey",
                gw.base
            ))
            .bearer_auth(&alice)
            .json(&json!({"startedAt": "not-a-date"}))
            .send()
            .await
            .unwrap()
            .status()
            .as_u16(),
        400
    );
    let idle: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams/passkey",
            gw.base
        ))
        .bearer_auth(&alice)
        .json(&json!({"startedAt": "2026-01-01T00:00:00.000Z"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(idle, json!({"status": "closed"}));

    // Start Teams reauth and exercise passkey owner/reference/active checks.
    let started: Value = client
        .post(format!("{}/api/messenger/bridge-reauth/teams", gw.base))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(started["phase"], "waiting_login");
    let started_at = started["startedAt"].as_str().unwrap().to_owned();

    let foreign: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams/passkey",
            gw.base
        ))
        .bearer_auth(&bob)
        .json(&json!({"startedAt": started_at}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(foreign, json!({"status": "closed"}));

    let missing_ref: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams/passkey",
            gw.base
        ))
        .bearer_auth(&alice)
        .json(&json!({
            "startedAt": started_at,
            "referenceId": uuid::Uuid::new_v4().to_string(),
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(missing_ref, json!({"status": "missing"}));

    let active: Value = client
        .post(format!(
            "{}/api/messenger/bridge-reauth/teams/passkey",
            gw.base
        ))
        .bearer_auth(&alice)
        .json(&json!({"startedAt": started_at}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(active, json!({"status": "unavailable"}));

    // Configure Outlook OAuth credentials so teamsCalendarAuthorization starts when reauth finishes.
    let cfg = client
        .post(format!("{}/api/email/config/outlook", gw.base))
        .bearer_auth(&alice)
        .json(&json!({"clientId": "ms-client-id", "clientSecret": "ms-client-secret"}))
        .send()
        .await
        .unwrap();
    assert_eq!(cfg.status().as_u16(), 200);

    std::fs::write(&signal_file, "ok").unwrap();
    let mut reached_calendar = false;
    for _ in 0..80 {
        let state: Value = client
            .get(format!("{}/api/messenger/bridge-reauth/teams", gw.base))
            .bearer_auth(&alice)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if state["phase"] == "calendar" {
            reached_calendar = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        reached_calendar,
        "expected Teams reauth to transition to teamsCalendarAuthorization phase"
    );

    // Unknown/cancelled teams-calendar OAuth callback returns text/plain no-store denial.
    let cb = client
        .get(format!(
            "{}/api/email/oauth/callback?state=teams-calendar.unknown&error=access_denied",
            gw.base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cb.status().as_u16(), 200);
    assert_eq!(
        cb.headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    assert_eq!(cb.text().await.unwrap(), "Calendar access was not granted.");

    let cancelled: Value = client
        .delete(format!("{}/api/messenger/bridge-reauth/teams", gw.base))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(cancelled["phase"], "idle");
    let _ = std::fs::remove_dir_all(&signal_dir);
}

#[tokio::test]
async fn consent_tool_approvals_routes_are_owner_scoped_and_persisted_through_the_binary() {
    let gw = Gateway::start(&[]);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let alice = register_owner(&client, &gw.base, "alice").await;
    let bob = register_invited(&client, &gw.base, &alice, "bob").await;
    let url = format!("{}/api/consent/tool-approvals", gw.base);

    assert_eq!(
        client.get(&url).send().await.unwrap().status().as_u16(),
        401
    );

    let initial: Value = client
        .get(&url)
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(initial["approvals"], json!([]));
    let tools = initial["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "terminal.run"));
    assert!(!tools.iter().any(|t| t["name"] == "settings.update"));
    assert!(!tools.iter().any(|t| t["name"] == "file.read"));

    for rejected in ["*", "settings.update", "file.read"] {
        let resp = client
            .post(&url)
            .bearer_auth(&alice)
            .json(&json!({"toolName": rejected}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 400, "expected 400 for {rejected}");
    }

    for (token, tool) in [
        (&alice, "terminal.run"),
        (&alice, "file.write"),
        (&bob, "file.write"),
    ] {
        let resp = client
            .post(&url)
            .bearer_auth(token)
            .json(&json!({"toolName": tool}))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status().as_u16(), 200);
    }

    let alice_after_one: Value = client
        .delete(format!("{url}/terminal.run"))
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(alice_after_one["approvals"].as_array().unwrap().len(), 1);
    assert_eq!(alice_after_one["approvals"][0]["toolName"], "file.write");

    let alice_cleared: Value = client
        .delete(&url)
        .bearer_auth(&alice)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(alice_cleared["approvals"], json!([]));

    // Bob's approval remains untouched.
    let bob_list: Value = client
        .get(&url)
        .bearer_auth(&bob)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bob_list["approvals"].as_array().unwrap().len(), 1);
    assert_eq!(bob_list["approvals"][0]["toolName"], "file.write");
}
