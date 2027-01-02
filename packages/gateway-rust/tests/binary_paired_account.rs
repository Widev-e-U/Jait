//! Offline provider selection through agent and thread routes. A device can
//! advertise arbitrary provider names, including a different user's account ID.
#[path = "support/fixture.rs"]
mod fixture;

use fixture::Gateway;
use futures_util::{SinkExt, StreamExt};
use reqwest::{Client, RequestBuilder};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::time::Duration;
use tokio_tungstenite::{connect_async, tungstenite::Message};

async fn send(request: RequestBuilder, expected: u16) -> Value {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), expected);
    response.json().await.unwrap()
}

async fn frame(
    socket: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Value {
    let message = tokio::time::timeout(Duration::from_secs(8), socket.next())
        .await
        .expect("missing paired device frame")
        .unwrap()
        .unwrap();
    serde_json::from_str(message.to_text().unwrap()).unwrap()
}

fn profile(provider: &str) -> Value {
    json!({
        "name":"Helper", "persona":"Assist", "avatar":"Nova", "providerId":provider,
        "requiresApproval":false, "paused":false, "repositoryIds":[], "skillIds":[],
        "allowedTools":[], "schedule":{"kind":"adaptive","rules":""},
        "notificationChannels":[], "notificationEvents":[]
    })
}

struct Routes<'a> {
    base: &'a str,
    token: &'a str,
    client: &'a Client,
    agent: &'a str,
}

impl Routes<'_> {
    fn save(&self, provider: &str) -> RequestBuilder {
        self.client
            .put(format!("{}/api/persona-agents/{}", self.base, self.agent))
            .bearer_auth(self.token)
            .json(&profile(provider))
    }

    fn create(&self, provider: &str) -> RequestBuilder {
        self.client
            .post(format!("{}/api/threads", self.base))
            .bearer_auth(self.token)
            .json(&json!({"providerId":provider,"title":"Selection"}))
    }

    fn edit(&self, thread: &str, provider: &str) -> RequestBuilder {
        self.client
            .patch(format!("{}/api/threads/{thread}", self.base))
            .bearer_auth(self.token)
            .json(&json!({"providerId":provider}))
    }

    async fn denied(&self, thread: &str, provider: &str) {
        let save = self.save(provider).send().await.unwrap();
        let create = self.create(provider).send().await.unwrap();
        let edit = self.edit(thread, provider).send().await.unwrap();
        assert_eq!(
            [
                save.status().as_u16(),
                create.status().as_u16(),
                edit.status().as_u16()
            ],
            [400; 3]
        );
        assert_eq!(
            save.json::<Value>().await.unwrap(),
            json!({"error":"Invalid agent profile"})
        );
        for response in [create, edit] {
            assert_eq!(
                response.json::<Value>().await.unwrap(),
                json!({"error":format!("Provider '{provider}' is not available for this user")})
            );
        }
    }
}

#[tokio::test]
async fn paired_provider_selection_preserves_private_accounts() {
    let gateway = Gateway::launch(
        "profile-provider",
        "isolated-profile-provider-secret",
        |_, _| {},
    );
    let base = gateway.base.as_str();
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let register = |body: Value| client.post(format!("{base}/api/auth/register")).json(&body);
    let account = register(json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let owner = account["access_token"].as_str().unwrap();
    let invitation = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other_account = register(json!({"username":"other","password":"other-pass-123","invitation":invitation["invitation"]}))
        .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
    let other = other_account["access_token"].as_str().unwrap();
    let url = format!("{}/ws?token={owner}", base.replacen("http://", "ws://", 1));
    let (mut socket, _) = connect_async(url).await.unwrap();
    assert_eq!(frame(&mut socket).await["payload"]["authenticated"], true);
    let message = |body: Value| Message::Text(body.to_string().into());
    socket.send(message(json!({"type":"node.hello","payload":{
        "id":"profile-node","name":"Profile Node","platform":"linux","role":"remote","pairCredential":true
    }}))).await.unwrap();
    assert_eq!(frame(&mut socket).await["type"], "node.credential");

    let hidden = client
        .post(format!("{base}/api/provider-accounts"))
        .bearer_auth(other)
        .json(&json!({"providerType":"codex","label":"Private account","nodeId":"profile-node"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let private = hidden["account"]["id"].as_str().unwrap();
    assert_ne!(private, "codex");
    socket
        .send(message(json!({"type":"fs.register-node","payload":{
            "id":"profile-node","name":"Profile Node","platform":"linux",
            "providers":["node-tool", private],"confirmRegistration":true
        }})))
        .await
        .unwrap();
    let registration = frame(&mut socket).await;
    assert_eq!(registration["type"], "node.registration");
    assert_eq!(registration["payload"]["ok"], true);

    let local = Routes {
        base,
        token: owner,
        client: &client,
        agent: "worker",
    };
    let foreign = Routes {
        base,
        token: other,
        client: &client,
        agent: "other-worker",
    };
    assert_eq!(
        send(local.save("node-tool"), 200).await["providerId"],
        "node-tool"
    );
    let thread = send(local.create("node-tool"), 201).await;
    assert_eq!(thread["providerId"], "node-tool");
    let thread_id = thread["id"].as_str().unwrap();
    assert_eq!(
        send(local.edit(thread_id, "jait"), 200).await["providerId"],
        "jait"
    );
    assert_eq!(
        send(local.edit(thread_id, "node-tool"), 200).await["providerId"],
        "node-tool"
    );
    let other_thread = send(foreign.create("jait"), 201).await;
    foreign
        .denied(other_thread["id"].as_str().unwrap(), "node-tool")
        .await;
    local.denied(thread_id, "codex").await;
    local.denied(thread_id, private).await;

    let response = client
        .delete(format!("{base}/api/nodes/profile-node/credential"))
        .bearer_auth(owner)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    local.denied(thread_id, "node-tool").await;
    let db = Connection::open_with_flags(
        gateway.directory.join("gateway.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let saved: (i64, String) = db
        .query_row(
            "SELECT count(*), json_extract(data, '$.providerId') FROM persona_agents",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(saved, (1, "node-tool".to_owned()));
    let threads: (i64,i64,i64) = db.query_row("SELECT count(*), sum(id = ?1 AND provider_id = 'node-tool'), sum(id = ?2 AND provider_id = 'jait') FROM agent_threads",
        [thread_id,other_thread["id"].as_str().unwrap()], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
    assert_eq!(threads, (2, 1, 1));
}
