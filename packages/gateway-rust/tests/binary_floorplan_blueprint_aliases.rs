//! Duplicate planned file identities through an isolated Floorplan gateway.
#![cfg(unix)]
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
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
    fn start_configured(configure: impl FnOnce(&Path, &mut Command)) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-floorplan-blueprint-aliases-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let (child, base) = Self::launch(&directory, configure);
        Self {
            child,
            directory,
            base,
        }
    }

    fn launch(directory: &Path, configure: impl FnOnce(&Path, &mut Command)) -> (Child, String) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        command
            .env_clear()
            .env("HOME", directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env(
                "JWT_SECRET",
                "isolated-floorplan-blueprint-alias-test-secret",
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        configure(directory, &mut command);
        let mut child = command.spawn().unwrap();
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

async fn login(client: &reqwest::Client, gateway: &Gateway) -> String {
    let login: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    login["access_token"].as_str().unwrap().to_string()
}

fn blueprint_fixture_skill() -> PathBuf {
    std::env::var_os("JAIT_TEST_FLOORPLAN_SKILL_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../gateway/skills/floorplan")
        })
        .canonicalize()
        .expect("the offline fixture needs the bundled Floorplan scripts")
}

fn blueprint_fixture_node() -> PathBuf {
    std::env::var_os("JAIT_TEST_NODE_BIN")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::split_paths(&std::env::var_os("PATH")?)
                .map(|dir| dir.join("node"))
                .find(|path| path.is_file())
        })
        .expect("the offline fixture needs Node")
}

fn seed_blueprint(project: &Path) -> PathBuf {
    let map = project.join("floorplan");
    std::fs::create_dir_all(map.join(".cache")).unwrap();
    for (name, contents) in [
        (
            "architecture.json",
            r#"{"project":{"name":"Orders","summary":"An offline orders fixture."},"nodes":[{"id":"orders","label":"Orders","kind":"service","summary":"Orders service.","paths":["src/**","api/**"]}]}"#,
        ),
        (
            "graph.json",
            r#"{"meta":{"blueprint":{"source":"Original plan"}}}"#,
        ),
        (
            ".cache/scan.json",
            r#"{"blueprint":{"source":"Original plan"}}"#,
        ),
        ("index.html", "<html>Original plan</html>"),
    ] {
        std::fs::write(map.join(name), contents).unwrap();
    }
    map
}

#[tokio::test]
async fn floorplan_blueprint_refresh_rejects_duplicate_file_identities() {
    let gateway = Gateway::start_configured(|_, command| {
        command
            .env("JAIT_FLOORPLAN_SKILL_DIR", blueprint_fixture_skill())
            .env("JAIT_NODE_BIN", blueprint_fixture_node());
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let token = login(&client, &gateway).await;
    let project = gateway.directory.join("blueprint");
    let map = seed_blueprint(&project);
    let artifacts = [".cache/scan.json", "graph.json", "index.html"];
    let read_artifacts = || artifacts.map(|path| std::fs::read(map.join(path)).unwrap());
    let original = read_artifacts();
    let refresh = async |files: [&str; 2]| {
        let plan = json!({"files": files.map(|path| json!({"path": path}))});
        std::fs::write(map.join("plan.json"), plan.to_string()).unwrap();
        client
            .post(format!("{}/api/floorplan/refresh", gateway.base))
            .bearer_auth(&token)
            .json(&json!({"projectRoot": project}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };

    for duplicate in [
        "./src/orders.ts",
        "src/./orders.ts",
        "src//orders.ts",
        "././src/orders.ts",
    ] {
        let result = refresh(["src/orders.ts", duplicate]).await;
        assert_eq!(result["ok"], false, "{duplicate}: {result}");
        assert!(
            result["output"]
                .as_str()
                .unwrap()
                .contains("duplicates an earlier file"),
            "{duplicate}: {result}"
        );
        assert_eq!(read_artifacts(), original, "{duplicate}");
    }

    let result = refresh(["src/./orders.ts", "src/invoices.ts"]).await;
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(result["status"]["counts"]["files"], 2, "{result}");
    let scan: Value = serde_json::from_slice(&read_artifacts()[0]).unwrap();
    assert_eq!(scan["files"][0]["path"], "src/./orders.ts");
    assert_eq!(scan["files"][1]["path"], "src/invoices.ts");
}
