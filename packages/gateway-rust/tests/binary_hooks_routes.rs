//! Webhook routes (`/hooks/wake`, `/hooks/agent`) through the production binary.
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
    fn start(hook_secret: &str) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-hooks-routes-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-hooks-secret")
            .env("HOOK_SECRET", hook_secret)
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

#[tokio::test]
async fn hook_routes_authenticate_and_dispatch_through_the_binary() {
    let secret = "binary-hook-secret-42";
    let gateway = Gateway::start(secret);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);

    // Reject missing or wrong hook token.
    for path in ["/hooks/wake", "/hooks/agent"] {
        let missing = client
            .post(url(path))
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(missing.status(), 401, "missing token on {path}");
        assert_eq!(
            missing.json::<Value>().await.unwrap()["error"],
            "UNAUTHORIZED"
        );

        let wrong = client
            .post(url(path))
            .header("x-hook-token", "wrong-secret")
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 401, "wrong token on {path}");

        let forbidden_origin = client
            .post(url(path))
            .header(reqwest::header::ORIGIN, "https://untrusted.example")
            .header("x-hook-token", secret)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(forbidden_origin.status(), 403, "untrusted origin on {path}");
    }

    // Wake hook ticks the scheduler and returns { ok: true }.
    let wake = client
        .post(url("/hooks/wake"))
        .header("x-hook-token", secret)
        .send()
        .await
        .unwrap();
    assert_eq!(wake.status(), 200);
    assert_eq!(wake.json::<Value>().await.unwrap(), json!({"ok": true}));

    // Agent hook emits agent.webhook and returns { ok: true, result: { accepted: true } }.
    let agent = client
        .post(url("/hooks/agent"))
        .header("x-hook-token", secret)
        .json(&json!({"source": "ci", "event": "deploy"}))
        .send()
        .await
        .unwrap();
    assert_eq!(agent.status(), 200);
    assert_eq!(
        agent.json::<Value>().await.unwrap(),
        json!({"ok": true, "result": {"accepted": true}})
    );
}
