//! Composed gateway black-box coverage for Batch 1B routes:
//! - `POST /api/plugins/scan`
//! - `POST /api/plugins/:id/enable`
//! - `POST /api/git/run-stacked-action` (including `commit_push_pr`)
//! - `POST /api/git/run-commit-flow`
//! - `POST /api/threads/:id/create-pr`

use serde_json::{Value, json};
use std::{
    net::TcpListener,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn reserve_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn scratch_dir(prefix: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.jait/artifacts/disposable")
        .join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

struct Gateway {
    child: Child,
    base: String,
    directory: PathBuf,
    state_dir: PathBuf,
}

impl Gateway {
    async fn spawn(prefix: &str, path_prefix: Option<&Path>) -> Self {
        let directory = scratch_dir(prefix);
        let state_dir = directory.join(".jait");
        std::fs::create_dir_all(&state_dir).unwrap();
        let db_path = state_dir.join("gateway.sqlite");
        let port = reserve_port();
        let base = format!("http://127.0.0.1:{port}");

        let base_path = std::env::var_os("PATH").unwrap_or_default();
        let search_path = match path_prefix {
            Some(prefix_dir) => std::env::join_paths(
                std::iter::once(prefix_dir.to_path_buf()).chain(std::env::split_paths(&base_path)),
            )
            .unwrap(),
            None => base_path,
        };

        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("PATH", search_path)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "coverage-100-batch1b-secret-012345678")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn jait-gateway");

        let client = reqwest::Client::builder()
            .timeout(Duration::from_millis(500))
            .build()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if let Some(status) = child.try_wait().unwrap() {
                panic!("jait-gateway exited early with {status}");
            }
            if client
                .get(format!("{base}/health"))
                .send()
                .await
                .is_ok_and(|res| res.status().is_success())
            {
                return Self {
                    child,
                    base,
                    directory,
                    state_dir,
                };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("jait-gateway failed to become healthy within 15s");
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

async fn register_user(
    client: &reqwest::Client,
    base: &str,
    username: &str,
    invitation: Option<&str>,
) -> String {
    let mut body = json!({ "username": username, "password": "strong-password-123" });
    if let Some(code) = invitation {
        body["invitation"] = json!(code);
    }
    let res = client
        .post(format!("{base}/api/auth/register"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let data: Value = res.json().await.unwrap();
    data["access_token"].as_str().unwrap().to_owned()
}

async fn create_invitation(client: &reqwest::Client, base: &str, owner_token: &str) -> String {
    let res = client
        .post(format!("{base}/api/auth/invitations"))
        .bearer_auth(owner_token)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let data: Value = res.json().await.unwrap();
    data["invitation"].as_str().unwrap().to_owned()
}

async fn approve_consents_for(client: &reqwest::Client, base: &str, token: &str, count: usize) {
    for _ in 0..count {
        let mut approved = false;
        for _ in 0..200 {
            let listed: Value = client
                .get(format!("{base}/api/consent/pending"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(first) = listed["requests"].as_array().and_then(|arr| arr.first()) {
                let id = first["id"].as_str().unwrap();
                let decided = client
                    .post(format!("{base}/api/consent/{id}/approve"))
                    .bearer_auth(token)
                    .json(&json!({}))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(decided.status(), 200);
                approved = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(approved, "timed out waiting for pending consent request");
    }
}

fn write_plugin(ext_dir: &Path, id: &str, entry_js: &str) {
    let dir = ext_dir.join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("jait.plugin.json"),
        serde_json::to_string_pretty(&json!({
            "id": id,
            "displayName": format!("Plugin {id}"),
            "version": "1.0.0",
            "main": "index.mjs",
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(dir.join("index.mjs"), entry_js).unwrap();
}

#[tokio::test]
async fn plugins_scan_and_enable_execute_pinned_plugin_code_and_enforce_collisions_through_the_binary()
 {
    let gateway = Gateway::spawn("batch1b-plugins", None).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let owner = register_user(&client, &gateway.base, "owner", None).await;

    let ext_dir = gateway.state_dir.join("extensions");
    write_plugin(
        &ext_dir,
        "alpha-plugin",
        r#"export default { async setup() { return { tools: [{ name: "shared.tool" }] }; } };"#,
    );
    write_plugin(
        &ext_dir,
        "beta-collider",
        r#"export default { async setup() { return { tools: [{ name: "shared.tool" }] }; } };"#,
    );
    write_plugin(
        &ext_dir,
        "broken-plugin",
        r#"export default { async setup() { throw new Error("plugin-boom"); } };"#,
    );

    let scan = client
        .post(format!("{}/api/plugins/scan", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(scan.status(), 200);
    let list: Value = scan.json().await.unwrap();
    let ids: Vec<&str> = list
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    assert!(ids.contains(&"alpha-plugin"), "{list}");
    assert!(ids.contains(&"beta-collider"), "{list}");
    assert!(ids.contains(&"broken-plugin"), "{list}");

    // Enable alpha-plugin -> runs pinned ESM entry and registers shared.tool
    let enabled = client
        .post(format!("{}/api/plugins/alpha-plugin/enable", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let enabled_status = enabled.status();
    let enabled_body: Value = enabled.json().await.unwrap();
    assert_eq!(enabled_status, 200, "{enabled_body}");
    assert_eq!(enabled_body["status"], "enabled", "{enabled_body}");

    // Enable beta-collider -> fails atomically because shared.tool collides with alpha-plugin
    let collided = client
        .post(format!("{}/api/plugins/beta-collider/enable", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let collided_status = collided.status();
    let collided_body: Value = collided.json().await.unwrap();
    assert_eq!(collided_status, 400, "{collided_body}");
    assert!(
        collided_body["error"]
            .as_str()
            .unwrap()
            .contains("collides"),
        "{collided_body}"
    );

    // Enable broken-plugin -> executes JS and surfaces setup error
    let broken = client
        .post(format!("{}/api/plugins/broken-plugin/enable", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(broken.status(), 400);
    let broken_body: Value = broken.json().await.unwrap();
    assert!(
        broken_body["error"]
            .as_str()
            .unwrap()
            .contains("plugin-boom"),
        "{broken_body}"
    );

    // Disable alpha-plugin releases shared.tool so beta-collider can now enable cleanly
    let disabled = client
        .post(format!("{}/api/plugins/alpha-plugin/disable", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(disabled.status(), 200);

    let beta_ok = client
        .post(format!("{}/api/plugins/beta-collider/enable", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(beta_ok.status(), 200);
    assert_eq!(beta_ok.json::<Value>().await.unwrap()["status"], "enabled");
}

fn run_git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

#[tokio::test]
async fn git_stacked_action_commit_push_pr_commit_flow_and_thread_create_pr_through_the_binary() {
    let offline = std::env::var_os("JAIT_TEST_PR_COMMANDS");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let commands = manifest.join("tests/fixtures/offline-commands/pr-stacked");
    let fixture = if let Some(selected) = &offline {
        assert_eq!(Path::new(selected), commands);
        assert_eq!(commands.canonicalize().unwrap(), commands);
        for program in ["git", "gh"] {
            let path = commands.join(program);
            assert_eq!(path.canonicalize().unwrap(), path);
            assert_eq!(
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o500
            );
        }
        let root = manifest
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(".jait/artifacts/disposable/pr-stacked");
        std::fs::create_dir(&root).unwrap();
        assert_eq!(root.canonicalize().unwrap(), root);
        root
    } else {
        scratch_dir("batch1b-git-fixture")
    };
    let bare = fixture.join("origin.git");
    let fake_bin = fixture.join("bin");
    let pr_state_file = fixture.join("pr-created.flag");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::create_dir_all(&fake_bin).unwrap();
    run_git(&bare, &["init", "--bare", "-q"]);

    let fake_bin = if offline.is_some() {
        commands
    } else {
        let real_git = Command::new("which")
            .arg("git")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap();

        let gh_script = format!(
            r#"#!/bin/sh
set -eu
case "$*" in
  *"--version"*) echo "gh version 2.70.0"; exit 0 ;;
  *"api --hostname github.com user"*) printf '{{"login":"octocat"}}\n'; exit 0 ;;
  *"pr list --repo github.com/octo/widget"*)
    if [ -f "{flag}" ]; then
      printf '[{{"number":77,"url":"https://github.com/octo/widget/pull/77","title":"feat: stacked pr","state":"OPEN","baseRefName":"main","headRefName":"feature/stacked"}}]\n'
    else
      printf '[]\n'
    fi
    exit 0
    ;;
  *"pr create --repo github.com/octo/widget"*)
    cat > /dev/null
    touch "{flag}"
    printf 'https://github.com/octo/widget/pull/77\n'
    exit 0
    ;;
esac
echo "unexpected gh args: $*" >&2
exit 2
"#,
            flag = pr_state_file.display()
        );
        write_executable(&fake_bin.join("gh"), &gh_script);

        // Thin git shim rewriting origin fetches/pushes to our offline local bare repo while keeping
        // github.com/octo/widget.git as the configured remote URL for consent/forge verification.
        let git_script = format!(
            r#"#!/bin/sh
set -eu
case "${{1:-}}" in
  fetch|pull|push)
    exec env GIT_ALLOW_PROTOCOL=file "{real_git}" -c "url.{bare}.insteadOf=https://github.com/octo/widget.git" "$@"
    ;;
  *)
    exec "{real_git}" "$@"
    ;;
esac
"#,
            real_git = real_git,
            bare = bare.display()
        );
        write_executable(&fake_bin.join("git"), &git_script);

        fake_bin
    };

    let gateway = Gateway::spawn("batch1b-git", Some(&fake_bin)).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let owner = register_user(&client, &gateway.base, "owner", None).await;
    let invite = create_invitation(&client, &gateway.base, &owner).await;
    let other = register_user(&client, &gateway.base, "other", Some(&invite)).await;

    let project_dir = gateway.directory.join("widget");
    std::fs::create_dir(&project_dir).unwrap();
    run_git(&project_dir, &["init", "-q", "-b", "main"]);
    run_git(&project_dir, &["config", "user.name", "Test"]);
    run_git(&project_dir, &["config", "user.email", "test@example.com"]);
    run_git(
        &project_dir,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/octo/widget.git",
        ],
    );
    std::fs::write(
        project_dir.join("package.json"),
        "{\n  \"name\": \"widget\",\n  \"version\": \"1.2.3\"\n}\n",
    )
    .unwrap();
    run_git(&project_dir, &["add", "package.json"]);
    run_git(&project_dir, &["commit", "-q", "-m", "initial"]);
    run_git(
        &project_dir,
        &["push", "-q", bare.to_str().unwrap(), "main:refs/heads/main"],
    );

    let proj = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "name": "widget", "rootPath": project_dir }))
        .send()
        .await
        .unwrap();
    assert_eq!(proj.status(), 201);

    // 1. Store GitHub token (1 consent prompt for forge)
    let c1 = client.clone();
    let b1 = gateway.base.clone();
    let t1 = owner.clone();
    let approve_auth = tokio::spawn(async move { approve_consents_for(&c1, &b1, &t1, 1).await });
    let gh_auth = client
        .post(format!("{}/api/git/gh-auth", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "cwd": project_dir, "token": "ghp_batch1b_token" }))
        .send()
        .await
        .unwrap();
    assert_eq!(gh_auth.status(), 200);
    approve_auth.await.unwrap();

    // 2. POST /api/git/run-commit-flow -> bumps 1.2.3 -> 1.2.4, commits, pushes (2 consents: fetch + push)
    let c2 = client.clone();
    let b2 = gateway.base.clone();
    let t2 = owner.clone();
    let approve_flow = tokio::spawn(async move { approve_consents_for(&c2, &b2, &t2, 2).await });
    let flow = client
        .post(format!("{}/api/git/run-commit-flow", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "cwd": project_dir }))
        .send()
        .await
        .unwrap();
    let flow_status = flow.status();
    let flow_body: Value = flow.json().await.unwrap();
    approve_flow.await.unwrap();
    assert_eq!(flow_status, 200, "{flow_body}");
    assert_eq!(flow_body["version"]["previousVersion"], "1.2.3");
    assert_eq!(flow_body["version"]["nextVersion"], "1.2.4");
    assert_eq!(flow_body["git"]["commit"]["status"], "created");
    assert_eq!(flow_body["git"]["push"]["status"], "pushed");
    let remote_pkg = run_git(&bare, &["show", "refs/heads/main:package.json"]);
    assert!(remote_pkg.contains("\"1.2.4\""), "{remote_pkg}");

    // 3. POST /api/git/run-stacked-action with action=commit_push_pr (1 new consent for PR create)
    run_git(&project_dir, &["checkout", "-q", "-b", "feature/stacked"]);
    std::fs::write(project_dir.join("feature.txt"), "hello stacked pr\n").unwrap();
    let c3 = client.clone();
    let b3 = gateway.base.clone();
    let t3 = owner.clone();
    let approve_pr = tokio::spawn(async move { approve_consents_for(&c3, &b3, &t3, 1).await });
    let stacked = client
        .post(format!("{}/api/git/run-stacked-action", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "cwd": project_dir,
            "action": "commit_push_pr",
            "commitMessage": "feat: stacked pr",
            "baseBranch": "main"
        }))
        .send()
        .await
        .unwrap();
    let stacked_status = stacked.status();
    let stacked_body: Value = stacked.json().await.unwrap();
    approve_pr.await.unwrap();
    assert_eq!(stacked_status, 200, "{stacked_body}");
    assert_eq!(
        stacked_body["commit"]["status"], "created",
        "{stacked_body}"
    );
    assert_eq!(stacked_body["push"]["status"], "pushed", "{stacked_body}");
    assert_eq!(stacked_body["pr"]["status"], "created", "{stacked_body}");
    assert_eq!(stacked_body["pr"]["number"], 77);
    assert_eq!(
        stacked_body["pr"]["url"],
        "https://github.com/octo/widget/pull/77"
    );

    // 4. POST /api/threads/:id/create-pr
    let thread_res = client
        .post(format!("{}/api/threads", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "title": "PR Thread",
            "providerId": "jait",
            "workingDirectory": project_dir,
            "branch": "feature/stacked"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(thread_res.status(), 201);
    let thread_json: Value = thread_res.json().await.unwrap();
    let thread_id = thread_json["id"]
        .as_str()
        .or_else(|| thread_json["thread"]["id"].as_str())
        .unwrap_or_else(|| panic!("thread id missing in {thread_json}"))
        .to_owned();

    // Non-owner -> 404
    assert_eq!(
        client
            .post(format!(
                "{}/api/threads/{thread_id}/create-pr",
                gateway.base
            ))
            .bearer_auth(&other)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    // Not completed yet -> 409
    assert_eq!(
        client
            .post(format!(
                "{}/api/threads/{thread_id}/create-pr",
                gateway.base
            ))
            .bearer_auth(&owner)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        409
    );

    // Mark completed (simulating a finished thread turn), then create-pr (finds existing open PR #77 -> opened_existing)
    {
        let conn = rusqlite::Connection::open(gateway.state_dir.join("gateway.sqlite")).unwrap();
        let rows = conn
            .execute(
                "UPDATE agent_threads SET status = 'completed', completed_at = ?2 WHERE id = ?1",
                rusqlite::params![&thread_id, "2026-12-06T19:00:00.000Z"],
            )
            .unwrap();
        assert_eq!(rows, 1);
    }

    let thread_pr = client
        .post(format!(
            "{}/api/threads/{thread_id}/create-pr",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "baseBranch": "main" }))
        .send()
        .await
        .unwrap();
    let thread_pr_status = thread_pr.status();
    let thread_pr_body: Value = thread_pr.json().await.unwrap();
    assert_eq!(thread_pr_status, 200, "{thread_pr_body}");
    assert_eq!(
        thread_pr_body["prUrl"],
        "https://github.com/octo/widget/pull/77"
    );
    assert_eq!(thread_pr_body["result"]["pr"]["status"], "opened_existing");
    assert_eq!(thread_pr_body["thread"]["prState"], "open");
    assert_eq!(thread_pr_body["thread"]["prNumber"], 77);

    let _ = std::fs::remove_dir_all(&fixture);
}
