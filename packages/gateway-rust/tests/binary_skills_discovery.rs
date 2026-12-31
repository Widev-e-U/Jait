//! Startup skill discovery through the composed gateway executable.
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
    root: PathBuf,
    base: String,
}
impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn discovers_sibling_openclaw_skills_after_project_skills() {
    check_discovery("directory").await;
}

#[cfg(unix)]
#[tokio::test]
async fn ignores_symlinked_sibling_components() {
    check_discovery("openclaw-symlink").await;
    check_discovery("skills-symlink").await;
}

fn start_gateway(layout: &str) -> Gateway {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-skills-tests")
        .join(uuid::Uuid::new_v4().to_string());
    let project = root.join("project");
    let project_skill = project.join(".jait/skills/example");
    let bundled_skill = project.join("packages/gateway/skills/dependency-review");
    let target = root.join("target");
    let sibling_skill = if layout == "directory" {
        root.join("openclaw/skills/example")
    } else {
        target.join("skills/example")
    };
    std::fs::create_dir_all(&project_skill).unwrap();
    std::fs::create_dir_all(&sibling_skill).unwrap();
    std::fs::create_dir_all(&bundled_skill).unwrap();
    std::fs::write(
        bundled_skill.join("SKILL.md"),
        include_str!("../../gateway/skills/dependency-review/SKILL.md"),
    )
    .unwrap();
    #[cfg(unix)]
    match layout {
        "openclaw-symlink" => std::os::unix::fs::symlink(&target, root.join("openclaw")).unwrap(),
        "skills-symlink" => {
            std::fs::create_dir(root.join("openclaw")).unwrap();
            std::os::unix::fs::symlink(target.join("skills"), root.join("openclaw/skills"))
                .unwrap();
        }
        _ => {}
    }
    std::fs::write(
        project_skill.join("SKILL.md"),
        "---\nname: Project skill\ndescription: Project description\n---\n",
    )
    .unwrap();
    std::fs::write(
        sibling_skill.join("SKILL.md"),
        "---\nname: OpenClaw skill\ndescription: Sibling description\n---\n",
    )
    .unwrap();
    let root = root.canonicalize().unwrap();
    let project = project.canonicalize().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
        .env_clear()
        .env("HOME", &root)
        .env("JAIT_RUST_APPLICATION", "1")
        .env("JAIT_RUST_PORT", "0")
        .env("JAIT_RUST_PROJECT_ROOT", &project)
        .env("JAIT_RUST_DB", root.join("gateway.sqlite"))
        .env("JWT_SECRET", "isolated-binary-skills-test-secret")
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
    Gateway {
        child,
        root,
        base: format!("http://{address}"),
    }
}

async fn authenticated_client(gateway: &Gateway) -> (reqwest::Client, String) {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let register = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner","password":"owner-pass-123"}))
        .send()
        .await
        .unwrap();
    assert_eq!(register.status(), 200);
    let token = register.json::<Value>().await.unwrap()["access_token"]
        .as_str()
        .unwrap()
        .to_owned();
    (client, token)
}

async fn check_discovery(layout: &str) {
    let gateway = start_gateway(layout);
    let (client, token) = authenticated_client(&gateway).await;
    let response = client
        .get(format!("{}/api/skills", gateway.base))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let skills = response.json::<Vec<Value>>().await.unwrap();
    let dependency_review = skills
        .iter()
        .find(|skill| skill["id"] == "dependency-review")
        .unwrap();
    assert_eq!(dependency_review["source"], "bundled");
    assert_eq!(dependency_review["enabled"], true);

    let skill = skills
        .iter()
        .find(|skill| skill["id"] == "example")
        .unwrap();
    if layout == "directory" {
        assert_eq!(skill["name"], "OpenClaw skill");
        assert_eq!(skill["source"], "bundled");
    } else {
        assert_eq!(skill["name"], "Project skill");
        assert_eq!(skill["source"], "project");
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn managed_skill_sources_recheck_owner_policy_in_authenticated_routes() {
    use std::os::unix::fs::MetadataExt;

    let gateway = start_gateway("skills-symlink");
    let (client, token) = authenticated_client(&gateway).await;
    let base = format!("{}/api/skills", gateway.base);
    let list_skills = || async {
        let response = client.get(&base).bearer_auth(&token).send().await.unwrap();
        assert_eq!(response.status(), 200);
        response.json::<Vec<Value>>().await.unwrap()
    };
    assert!(
        list_skills()
            .await
            .iter()
            .any(|skill| skill["id"] == "example")
    );

    let source = gateway.root.join("project/.jait/skills/example/SKILL.md");
    let metadata = std::fs::metadata(&source).unwrap();
    let renamed = source.parent().unwrap().with_file_name("renamed-example");
    std::fs::rename(source.parent().unwrap(), &renamed).unwrap();
    let db = rusqlite::Connection::open(gateway.root.join("gateway.sqlite")).unwrap();
    assert_eq!(
        db.execute(
            "INSERT INTO project_source_restrictions
             (user_id,project_id,source_path,is_directory,device,inode)
             SELECT id,'project',?1,0,?2,?3 FROM users WHERE username='owner'",
            rusqlite::params![
                source.to_str().unwrap(),
                metadata.dev() as i64,
                metadata.ino() as i64
            ],
        )
        .unwrap(),
        1,
    );
    let visible = list_skills().await;
    assert!(
        !visible
            .iter()
            .any(|skill| skill["id"] == "example" || skill["id"] == "renamed-example")
    );
    assert!(
        visible
            .iter()
            .any(|skill| skill["id"] == "dependency-review")
    );
    for id in ["example", "renamed-example"] {
        let update = client
            .patch(format!("{base}/{id}"))
            .bearer_auth(&token)
            .json(&json!({"enabled":false}))
            .send()
            .await
            .unwrap();
        assert_eq!(update.status(), 404);
        let install = client
            .post(format!("{base}/{id}/install-tool"))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(install.status(), 404);
    }
    let allowed = client
        .patch(format!("{base}/dependency-review"))
        .bearer_auth(&token)
        .json(&json!({"enabled":false}))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), 200);
    assert_eq!(allowed.json::<Value>().await.unwrap()["enabled"], false);
}

#[tokio::test]
async fn skill_toggle_updates_the_discovered_registry_through_the_binary() {
    let gateway = start_gateway("directory");
    let (client, token) = authenticated_client(&gateway).await;
    let skill_url = format!("{}/api/skills/example", gateway.base);
    let unauthorized = client
        .patch(&skill_url)
        .json(&json!({"enabled": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthorized.status(), 401);

    let read_skill = || async {
        let response = client
            .get(format!("{}/api/skills", gateway.base))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        response
            .json::<Vec<Value>>()
            .await
            .unwrap()
            .into_iter()
            .find(|skill| skill["id"] == "example")
            .unwrap()
    };
    let initial = read_skill().await;
    assert_eq!(initial["enabled"], true);

    for raw in [
        r#"{"enabled":true,"enabled":false}"#,
        r#"{"enabled":null,"enabl\u0065d":false}"#,
    ] {
        let rejected = client
            .patch(&skill_url)
            .bearer_auth(&token)
            .header("content-type", "application/json")
            .body(raw)
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 400);
        assert_eq!(read_skill().await, initial);
    }

    for (body, enabled) in [
        (json!({"enabled":false,"metadata":{"enabled":true}}), false),
        (json!({"enabled":true}), true),
        (json!({"enabled": false}), false),
        (json!({"enabled": "true"}), false),
        (json!({"enabled": true}), true),
    ] {
        let response = client
            .patch(&skill_url)
            .bearer_auth(&token)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let updated = response.json::<Value>().await.unwrap();
        let mut expected = initial.clone();
        expected["enabled"] = json!(enabled);
        assert_eq!(updated, expected);
        assert_eq!(read_skill().await, expected);
    }

    let missing = client
        .patch(format!("{}/api/skills/unknown", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"enabled": false}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);
    assert_eq!(
        missing.json::<Value>().await.unwrap(),
        json!({"error": "Skill not found"})
    );
}

#[cfg(unix)]
#[tokio::test]
async fn skill_tool_install_executes_npm_and_refreshes_bin_cache_through_the_binary() {
    use std::os::unix::fs::PermissionsExt;

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/binary-skills-tests")
        .join(uuid::Uuid::new_v4().to_string());
    let project = root.join("project");
    let bin_dir = root.join("bin");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&bin_dir).unwrap();

    let write_skill = |id: &str, content: &str| {
        let dir = project.join(".jait/skills").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SKILL.md"), content).unwrap();
    };
    write_skill(
        "no-install",
        "---\nname: No install\ndescription: Skill without install metadata\n---\n",
    );
    write_skill(
        "brew-only",
        "---\nname: Brew only\ndescription: Uses brew\ninstall:\n  - id: brew-opt\n    kind: brew\n    bins:\n      - jq\n---\n",
    );
    write_skill(
        "bad-pkg",
        "---\nname: Bad package\ndescription: Malicious npm arg\ninstall:\n  - id: bad\n    kind: node\n    package: \"--prefix=/tmp\"\n---\n",
    );
    write_skill(
        "demo",
        "---\nname: Demo tool\ndescription: Needs demo-tool binary\nrequires:\n  bins:\n    - demo-tool\ninstall:\n  - id: npm-demo\n    kind: node\n    package: \"@scope/demo-tool\"\n    bins:\n      - demo-tool\n---\n",
    );
    write_skill(
        "failing",
        "---\nname: Failing install\ndescription: Fails npm install\ninstall:\n  - id: npm-fail\n    kind: node\n    package: fail-pkg\n---\n",
    );

    let root = root.canonicalize().unwrap();
    let project = project.canonicalize().unwrap();
    let bin_dir = bin_dir.canonicalize().unwrap();

    let script = include_str!("fixtures/offline-commands/skills/npm");
    let npm_dir = if let Some(path) = std::env::var_os("JAIT_TEST_SKILL_NPM") {
        let path = PathBuf::from(path);
        assert_eq!(
            path,
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/offline-commands/skills/npm")
        );
        assert_eq!(std::fs::read(&path).unwrap(), script.as_bytes());
        path.parent().unwrap().to_path_buf()
    } else {
        let path = root.join("npm");
        std::fs::create_dir(&path).unwrap();
        let npm = path.join("npm");
        std::fs::write(&npm, script).unwrap();
        std::fs::set_permissions(&npm, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    };
    let search = std::env::join_paths([&npm_dir, &bin_dir]).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
        .env_clear()
        .env("HOME", &root)
        .env("PATH", search)
        .env("JAIT_RUST_APPLICATION", "1")
        .env("JAIT_RUST_PORT", "0")
        .env("JAIT_RUST_PROJECT_ROOT", &project)
        .env("JAIT_RUST_DB", root.join("gateway.sqlite"))
        .env("JWT_SECRET", "isolated-binary-skills-test-secret")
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
    let address = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    let gateway = Gateway {
        child,
        root: root.clone(),
        base: format!("http://{address}"),
    };
    let (client, token) = authenticated_client(&gateway).await;

    // Unauthenticated call is rejected.
    assert_eq!(
        client
            .post(format!("{}/api/skills/demo/install-tool", gateway.base))
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    // Unknown skill returns 404.
    assert_eq!(
        client
            .post(format!("{}/api/skills/missing/install-tool", gateway.base))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // Missing install option, unsupported kind, and invalid npm specifier all return 400.
    for (skill_id, expected_substring) in [
        ("no-install", "No matching install option"),
        ("brew-only", "Unsupported install kind \"brew\""),
        ("bad-pkg", "Invalid or unsupported npm package specifier"),
    ] {
        let response = client
            .post(format!(
                "{}/api/skills/{skill_id}/install-tool",
                gateway.base
            ))
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{skill_id}");
        let body: Value = response.json().await.unwrap();
        assert!(
            body["error"]
                .as_str()
                .unwrap_or("")
                .contains(expected_substring),
            "{skill_id}: {body}"
        );
    }
    assert!(!root.join("installed-pkg").exists());

    let install_url = format!("{}/api/skills/demo/install-tool", gateway.base);
    let post = |raw: &'static str| {
        client
            .post(&install_url)
            .header("content-type", "application/json")
            .body(raw)
    };
    let repeated = r#"{"installId":"missing","installId":"npm-demo"}"#;
    assert_eq!(post(repeated).send().await.unwrap().status(), 401);
    for raw in [
        repeated,
        r#"{"installId":null,"install\u0049d":"npm-demo"}"#,
    ] {
        let result = post(raw).bearer_auth(&token).send().await.unwrap();
        assert_eq!(result.status(), 400);
        assert!(!root.join("installer-started").try_exists().unwrap());
        assert!(!bin_dir.join("demo-tool").try_exists().unwrap());
    }

    // Confirm demo-tool is initially reported missing.
    let skills: Vec<Value> = client
        .get(format!("{}/api/skills", gateway.base))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let demo_before = skills.iter().find(|s| s["id"] == "demo").unwrap();
    assert_eq!(demo_before["toolsSatisfied"], false);
    assert_eq!(demo_before["missingTools"], json!(["demo-tool"]));

    // Install demo-tool via npm and verify BinCache invalidation updates skill status.
    let installed = client
        .post(format!("{}/api/skills/demo/install-tool", gateway.base))
        .bearer_auth(&token)
        .json(&json!({"installId":"npm-demo","metadata":{"installId":"missing"}}))
        .send()
        .await
        .unwrap();
    let status = installed.status();
    let body: Value = installed.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true, "{body}");
    assert_eq!(body["package"], "@scope/demo-tool");
    assert!(
        body["output"]
            .as_str()
            .unwrap_or("")
            .contains("installed @scope/demo-tool"),
        "{body}"
    );
    assert_eq!(body["skill"]["toolsSatisfied"], true, "{body}");
    assert_eq!(body["skill"]["missingTools"], json!([]), "{body}");
    assert_eq!(
        std::fs::read_to_string(root.join("installed-pkg")).unwrap(),
        "@scope/demo-tool"
    );

    assert!(root.join("installer-started").is_file());
    assert_eq!(
        bin_dir.join("demo-tool").canonicalize().unwrap(),
        npm_dir.join("npm")
    );

    // Non-zero npm exit code returns 500 with exit code and stderr.
    let failed = client
        .post(format!("{}/api/skills/failing/install-tool", gateway.base))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(failed.status(), 500);
    let err_body: Value = failed.json().await.unwrap();
    let err_msg = err_body["error"].as_str().unwrap_or("");
    assert!(
        err_msg.contains("npm install exited with code 7"),
        "{err_body}"
    );
    assert!(err_msg.contains("simulated npm failure"), "{err_body}");
}

#[tokio::test]
async fn skill_rescan_picks_up_install_edit_and_removal_without_losing_disable_override() {
    let gateway = start_gateway("directory");
    let (client, token) = authenticated_client(&gateway).await;
    let base = format!("{}/api/skills", gateway.base);
    let id = "rescan-fixture";
    let read_skill = || async {
        client
            .get(&base)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Vec<Value>>()
            .await
            .unwrap()
            .into_iter()
            .find(|skill| skill["id"] == id)
    };
    assert!(read_skill().await.is_none());

    let skill_dir = gateway.root.join("project/.jait/skills").join(id);
    std::fs::create_dir(&skill_dir).unwrap();
    let skill_path = skill_dir.join("SKILL.md");
    let write = |name| {
        std::fs::write(
            &skill_path,
            format!("---\nname: {name}\ndescription: Skill rescan fixture\n---\n"),
        )
        .unwrap();
    };
    write("New skill");
    let wait_for_name = |name| async move {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(skill) = read_skill().await
                    && skill["name"] == name
                {
                    return skill;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap()
    };
    assert_eq!(wait_for_name("New skill").await["enabled"], true);

    client
        .patch(format!("{base}/{id}"))
        .bearer_auth(&token)
        .json(&json!({"enabled": false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    write("Edited skill");
    assert_eq!(wait_for_name("Edited skill").await["enabled"], false);

    std::fs::remove_file(skill_path).unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        while read_skill().await.is_some() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .unwrap();
}
