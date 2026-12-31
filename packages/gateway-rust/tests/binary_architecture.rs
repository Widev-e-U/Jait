//! The retired architecture route stays unmounted after the move to floor plans.
#![cfg(unix)]
use serde_json::{Value, json};
#[path = "support/fixture.rs"]
mod gateway_fixture;
use gateway_fixture::Gateway;
use std::time::Duration;

impl Gateway {
    fn start() -> Self {
        Self::launch(
            "architecture",
            "isolated-binary-profile-test-secret",
            |_, _| {},
        )
    }
}

#[tokio::test]
async fn retired_architecture_route_never_reads_or_writes_storage() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap();
    let project = gateway.directory.join("project");
    let outside = gateway.directory.join("outside");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::set_permissions(&project, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let sentinel = outside.join("architecture.mmd");
    std::fs::write(&sentinel, "outside sentinel").unwrap();
    symlink(&outside, project.join(".jait")).unwrap();
    let login: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["access_token"].as_str().unwrap();
    let url = format!("{}/api/architecture", gateway.base);
    let response = client
        .put(&url)
        .bearer_auth(token)
        .json(&json!({"projectRoot":project.to_str().unwrap(), "diagram":"graph TD; A-->B"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 404);
    assert_eq!(
        std::fs::read_to_string(&sentinel).unwrap(),
        "outside sentinel"
    );
    let query = reqwest::Url::parse_with_params(&url, [("projectRoot", project.to_str().unwrap())])
        .unwrap();
    let response = client.get(query).bearer_auth(token).send().await.unwrap();
    let status = response.status();
    let body = response.text().await.unwrap();
    assert_eq!(status, 404, "{body}");
    assert!(
        !body.contains("outside sentinel"),
        "linked file was exposed"
    );
}
