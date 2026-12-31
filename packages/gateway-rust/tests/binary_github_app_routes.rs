//! Persisted GitHub App settings through the production binary.
use jait_gateway::services::user_secrets::{SaveSecretParams, UserSecretService};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

const KEY: &str = "isolated-github-test-key";
const DATE: &str = "2026-04-01T00:00:00.000Z";

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-github-app-routes")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let (child, base) = Self::spawn(&directory);
        Self {
            child,
            directory,
            base,
        }
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        (self.child, self.base) = Self::spawn(&self.directory);
    }

    fn spawn(directory: &std::path::Path) -> (Child, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", KEY)
            .env("JAIT_PUBLIC_URL", "https://jait.example.invalid/")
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
        (child, format!("http://{address}"))
    }

    async fn register_users(&self, client: &reqwest::Client) -> (String, String) {
        let register = |name: &'static str, invitation: Option<Value>| {
            let client = client.clone();
            let target = format!("{}/api/auth/register", self.base);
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
            .post(format!("{}/api/auth/invitations", self.base))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let other = register("other", Some(invite["invitation"].clone())).await;
        (owner, other)
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn fixture(db: &Connection, username: &str, agent: &str, connected: bool) -> String {
    let user: String = db
        .query_row(
            "SELECT id FROM users WHERE username=?1",
            [username],
            |row| row.get(0),
        )
        .unwrap();
    let status = if connected {
        "connected"
    } else {
        "awaiting_installation"
    };
    db.execute(
        "INSERT INTO persona_agents (id,user_id,data,updated_at) VALUES (?1,?2,'{}',?3)",
        params![agent, user, DATE],
    )
    .unwrap();
    let data = json!({"agentId":agent,"status":status,"manifestState":"private-state"});
    db.execute("INSERT INTO agent_github_apps (id,user_id,agent_id,status,data,updated_at) VALUES (?1,?2,?1,?3,?4,?5)", params![agent,user,status,data.to_string(),DATE]).unwrap();
    let secrets = UserSecretService::new(KEY);
    for key in [format!("agent:{agent}"), format!("agent:{agent}:webhook")] {
        secrets
            .save(
                db,
                SaveSecretParams {
                    user_id: Some(user.clone()),
                    r#type: "github-app".into(),
                    key,
                    label: "Fixture".into(),
                    value: "private-fixture-value".into(),
                },
            )
            .unwrap();
    }
    db.execute("INSERT INTO github_intake_decisions (id,user_id,agent_id,delivery_id,event,action,repository,sender,result,reason,created_at) VALUES (?1,?2,?1,?1,'issues','opened','acme/example','dependabot[bot]','observe','fixture',?3)", params![agent,user,DATE]).unwrap();
    user
}

#[tokio::test]
async fn github_app_connections_and_intake_are_persisted_and_owner_scoped() {
    let mut gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let (owner, other) = gateway.register_users(&client).await;
    let db = Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let owner_id = fixture(&db, "owner", "owned", true);
    let other_id = fixture(&db, "other", "foreign", true);
    fixture(&db, "owner", "pending", false);
    let list_path = "/api/github-apps";
    let detail_path = "/api/agents/owned/github-app";
    let intake_path = "/api/agents/owned/github-app/intake";
    let url = |gateway: &Gateway, path: &str| format!("{}{path}", gateway.base);
    for path in [list_path, detail_path, intake_path] {
        assert_eq!(
            client
                .get(url(&gateway, path))
                .send()
                .await
                .unwrap()
                .status(),
            401
        );
    }
    let list: Value = client
        .get(url(&gateway, list_path))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["configured"], 1);
    assert_eq!(
        list["webhookUrl"],
        "https://jait.example.invalid/api/github/apps/webhook"
    );
    let mut ids: Vec<_> = list["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|connection| connection["agentId"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, ["owned", "pending"]);
    let response = client
        .get(url(&gateway, detail_path))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    // The composed binary advertises its stateful installation flow; the web
    // client (`agents-api.ts`) reads this header to choose the issuance path.
    assert_eq!(
        response.headers()["x-jait-github-installation-flow"],
        "stateful"
    );
    assert_eq!(
        response.headers()["access-control-expose-headers"],
        "x-jait-github-installation-flow"
    );
    assert_eq!(response.headers()["cache-control"], "no-store");
    let detail: Value = response.error_for_status().unwrap().json().await.unwrap();
    assert_eq!(detail["webhookSecretAvailable"], true);
    assert_eq!(
        detail["connection"],
        json!({"agentId":"owned","status":"connected","hasPrivateKey":true})
    );
    // Decode the agent ID once before applying the same ownership boundary.
    let encoded = "/api/agents/%6Fwned/github-app";
    let equivalent = client
        .get(url(&gateway, encoded))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(equivalent.status(), 200);
    assert_eq!(equivalent.headers()["cache-control"], "no-store");
    assert_eq!(equivalent.json::<Value>().await.unwrap(), detail);
    for (path, token) in [
        (encoded, &other),
        ("/api/agents/%6Fwned/github-app/intake", &other),
        ("/api/agents/%256Fwned/github-app", &owner),
    ] {
        let denied = client
            .get(url(&gateway, path))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        assert_eq!(denied.headers()["cache-control"], "no-store");
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"detail":"agent_not_found"})
        );
    }
    for path in [detail_path, intake_path] {
        let denied = client
            .get(url(&gateway, path))
            .bearer_auth(&other)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), 404);
        assert_eq!(denied.headers()["cache-control"], "no-store");
        assert_eq!(
            denied.json::<Value>().await.unwrap(),
            json!({"detail":"agent_not_found"})
        );
    }
    let rules = json!([{"repository":"acme/example","sender":"dependabot[bot]","event":"issues","action":"opened"}]);
    assert_eq!(
        client
            .put(url(&gateway, intake_path))
            .bearer_auth(&other)
            .json(&json!({"rules":rules}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .put(url(&gateway, intake_path))
            .bearer_auth(&owner)
            .json(&json!({"rules":[{"repository":"*/*"}]}))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let saved: Value = client
        .put(url(&gateway, intake_path))
        .bearer_auth(&owner)
        .json(&json!({"rules":rules}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved, json!({"mode":"observe","rules":rules}));

    gateway.restart();
    let intake: Value = client
        .get(url(&gateway, intake_path))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(intake["mode"], "observe");
    assert_eq!(intake["rules"], rules);
    let decisions = intake["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0]["deliveryId"], "owned");
    assert_eq!(decisions[0]["userId"], owner_id);
    let foreign_delete: Value = client
        .delete(url(&gateway, detail_path))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(foreign_delete, json!({"disconnected":false}));
    db.execute("DELETE FROM persona_agents WHERE id='owned'", [])
        .unwrap();
    assert_eq!(
        client
            .get(url(&gateway, detail_path))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    for expected in [true, false] {
        let result: Value = client
            .delete(url(&gateway, detail_path))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(result, json!({"disconnected":expected}));
    }
    let secrets = UserSecretService::new(KEY);
    for key in ["agent:owned", "agent:owned:webhook"] {
        assert_eq!(
            secrets
                .get_value(&db, Some(&owner_id), "github-app", key)
                .unwrap(),
            None
        );
    }
    assert_eq!(
        secrets
            .list(&db, Some(&other_id), Some("github-app"))
            .unwrap()
            .len(),
        2
    );
    let list: Value = client
        .get(url(&gateway, list_path))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["configured"], 0);
    assert_eq!(list["connections"].as_array().unwrap().len(), 1);
    assert_eq!(list["connections"][0]["agentId"], "pending");
}
