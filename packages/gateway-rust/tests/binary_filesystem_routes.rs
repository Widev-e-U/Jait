//! Filesystem requests through the real gateway executable and isolated storage.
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
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("binary-filesystem-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let (child, base) = Self::launch(&directory);
        Self {
            child,
            directory,
            base,
        }
    }

    fn launch(directory: &std::path::Path) -> (Child, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-binary-filesystem-test-secret")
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
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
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
        .get(&url)
        .bearer_auth(&token)
        .query(&[("nodeId", "gateway"), ("path", folder.to_str().unwrap())])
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
        .get(url)
        .bearer_auth(token)
        .query(&[("nodeId", "gateway"), ("path", selected)])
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
            .get(&url)
            .bearer_auth(&token)
            .query(&[("nodeId", "gateway"), ("path", path.to_str().unwrap())])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{}", path.display());
        let error = response.json::<Value>().await.unwrap();
        assert_eq!(error["error"], code, "{}: {error}", path.display());
    }
}
