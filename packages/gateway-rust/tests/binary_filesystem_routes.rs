//! Filesystem requests through the real gateway executable and isolated storage.
use serde_json::{Value, json};
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch(
            "filesystem",
            "isolated-binary-filesystem-test-secret",
            |_, _| {},
        )
    }
}

fn browse_url(url: &str, path: &str) -> reqwest::Url {
    reqwest::Url::parse_with_params(url, [("nodeId", "gateway"), ("path", path)]).unwrap()
}

async fn register_owner(client: &reqwest::Client, gateway: &Gateway) -> String {
    let response = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[tokio::test]
async fn remote_filesystem_requests_never_fall_back_to_local_browsing() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let nodes = format!("{}/api/filesystem/nodes", gateway.base);
    assert_eq!(client.get(&nodes).send().await.unwrap().status(), 401);
    for route in ["roots", "browse"] {
        let url = format!(
            "{}/api/filesystem/{route}?nodeId=remote-node&path=.",
            gateway.base
        );
        assert_eq!(client.get(url).send().await.unwrap().status(), 401);
    }
    let token = register_owner(&client, &gateway).await;
    let list: Value = client
        .get(&nodes)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        list["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|node| node["id"] == "gateway")
    );
    for route in ["roots", "browse"] {
        for node_query in [
            "nodeId=remote-node",
            "nodeId=gateway&nodeId=remote-node",
            "nodeId=remote-node&nodeId=gateway",
            "nodeId=&nodeId=remote-node",
            "nodeId=remote%2Dnode",
        ] {
            let response = client
                .get(format!(
                    "{}/api/filesystem/{route}?{node_query}&path=.",
                    gateway.base
                ))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), 502);
            assert_eq!(
                response.json::<Value>().await.unwrap()["error"],
                "NODE_BROWSE_FAILED"
            );
        }
    }
    let response = client
        .get(format!(
            "{}/api/filesystem/roots?nodeId=gateway",
            gateway.base
        ))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert!(response.json::<Value>().await.unwrap()["roots"].is_array());
}

#[tokio::test]
async fn local_filesystem_picker_lists_visible_folders_before_files() {
    let gateway = Gateway::start();
    let folder = gateway.directory.join("Documents & café");
    for name in ["Zulu", "alpha", ".hidden", "$RECYCLE.BIN"] {
        std::fs::create_dir_all(folder.join(name)).unwrap();
    }
    for name in ["agenda.txt", "Briefing.md", "pagefile.sys", ".draft"] {
        std::fs::write(folder.join(name), "picker fixture").unwrap();
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = register_owner(&client, &gateway).await;
    let url = format!("{}/api/filesystem/browse", gateway.base);
    let response = client
        .get(browse_url(&url, folder.to_str().unwrap()))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = response.json::<Value>().await.unwrap();
    assert_eq!(body["path"], json!(folder));
    assert_eq!(body["parent"], json!(gateway.directory));
    assert_eq!(
        body["entries"],
        json!([
            {"name": "alpha", "path": folder.join("alpha"), "type": "dir"},
            {"name": "Zulu", "path": folder.join("Zulu"), "type": "dir"},
            {"name": "agenda.txt", "path": folder.join("agenda.txt"), "type": "file"},
            {"name": "Briefing.md", "path": folder.join("Briefing.md"), "type": "file"}
        ])
    );

    let selected = body["entries"][0]["path"].as_str().unwrap();
    let response = client
        .get(browse_url(&url, selected))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<Value>().await.unwrap(),
        json!({"path": folder.join("alpha"), "parent": folder, "entries": []})
    );
}

#[tokio::test]
async fn local_filesystem_picker_reports_files_and_missing_folders() {
    let gateway = Gateway::start();
    let file = gateway.directory.join("meeting agenda.txt");
    std::fs::write(&file, "Agenda").unwrap();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let token = register_owner(&client, &gateway).await;
    let url = format!("{}/api/filesystem/browse", gateway.base);

    for (path, code) in [
        (file, "NOT_A_DIRECTORY"),
        (gateway.directory.join("absent folder"), "BROWSE_FAILED"),
    ] {
        let response = client
            .get(browse_url(&url, path.to_str().unwrap()))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{}", path.display());
        let error = response.json::<Value>().await.unwrap();
        assert_eq!(error["error"], code, "{}: {error}", path.display());
    }
}
