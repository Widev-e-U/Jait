//! Skill store routes through the production binary against a loopback mock ClawHub registry.
use axum::{
    Router,
    extract::Path,
    http::{StatusCode, Uri, header},
    response::IntoResponse,
    routing::get,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Cursor, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};
use tokio::net::TcpListener;

struct Gateway {
    child: Child,
    directory: PathBuf,
    base: String,
}

impl Gateway {
    fn start(registry_url: &str) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable/binary-store-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-store-secret")
            .env("CLAWHUB_REGISTRY", registry_url)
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

fn demo_skill_zip() -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o644);
        writer.start_file("SKILL.md", options).unwrap();
        writer
            .write_all(
                b"---\nname: \"Demo Skill\"\ndescription: \"A mock ClawHub skill\"\n---\n\nUse this skill for testing.\n",
            )
            .unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

async fn start_mock_clawhub() -> String {
    let zip_bytes = std::sync::Arc::new(demo_skill_zip());
    let app = Router::new()
        .route(
            "/api/v1/search",
            get(|uri: Uri| async move {
                let q = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
                    .find(|(k, _)| k == "q")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_default();
                axum::Json(json!({
                    "results": [
                        {
                            "slug": "demo-skill",
                            "displayName": "Demo Skill",
                            "summary": format!("Matched {q}"),
                            "version": "1.2.3",
                            "score": 0.95
                        }
                    ]
                }))
            }),
        )
        .route(
            "/api/v1/skills/{slug}",
            get(|Path(slug): Path<String>| async move {
                if slug == "demo-skill" {
                    (
                        StatusCode::OK,
                        axum::Json(json!({
                            "skill": {
                                "slug": "demo-skill",
                                "displayName": "Demo Skill",
                                "summary": "A mock ClawHub skill",
                                "stats": {"downloads": 42, "stars": 7}
                            },
                            "latestVersion": {
                                "version": "1.2.3",
                                "createdAt": 1700000000,
                                "changelog": "Initial release"
                            },
                            "owner": {"handle": "jait"}
                        })),
                    )
                } else {
                    (
                        StatusCode::NOT_FOUND,
                        axum::Json(json!({"error": "Not found"})),
                    )
                }
            }),
        )
        .route(
            "/api/v1/download",
            get({
                let zip_bytes = zip_bytes.clone();
                move |uri: Uri| {
                    let zip_bytes = zip_bytes.clone();
                    async move {
                        let slug =
                            url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes())
                                .find(|(k, _)| k == "slug")
                                .map(|(_, v)| v.into_owned());
                        if slug.as_deref() == Some("demo-skill") {
                            (
                                StatusCode::OK,
                                [(header::CONTENT_TYPE, "application/zip")],
                                (*zip_bytes).clone(),
                            )
                                .into_response()
                        } else {
                            StatusCode::NOT_FOUND.into_response()
                        }
                    }
                }
            }),
        )
        .route(
            "/api/v1/plugins",
            get(|| async {
                axum::Json(json!({
                    "items": [
                        {
                            "name": "demo-pkg",
                            "displayName": "Demo Package",
                            "version": "0.1.0",
                            "downloads": 12
                        }
                    ]
                }))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://{addr}")
}

#[tokio::test]
async fn store_routes_work_natively_through_the_binary() {
    let registry_url = start_mock_clawhub().await;
    let gateway = Gateway::start(&registry_url);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let response = client
        .post(url("/api/auth/register"))
        .json(&json!({"username": "owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let token = response.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();

    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let mut request = client.request(method, target);
            if !token.is_empty() {
                request = request.bearer_auth(token);
            }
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

    // All 5 store routes require authentication.
    for (m, p) in [
        (M::GET, "/api/store/skills"),
        (M::GET, "/api/store/packages"),
        (M::GET, "/api/store/skills/demo-skill"),
        (M::DELETE, "/api/store/skills/demo-skill"),
        (M::POST, "/api/store/skills/demo-skill/install"),
    ] {
        let (st, b) = call(m.clone(), p.into(), String::new(), None).await;
        assert_eq!(st, 401, "{m} {p} {b}");
    }

    // 1. Search skills (enriched with stats + installed=false).
    let (st, body) = call(
        M::GET,
        "/api/store/skills?q=demo".into(),
        token.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["results"][0]["slug"], "demo-skill");
    assert_eq!(body["results"][0]["installed"], false);
    assert_eq!(body["results"][0]["stats"]["downloads"], 42);
    assert_eq!(body["results"][0]["latestVersion"]["version"], "1.2.3");

    // 2. Browse packages.
    let (st, body) = call(M::GET, "/api/store/packages".into(), token.clone(), None).await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["items"][0]["name"], "demo-pkg");

    // 3. Skill detail before install.
    let (st, body) = call(
        M::GET,
        "/api/store/skills/demo-skill".into(),
        token.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["installed"], false);
    assert_eq!(body["skill"]["displayName"], "Demo Skill");

    // 4. Install skill from mock ClawHub.
    let (st, body) = call(
        M::POST,
        "/api/store/skills/demo-skill/install".into(),
        token.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["skill"]["id"], "demo-skill");

    // 5. Skill detail after install reports installed=true and origin.json exists on disk.
    let (st, body) = call(
        M::GET,
        "/api/store/skills/demo-skill".into(),
        token.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["installed"], true);
    assert!(
        gateway
            .directory
            .join(".jait/skills/demo-skill/.clawhub/origin.json")
            .is_file()
    );

    // 6. Uninstall skill removes it and reports installed=false.
    let (st, body) = call(
        M::DELETE,
        "/api/store/skills/demo-skill".into(),
        token.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["ok"], true);
    assert!(!gateway.directory.join(".jait/skills/demo-skill").exists());

    let (st, body) = call(
        M::GET,
        "/api/store/skills/demo-skill".into(),
        token.clone(),
        None,
    )
    .await;
    assert_eq!(st, 200, "{body}");
    assert_eq!(body["installed"], false);

    // 7. Uninstalling a non-ClawHub skill (directory exists without .clawhub/origin.json) fails with 400.
    let local_dir = gateway.directory.join(".jait/skills/local-only");
    std::fs::create_dir_all(&local_dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&local_dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let (st, body) = call(
        M::DELETE,
        "/api/store/skills/local-only".into(),
        token.clone(),
        None,
    )
    .await;
    assert_eq!(st, 400, "{body}");
}
