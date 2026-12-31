//! Paired-node credentials and filesystem registration through the production binary.

#[path = "support/gateway.rs"]
mod gateway_process;
#[cfg(unix)]
#[path = "nodes/command.rs"]
mod node_command;
#[path = "nodes/resource_workers.rs"]
mod resource_workers;
use gateway_process::binary as gateway_binary;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::Duration,
};

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start() -> Self {
        let directory = gateway_process::directory("node-credentials-test");
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let (child, base) =
            gateway_process::launch(&directory, "isolated-repos-secret", |command| {
                command.env("PATH", std::env::var_os("PATH").unwrap_or_default());
            });
        Self {
            child,
            directory,
            base,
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

async fn register_node_users(gateway: &Gateway, client: &reqwest::Client) -> (Value, Value) {
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner_token = owner["access_token"].as_str().unwrap();
    let invitation = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let foreign = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"foreign", "password":"foreign-pass-123", "invitation":invitation["invitation"]}))
        .send().await.unwrap().error_for_status().unwrap()
        .json::<Value>().await.unwrap();
    (owner, foreign)
}

#[tokio::test]
async fn authenticated_node_hello_bootstraps_a_revocable_credential() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let (owner, foreign) = register_node_users(&gateway, &client).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let foreign_token = foreign["access_token"].as_str().unwrap();
    let mut issuer = node_ws_connect(&gateway.base, Some(owner_token)).await;
    assert_eq!(
        node_ws_read(&mut issuer).await["payload"]["authenticated"],
        true
    );
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "INSERT INTO provider_accounts (id, user_id, provider_type, node_id, label, created_at, updated_at)
             SELECT username || '-codex', id, 'codex', 'bootstrap-node', 'Node account', 'now', 'now'
             FROM users WHERE username IN ('owner', 'foreign')",
            [],
        )
        .unwrap(),
        2
    );
    let usage_profile = |token, username: &str, added: Option<&str>| {
        let added = added.map(str::to_owned);
        let request = client
            .get(format!(
                "{}/api/provider-usage/summary?refresh=0",
                gateway.base
            ))
            .bearer_auth(token);
        let account_id = format!("{username}-codex");
        async move {
            let summary = request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            let profiles = summary["profiles"].as_array().unwrap();
            if let Some(added) = added {
                assert_eq!(profiles.len(), 2, "{summary}");
                let mut ids = profiles
                    .iter()
                    .map(|p| p["id"].as_str().unwrap())
                    .collect::<Vec<_>>();
                ids.sort_unstable();
                let mut expected = [account_id.as_str(), added.as_str()];
                expected.sort_unstable();
                assert_eq!(ids, expected);
                for profile in profiles {
                    assert_eq!(profile["nodeId"], "bootstrap-node");
                    assert_eq!(profile["nodeName"], "bootstrap-node");
                    assert_eq!(profile["providerType"], "codex");
                }
                return profiles
                    .iter()
                    .find(|p| p["id"] == account_id)
                    .unwrap()
                    .clone();
            }
            assert_eq!(profiles.len(), 1, "{summary}");
            assert_eq!(profiles[0]["id"], account_id);
            assert_eq!(profiles[0]["nodeId"], "bootstrap-node");
            profiles[0].clone()
        }
    };
    let mut observer = node_ws_connect(&gateway.base, Some(owner_token)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["payload"]["authenticated"],
        true
    );
    let mut foreign_socket = node_ws_connect(&gateway.base, Some(foreign_token)).await;
    assert_eq!(
        node_ws_read(&mut foreign_socket).await["payload"]["authenticated"],
        true
    );
    let mut guest = node_ws_connect(&gateway.base, None).await;
    assert_eq!(
        node_ws_read(&mut guest).await["payload"]["authenticated"],
        false
    );

    let hello = json!({"type":"node.hello", "payload":{
        "id":"bootstrap-node", "name":"Bootstrap Node", "platform":"linux",
        "role":"remote", "pairCredential":true
    }});
    node_ws_send(&mut guest, hello.clone()).await;
    assert_eq!(
        node_ws_read(&mut guest).await["payload"]["code"],
        "UNAUTHORIZED"
    );
    for (field, value) in [("id", "gateway"), ("role", "gateway")] {
        let mut reserved = hello.clone();
        reserved["payload"][field] = json!(value);
        node_ws_send(&mut issuer, reserved).await;
        assert_eq!(
            node_ws_read(&mut issuer).await["payload"]["code"],
            "NODE_FORBIDDEN"
        );
    }
    node_ws_send(&mut issuer, hello.clone()).await;
    let response = node_ws_read(&mut issuer).await;
    assert_eq!(
        response["type"], "node.credential",
        "payload error: {:?}",
        response["payload"]["message"]
    );
    assert_eq!(response["sessionId"], "");
    assert_eq!(response["payload"]["nodeId"], "bootstrap-node");
    let credential = response["payload"]["credential"].as_str().unwrap();
    assert!(credential.starts_with("jait-node-"));

    assert_eq!(node_ws_read(&mut observer).await["type"], "node.updated");
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    assert_eq!(
        node_ws_read(&mut foreign_socket).await["type"],
        "node.updated"
    );
    assert_eq!(
        node_ws_read(&mut foreign_socket).await["type"],
        "nodes.permissions"
    );
    node_ws_send(&mut foreign_socket, hello).await;
    assert_eq!(
        node_ws_read(&mut foreign_socket).await["payload"]["code"],
        "NODE_FORBIDDEN"
    );

    node_ws_send(&mut issuer, json!({"type":"nodes.list"})).await;
    assert_eq!(
        node_ws_read(&mut issuer).await["payload"]["code"],
        "FORBIDDEN"
    );
    node_ws_send(
        &mut issuer,
        json!({"type":"fs.register-node", "payload":{
            "id":"bootstrap-node", "name":"Bootstrap Node", "platform":"linux",
            "providers":["node-only-provider", "codex"], "confirmRegistration":true
        }}),
    )
    .await;
    let registration = node_ws_read(&mut issuer).await;
    assert_eq!(registration["type"], "node.registration");
    assert_eq!(registration["payload"]["ok"], true);

    assert_eq!(
        usage_profile(owner_token, "owner", None).await["nodeName"],
        "Bootstrap Node"
    );
    assert_eq!(
        usage_profile(foreign_token, "foreign", None).await["nodeName"],
        "bootstrap-node"
    );

    let create_project = async |token: &str, node_id: &str| {
        let project = client
            .post(format!("{}/api/projects", gateway.base))
            .bearer_auth(token)
            .json(&json!({"title":"Chat move destination", "nodeId":node_id}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(project["nodeId"], node_id);
        project["id"].as_str().unwrap().to_owned()
    };
    let move_chat =
        async |token: &str, project_id: &str, provider: &str, expected_provider: &str| {
            let session = client
                .post(format!("{}/api/sessions", gateway.base))
                .bearer_auth(token)
                .json(&json!({}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            let session_id = session["id"].as_str().unwrap();
            let url = format!("{}/api/sessions/{session_id}", gateway.base);
            let models = json!({(provider):"device-model", "jait":"saved-jait-model"});
            client
                .patch(format!("{url}/state"))
                .bearer_auth(token)
                .json(&json!({"chat.provider":provider, "chat.cliModels":models}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap();
            let moved = client
                .post(format!("{url}/move"))
                .bearer_auth(token)
                .json(&json!({"projectId":project_id}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            assert_eq!(moved["moved"], true);
            assert_eq!(moved["toProjectId"], project_id);
            let state = client
                .get(format!("{url}/state"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            assert_eq!(state["chat.provider"], expected_provider);
            assert_eq!(state["chat.cliModels"], models);
        };
    let owner_project = create_project(owner_token, "bootstrap-node").await;
    let other_project = create_project(foreign_token, "bootstrap-node").await;
    // Both projects point at the same live device. Its advertised provider is
    // only available for moves by the owner of the device credential.
    move_chat(
        owner_token,
        &owner_project,
        "node-only-provider",
        "node-only-provider",
    )
    .await;
    move_chat(foreign_token, &other_project, "node-only-provider", "jait").await;

    let account = client
        .post(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(owner_token)
        .json(&json!({"providerType":"codex", "label":"Paired Codex", "nodeId":"bootstrap-node"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let provider = account["account"]["id"].as_str().unwrap();
    assert_ne!(provider, "codex");
    move_chat(owner_token, &owner_project, provider, provider).await;
    move_chat(foreign_token, &other_project, provider, "jait").await;
    let gateway_project = create_project(owner_token, "gateway").await;
    move_chat(owner_token, &gateway_project, provider, "jait").await;

    // A device can advertise arbitrary strings, including another user's account ID.
    let hidden = client
        .post(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(foreign_token)
        .json(&json!({"providerType":"codex","label":"Foreign paired account","nodeId":"bootstrap-node"}))
        .send().await.unwrap().error_for_status().unwrap()
        .json::<Value>().await.unwrap();
    let hidden_id = hidden["account"]["id"].as_str().unwrap();
    assert_ne!(hidden_id, provider);
    node_ws_send(
        &mut issuer,
        json!({"type":"fs.register-node", "payload":{
            "id":"bootstrap-node", "name":"Bootstrap Node", "platform":"linux",
            "providers":["node-only-provider", "codex", hidden_id], "confirmRegistration":true
        }}),
    )
    .await;
    let refreshed = node_ws_read(&mut issuer).await;
    assert_eq!(refreshed["type"], "node.registration");
    assert_eq!(refreshed["payload"]["ok"], true);
    move_chat(owner_token, &owner_project, hidden_id, "jait").await;
    move_chat(owner_token, &owner_project, provider, provider).await;
    move_chat(
        owner_token,
        &owner_project,
        "node-only-provider",
        "node-only-provider",
    )
    .await;

    let save_profile = |token, id| {
        client
            .put(format!("{}/api/persona-agents/{id}", gateway.base))
            .bearer_auth(token)
            .json(&json!({
                "name": "Node helper", "persona": "Help the owner", "avatar": "Nova",
                "providerId": "node-only-provider", "requiresApproval": false, "paused": false,
                "repositoryIds": [], "skillIds": [], "allowedTools": [],
                "schedule": { "kind": "adaptive", "rules": "" },
                "notificationChannels": [], "notificationEvents": []
            }))
            .send()
    };
    assert_eq!(
        save_profile(owner_token, "owner-agent")
            .await
            .unwrap()
            .status(),
        200
    );
    let rejected = save_profile(foreign_token, "foreign-agent").await.unwrap();
    assert_eq!(rejected.status(), 400);
    assert_eq!(
        rejected.json::<Value>().await.unwrap(),
        json!({"error": "Invalid agent profile"})
    );

    let mut paired = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut paired).await["payload"]["authenticated"],
        true
    );
    assert_eq!(
        client
            .delete(format!(
                "{}/api/nodes/bootstrap-node/credential",
                gateway.base
            ))
            .bearer_auth(owner_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    for socket in [&mut issuer, &mut paired] {
        assert_eq!(node_ws_read_frame(socket).await.close_code(), Some(4001));
    }
    move_chat(owner_token, &owner_project, "node-only-provider", "jait").await;
    move_chat(owner_token, &owner_project, provider, "jait").await;
    assert_eq!(
        usage_profile(owner_token, "owner", Some(provider)).await["nodeName"],
        "bootstrap-node"
    );
    assert_eq!(
        usage_profile(foreign_token, "foreign", Some(hidden_id)).await["nodeName"],
        "bootstrap-node"
    );
    let rejected = save_profile(owner_token, "revoked-agent").await.unwrap();
    assert_eq!(rejected.status(), 400);
    assert_eq!(
        rejected.json::<Value>().await.unwrap(),
        json!({"error": "Invalid agent profile"})
    );
    let mut revoked = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut revoked).await["payload"]["code"],
        "UNAUTHORIZED"
    );
}

#[tokio::test]
async fn credential_issuance_and_revocation_are_owner_scoped() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    let gateway = Gateway::start();
    let client = reqwest::Client::new();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let invitation = client
        .post(format!("{}/api/auth/invitations", gateway.base))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["invitation"]
        .clone();
    let other = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"other", "password":"owner-pass-123", "invitation":invitation}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other_token = other["access_token"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username='owner'", [], |r| {
            r.get(0)
        })
        .unwrap();
    db.execute("INSERT INTO nodes(node_id, user_id, first_seen_at, last_seen_at, created_at, updated_at) VALUES('test-node', ?1, 'now', 'now', 'now', 'now')", [&owner_id]).unwrap();
    db.execute(
        "INSERT INTO automation_repositories(id,user_id,name,local_path,device_id,created_at,updated_at)
         SELECT 'repo-' || username, id, 'Remote repository', '/remote/repo', 'test-node', 'now', 'now'
         FROM users WHERE username IN ('owner', 'other')",
        [],
    )
    .unwrap();
    let windows_root = r"C:\Users\owner\work";
    let project = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title":"Paired project", "rootPath": windows_root, "nodeId":"test-node"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap();
    let project_url = format!("{}/api/projects/{project_id}", gateway.base);
    let local = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title":"Paired project local", "rootPath":gateway.directory}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    // Older databases can contain multiple projects pointing at the same node path.
    db.execute(
        "INSERT INTO projects(id,user_id,title,root_path,node_id,created_at,last_active_at,status,kind)
         SELECT 'duplicate-root',user_id,'Paired project duplicate',root_path,node_id,created_at,last_active_at,status,kind
         FROM projects WHERE id=?1",
        [project_id],
    )
    .unwrap();
    let project_collection = |path: &str, jwt: &str| {
        let request = client
            .get(format!("{}{path}", gateway.base))
            .bearer_auth(jwt)
            .timeout(Duration::from_secs(5));
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()["projects"]
                .as_array()
                .unwrap()
                .iter()
                .map(|project| {
                    (
                        project["id"].as_str().unwrap().to_owned(),
                        project["rootPathStatus"].as_str().unwrap().to_owned(),
                    )
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        }
    };
    let project_collections = ["/api/projects", "/api/projects/search?q=Paired+project"];
    for path in project_collections {
        assert!(project_collection(path, other_token).await.is_empty());
    }
    let project_detail = |jwt: &str| {
        let request = client
            .get(&project_url)
            .bearer_auth(jwt)
            .timeout(Duration::from_secs(5));
        async move {
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    assert_eq!(project_detail(other_token).await.0, 404);
    assert_eq!(
        project_detail(token).await.1["rootPathStatus"],
        "unreachable"
    );
    client
        .post(format!("{project_url}/members"))
        .bearer_auth(token)
        .json(&json!({"username":"other"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let snapshot = format!("{}/api/environment/snapshot", gateway.base);
    assert_eq!(client.get(&snapshot).send().await.unwrap().status(), 401);
    let repository_connectivity = |jwt: &str, repo_id: &'static str| {
        let request = client
            .get(&snapshot)
            .bearer_auth(jwt)
            .timeout(Duration::from_secs(10));
        async move {
            let response = request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            let repositories = response["snapshot"]["repositories"].as_array().unwrap();
            assert_eq!(repositories.len(), 1, "repositories must be owner-scoped");
            let repo = &repositories[0];
            assert_eq!(repo["id"], repo_id);
            assert_eq!(repo["deviceId"], "test-node");
            (repo["connected"].clone(), repo["nodeName"].clone())
        }
    };
    let offline = (json!(false), Value::Null);
    assert_eq!(repository_connectivity(token, "repo-owner").await, offline);
    let endpoint = format!("{}/api/nodes/test-node/credential", gateway.base);
    assert_eq!(client.post(&endpoint).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth(other_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(&endpoint)
            .bearer_auth(other_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&endpoint)
            .header("Origin", "https://untrusted.example")
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let response = client
        .post(&endpoint)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = response.json::<Value>().await.unwrap();
    let credential = body["credential"].as_str().unwrap();
    assert!(credential.starts_with("jait-node-"));
    // A paired-node credential must not inherit the owner's HTTP authority.
    assert_eq!(
        client
            .get(format!("{}/api/auth/me", gateway.base))
            .bearer_auth(credential)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth(credential)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    // Both upgrade and message authentication admit a restricted node identity.
    let mut upgrade = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut upgrade).await["payload"]["authenticated"],
        true
    );
    let mut message = node_ws_connect(&gateway.base, None).await;
    assert_eq!(
        node_ws_read(&mut message).await["payload"]["authenticated"],
        false
    );
    node_ws_send(
        &mut message,
        json!({"type":"authenticate", "token":credential}),
    )
    .await;
    assert_eq!(
        node_ws_read(&mut message).await["payload"]["authenticated"],
        true
    );
    for socket in [&mut upgrade, &mut message] {
        node_ws_send(socket, json!({"type":"subscribe", "sessionId":"other"})).await;
        assert_eq!(node_ws_read(socket).await["payload"]["code"], "FORBIDDEN");
    }
    // Neither authentication path authorizes a paired node to claim another ID.
    for socket in [&mut upgrade, &mut message] {
        node_ws_send(socket, json!({"type":"node.hello", "payload":{"id":"spoofed-node", "name":"Spoof", "platform":"linux"}})).await;
        assert_eq!(
            node_ws_read(socket).await["payload"]["code"],
            "NODE_FORBIDDEN"
        );
    }
    let mut observer = node_ws_connect(&gateway.base, Some(token)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["payload"]["authenticated"],
        true
    );
    for (socket, name) in [
        (&mut upgrade, "Upgrade Node"),
        (&mut message, "Message Node"),
    ] {
        node_ws_send(socket, json!({"type":"node.hello", "payload":{"id":"test-node", "name":name, "platform":"linux", "role":"desktop", "appVersion":"1.2.3", "capabilities":{"surfaces":["terminal"], "interactiveTerminal":true}}})).await;
        let update = node_ws_read(&mut observer).await;
        assert_eq!(update["type"], "node.updated");
        assert_eq!(update["payload"]["id"], "test-node");
        assert_eq!(update["payload"]["name"], name);
        assert_eq!(
            node_ws_read(&mut observer).await["type"],
            "nodes.permissions"
        );
    }
    let mut foreign_observer = node_ws_connect(&gateway.base, Some(other_token)).await;
    assert_eq!(
        node_ws_read(&mut foreign_observer).await["payload"]["authenticated"],
        true
    );
    let filesystem_registration = json!({
        "type": "fs.register-node",
        "payload": {
            "id": "test-node", "name": "Message Node", "platform": "linux",
            "providers": ["codex"], "providerStatuses": [], "confirmRegistration": true,
        },
    });
    // The superseded socket still possesses the credential, but cannot publish its filesystem.
    node_ws_send(&mut upgrade, filesystem_registration.clone()).await;
    assert_eq!(
        node_ws_read(&mut upgrade).await["payload"]["code"],
        "NODE_FORBIDDEN"
    );
    node_ws_send(
        &mut message,
        json!({
            "type": "fs.register-node",
            "payload": {"id": "spoofed-node", "name": "Spoof", "platform": "linux"},
        }),
    )
    .await;
    assert_eq!(
        node_ws_read(&mut message).await["payload"]["code"],
        "NODE_FORBIDDEN"
    );
    node_ws_send(&mut message, filesystem_registration).await;
    let acknowledgement = node_ws_read(&mut message).await;
    assert_eq!(acknowledgement["type"], "node.registration");
    assert_eq!(
        acknowledgement["payload"],
        json!({"id":"test-node", "name":"Message Node", "ok":true})
    );
    let filesystem = node_ws_read(&mut observer).await;
    assert_eq!(filesystem["type"], "fs.node-registered");
    assert_eq!(filesystem["payload"]["providers"], json!(["codex"]));
    let update = node_ws_read(&mut observer).await;
    assert_eq!(update["type"], "node.updated");
    assert_eq!(update["payload"]["role"], "desktop");
    assert_eq!(update["payload"]["appVersion"], "1.2.3");
    assert_eq!(
        update["payload"]["capabilities"]["surfaces"],
        json!(["terminal", "filesystem"])
    );
    assert_eq!(
        update["payload"]["capabilities"]["interactiveTerminal"],
        true
    );
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    assert_eq!(
        node_ws_read(&mut foreign_observer).await["type"],
        "nodes.permissions"
    );
    let list_filesystems = |jwt: &str| {
        let request = client
            .get(format!("{}/api/filesystem/nodes", gateway.base))
            .bearer_auth(jwt);
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()["nodes"]
                .as_array()
                .unwrap()
                .clone()
        }
    };
    let listed = list_filesystems(token).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["id"], "gateway");
    let remote = &listed[1];
    assert_eq!(remote["id"], "test-node");
    assert_eq!(remote["name"], "Message Node");
    assert_eq!(remote["platform"], "linux");
    assert_eq!(remote["isGateway"], false);
    assert_eq!(remote["providers"], json!(["codex"]));
    assert_eq!(remote["providerStatuses"], json!([]));
    assert!(
        remote["registeredAt"]
            .as_str()
            .is_some_and(|date| !date.is_empty())
    );
    assert!(remote["clientId"].as_str().is_some_and(|id| !id.is_empty()));
    assert_eq!(list_filesystems(other_token).await, listed[..1]);
    assert_eq!(
        repository_connectivity(token, "repo-owner").await,
        (json!(true), json!("Message Node"))
    );
    assert_eq!(
        repository_connectivity(other_token, "repo-other").await,
        offline
    );

    let filesystem_read = |operation: &str, jwt: &str| {
        let request = client
            .get(format!("{}/api/filesystem/{operation}", gateway.base))
            .bearer_auth(jwt)
            .timeout(Duration::from_secs(5));
        async move {
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            (status, response.json::<Value>().await.unwrap())
        }
    };
    let roots = "roots?nodeId=test-node";
    let browse = "browse?nodeId=test-node";
    let permission_error = json!({
        "error":"NODE_BROWSE_FAILED",
        "message":"permission_denied: node test-node not granted filesystem"
    });
    let unavailable =
        json!({"error":"NODE_BROWSE_FAILED", "message":"Remote filesystem node is unavailable"});
    assert_eq!(
        filesystem_read(roots, token).await,
        (502, permission_error.clone())
    );
    assert_eq!(
        project_detail(token).await.1["rootPathStatus"],
        "unreachable"
    );
    for path in project_collections {
        let projects = project_collection(path, token).await;
        assert_eq!(projects[project_id], "unreachable");
        assert_eq!(projects["duplicate-root"], "unreachable");
        assert_eq!(projects[local["id"].as_str().unwrap()], "available");
    }
    let set_filesystem_grant = |granted: bool| {
        json!({
            "type": "nodes.update-permissions",
            "payload": {"nodeId":"test-node", "grants":{"filesystem":granted}}
        })
    };
    node_ws_send(&mut observer, set_filesystem_grant(true)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    assert_eq!(
        filesystem_read(roots, other_token).await,
        (502, unavailable)
    );

    let read_inventory = |jwt: &str, cwd: &str| {
        let request = client
            .post(format!("{}/api/git/inventory", gateway.base))
            .bearer_auth(jwt)
            .json(&json!({"cwd": cwd, "nodeId": "test-node"}));
        async move { request.send().await.unwrap() }
    };
    assert_eq!(
        read_inventory(other_token, windows_root).await.status(),
        403
    );
    assert_eq!(read_inventory(token, "C:\\different").await.status(), 403);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;

        async fn without_device_request<T>(
            socket: &mut tokio::net::TcpStream,
            task: impl std::future::Future<Output = T>,
        ) -> T {
            tokio::select! {
                biased;
                frame = node_ws_read(socket) => panic!("Restricted read reached the device: {}", frame["type"]),
                result = task => result,
            }
        }

        let file = gateway.directory.join("restricted-device-metadata.txt");
        std::fs::write(&file, "fixture only").unwrap();
        let identity = file.metadata().unwrap();
        let local_project = local["id"].as_str().unwrap();
        let file = file.to_str().unwrap();
        let restrict = || {
            assert_eq!(
                db.execute(
                    "INSERT INTO project_source_restrictions
                        (user_id,project_id,source_path,is_directory,device,inode)
                     VALUES (?1,?2,?3,0,?4,?5)",
                    rusqlite::params![
                        owner_id,
                        local_project,
                        file,
                        identity.dev() as i64,
                        identity.ino() as i64
                    ],
                )
                .unwrap(),
                1
            );
        };
        let clear = || {
            assert_eq!(
                db.execute(
                    "DELETE FROM project_source_restrictions
                     WHERE user_id = ?1 AND project_id = ?2 AND source_path = ?3",
                    rusqlite::params![owner_id, local_project, file],
                )
                .unwrap(),
                1
            );
        };
        let reason = "Reading this project source is restricted by account policy";
        let denied_browse = (502, json!({"error":"NODE_BROWSE_FAILED", "message":reason}));
        let assert_denied_inventory = |response: reqwest::Response| async move {
            assert_eq!(response.status(), 403);
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":reason})
            );
        };

        restrict();
        assert_denied_inventory(
            without_device_request(&mut message, read_inventory(token, windows_root)).await,
        )
        .await;
        for operation in [roots, browse] {
            assert_eq!(
                without_device_request(&mut message, filesystem_read(operation, token)).await,
                denied_browse,
            );
        }
        let (status, detail) = without_device_request(&mut message, project_detail(token)).await;
        assert_eq!(status, 200);
        assert_eq!(detail["rootPathStatus"], "unreachable");
        for path in project_collections {
            let projects =
                without_device_request(&mut message, project_collection(path, token)).await;
            assert_eq!(projects[project_id], "unreachable");
            assert_eq!(projects[local_project], "available");
        }
        clear();

        let pending = tokio::spawn(read_inventory(token, windows_root));
        let inventory = node_ws_read(&mut message).await;
        assert_eq!(inventory["payload"]["op"], "git-inventory");
        node_ws_send(
            &mut message,
            json!({"type":"fs.op-response","payload":{
                "requestId":inventory["payload"]["requestId"],
                "error":"Unsupported fs op: git-inventory",
            }}),
        )
        .await;
        let command = node_ws_read(&mut message).await;
        assert_eq!(command["payload"]["op"], "git");
        assert_eq!(
            command["payload"]["args"],
            "branch --list --no-color --no-abbrev -v"
        );
        restrict();
        node_ws_send(
            &mut message,
            json!({"type":"fs.op-response","payload":{
                "requestId":command["payload"]["requestId"],
                "result":{"stdout":"* private abc1234","exitCode":0},
            }}),
        )
        .await;
        assert_denied_inventory(
            without_device_request(&mut message, async { pending.await.unwrap() }).await,
        )
        .await;
        clear();

        let pending_browse = tokio::spawn(filesystem_read(browse, token));
        let listing = node_ws_read(&mut message).await;
        assert_eq!(listing["type"], "fs.browse-request");
        let pending_probe = tokio::spawn(project_detail(token));
        let probe = node_ws_read(&mut message).await;
        assert_eq!(probe["payload"]["op"], "exists");
        restrict();
        node_ws_send(
            &mut message,
            json!({"type":"fs.browse-response","payload":{
                "requestId":listing["payload"]["requestId"],
                "path":"/","entries":[{"name":"private","path":"/private","type":"dir"}],
            }}),
        )
        .await;
        node_ws_send(
            &mut message,
            json!({"type":"fs.op-response","payload":{
                "requestId":probe["payload"]["requestId"],"result":true,
            }}),
        )
        .await;
        assert_eq!(pending_browse.await.unwrap(), denied_browse);
        let (status, detail) = pending_probe.await.unwrap();
        assert_eq!(status, 200);
        assert_eq!(detail["rootPathStatus"], "unreachable");
        clear();
    }

    // A legacy device falls back only after the gateway-side project-record
    // check, and only with Node's four fixed read-only command strings.
    let legacy = tokio::spawn(read_inventory(token, windows_root));
    let request = node_ws_read(&mut message).await;
    assert_eq!(request["payload"]["op"], "git-inventory");
    node_ws_send(
        &mut message,
        json!({
            "type": "fs.op-response",
            "payload": {
                "requestId": request["payload"]["requestId"],
                "error": "Unsupported fs op: git-inventory",
            },
        }),
    )
    .await;
    let legacy_outputs = [
        "  legacy-branch\u{feff}abc1234 branch --list subject\n   padded abc1234\n  uppercase ABC1234\n* current   cba1234\n+ linked\tabc1234\n!?invented abc1234\n",
        "  origin/HEAD -> origin/legacy-branch\n  origin/legacy-branch def5678 branch --remotes subject\n",
        "worktree \0HEAD abc1234\0\0worktree C:\\project\0HEAD abc1234\0branch refs/heads/legacy-branch\0\0",
        "C:\\project\n",
    ];
    let legacy_args = [
        "branch --list --no-color --no-abbrev -v",
        "branch --remotes --no-color --no-abbrev -v",
        "worktree list --porcelain -z",
        "rev-parse --show-toplevel",
    ];
    for (stdout, args) in legacy_outputs.into_iter().zip(legacy_args) {
        let legacy_request = node_ws_read(&mut message).await;
        assert_eq!(legacy_request["type"], "fs.op-request");
        assert_eq!(legacy_request["payload"]["op"], "git");
        assert_eq!(legacy_request["payload"]["cwd"], windows_root);
        assert_eq!(legacy_request["payload"]["args"], args);
        node_ws_send(
            &mut message,
            json!({
                "type": "fs.op-response",
                "payload": {
                    "requestId": legacy_request["payload"]["requestId"],
                    "result": {"exitCode": 0, "stdout": stdout, "stderr": ""},
                },
            }),
        )
        .await;
    }
    let response = legacy.await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({
            "branches": [
                {"name": "legacy-branch", "remote": false, "head": "abc1234"},
                {"name": "current", "remote": false, "head": "cba1234"},
                {"name": "linked", "remote": false, "head": "abc1234"},
                {"name": "origin/legacy-branch", "remote": true, "head": "def5678"},
            ],
            "worktrees": [{
                "path": "C:\\project",
                "head": "abc1234",
                "branch": "legacy-branch",
                "current": true,
                "bare": false,
                "locked": false,
                "prunable": false,
            }],
        })
    );

    let pending = tokio::spawn(read_inventory(token, windows_root));
    let inventory_request = node_ws_read(&mut message).await;
    assert_eq!(inventory_request["type"], "fs.op-request");
    assert_eq!(inventory_request["payload"]["op"], "git-inventory");
    assert_eq!(inventory_request["payload"]["path"], windows_root);
    node_ws_send(&mut message, json!({
        "type": "fs.op-response",
        "payload": {
            "requestId": inventory_request["payload"]["requestId"],
            "result": {
                "root": format!("{windows_root}\n"),
                "refs": "refs/heads/desktop-branch\0abc123\0\n",
                "listing": format!("worktree {windows_root}\0HEAD abc123\0branch refs/heads/desktop-branch\0\0"),
            },
        },
    })).await;
    let response = pending.await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({
            "branches": [{"name": "desktop-branch", "head": "abc123", "remote": false}],
            "worktrees": [{"path": windows_root, "head": "abc123", "branch": "desktop-branch", "current": true,
                "bare": false, "locked": false, "prunable": false}],
        })
    );

    let (status, shared) = project_detail(other_token).await;
    assert_eq!(status, 200);
    assert_eq!(shared["canManageProject"], false);
    assert_eq!(shared["rootPathStatus"], "unreachable");
    for (result, expected) in [
        (json!(true), "available"),
        (json!(false), "missing"),
        (json!("true"), "unreachable"),
    ] {
        let pending = tokio::spawn(project_detail(token));
        let request = node_ws_read(&mut message).await;
        assert_eq!(request["type"], "fs.op-request");
        assert_eq!(request["payload"]["op"], "exists");
        assert_eq!(request["payload"]["path"], windows_root);
        node_ws_send(&mut message, json!({
            "type":"fs.op-response", "payload":{"requestId":request["payload"]["requestId"], "result":result}
        })).await;
        let (status, data) = pending.await.unwrap();
        assert_eq!(status, 200);
        assert_eq!(data["rootPathStatus"], expected);
    }

    for (path, exists, expected) in [
        (project_collections[0], true, "available"),
        (project_collections[1], false, "missing"),
    ] {
        let shared = project_collection(path, other_token).await;
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[project_id], "unreachable");

        let pending = tokio::spawn(project_collection(path, token));
        let request = node_ws_read(&mut message).await;
        assert_eq!(request["type"], "fs.op-request");
        assert_eq!(request["payload"]["op"], "exists");
        assert_eq!(request["payload"]["path"], windows_root);
        node_ws_send(&mut message, json!({
            "type":"fs.op-response", "payload":{"requestId":request["payload"]["requestId"], "result":exists}
        })).await;
        let projects = pending.await.unwrap();
        assert_eq!(projects.len(), 3);
        assert_eq!(projects[project_id], expected);
        assert_eq!(projects["duplicate-root"], expected);
        assert_eq!(projects[local["id"].as_str().unwrap()], "available");
    }

    let pending_roots = tokio::spawn(filesystem_read(roots, token));
    let pending_browse = tokio::spawn(filesystem_read(browse, token));
    let first = node_ws_read(&mut message).await;
    let second = node_ws_read(&mut message).await;
    let (root_request, browse_request) = if first["type"] == "fs.roots-request" {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(root_request["type"], "fs.roots-request");
    assert_eq!(root_request["sessionId"], "");
    assert_eq!(browse_request["type"], "fs.browse-request");
    assert_eq!(browse_request["payload"]["path"], "~");
    let root_id = &root_request["payload"]["requestId"];
    let browse_id = &browse_request["payload"]["requestId"];
    let entries = json!([{"path":"/home/remote", "name":"Home", "type":"dir"}]);
    // Knowing a request ID is insufficient on a superseded socket or a different response type.
    node_ws_send(
        &mut upgrade,
        json!({
            "type":"fs.roots-response", "payload":{"requestId":root_id, "error":"stale socket"}
        }),
    )
    .await;
    node_ws_send(&mut message, json!({
        "type":"fs.browse-response", "payload":{"requestId":root_id, "error":"wrong response type"}
    })).await;
    node_ws_send(&mut message, json!({
        "type":"fs.browse-response", "payload":{"requestId":browse_id, "path":"/home", "parent":"/", "entries":entries}
    })).await;
    assert_eq!(
        pending_browse.await.unwrap(),
        (
            200,
            json!({"path":"/home", "parent":"/", "entries":entries})
        )
    );
    node_ws_send(
        &mut message,
        json!({
            "type":"fs.roots-response", "payload":{"requestId":root_id, "roots":entries}
        }),
    )
    .await;
    assert_eq!(
        pending_roots.await.unwrap(),
        (200, json!({"roots":entries}))
    );

    let pending = tokio::spawn(filesystem_read(
        "browse?nodeId=test-node&path=%2Fmissing",
        token,
    ));
    let request = node_ws_read(&mut message).await;
    assert_eq!(request["payload"]["path"], "/missing");
    node_ws_send(&mut message, json!({
        "type":"fs.browse-response", "payload":{"requestId":request["payload"]["requestId"], "error":"Missing remote directory"}
    })).await;
    assert_eq!(
        pending.await.unwrap(),
        (
            502,
            json!({"error":"NODE_BROWSE_FAILED","message":"Missing remote directory"})
        )
    );

    let pending = tokio::spawn(filesystem_read(roots, token));
    let request = node_ws_read(&mut message).await;
    // Change the persisted grant outside the hub so only the settlement recheck can catch it.
    db.execute("UPDATE node_permissions SET granted=0 WHERE node_id='test-node' AND capability='filesystem'", []).unwrap();
    node_ws_send(&mut message, json!({
        "type":"fs.roots-response", "payload":{"requestId":request["payload"]["requestId"], "roots":entries}
    })).await;
    assert_eq!(pending.await.unwrap(), (502, permission_error.clone()));
    node_ws_send(&mut observer, set_filesystem_grant(true)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    let pending = tokio::spawn(filesystem_read(roots, token));
    assert_eq!(node_ws_read(&mut message).await["type"], "fs.roots-request");
    node_ws_send(&mut observer, set_filesystem_grant(false)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    assert_eq!(pending.await.unwrap(), (502, permission_error));
    node_ws_send(&mut observer, set_filesystem_grant(true)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );

    let spoofed: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM nodes WHERE node_id='spoofed-node'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(spoofed, 0);
    let service = NodeCredentialsService::new(Some(&db));
    let identity = service.resolve(credential).unwrap().unwrap();
    assert_eq!(identity.node_id, "test-node");
    assert_eq!(identity.user_id, owner_id);
    let stored: String = db
        .query_row(
            "SELECT token_hash FROM node_credentials WHERE node_id='test-node'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_ne!(stored, credential);
    assert_eq!(
        client
            .delete(&endpoint)
            .bearer_auth(other_token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(service.resolve(credential).unwrap().is_some());
    let second_body = client
        .post(&endpoint)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let second = second_body["credential"].as_str().unwrap();
    assert_ne!(credential, second);
    assert!(service.resolve(second).unwrap().is_some());

    // Simulate a persisted ownership change and check authority against the current
    // owner, including credentials issued before the change.
    let other_id: String = db
        .query_row("SELECT id FROM users WHERE username='other'", [], |r| {
            r.get(0)
        })
        .unwrap();
    // A pending transfer holds SQLite's write lock while the previous owner
    // attempts issuance or revocation. Once committed, neither request may
    // mutate credentials under the stale ownership decision.
    for method in [reqwest::Method::POST, reqwest::Method::DELETE] {
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        db.execute(
            "UPDATE nodes SET user_id=? WHERE node_id='test-node'",
            [&other_id],
        )
        .unwrap();
        let request = client.request(method, &endpoint).bearer_auth(token);
        let pending = tokio::spawn(async move { request.send().await.unwrap().status() });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !pending.is_finished(),
            "request should wait for the transfer"
        );
        db.execute_batch("COMMIT").unwrap();
        assert_eq!(pending.await.unwrap(), 404);
        assert_eq!(list_filesystems(token).await, listed[..1]);
        assert_eq!(list_filesystems(other_token).await, listed[..1]);
        assert_eq!(repository_connectivity(token, "repo-owner").await, offline);
        let count: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM node_credentials WHERE node_id='test-node'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 2);
        db.execute(
            "UPDATE nodes SET user_id=? WHERE node_id='test-node'",
            [&owner_id],
        )
        .unwrap();
    }
    let pending_at_replacement = tokio::spawn(filesystem_read(browse, token));
    assert_eq!(
        node_ws_read(&mut message).await["type"],
        "fs.browse-request"
    );
    let project_at_replacement = tokio::spawn(project_detail(token));
    assert_eq!(node_ws_read(&mut message).await["type"], "fs.op-request");
    let mut replacement = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut replacement).await["payload"]["authenticated"],
        true
    );
    node_ws_send(&mut replacement, json!({
        "type": "node.hello",
        "payload": {"id":"test-node", "name":"Replacement", "platform":"linux", "role":"desktop"},
    })).await;
    let update = node_ws_read(&mut observer).await;
    assert_eq!(update["type"], "node.updated");
    assert_eq!(update["payload"]["name"], "Replacement");
    let disconnected_error =
        json!({"error":"NODE_BROWSE_FAILED", "message":"Node test-node is not connected"});
    assert_eq!(
        pending_at_replacement.await.unwrap(),
        (502, disconnected_error.clone())
    );
    let (status, project) = project_at_replacement.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(project["rootPathStatus"], "unreachable");
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    assert_eq!(list_filesystems(token).await, listed[..1]);
    node_ws_send(&mut replacement, json!({
        "type": "fs.register-node",
        "payload": {"id":"test-node", "name":"Replacement", "platform":"linux", "confirmRegistration":true},
    })).await;
    assert_eq!(node_ws_read(&mut replacement).await["payload"]["ok"], true);
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "fs.node-registered"
    );
    assert_eq!(node_ws_read(&mut observer).await["type"], "node.updated");
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    let current = list_filesystems(token).await;
    assert_eq!(current.len(), 2);
    assert_eq!(current[1]["name"], "Replacement");
    assert_eq!(
        repository_connectivity(token, "repo-owner").await,
        (json!(true), json!("Replacement"))
    );
    assert_ne!(current[1]["clientId"], remote["clientId"]);
    let pending_at_disconnect = tokio::spawn(filesystem_read(roots, token));
    assert_eq!(
        node_ws_read(&mut replacement).await["type"],
        "fs.roots-request"
    );
    drop(replacement);
    assert_eq!(
        pending_at_disconnect.await.unwrap(),
        (502, disconnected_error)
    );
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "node.disconnected"
    );
    let disconnected = node_ws_read(&mut observer).await;
    assert_eq!(disconnected["type"], "fs.node-disconnected");
    assert_eq!(disconnected["payload"], json!({"nodeId":"test-node"}));
    assert_eq!(list_filesystems(token).await, listed[..1]);
    assert_eq!(repository_connectivity(token, "repo-owner").await, offline);

    db.execute(
        "UPDATE nodes SET user_id=? WHERE node_id='test-node'",
        [&other_id],
    )
    .unwrap();
    assert!(service.resolve(credential).unwrap().is_none());
    assert!(service.resolve(second).unwrap().is_none());
    for socket in [&mut upgrade, &mut message] {
        node_ws_send(socket, json!({"type":"subscribe", "sessionId":"other"})).await;
        assert_eq!(
            node_ws_read(socket).await["payload"]["code"],
            "UNAUTHORIZED"
        );
    }

    assert_eq!(
        client
            .post(&endpoint)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .delete(&endpoint)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    let transferred = client
        .post(&endpoint)
        .bearer_auth(other_token)
        .send()
        .await
        .unwrap();
    assert_eq!(transferred.status(), 200);
    let transferred_body = transferred.json::<Value>().await.unwrap();
    let transferred_token = transferred_body["credential"].as_str().unwrap();
    assert_eq!(
        service.resolve(transferred_token).unwrap().unwrap().user_id,
        other_id
    );
    let mut revoked_upgrade = node_ws_connect(&gateway.base, Some(transferred_token)).await;
    assert_eq!(
        node_ws_read(&mut revoked_upgrade).await["payload"]["authenticated"],
        true
    );
    let mut revoked_message = node_ws_connect(&gateway.base, None).await;
    assert_eq!(
        node_ws_read(&mut revoked_message).await["payload"]["authenticated"],
        false
    );
    node_ws_send(
        &mut revoked_message,
        json!({"type":"authenticate", "token":transferred_token}),
    )
    .await;
    assert_eq!(
        node_ws_read(&mut revoked_message).await["payload"]["authenticated"],
        true
    );
    assert_eq!(
        client
            .delete(&endpoint)
            .bearer_auth(other_token)
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    for socket in [&mut revoked_upgrade, &mut revoked_message] {
        let close = node_ws_read_frame(socket).await;
        assert_eq!(close.opcode, jait_gateway::ws::OpCode::Close);
        assert_eq!(close.close_code(), Some(4001));
        assert_eq!(&close.payload[2..], b"Node credential revoked");
    }
    assert!(service.resolve(credential).unwrap().is_none());
    assert!(service.resolve(second).unwrap().is_none());
    assert!(service.resolve(transferred_token).unwrap().is_none());
    let remaining: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM node_credentials WHERE node_id='test-node'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn in_memory_credentials_respect_ownership_and_revocation() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;

    let mut service = NodeCredentialsService::new(None);
    assert!(service.bind("node", "owner").unwrap());
    assert!(!service.bind("node", "other").unwrap());
    assert!(service.issue("node", "other").unwrap().is_none());
    let token = service.issue("node", "owner").unwrap().unwrap();
    let identity = service.resolve(&token).unwrap().unwrap();
    assert_eq!(identity.user_id, "owner");
    assert_eq!(identity.node_id, "node");
    assert!(!service.revoke("node", "other").unwrap());
    assert!(service.resolve(&token).unwrap().is_some());
    assert!(service.revoke("node", "owner").unwrap());
    assert!(service.resolve(&token).unwrap().is_none());
}

#[test]
fn persisted_node_binding_rejects_missing_and_conflicting_owners() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE nodes (node_id TEXT PRIMARY KEY, user_id TEXT); INSERT INTO nodes VALUES ('node', NULL);").unwrap();
    let mut credentials = NodeCredentialsService::new(Some(&db));
    assert!(!credentials.bind("missing", "alice").unwrap());
    assert!(credentials.bind("node", "alice").unwrap());
    assert!(credentials.bind("node", "alice").unwrap());
    assert!(!credentials.bind("node", "bob").unwrap());
    assert_eq!(credentials.owner("node").unwrap().as_deref(), Some("alice"));
}

#[test]
fn concurrent_persisted_claims_have_exactly_one_owner() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    use std::sync::{Arc, Barrier};
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-node-credentials-tests")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("claims.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE nodes (node_id TEXT PRIMARY KEY, user_id TEXT); INSERT INTO nodes VALUES ('node', NULL);").unwrap();
    let barrier = Arc::new(Barrier::new(3));
    let threads: Vec<_> = ["alice", "bob"]
        .into_iter()
        .map(|user| {
            let path = path.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let db = rusqlite::Connection::open(path).unwrap();
                db.busy_timeout(Duration::from_secs(5)).unwrap();
                let mut service = NodeCredentialsService::new(Some(&db));
                barrier.wait();
                (user, service.bind("node", user).unwrap())
            })
        })
        .collect();
    barrier.wait();
    let results: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|(_, success)| *success).count(), 1);
    let winner = results.iter().find(|(_, success)| *success).unwrap().0;
    let owner: String = db
        .query_row(
            "SELECT user_id FROM nodes WHERE node_id='node'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(owner, winner);
    drop(db);
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn persisted_credential_stops_resolving_after_ownership_changes() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE users (id TEXT PRIMARY KEY); INSERT INTO users VALUES ('alice'); CREATE TABLE nodes (node_id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE node_credentials (token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT); INSERT INTO nodes VALUES ('node', 'alice');").unwrap();
    let mut service = NodeCredentialsService::new(Some(&db));
    let token = service.issue("node", "alice").unwrap().unwrap();
    assert!(service.resolve(&token).unwrap().is_some());
    db.execute("UPDATE nodes SET user_id='bob' WHERE node_id='node'", [])
        .unwrap();
    assert!(service.resolve(&token).unwrap().is_none());
    db.execute("DELETE FROM nodes WHERE node_id='node'", [])
        .unwrap();
    assert!(service.resolve(&token).unwrap().is_none());
}

#[test]
fn empty_node_or_owner_cannot_claim_or_issue_credentials() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE nodes (node_id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE node_credentials (token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT); INSERT INTO nodes VALUES ('node', ''), ('', 'alice');").unwrap();
    use sha2::{Digest, Sha256};
    let hash = hex::encode(Sha256::digest(b"legacy-token"));
    db.execute(
        "INSERT INTO node_credentials VALUES (?1, 'node', '', 'now')",
        [&hash],
    )
    .unwrap();
    assert!(
        NodeCredentialsService::new(Some(&db))
            .resolve("legacy-token")
            .unwrap()
            .is_none()
    );
    for database in [Some(&db), None] {
        let mut service = NodeCredentialsService::new(database);
        assert!(!service.bind("node", "").unwrap());
        assert!(!service.bind("", "alice").unwrap());
        assert!(service.issue("node", "").unwrap().is_none());
        assert!(service.issue("", "alice").unwrap().is_none());
        assert!(!service.revoke("node", "").unwrap());
    }
}

#[test]
fn credential_issuance_requires_live_owner_in_write_transaction() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE users (id TEXT PRIMARY KEY); CREATE TABLE nodes (node_id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE node_credentials (token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT); INSERT INTO nodes VALUES ('node', 'alice');").unwrap();
    let mut service = NodeCredentialsService::new(Some(&db));
    assert!(service.issue("node", "alice").unwrap().is_none());
    db.execute("INSERT INTO users VALUES ('alice')", [])
        .unwrap();
    assert!(service.issue("node", "alice").unwrap().is_some());
    db.execute("DELETE FROM users WHERE id='alice'", [])
        .unwrap();
    assert!(service.issue("node", "alice").unwrap().is_none());
    let count: i64 = db
        .query_row("SELECT COUNT(*) FROM node_credentials", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn credential_database_failures_roll_back_and_leave_existing_tokens_usable() {
    use jait_gateway::services::node_credentials::NodeCredentialsService;
    let db = rusqlite::Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE users (id TEXT PRIMARY KEY); INSERT INTO users VALUES ('alice'); CREATE TABLE nodes (node_id TEXT PRIMARY KEY, user_id TEXT); CREATE TABLE node_credentials (token_hash TEXT PRIMARY KEY, node_id TEXT, user_id TEXT, created_at TEXT); INSERT INTO nodes VALUES ('node', 'alice');").unwrap();
    let mut service = NodeCredentialsService::new(Some(&db));
    let original = service.issue("node", "alice").unwrap().unwrap();
    db.execute_batch("CREATE TRIGGER fail_insert BEFORE INSERT ON node_credentials BEGIN SELECT RAISE(ABORT, 'insert failed'); END;").unwrap();
    assert!(service.issue("node", "alice").is_err());
    assert!(service.resolve(&original).unwrap().is_some());
    db.execute_batch("DROP TRIGGER fail_insert; CREATE TRIGGER fail_delete BEFORE DELETE ON node_credentials BEGIN SELECT RAISE(ABORT, 'delete failed'); END;").unwrap();
    assert!(service.revoke("node", "alice").is_err());
    assert!(service.resolve(&original).unwrap().is_some());
    db.execute_batch("DROP TRIGGER fail_delete;").unwrap();
    assert!(service.revoke("node", "alice").unwrap());
    assert!(service.resolve(&original).unwrap().is_none());
}

async fn node_ws_connect(base: &str, token: Option<&str>) -> tokio::net::TcpStream {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let host = base.trim_start_matches("http://");
    let mut stream = tokio::net::TcpStream::connect(host).await.unwrap();
    let path = token
        .map(|t| format!("/ws?token={t}"))
        .unwrap_or_else(|| "/ws".into());
    stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n").as_bytes()).await.unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    assert!(String::from_utf8_lossy(&head).starts_with("HTTP/1.1 101"));
    stream
}
async fn node_ws_read(socket: &mut tokio::net::TcpStream) -> Value {
    let frame = node_ws_read_frame(socket).await;
    serde_json::from_str(frame.text().unwrap()).unwrap()
}
async fn node_ws_read_frame(socket: &mut tokio::net::TcpStream) -> jait_gateway::ws::Frame {
    tokio::time::timeout(
        Duration::from_secs(5),
        jait_gateway::ws::read_frame(socket, 1 << 20),
    )
    .await
    .unwrap()
    .unwrap()
    .unwrap()
}
async fn node_ws_send(socket: &mut tokio::net::TcpStream, value: Value) {
    jait_gateway::ws::write_client_frame(
        socket,
        jait_gateway::ws::OpCode::Text,
        value.to_string().as_bytes(),
        [1, 2, 3, 4],
    )
    .await
    .unwrap();
}

#[cfg(unix)]
struct Remote(Child);

#[cfg(unix)]
impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn outbound_primary_link_serves_granted_filesystem_and_shuts_down() {
    use jait_gateway::services::primary_link::{credential_path, node_id_path};

    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let owner_id: String = db
        .query_row("SELECT id FROM users WHERE username='owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    db.execute("INSERT INTO nodes(node_id, user_id, first_seen_at, last_seen_at, created_at, updated_at) VALUES('remote-binary', ?1, 'now', 'now', 'now', 'now')", [&owner_id]).unwrap();
    let pairing = client
        .post(format!(
            "{}/api/nodes/remote-binary/credential",
            gateway.base
        ))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let credential = pairing["credential"].as_str().unwrap();

    let home = gateway.directory.join("remote-home");
    let state = home.join("state");
    let pair_path = credential_path(&state, &gateway.base);
    std::fs::create_dir_all(pair_path.parent().unwrap()).unwrap();
    std::fs::write(node_id_path(&state), "remote-binary\n").unwrap();
    std::fs::write(
        pair_path,
        json!({"nodeId":"remote-binary", "credential":credential}).to_string(),
    )
    .unwrap();
    std::fs::write(home.join("remote-marker.txt"), "only on the remote").unwrap();
    std::fs::write(home.join(".hidden-marker"), "hidden").unwrap();
    for args in [
        &["init", "-b", "device-branch"][..],
        &[
            "-c",
            "user.name=Device Test",
            "-c",
            "user.email=device@example.test",
            "commit",
            "--allow-empty",
            "-m",
            "initial",
        ][..],
    ] {
        let output = Command::new("git")
            .args(args)
            .env_clear()
            .env("HOME", &home)
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&home)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let indirection = home.join("indirect-project");
    std::fs::create_dir(&indirection).unwrap();
    std::fs::write(indirection.join(".git"), "gitdir: ../.git\n").unwrap();

    let mut project_urls = Vec::new();
    for (root, expected) in [
        (&home, "available"),
        (&home.join("absent"), "missing"),
        (&indirection, "available"),
    ] {
        let project = client
            .post(format!("{}/api/projects", gateway.base))
            .bearer_auth(token)
            .json(&json!({"title":"Remote project", "rootPath":root, "nodeId":"remote-binary"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let id = project["id"].as_str().unwrap();
        project_urls.push((format!("{}/api/projects/{id}", gateway.base), expected));
    }
    let root_status = |url: &str| {
        let request = client.get(url).bearer_auth(token);
        async move {
            request
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()["rootPathStatus"]
                .clone()
        }
    };

    let mut observer = node_ws_connect(&gateway.base, Some(token)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["payload"]["authenticated"],
        true
    );
    let child = Command::new(gateway_binary())
        .env_clear()
        .env("HOME", &home)
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("JAIT_STATE_DIR", &state)
        .env("JAIT_PRIMARY_GATEWAY", &gateway.base)
        .env("JAIT_PRIMARY_TOKEN", "unused-when-paired")
        .env("JAIT_NODE_NAME", "Remote Binary")
        .env("JAIT_RUST_PORT", "invalid-for-http")
        .current_dir(&home)
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let mut remote = Remote(child);
    for event in [
        "node.updated",
        "nodes.permissions",
        "fs.node-registered",
        "node.updated",
        "nodes.permissions",
    ] {
        let event_body = node_ws_read(&mut observer).await;
        assert_eq!(event_body["type"], event);
        if event == "node.updated" {
            assert_eq!(
                event_body["payload"]["capabilities"]["surfaces"],
                json!(["filesystem"])
            );
            assert_eq!(event_body["payload"]["capabilities"]["tools"], json!([]));
        }
    }
    let read = |operation: &str| {
        client
            .get(format!(
                "{}/api/filesystem/{operation}?nodeId=remote-binary",
                gateway.base
            ))
            .bearer_auth(token)
    };
    let inventory = |path: &std::path::Path, node: Option<&str>| {
        client
            .post(format!("{}/api/git/inventory", gateway.base))
            .bearer_auth(token)
            .json(&json!({"cwd": path, "nodeId": node}))
    };
    assert_eq!(
        inventory(&home, Some("remote-binary"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(read("roots").send().await.unwrap().status(), 502);
    assert_eq!(root_status(&project_urls[0].0).await, "unreachable");
    node_ws_send(
        &mut observer,
        json!({
            "type":"nodes.update-permissions",
            "payload":{"nodeId":"remote-binary", "grants":{"filesystem":true}}
        }),
    )
    .await;
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "nodes.permissions"
    );
    let response = inventory(&home, Some("remote-binary"))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let result: Value = response.json().await.unwrap();
    assert_eq!(status, 200, "{result}");
    assert_eq!(result["branches"][0]["name"], "device-branch");
    assert_eq!(result["worktrees"][0]["path"], json!(home));
    assert_eq!(result["worktrees"][0]["current"], true);
    assert_eq!(inventory(&home, None).send().await.unwrap().status(), 403);
    assert_eq!(
        inventory(&home, Some("wrong-node"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        inventory(&home.join(".git"), Some("remote-binary"))
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    assert_eq!(
        inventory(&indirection, Some("remote-binary"))
            .send()
            .await
            .unwrap()
            .status(),
        502
    );
    for (url, expected) in project_urls {
        assert_eq!(root_status(&url).await, expected);
    }
    let roots = read("roots")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        roots["roots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|root| root["path"] == json!(home))
    );
    let browse = read("browse")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(browse["path"], json!(home));
    let entries = browse["entries"].as_array().unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry["name"] == "remote-marker.txt")
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry["name"] != ".hidden-marker")
    );

    // SAFETY: this test owns the child returned by spawn.
    assert_eq!(
        unsafe { libc::kill(remote.0.id() as i32, libc::SIGTERM) },
        0
    );
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "node.disconnected"
    );
    assert_eq!(
        node_ws_read(&mut observer).await["type"],
        "fs.node-disconnected"
    );
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            if let Some(status) = remote.0.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(read("roots").send().await.unwrap().status(), 502);
    assert_eq!(
        inventory(&home, Some("remote-binary"))
            .send()
            .await
            .unwrap()
            .status(),
        503
    );
}

#[cfg(unix)]
#[tokio::test]
async fn outbound_primary_link_enrolls_against_a_composed_rust_gateway() {
    use jait_gateway::services::primary_link::credential_path;

    let primary = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let owner = client
        .post(format!("{}/api/auth/register", primary.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let mut observer = node_ws_connect(&primary.base, Some(token)).await;
    assert_eq!(
        node_ws_read(&mut observer).await["payload"]["authenticated"],
        true
    );

    let state = primary.directory.join("enrollment-state");
    let path = credential_path(&state, &primary.base);
    assert!(!path.exists());
    let _remote = Remote(
        Command::new(gateway_binary())
            .env_clear()
            .env("HOME", &primary.directory)
            .env("JAIT_STATE_DIR", &state)
            .env("JAIT_PRIMARY_GATEWAY", &primary.base)
            .env("JAIT_PRIMARY_TOKEN", token)
            .env("JAIT_NODE_NAME", "Enrollment Fixture")
            .current_dir(&primary.directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    let registration = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let message = node_ws_read(&mut observer).await;
            if message["type"] == "fs.node-registered" {
                break message;
            }
        }
    })
    .await
    .unwrap();
    let pairing = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            match std::fs::read_to_string(&path) {
                Ok(contents) => break serde_json::from_str::<Value>(&contents).unwrap(),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(error) => panic!("could not read persisted pairing: {error}"),
            }
        }
    })
    .await
    .unwrap();
    let id = pairing["nodeId"].as_str().unwrap();
    assert_eq!(registration["payload"]["nodeId"], id);
    let credential = pairing["credential"].as_str().unwrap();
    assert!(credential.starts_with("jait-node-"));
    let mut paired = node_ws_connect(&primary.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut paired).await["payload"]["authenticated"],
        true
    );
}

#[cfg(unix)]
#[tokio::test]
async fn outbound_primary_link_reconnects_with_saved_credential_after_registration() {
    use futures_util::{SinkExt, StreamExt};
    use jait_gateway::services::primary_link::credential_path;
    use tokio::{
        net::{TcpListener, TcpStream},
        time::timeout,
    };
    use tokio_tungstenite::{
        WebSocketStream, accept_hdr_async,
        tungstenite::{
            Message,
            handshake::server::{Request, Response},
        },
    };

    #[expect(
        clippy::result_large_err,
        reason = "Tungstenite fixes the handshake callback error type"
    )]
    async fn accept(listener: &TcpListener, token: &str) -> WebSocketStream<TcpStream> {
        let (stream, _) = timeout(Duration::from_secs(8), listener.accept())
            .await
            .unwrap()
            .unwrap();
        timeout(
            Duration::from_secs(8),
            accept_hdr_async(stream, |request: &Request, response: Response| {
                assert_eq!(request.uri().path(), "/ws");
                assert!(
                    request
                        .uri()
                        .query()
                        .is_some_and(|query| query == format!("token={token}"))
                );
                Ok(response)
            }),
        )
        .await
        .unwrap()
        .unwrap()
    }
    async fn next_message(socket: &mut WebSocketStream<TcpStream>) -> Value {
        let frame = timeout(Duration::from_secs(8), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_str(frame.to_text().unwrap()).unwrap()
    }

    // The listener below is the primary. Only the reconnecting gateway needs a server slot.
    struct Home(PathBuf);
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-node-credentials-tests")
        .join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    let home = Home(directory.canonicalize().unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("ws://{}", listener.local_addr().unwrap());
    let state = home.0.join("gateway-state");
    let mut child = Command::new(gateway_binary())
        .env_clear()
        .env("HOME", &home.0)
        .env("JAIT_STATE_DIR", &state)
        .env("JAIT_PRIMARY_GATEWAY", &endpoint)
        .env("JAIT_PRIMARY_TOKEN", "bootstrap")
        .env("JAIT_NODE_ONLY", "0")
        .env("JAIT_RUST_PORT", "0")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let _remote = Remote(child);
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let ready = BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
            .find(|event| event["event"] == "gateway.ready");
        let _ = ready_tx.send(ready);
    });
    assert!(
        timeout(Duration::from_secs(8), ready_rx)
            .await
            .unwrap()
            .unwrap()
            .is_some()
    );

    let mut first = accept(&listener, "bootstrap").await;
    let hello = next_message(&mut first).await;
    assert_eq!(hello["type"], "node.hello");
    let id = hello["payload"]["id"].as_str().unwrap();
    let registration = next_message(&mut first).await;
    assert_eq!(registration["type"], "fs.register-node");
    let credential = json!({"nodeId":id,"credential":"jait-node-rotated"});
    for message in [
        json!({"type":"fs.roots-request","payload":{"requestId":"early"}}),
        json!({"type":"node.credential","payload":credential}),
        json!({"type":"node.registration","payload":{"id":id,"ok":true}}),
        json!({"type":"fs.op-request","payload":{"requestId":"unsupported","op":"write","path":home.0.join("unexpected")}}),
        json!({"type":"fs.roots-request","payload":{"requestId":"active"}}),
    ] {
        first
            .send(Message::Text(message.to_string().into()))
            .await
            .unwrap();
    }
    let roots = next_message(&mut first).await;
    assert_eq!(roots["type"], "fs.roots-response");
    assert_eq!(roots["payload"]["requestId"], "active");
    assert!(
        roots["payload"]["roots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry["path"] == json!(home.0) })
    );
    assert!(!home.0.join("unexpected").exists());

    let marker = home.0.join("filesystem-wire-marker");
    std::fs::write(&marker, "fixture").unwrap();
    for (request_id, path, exists) in [
        ("present", marker, true),
        ("missing", home.0.join("unexpected"), false),
    ] {
        let request = json!({
            "type":"fs.op-request", "payload":{"requestId":request_id,"op":"exists","path":path},
        });
        first
            .send(Message::Text(request.to_string().into()))
            .await
            .unwrap();
        assert_eq!(
            next_message(&mut first).await,
            json!({"type":"fs.op-response","payload":{"requestId":request_id,"result":exists}}),
        );
    }
    let request = json!({
        "type":"fs.browse-request", "payload":{"requestId":"browse","path":"~"},
    });
    first
        .send(Message::Text(request.to_string().into()))
        .await
        .unwrap();
    let browse = next_message(&mut first).await;
    assert_eq!(browse["type"], "fs.browse-response");
    assert_eq!(browse["payload"]["requestId"], "browse");
    assert_eq!(browse["payload"]["path"], json!(home.0));
    assert!(
        browse["payload"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| { entry["name"] == "filesystem-wire-marker" })
    );
    let path = credential_path(&state, &endpoint);
    assert_eq!(
        serde_json::from_str::<Value>(&std::fs::read_to_string(&path).unwrap()).unwrap(),
        credential
    );
    use std::os::unix::fs::PermissionsExt;
    assert_eq!(
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    first.close(None).await.unwrap();
    let mut second = accept(&listener, "jait-node-rotated").await;
    assert_eq!(next_message(&mut second).await["payload"]["id"], id);
    assert_eq!(next_message(&mut second).await["type"], "fs.register-node");
}

// Web Ask mode sends the account token and a client-generated message ID.
// The paired socket must supply the file and only read tools may be offered.
async fn assert_web_ask_reads_device(
    request: reqwest::RequestBuilder,
    session_id: &Value,
    socket: &mut tokio::net::TcpStream,
    requests: &mut tokio::sync::mpsc::UnboundedReceiver<Value>,
    restricted: bool,
) {
    let read = async {
        let body = json!({
            "sessionId":session_id, "content":"Read my paired note",
            "clientMessageId":format!("user-{}", uuid::Uuid::new_v4()),
            "mode":"ask", "model":"fixture-model", "runtimeMode":"supervised",
        });
        let response = request
            .json(&body)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        response.text().await.unwrap()
    };
    eprintln!("Awaiting paired chat read (restricted={restricted})");
    let stream = if restricted {
        tokio::select! {
            biased;
            frame = node_ws_read(socket) => panic!("restricted Chat read reached the device: {}", frame["type"]),
            stream = read => stream,
        }
    } else {
        let device = async {
            let event = node_ws_read(socket).await;
            assert_eq!(event["type"], "tool.op-request");
            let payload = &event["payload"];
            assert_eq!(payload["terminalChat"], true);
            assert_eq!(payload["sessionId"], *session_id);
            assert_eq!(payload["projectRoot"], "/home/approved/notes");
            assert_eq!(payload["tool"], "file.read");
            assert_eq!(payload["args"]["path"], "notes.txt");
            let reply = json!({
                "type":"tool.op-response", "payload":{
                    "requestId":payload["requestId"],
                    "result":{"ok":true,"message":"File read","data":{"content":"paired-marker"}}
                }
            });
            node_ws_send(socket, reply).await;
        };
        tokio::pin!(read);
        tokio::select! {
            biased;
            () = device => read.await,
            _ = &mut read => panic!("authorized chat finished without a device reply"),
        }
    };
    assert!(
        stream.contains("Answer for the approved terminal"),
        "{stream}"
    );
    assert!(stream.contains("\"type\":\"done\""), "{stream}");
    let first = requests.try_recv().unwrap();
    let tools: Vec<_> = first["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["function"]["name"].as_str().unwrap())
        .collect();
    assert!(tools.contains(&"file_read"));
    for denied in ["file_write", "file_patch", "terminal_run"] {
        assert!(!tools.contains(&denied));
    }
    assert!(!first["messages"].to_string().contains("paired-marker"));
    let followup = requests.try_recv().unwrap();
    let reply = followup["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|message| message["role"] == "tool")
        .unwrap();
    let call_id = reply["tool_call_id"].as_str().unwrap();
    assert!(uuid::Uuid::parse_str(call_id).is_ok());
    let assistant = followup["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rfind(|message| message["role"] == "assistant")
        .unwrap();
    assert_eq!(assistant["tool_calls"][0]["id"], call_id);
    assert!(!first["messages"].to_string().contains(call_id));
    let result = reply["content"].to_string();
    if restricted {
        assert!(result.contains("Reading this project source is restricted by account policy"));
        assert!(!result.contains("paired-marker"));
    } else {
        assert!(result.contains("paired-marker"));
    }
}

// The browser opens the file panel separately from POST /api/chat. Verify the
// actual device frame, including the scope which the terminal checks locally.
async fn browser_file_request(
    request: reqwest::RequestBuilder,
    socket: &mut tokio::net::TcpStream,
    session: &Value,
    tool: &str,
    path: &str,
    result: Value,
) -> reqwest::Response {
    let response = request.send();
    tokio::pin!(response);
    let frame = tokio::select! {
        event = node_ws_read(socket) => event,
        reply = &mut response => {
            let reply = reply.unwrap();
            panic!("expected {tool} on the node, got HTTP {} {}", reply.status(), reply.text().await.unwrap());
        }
    };
    assert_eq!(frame["type"], "tool.op-request");
    let payload = &frame["payload"];
    assert_eq!(payload["terminalChat"], true);
    assert_eq!(payload["sessionId"], *session);
    assert_eq!(payload["projectRoot"], "/home/approved/notes");
    assert_eq!(payload["tool"], tool);
    assert_eq!(payload["args"], json!({"path":path}));
    let mut reply = json!({"requestId":payload["requestId"]});
    if result.is_null() {
        reply["error"] = json!("Open terminal chat in this trusted folder before using its tools.");
    } else {
        reply["result"] = json!({"ok":true,"message":"ok","data":result});
    }
    node_ws_send(socket, json!({"type":"tool.op-response","payload":reply})).await;
    response.await.unwrap()
}

async fn assert_browser_project_files(
    gateway: &Gateway,
    client: &reqwest::Client,
    owner: &str,
    socket: &mut tokio::net::TcpStream,
    sessions: [&Value; 2],
    node: &str,
    requests: &mut tokio::sync::mpsc::UnboundedReceiver<Value>,
) {
    let [terminal, web] = sessions;
    let root = "/home/approved/notes";
    let url = |route: &str| format!("{}/api/project/{route}", gateway.base);
    let open = |session: &Value, path: &str, target: &str, show: bool| {
        client.post(url("open")).bearer_auth(owner).json(&json!({
            "path":path,"sessionId":session["id"],"nodeId":target,"openPanel":show
        }))
    };
    let get = |route: &str, surface: &str, path: &str| {
        client
            .get(
                reqwest::Url::parse_with_params(
                    &url(route),
                    [("surfaceId", surface), ("path", path)],
                )
                .unwrap(),
            )
            .bearer_auth(owner)
    };
    let stat = json!({"isDirectory":true,"size":4096});
    let mut last = String::new();
    for (session, show) in [(terminal, false), (web, true), (web, false)] {
        let reply = browser_file_request(
            open(session, root, node, show),
            socket,
            &session["id"],
            "file.stat",
            root,
            stat.clone(),
        )
        .await
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
        assert_eq!(reply["projectId"], web["projectId"]);
        assert_eq!(reply["nodeId"], node);
        assert_eq!(reply["panelOpen"], show);
        assert_eq!(reply["readOnly"], true);
        assert_eq!(reply["projectRoot"], root);
        let id = reply["surfaceId"].as_str().unwrap();
        if session == web && !show {
            let stale = get("list", &last, root).send().await.unwrap();
            assert_eq!(stale.status(), 404);
        }
        let listing = browser_file_request(
            get("list", id, root),
            socket,
            &session["id"],
            "file.list",
            root,
            json!([{"name":"notes.txt","type":"file"},{"name":"docs","type":"dir"}]),
        )
        .await
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
        assert_eq!(listing["entries"], json!(["docs/", "notes.txt"]));
        last = id.to_owned();
    }
    let file = "/home/approved/notes/notes.txt";
    let read = browser_file_request(
        get("read", &last, "notes.txt"),
        socket,
        &web["id"],
        "file.read",
        file,
        json!({"content":"only on the node","size":16}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    assert_eq!(read["content"], "only on the node");
    assert_eq!(read["path"], "notes.txt");
    let metadata = browser_file_request(
        get("stat", &last, file),
        socket,
        &web["id"],
        "file.stat",
        file,
        json!({"isDirectory":false,"size":16,"modified":"2026-01-01T00:00:00Z"}),
    )
    .await
    .error_for_status()
    .unwrap()
    .json::<Value>()
    .await
    .unwrap();
    assert_eq!(metadata["isFile"], true);
    assert_eq!(metadata["size"], 16);
    for invalid in [
        open(web, "/home/approved/other", node, false),
        open(web, root, "other-node", false),
        client
            .post(url("open"))
            .bearer_auth(owner)
            .json(&json!({"path":root,"sessionId":web["id"]})),
        client
            .post(url("open"))
            .bearer_auth(owner)
            .json(&json!({"path":root,"sessionId":web["id"],"nodeId":node,"projectId":"another"})),
        open(web, gateway.directory.to_str().unwrap(), "gateway", false),
        get("read", &last, "../other/notes.txt"),
        get("read", &last, "/home/approved/notes-extra/notes.txt"),
        get("download", &last, file),
        get("search", &last, root),
        client
            .get(format!(
                "{}?surfaceId={last}&path=picture.png&format=image",
                url("read")
            ))
            .bearer_auth(owner),
        client
            .post(url("write"))
            .bearer_auth(owner)
            .json(&json!({"surfaceId":last,"path":file,"content":"unapproved"})),
    ] {
        let response = invalid.send().await.unwrap();
        assert!(response.status().is_client_error(), "{response:?}");
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;

        let local_root = gateway.directory.join("restricted-source");
        std::fs::create_dir(&local_root).unwrap();
        let source = local_root.join("notes.txt");
        std::fs::write(&source, "standing restriction fixture").unwrap();
        let project = client
            .post(format!("{}/api/projects", gateway.base))
            .bearer_auth(owner)
            .json(&json!({"title":"Restricted source fixture","rootPath":local_root}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let project_id = project["id"].as_str().unwrap();
        let metadata = std::fs::metadata(&source).unwrap();
        let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        assert_eq!(
            db.execute(
                "INSERT INTO project_source_restrictions
                 (user_id, project_id, source_path, is_directory, device, inode)
                 SELECT user_id, id, ?1, 0, ?2, ?3 FROM projects WHERE id = ?4",
                rusqlite::params![
                    source.to_str().unwrap(),
                    metadata.dev() as i64,
                    metadata.ino() as i64,
                    project_id,
                ],
            )
            .unwrap(),
            1,
        );
        for (route, path) in [("list", root), ("stat", file), ("read", "notes.txt")] {
            let response = tokio::select! {
                biased;
                frame = node_ws_read(socket) => panic!("restricted {route} reached the node: {}", frame["type"]),
                response = get(route, &last, path).send() => response.unwrap(),
            };
            assert_eq!(response.status(), 403, "{route}");
            let error: Value = response.json().await.unwrap();
            assert_eq!(error["error"], "SOURCE_RESTRICTED", "{route}");
            assert!(error.get("content").is_none());
            assert!(error.get("entries").is_none());
        }
        assert_web_ask_reads_device(
            client
                .post(format!("{}/api/chat", gateway.base))
                .bearer_auth(owner),
            &web["id"],
            socket,
            requests,
            true,
        )
        .await;
        for (tool, input) in [
            ("read", json!({"path":"notes.txt"})),
            ("file.search", json!({"query":"notes"})),
        ] {
            let request = client
                .post(format!("{}/api/tools/execute", gateway.base))
                .bearer_auth(owner)
                .json(&json!({"nodeId":node,"sessionId":web["id"],"tool":tool,"input":input}));
            let response = tokio::select! {
                biased;
                frame = node_ws_read(socket) => panic!("restricted {tool} reached the device: {}", frame["type"]),
                response = request.send() => response.unwrap(),
            };
            assert_eq!(response.status(), 403, "{tool}");
            let result: Value = response.json().await.unwrap();
            assert_eq!(result["error"], "SOURCE_RESTRICTED", "{result}");
            assert!(result.get("data").is_none());
        }
        assert_eq!(
            db.execute(
                "DELETE FROM project_source_restrictions WHERE project_id = ?1",
                [project_id],
            )
            .unwrap(),
            1,
        );
        browser_file_request(
            get("read", &last, "notes.txt"),
            socket,
            &web["id"],
            "file.read",
            file,
            json!({"content":"source access restored","size":22}),
        )
        .await
        .error_for_status()
        .unwrap();
    }
    // A grant can disappear while the socket remains connected. Never try the
    // gateway, another trusted root or an unscoped filesystem message.
    let denied = browser_file_request(
        get("read", &last, file),
        socket,
        &web["id"],
        "file.read",
        file,
        Value::Null,
    )
    .await;
    assert_eq!(denied.status(), 403);
    let denied = browser_file_request(
        open(web, root, node, true),
        socket,
        &web["id"],
        "file.stat",
        root,
        Value::Null,
    )
    .await;
    assert_eq!(denied.status(), 403);
    assert_eq!(
        denied.json::<Value>().await.unwrap()["error"],
        "FOLDER_ACCESS_REQUIRED"
    );
    // A failed replacement leaves the old panel usable once trust is renewed.
    browser_file_request(
        get("list", &last, root),
        socket,
        &web["id"],
        "file.list",
        root,
        json!([]),
    )
    .await
    .error_for_status()
    .unwrap();
}

async fn assert_terminal_selection_sync(
    gateway: &Gateway,
    owner: &str,
    id: &str,
    api: &impl Fn(reqwest::Method, &str) -> reqwest::RequestBuilder,
    scoped: &impl Fn(reqwest::Method, &str) -> reqwest::RequestBuilder,
) {
    use reqwest::{Method, StatusCode};
    // The active web composer and the terminal need one selection. A paired
    // device must never be able to read or change arbitrary browser state.
    let session_route = format!("sessions/{id}");
    let state_route = format!("{session_route}/state");
    let browser_state = || api(Method::GET, &state_route).bearer_auth(owner);
    let read_terminal = || scoped(Method::GET, &session_route);
    api(Method::PATCH, &state_route)
        .bearer_auth(owner)
        .json(&json!({
            "chat.providerRuntimeMode":"full-access",
            "chat.provider":"jait",
            "chat.cliModels":{"jait":"from-web","other":"retain-me"},
            "chat.reasoningEffort":"high",
            "chat.mode":"ask",
            "private.only":"never-expose"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let initial = read_terminal()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(
        initial["selection"],
        json!({
            "provider":"jait","model":"from-web","reasoningEffort":"high","mode":"ask"
        })
    );
    assert!(!initial.to_string().contains("never-expose"));
    assert!(!initial.to_string().contains("retain-me"));
    assert!(!initial.to_string().contains("full-access"));
    let mut browser = node_ws_connect(&gateway.base, Some(owner)).await;
    assert_eq!(
        node_ws_read(&mut browser).await["payload"]["authenticated"],
        true
    );
    node_ws_send(&mut browser, json!({"type":"subscribe","sessionId":id})).await;
    let read_event = |mut browser: tokio::net::TcpStream, kind: &'static str| async move {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let frame = node_ws_read(&mut browser).await;
                if frame["type"] == kind && frame["sessionId"] == id {
                    break frame;
                }
            }
        })
        .await
        .map(|frame| (browser, frame))
        .expect("subscribed web event")
    };
    let (browser, _) = read_event(browser, "ui.full-state").await;
    for invalid in [
        json!({"runtimeMode":"full-access"}),
        json!({"mode":"swarm"}),
        json!({"provider":"acp"}),
        json!({"reasoningEffort":"bad value"}),
        json!({"model":"unsafe\u{202e}label"}),
        json!({"unknown":null}),
    ] {
        assert_eq!(
            scoped(Method::PATCH, &session_route)
                .json(&invalid)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let choice =
        json!({"provider":"jait","model":"fixture-model","reasoningEffort":null,"mode":"plan"});
    let updated = scoped(Method::PATCH, &session_route)
        .json(&choice)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(updated["selection"], choice);
    assert_ne!(updated["revision"], initial["revision"]);
    let (mut browser, event) = read_event(browser, "ui.state-sync").await;
    assert_eq!(
        event["payload"],
        json!({"key":"chat.selection","value":choice})
    );
    let state = browser_state()
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(state["chat.provider"], "jait");
    assert_eq!(
        state["chat.cliModels"],
        json!({"jait":"fixture-model","other":"retain-me"})
    );
    assert!(state.get("chat.reasoningEffort").is_none());
    assert_eq!(state["chat.mode"], "plan");
    assert_eq!(state["private.only"], "never-expose");
    let saved = api(Method::GET, &session_route)
        .bearer_auth(owner)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let summary: Value = serde_json::from_str(saved["metadata"].as_str().unwrap()).unwrap();
    assert_eq!(summary["chat"]["model"], "fixture-model");
    assert_eq!(summary["chat"]["reasoningEffort"], Value::Null);
    let revision = updated["revision"].as_str().unwrap();
    let pending = read_terminal().query(&[("after", revision)]).send();
    let edit = async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        node_ws_send(
            &mut browser,
            json!({"type":"ui.state","payload":{
                "sessionId":id,"key":"chat.provider","value":"auto"
            }}),
        )
        .await;
    };
    let (signal, _) = tokio::time::timeout(Duration::from_secs(4), async {
        tokio::join!(pending, edit)
    })
    .await
    .expect("web edit must wake a terminal before the wait expires");
    let signal = signal.unwrap();
    assert_eq!(
        signal
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"changed": true})
    );
    let latest = read_terminal()
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(latest["selection"]["provider"], "auto");
    assert_eq!(latest["selection"]["model"], Value::Null);
    assert_ne!(latest["revision"], updated["revision"]);
    // A mode change must preserve a concurrent provider pick from the browser.
    let partial = scoped(Method::PATCH, &session_route)
        .json(&json!({"mode":"ask"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(partial["selection"]["provider"], "auto");
    assert_eq!(partial["selection"]["mode"], "ask");
    let cleared = scoped(Method::PATCH, &session_route)
        .json(&json!({"provider":"jait","model":null,"reasoningEffort":null,"mode":"agent"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(cleared["selection"]["model"], Value::Null);
    assert_eq!(cleared["selection"]["mode"], "agent");
    assert_eq!(
        browser_state()
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()["chat.cliModels"]["other"],
        "retain-me"
    );
}

async fn assert_terminal_device_chat(
    gateway: &Gateway,
    client: &reqwest::Client,
    owner: &str,
    node_id: &str,
    filesystem_node: Option<&mut tokio::net::TcpStream>,
    authorize: impl Fn(reqwest::RequestBuilder) -> reqwest::RequestBuilder,
) -> String {
    use axum::{Json, Router, response::IntoResponse, routing::post};
    use reqwest::{Method, StatusCode};

    let (observed, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let model = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<Value>| {
            let observed = observed.clone();
            async move {
                if body["stream"] != true {
                    return Json(
                        json!({"choices":[{"message":{"content":"Terminal chat finished"}}]}),
                    )
                    .into_response();
                }
                let messages = body["messages"].as_array().unwrap();
                let read = messages
                    .iter()
                    .rfind(|m| m["role"] == "user")
                    .is_some_and(|m| m["content"].to_string().contains("Read my paired note"))
                    && messages
                        .iter()
                        .rev()
                        .take_while(|m| m["role"] != "user")
                        .all(|m| m["role"] != "tool");
                observed.send(body).unwrap();
                let delta = if read {
                    json!({"choices":[{"index":0, "finish_reason":"tool_calls",
                        "delta":{"tool_calls":[{"index":0,"id":uuid::Uuid::new_v4().to_string(),"type":"function",
                            "function":{"name":"file_read","arguments":r#"{"path":"notes.txt"}"#}}]}
                    }]})
                } else {
                    json!({"choices":[{
                        "index":0,
                        "delta":{"content":"Answer for the approved terminal"},
                        "finish_reason":"stop",
                    }]})
                };
                (
                    [("content-type", "text/event-stream")],
                    format!("data: {delta}\n\ndata: [DONE]\n\n"),
                )
                    .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model_task = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let api = |method, route: &str| client.request(method, format!("{}/api/{route}", gateway.base));
    let scoped = |method, route: &str| {
        authorize(client.request(
            method,
            format!("{}/api/terminal-chat/{route}", gateway.base),
        ))
    };
    api(Method::PATCH, "auth/settings")
        .bearer_auth(owner)
        .json(&json!({
            "api_keys":{"OPENAI_API_KEY":"test-model-key","OPENAI_BASE_URL":model_base},
            "chat_provider":"jait",
            "selected_model":"fixture-model"
        }))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let settings = scoped(Method::GET, "auth/settings")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(settings["selected_model"], "fixture-model");
    assert!(settings.get("api_keys").is_none());
    let providers = scoped(Method::GET, "providers")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert!(
        providers["providers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == "jait")
    );

    let session_body = |node| {
        json!({
            "name":"Terminal chat", "projectPath":"/home/approved/notes", "nodeId":node
        })
    };
    let denied = scoped(Method::POST, "sessions")
        .json(&session_body("gateway"))
        .send()
        .await
        .unwrap();
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        denied.json::<Value>().await.unwrap()["error"],
        "TERMINAL_NODE_FORBIDDEN"
    );

    let private = api(Method::POST, "sessions")
        .bearer_auth(owner)
        .json(&session_body("gateway"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let private_session_path = format!("sessions/{}", private["id"].as_str().unwrap());
    let response = scoped(Method::GET, &private_session_path)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        scoped(Method::GET, &private_session_path)
            .query(&[("after", "a".repeat(64))])
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        scoped(Method::PATCH, &private_session_path)
            .json(&json!({"mode":"ask"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    let create = || scoped(Method::POST, "sessions").json(&session_body(node_id));
    let response = create().send().await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let session = response.json::<Value>().await.unwrap();
    let next = create()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(session["projectId"], next["projectId"]);
    let mut elsewhere = session_body(node_id);
    elsewhere["projectPath"] = json!("/home/approved/other");
    let other = scoped(Method::POST, "sessions")
        .json(&elsewhere)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_ne!(other["projectId"], session["projectId"]);
    for (folder, limit, expected) in [("notes", 50, 2), ("notes", 1, 1), ("other", 50, 1)] {
        let path = format!("/home/approved/{folder}");
        let sessions_url = reqwest::Url::parse_with_params(
            &format!("{}/api/terminal-chat/sessions", gateway.base),
            [
                ("status", "active"),
                ("limit", &limit.to_string()),
                ("projectPath", path.as_str()),
            ],
        )
        .unwrap();
        let result = authorize(client.get(sessions_url))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let rows = result["sessions"].as_array().unwrap();
        assert_eq!(rows.len(), expected);
        for row in rows {
            assert_eq!(row["projectPath"], path);
            assert_ne!(row["id"], private["id"]);
            if folder == "notes" {
                assert!(row["id"] == session["id"] || row["id"] == next["id"]);
            } else {
                assert_eq!(row["id"], other["id"]);
            }
        }
        if expected == 2 {
            assert_ne!(rows[0]["id"], rows[1]["id"]);
        }
    }
    let other_project = format!("projects/{}", private["projectId"].as_str().unwrap());
    let response = scoped(Method::GET, &other_project).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_ne!(session["projectId"], private["projectId"]);
    let project_path = format!("projects/{}", session["projectId"].as_str().unwrap());
    let project = scoped(Method::GET, &project_path)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(project["nodeId"], node_id);
    assert_eq!(project["rootPath"], "/home/approved/notes");

    assert_terminal_selection_sync(
        gateway,
        owner,
        session["id"].as_str().unwrap(),
        &api,
        &scoped,
    )
    .await;
    if filesystem_node.is_none() {
        let detail = api(Method::GET, &project_path)
            .bearer_auth(owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        assert_eq!(detail["terminalChat"], true);
        let index = api(Method::GET, "projects?status=active&limit=5")
            .bearer_auth(owner)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let projects = index["projects"].as_array().unwrap();
        assert!(
            projects
                .iter()
                .any(|row| row["id"] == session["projectId"] && row["terminalChat"] == true)
        );
        assert!(
            projects
                .iter()
                .all(|row| row["nodeId"] == node_id || row["terminalChat"] != true)
        );
    }

    let response = scoped(Method::POST, "chat")
        .json(&json!({
            "sessionId": session["id"], "content":"Reply from the approved folder",
            "provider":"jait", "model":"fixture-model", "mode":"agent", "runtimeMode":"supervised"
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let stream = response.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{stream}");
    assert!(
        stream.contains("Answer for the approved terminal"),
        "{stream}"
    );
    assert!(stream.contains("\"type\":\"done\""), "{stream}");
    let seen = tokio::time::timeout(Duration::from_secs(5), requests.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seen["model"], "fixture-model");

    // The web app uses an ordinary account session, including for chats
    // created in a project that was originally opened from a terminal.
    let sessions_route = format!("{project_path}/sessions");
    let web_session = api(Method::POST, &sessions_route)
        .bearer_auth(owner)
        .json(&json!({"name":"From the web"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(web_session["projectPath"], session["projectPath"]);
    for (row, with_client_id) in [(&session, true), (&web_session, false)] {
        let mut body = json!({
            "sessionId":row["id"], "content":"Continue in the approved folder",
            "model":"fixture-model", "runtimeMode":"supervised"
        });
        if with_client_id {
            body["clientMessageId"] = json!(format!("user-{}", uuid::Uuid::new_v4()));
        }
        let reply = api(Method::POST, "chat")
            .bearer_auth(owner)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = reply.status();
        let stream = reply.text().await.unwrap();
        assert_eq!(status, StatusCode::OK, "{stream}");
        assert!(
            stream.contains("Answer for the approved terminal"),
            "{stream}"
        );
        let seen = tokio::time::timeout(Duration::from_secs(5), requests.recv())
            .await
            .unwrap()
            .unwrap();
        let messages = seen["messages"].to_string();
        assert!(
            messages.contains(node_id),
            "web chat must use the paired node"
        );
        assert!(messages.contains("/home/approved/notes"));
        if with_client_id {
            let duplicate = api(Method::POST, "chat")
                .bearer_auth(owner)
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(duplicate.status(), StatusCode::CONFLICT);
            assert_eq!(
                duplicate.json::<Value>().await.unwrap()["error"],
                "MESSAGE_ID_ALREADY_EXISTS"
            );
        }
    }

    if let Some(socket) = filesystem_node {
        assert_browser_project_files(
            gateway,
            client,
            owner,
            socket,
            [&session, &web_session],
            node_id,
            &mut requests,
        )
        .await;
        assert_web_ask_reads_device(
            api(Method::POST, "chat").bearer_auth(owner),
            &web_session["id"],
            socket,
            &mut requests,
            false,
        )
        .await;
    }

    // A project is not proof of access to an arbitrary folder or device.
    let mismatched = api(Method::POST, "sessions")
        .bearer_auth(owner)
        .json(&json!({"projectId":session["projectId"], "projectPath":"/home/approved/other"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let conflict = api(Method::POST, &sessions_route)
        .bearer_auth(owner)
        .json(&json!({"metadata":{"chat":{"nodeId":"different-device"}}}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    for invalid in [mismatched, conflict] {
        assert_web_node_unavailable(gateway, client, owner, invalid["id"].as_str().unwrap()).await;
    }
    for option in [
        json!({"runtimeMode":"full-access"}),
        json!({"mode":"swarm"}),
        json!({"provider":"acp"}),
    ] {
        let mut body = option;
        body["sessionId"] = web_session["id"].clone();
        body["content"] = json!("No escalation");
        let reply = api(Method::POST, "chat")
            .bearer_auth(owner)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), StatusCode::BAD_REQUEST);
        let code = reply.json::<Value>().await.unwrap();
        assert_eq!(
            code["error"],
            if body.get("provider").is_some() {
                "CHAT_OPTION_UNSUPPORTED_FOR_PROVIDER"
            } else {
                "CHAT_OPTION_UNSUPPORTED_FOR_TERMINAL_NODE"
            }
        );
    }
    assert!(requests.try_recv().is_err());
    model_task.abort();
    web_session["id"].as_str().unwrap().to_owned()
}

async fn assert_web_node_unavailable(
    gateway: &Gateway,
    client: &reqwest::Client,
    token: &str,
    session: &str,
) {
    let reply = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(token)
        .json(&json!({"sessionId":session,"content":"No local fallback"}))
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        reply.json::<Value>().await.unwrap()["error"],
        "REMOTE_NODE_UNAVAILABLE"
    );
}

#[tokio::test]
async fn account_paired_terminal_chat_requires_active_matching_credentials() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .unwrap();
    let (owner, foreign) = register_node_users(&gateway, &client).await;
    let owner_token = owner["access_token"].as_str().unwrap();
    let foreign_token = foreign["access_token"].as_str().unwrap();
    let mut issuer = node_ws_connect(&gateway.base, Some(owner_token)).await;
    assert_eq!(
        node_ws_read(&mut issuer).await["payload"]["authenticated"],
        true
    );
    let hello = json!({"type":"node.hello", "payload":{
        "id":"bootstrap-node", "name":"Terminal", "platform":"linux", "role":"remote",
        "capabilities":{"terminalChat":true}
    }});
    let mut enroll = hello.clone();
    enroll["payload"]["pairCredential"] = json!(true);
    node_ws_send(&mut issuer, enroll).await;
    let issued = node_ws_read(&mut issuer).await;
    assert_eq!(issued["type"], "node.credential");
    let credential = issued["payload"]["credential"].as_str().unwrap();
    drop(issuer);

    let mut node = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut node).await["payload"]["authenticated"],
        true
    );
    node_ws_send(&mut node, hello).await;
    node_ws_send(
        &mut node,
        json!({"type":"fs.register-node", "payload":{
            "id":"bootstrap-node", "name":"Terminal", "platform":"linux", "confirmRegistration":true
        }}),
    )
    .await;
    assert_eq!(node_ws_read(&mut node).await["payload"]["ok"], true);

    // Account-paired nodes have no browser-issued terminal chat token.
    let settings = || client.get(format!("{}/api/terminal-chat/auth/settings", gateway.base));
    let node_header = "X-Jait-Node-Credential";
    let paired_chat = |request: reqwest::RequestBuilder| {
        request
            .bearer_auth(owner_token)
            .header(node_header, credential)
    };
    let probe = client
        .head(format!("{}/api/terminal-chat/auth/settings", gateway.base))
        .bearer_auth(owner_token)
        .send()
        .await
        .unwrap();
    assert_eq!(probe.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert_eq!(probe.headers()["www-authenticate"], "Jait-Paired-Node");
    for request in [
        settings().header(node_header, credential),
        settings()
            .header("cookie", format!("jait_token={owner_token}"))
            .header(node_header, credential),
        settings()
            .bearer_auth(owner_token)
            .header(node_header, format!("jait-node-{}", "A".repeat(43))),
        settings()
            .bearer_auth(foreign_token)
            .header(node_header, credential),
    ] {
        assert_eq!(
            request.send().await.unwrap().status(),
            reqwest::StatusCode::UNAUTHORIZED
        );
    }
    let web_id = assert_terminal_device_chat(
        &gateway,
        &client,
        owner_token,
        "bootstrap-node",
        None,
        paired_chat,
    )
    .await;
    let foreign_reply = client
        .post(format!("{}/api/chat", gateway.base))
        .bearer_auth(foreign_token)
        .json(&json!({"sessionId":web_id,"content":"Not my project"}))
        .send()
        .await
        .unwrap();
    assert_eq!(foreign_reply.status(), reqwest::StatusCode::NOT_FOUND);

    // Replacing a paired connection must not transfer its folder-aware
    // capability to another client, even one holding the same credential.
    drop(node);
    let mut legacy = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut legacy).await["payload"]["authenticated"],
        true
    );
    node_ws_send(
        &mut legacy,
        json!({"type":"node.hello", "payload":{
            "id":"bootstrap-node","name":"Terminal","platform":"linux","role":"remote",
            "capabilities":{"interactiveTerminal":true}
        }}),
    )
    .await;
    node_ws_send(
        &mut legacy,
        json!({"type":"fs.register-node", "payload":{
            "id":"bootstrap-node","name":"Terminal","platform":"linux","confirmRegistration":true
        }}),
    )
    .await;
    assert_eq!(node_ws_read(&mut legacy).await["payload"]["ok"], true);
    assert_web_node_unavailable(&gateway, &client, owner_token, &web_id).await;

    client
        .delete(format!(
            "{}/api/nodes/bootstrap-node/credential",
            gateway.base
        ))
        .bearer_auth(owner_token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    assert_eq!(
        paired_chat(settings()).send().await.unwrap().status(),
        reqwest::StatusCode::UNAUTHORIZED
    );
    assert_web_node_unavailable(&gateway, &client, owner_token, &web_id).await;
}

#[tokio::test]
async fn terminal_pairing_requires_browser_approval_and_revokes_both_credentials() {
    use reqwest::StatusCode;

    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .unwrap();
    let (owner, foreign) = register_node_users(&gateway, &client).await;
    let browser_cookie = format!("jait_token={}", owner["access_token"].as_str().unwrap());
    let pairing_api = format!("{}/api/nodes/pairing", gateway.base);
    let request_node = async |id: &str| {
        let response = client
            .post(&pairing_api)
            .json(&json!({
                "id": id, "name": id, "platform": "linux",
                "projectPath": "/home/approved/notes",
                "capabilities": ["terminal", "filesystem"]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let body = response.json::<Value>().await.unwrap();
        assert!(body.get("confirmationCode").is_none());
        (
            format!("{}/{}", pairing_api, body["requestId"].as_str().unwrap()),
            body["pollToken"].as_str().unwrap().to_owned(),
        )
    };
    let (request, poll_token) = request_node("terminal-device").await;
    let poll_api = format!("{request}/poll");
    let poll = || client.post(&poll_api).bearer_auth(&poll_token);
    let decision = json!({"approve": true, "permissions": ["filesystem"]});
    let browser = || client.post(&request).header("cookie", &browser_cookie);

    assert_eq!(
        client.get(&request).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .post(&request)
            .json(&decision)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client.post(&poll_api).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        poll().send().await.unwrap().json::<Value>().await.unwrap(),
        json!({"status": "pending"})
    );
    let preview = client
        .get(&request)
        .header("cookie", &browser_cookie)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(preview["id"], "terminal-device");
    assert_eq!(preview["projectPath"], "/home/approved/notes");
    assert_eq!(preview["capabilities"], json!(["terminal", "filesystem"]));
    assert!(preview.get("pollToken").is_none());
    assert!(preview.get("confirmationCode").is_none());
    assert!(preview.get("confirmationRequired").is_none());
    assert_eq!(
        browser()
            .header("origin", "https://other.invalid")
            .json(&decision)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        browser()
            .json(&json!({"approve": true, "permissions": ["camera"]}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        browser()
            .json(&decision)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap(),
        json!({"status": "approved"})
    );
    assert_eq!(
        browser().json(&decision).send().await.unwrap().status(),
        StatusCode::CONFLICT
    );
    for wrong_token in [
        owner["access_token"].as_str().unwrap(),
        "jait-pair-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    ] {
        assert_eq!(
            client
                .post(&poll_api)
                .bearer_auth(wrong_token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    let approved = poll().send().await.unwrap().json::<Value>().await.unwrap();
    let credential = approved["credential"].as_str().unwrap();
    let chat_token = approved["chatToken"].as_str().unwrap();
    assert!(credential.starts_with("jait-node-"));
    assert!(chat_token.starts_with("jait-terminal-chat-"));
    assert_eq!(
        poll().send().await.unwrap().json::<Value>().await.unwrap(),
        approved
    );
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let grants = db
        .prepare("SELECT capability FROM node_permissions WHERE node_id = 'terminal-device' AND granted = 1")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(grants, ["filesystem"]);
    assert_eq!(
        client
            .get(format!("{}/api/auth/settings", gateway.base))
            .bearer_auth(chat_token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        client
            .get(format!("{}/api/terminal-chat/auth/settings", gateway.base))
            .bearer_auth(chat_token)
            .header("X-Jait-Node-Credential", credential)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let node_hello = json!({"type": "node.hello", "payload": {
        "id": "terminal-device", "name": "terminal-device", "platform": "linux", "role": "remote",
        "capabilities":{"terminalChat":true}
    }});
    let mut scoped_chat_socket = node_ws_connect(&gateway.base, Some(chat_token)).await;
    let rejection = node_ws_read(&mut scoped_chat_socket).await;
    assert_eq!(rejection["type"], "error");
    assert_eq!(rejection["payload"]["code"], "UNAUTHORIZED");
    assert_eq!(rejection["payload"]["message"], "Authentication failed");
    let close = node_ws_read_frame(&mut scoped_chat_socket).await;
    assert_eq!(close.opcode, jait_gateway::ws::OpCode::Close);
    assert_eq!(close.close_code(), Some(4001));
    let mut node = node_ws_connect(&gateway.base, Some(credential)).await;
    assert_eq!(
        node_ws_read(&mut node).await["payload"]["authenticated"],
        true
    );
    node_ws_send(&mut node, node_hello).await;
    node_ws_send(
        &mut node,
        json!({"type": "fs.register-node", "payload": {
            "id": "terminal-device", "name": "terminal-device", "platform": "linux",
            "confirmRegistration": true
        }}),
    )
    .await;
    assert_eq!(node_ws_read(&mut node).await["payload"]["ok"], true);
    let web_id = assert_terminal_device_chat(
        &gateway,
        &client,
        owner["access_token"].as_str().unwrap(),
        "terminal-device",
        Some(&mut node),
        |request| request.bearer_auth(chat_token),
    )
    .await;

    // Knowing a valid file connection ID cannot grant another user access.
    let saved = client
        .get(format!("{}/api/sessions/{web_id}/state", gateway.base))
        .header("cookie", &browser_cookie)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let panel = &saved["project.panel"];
    assert_eq!(panel["nodeId"], "terminal-device");
    assert_eq!(panel["open"], false);
    let list = || {
        client.get(format!(
            "{}/api/project/list?surfaceId={}",
            gateway.base,
            panel["surfaceId"].as_str().unwrap()
        ))
    };
    let other = list()
        .bearer_auth(foreign["access_token"].as_str().unwrap())
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::NOT_FOUND);

    client
        .delete(format!(
            "{}/api/nodes/terminal-device/credential",
            gateway.base
        ))
        .header("cookie", &browser_cookie)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let count = db
        .query_row(
            "SELECT COUNT(*) FROM rust_terminal_chat_credentials",
            [],
            |row| row.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(count, 0);
    let revoked = list()
        .header("cookie", &browser_cookie)
        .send()
        .await
        .unwrap();
    assert!(matches!(revoked.status().as_u16(), 403 | 404 | 503));
    assert_web_node_unavailable(
        &gateway,
        &client,
        owner["access_token"].as_str().unwrap(),
        &web_id,
    )
    .await;
    assert_eq!(poll().send().await.unwrap().status(), StatusCode::NOT_FOUND);
    assert_eq!(
        client
            .get(format!("{}/api/terminal-chat/auth/settings", gateway.base))
            .bearer_auth(chat_token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let (denied_request, denied_token) = request_node("denied-device").await;
    client
        .post(&denied_request)
        .header("cookie", &browser_cookie)
        .json(&json!({"approve": false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let denied = client
        .post(format!("{denied_request}/poll"))
        .bearer_auth(denied_token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(denied, json!({"status": "denied"}));
    let (expired_request, expired_token) = request_node("expired-device").await;
    db.execute(
        "UPDATE rust_terminal_node_pairings SET expires_at = 0 WHERE node_id = 'expired-device'",
        [],
    )
    .unwrap();
    assert_eq!(
        client
            .post(format!("{expired_request}/poll"))
            .bearer_auth(expired_token)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
}
