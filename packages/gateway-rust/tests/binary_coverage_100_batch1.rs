//! Composed gateway black-box coverage for Batch 1 routes:
//! - `POST /api/provider-accounts`
//! - `DELETE /api/provider-accounts/:id`
//! - `POST /api/provider-accounts/:id/opencode-go`
//! - `POST /api/provider-usage/codex/:accountId/reset-credit`
//! - `POST /api/repos/:id/pull-requests/:number/resolve-conflicts`
//! - `POST /api/update/apply`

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
    async fn spawn(prefix: &str, extra_env: &[(&str, String)], path_prefix: Option<&Path>) -> Self {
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

        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jait-gateway"));
        cmd.env_clear()
            .env("HOME", &directory)
            .env("PATH", search_path)
            .env("JAIT_STATE_DIR", &state_dir)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", port.to_string())
            .env("JWT_SECRET", "coverage-100-batch1-secret-0123456789")
            .env("JAIT_RUST_DB", &db_path)
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        for (key, value) in extra_env {
            cmd.env(key, value);
        }
        let mut child = cmd.spawn().expect("spawn jait-gateway");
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

async fn approve_next_consent(client: &reqwest::Client, base: &str, token: &str) {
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
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting for pending consent request");
}

#[tokio::test]
async fn provider_account_lifecycle_opencode_go_and_codex_reset_credit_through_the_binary() {
    let stub_dir = scratch_dir("codex-stub");
    let script = include_str!("fixtures/offline-commands/codex-stub");
    let codex_bin = if let Some(path) = std::env::var_os("JAIT_TEST_RESET_CREDIT_STUB") {
        let path = PathBuf::from(path);
        assert_eq!(
            path,
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/offline-commands/codex-stub")
        );
        assert_eq!(std::fs::read(&path).unwrap(), script.as_bytes());
        path
    } else {
        let path = stub_dir.join("codex-stub");
        write_executable(&path, script);
        path
    };

    let gateway = Gateway::spawn(
        "batch1-providers",
        &[("JAIT_CODEX_BIN", codex_bin.to_string_lossy().into_owned())],
        None,
    )
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let owner = register_user(&client, &gateway.base, "owner", None).await;
    let invite = create_invitation(&client, &gateway.base, &owner).await;
    let other = register_user(&client, &gateway.base, "other", Some(&invite)).await;

    // 1. Create Codex account -> 201 { account }
    let created = client
        .post(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "providerType": "codex", "label": "Work Codex" }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201);
    let created_body: Value = created.json().await.unwrap();
    let codex_id = created_body["account"]["id"].as_str().unwrap().to_owned();
    assert_eq!(created_body["account"]["providerType"], "codex");
    assert_eq!(created_body["account"]["label"], "Work Codex");

    // Duplicate label for same user/provider -> 409
    let dup = client
        .post(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "providerType": "codex", "label": "Work Codex" }))
        .send()
        .await
        .unwrap();
    assert_eq!(dup.status(), 409);

    // 2. Create OpenCode account -> 201
    let oc = client
        .post(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "providerType": "opencode", "label": "Go Account" }))
        .send()
        .await
        .unwrap();
    assert_eq!(oc.status(), 201);
    let oc_body: Value = oc.json().await.unwrap();
    let oc_id = oc_body["account"]["id"].as_str().unwrap().to_owned();

    // 3. Connect OpenCode Go: rejects invalid keys, wrong provider type, and non-owners
    for bad_key in [json!(""), json!("   "), json!("bad\nkey")] {
        let res = client
            .post(format!(
                "{}/api/provider-accounts/{oc_id}/opencode-go",
                gateway.base
            ))
            .bearer_auth(&owner)
            .json(&json!({ "apiKey": bad_key }))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 400);
    }
    let wrong_provider = client
        .post(format!(
            "{}/api/provider-accounts/{codex_id}/opencode-go",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "apiKey": "ocg-secret-key" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_provider.status(), 400);

    let unowned_go = client
        .post(format!(
            "{}/api/provider-accounts/{oc_id}/opencode-go",
            gateway.base
        ))
        .bearer_auth(&other)
        .json(&json!({ "apiKey": "ocg-secret-key" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unowned_go.status(), 404);

    let go_ok = client
        .post(format!(
            "{}/api/provider-accounts/{oc_id}/opencode-go",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "apiKey": "ocg-secret-key" }))
        .send()
        .await
        .unwrap();
    assert_eq!(go_ok.status(), 200);
    assert_eq!(go_ok.json::<Value>().await.unwrap(), json!({ "ok": true }));
    let auth_json_path = gateway
        .state_dir
        .join("provider-accounts")
        .join(&oc_id)
        .join(".local/share/opencode/auth.json");
    let stored_auth: Value =
        serde_json::from_str(&std::fs::read_to_string(&auth_json_path).unwrap()).unwrap();
    assert_eq!(stored_auth["opencode-go"]["key"], "ocg-secret-key");

    // 4. Codex reset credit: validates auth, body, ownership, and runs isolated codex app-server
    let unauth_reset = client
        .post(format!(
            "{}/api/provider-usage/codex/{codex_id}/reset-credit",
            gateway.base
        ))
        .json(&json!({ "idempotencyKey": "k-1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth_reset.status(), 401);

    let missing_key = client
        .post(format!(
            "{}/api/provider-usage/codex/{codex_id}/reset-credit",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_key.status(), 400);

    let bad_credit = client
        .post(format!(
            "{}/api/provider-usage/codex/{codex_id}/reset-credit",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "idempotencyKey": "k-1", "creditId": 123 }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_credit.status(), 400);

    let other_reset = client
        .post(format!(
            "{}/api/provider-usage/codex/{codex_id}/reset-credit",
            gateway.base
        ))
        .bearer_auth(&other)
        .json(&json!({ "idempotencyKey": "k-1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(other_reset.status(), 404);

    let wrong_type_reset = client
        .post(format!(
            "{}/api/provider-usage/codex/{oc_id}/reset-credit",
            gateway.base
        ))
        .bearer_auth(&owner)
        .json(&json!({ "idempotencyKey": "k-1" }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong_type_reset.status(), 404);

    let reset_url = format!(
        "{}/api/provider-usage/codex/{codex_id}/reset-credit",
        gateway.base
    );
    let marker = gateway
        .state_dir
        .join("provider-accounts")
        .join(&codex_id)
        .join("reset-credit-marker");
    for raw in [
        r#"{"idempotencyKey":"first","idempotencyKey":"k","creditId":"c"}"#,
        r#"{"idempotencyKey":null,"idempotency\u004bey":"k","creditId":"c"}"#,
        r#"{"idempotencyKey":"k","creditId":"first","creditId":"c"}"#,
        r#"{"idempotencyKey":"k","creditId":null,"credit\u0049d":"c"}"#,
    ] {
        let rejected = client
            .post(&reset_url)
            .bearer_auth(&owner)
            .header("content-type", "application/json")
            .body(raw)
            .send()
            .await
            .unwrap();
        assert_eq!(rejected.status(), 400);
        assert!(
            !marker.try_exists().unwrap(),
            "ambiguous reset launched the provider"
        );
    }
    let nested = client
        .post(&reset_url)
        .bearer_auth(&owner)
        .json(&json!({
            "idempotencyKey": " k ", "creditId": "c",
            "metadata": {"idempotencyKey": "first", "creditId": "first"}
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(nested.status(), 200);
    assert_eq!(
        nested.json::<Value>().await.unwrap(),
        json!({"outcome":"reset"})
    );
    let input = marker.with_file_name("reset-credit-input");
    let recorded: Value = serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
    assert_eq!(
        recorded["params"],
        json!({"idempotencyKey":"k","creditId":"c"})
    );
    std::fs::remove_file(&input).unwrap();
    std::fs::remove_file(&marker).unwrap();
    let reset = |idempotency_key: &str, credit_id: &str| {
        client
            .post(&reset_url)
            .bearer_auth(&owner)
            .json(&json!({ "idempotencyKey": idempotency_key, "creditId": credit_id }))
    };
    let idempotency_key = "🚀".repeat(63);
    let credit_id = "🧪".repeat(128);
    let wrapped_key = format!("\u{feff}{idempotency_key} ");
    assert_eq!(
        reset(&format!("{wrapped_key}x"), &credit_id)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        reset(&wrapped_key, &format!("{credit_id}x"))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    assert_eq!(
        reset("\u{feff} ", &credit_id)
            .send()
            .await
            .unwrap()
            .status(),
        400
    );
    let reset_ok = reset(&wrapped_key, &credit_id).send().await.unwrap();
    assert_eq!(reset_ok.status(), 200);
    assert_eq!(
        reset_ok.json::<Value>().await.unwrap(),
        json!({ "outcome": "reset" })
    );
    assert!(marker.is_file(), "expected isolated CODEX_HOME marker");
    let native_request: Value = serde_json::from_slice(
        &std::fs::read(marker.with_file_name("reset-credit-input")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        native_request["params"],
        json!({"idempotencyKey": idempotency_key, "creditId": credit_id})
    );
    let upstream_error = reset("retry", "upstream-fail").send().await.unwrap();
    assert_eq!(upstream_error.status(), 502);
    assert_eq!(
        upstream_error.json::<Value>().await.unwrap(),
        json!({"error": "Codex temporarily unavailable"})
    );

    // 5. Delete accounts: enforces ownership, quiesces, cleans up home, and removes rows
    let unowned_delete = client
        .delete(format!("{}/api/provider-accounts/{codex_id}", gateway.base))
        .bearer_auth(&other)
        .send()
        .await
        .unwrap();
    assert_eq!(unowned_delete.status(), 404);

    for id in [&codex_id, &oc_id] {
        let deleted = client
            .delete(format!("{}/api/provider-accounts/{id}", gateway.base))
            .bearer_auth(&owner)
            .send()
            .await
            .unwrap();
        assert_eq!(deleted.status(), 200);
        assert_eq!(
            deleted.json::<Value>().await.unwrap(),
            json!({ "ok": true })
        );
    }
    let listed: Value = client
        .get(format!("{}/api/provider-accounts", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["accounts"], json!([]));
    assert!(
        !gateway
            .state_dir
            .join("provider-accounts")
            .join(&codex_id)
            .exists()
    );
    let _ = std::fs::remove_dir_all(&stub_dir);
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
async fn pull_request_conflict_resolution_through_the_binary() {
    let offline = std::env::var_os("JAIT_TEST_PR_COMMANDS");
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let commands = manifest.join("tests/fixtures/offline-commands/pr-conflict");
    let fixture_root = if let Some(selected) = &offline {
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
            .join(".jait/artifacts/disposable/pr-conflict");
        std::fs::create_dir(&root).unwrap();
        assert_eq!(root.canonicalize().unwrap(), root);
        root
    } else {
        scratch_dir("batch1-pr-conflicts-fixture")
    };
    let bare = fixture_root.join("origin.git");
    let seed = fixture_root.join("seed");
    let fake_bin = fixture_root.join("bin");
    std::fs::create_dir_all(&bare).unwrap();
    std::fs::create_dir_all(&seed).unwrap();
    std::fs::create_dir_all(&fake_bin).unwrap();

    run_git(&bare, &["init", "--bare", "-q"]);
    run_git(&seed, &["init", "-q", "-b", "main"]);
    run_git(&seed, &["remote", "add", "origin", bare.to_str().unwrap()]);
    std::fs::write(seed.join("conflict.txt"), "base line\n").unwrap();
    run_git(&seed, &["add", "conflict.txt"]);
    run_git(&seed, &["commit", "-q", "-m", "base"]);
    run_git(&seed, &["push", "-q", "origin", "main"]);

    run_git(&seed, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(seed.join("conflict.txt"), "feature line\n").unwrap();
    run_git(&seed, &["add", "conflict.txt"]);
    run_git(&seed, &["commit", "-q", "-m", "feature change"]);
    let head_oid = run_git(&seed, &["rev-parse", "HEAD"]);
    run_git(&seed, &["push", "-q", "origin", "feature"]);

    run_git(&seed, &["checkout", "-q", "main"]);
    std::fs::write(seed.join("conflict.txt"), "main line\n").unwrap();
    run_git(&seed, &["add", "conflict.txt"]);
    run_git(&seed, &["commit", "-q", "-m", "main change"]);
    let base_oid = run_git(&seed, &["rev-parse", "HEAD"]);
    run_git(&seed, &["push", "-q", "origin", "main"]);

    let fake_bin = if offline.is_some() {
        std::fs::write(fixture_root.join("base.oid"), &base_oid).unwrap();
        std::fs::write(fixture_root.join("head.oid"), &head_oid).unwrap();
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
  *"pr view 42 --repo github.com/octo/repo --json number,url,state,baseRefName,headRefName,baseRefOid,headRefOid,headRepository"*)
    printf '{{"number":42,"url":"https://github.com/octo/repo/pull/42","state":"OPEN","baseRefName":"main","headRefName":"feature","baseRefOid":"{base_oid}","headRefOid":"{head_oid}","headRepository":{{"url":"https://github.com/octo/repo"}}}}\n'
    exit 0
    ;;
esac
echo "unexpected gh args: $*" >&2
exit 2
"#
        );
        write_executable(&fake_bin.join("gh"), &gh_script);

        // Thin git shim that rewrites https://github.com/octo/repo to the local bare fixture
        // and permits file:// inside this offline test while keeping every real git merge check.
        let git_script = format!(
            r#"#!/bin/sh
set -eu
args=""
for arg in "$@"; do
  case "$arg" in
    "https://github.com/octo/repo"|"https://github.com/octo/repo.git")
      set -- "$@" "{bare}"
      shift
      ;;
    "protocol.https.allow=always")
      set -- "$@" "protocol.file.allow=always"
      shift
      ;;
    *)
      set -- "$@" "$arg"
      shift
      ;;
  esac
done
exec "{real_git}" "$@"
"#,
            bare = bare.display(),
            real_git = real_git
        );
        write_executable(&fake_bin.join("git"), &git_script);

        fake_bin
    };

    let gateway = Gateway::spawn("batch1-pr-conflicts", &[], Some(&fake_bin)).await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let owner = register_user(&client, &gateway.base, "owner", None).await;
    let invite = create_invitation(&client, &gateway.base, &owner).await;
    let other = register_user(&client, &gateway.base, "other", Some(&invite)).await;

    // Create a local project for gh-auth token registration
    let project_dir = gateway.directory.join("octo-project");
    std::fs::create_dir(&project_dir).unwrap();
    run_git(&project_dir, &["init", "-q", "-b", "main"]);
    run_git(
        &project_dir,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/octo/repo.git",
        ],
    );
    let proj_res = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "name": "octo", "rootPath": project_dir }))
        .send()
        .await
        .unwrap();
    assert_eq!(proj_res.status(), 201);

    // Store GitHub token via /api/git/gh-auth (approving forge consent)
    let auth_client = client.clone();
    let auth_base = gateway.base.clone();
    let auth_token = owner.clone();
    let approve_auth =
        tokio::spawn(
            async move { approve_next_consent(&auth_client, &auth_base, &auth_token).await },
        );
    let gh_auth = client
        .post(format!("{}/api/git/gh-auth", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "cwd": project_dir, "token": "ghp_test_conflict_token" }))
        .send()
        .await
        .unwrap();
    assert_eq!(gh_auth.status(), 200);
    approve_auth.await.unwrap();

    // Register owned repository pointing to github.com/octo/repo
    let repo_res = client
        .post(format!("{}/api/repos", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({
            "name": "Octo Repo",
            "localPath": project_dir,
            "githubUrl": "https://github.com/octo/repo"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(repo_res.status(), 200);
    let repo_body: Value = repo_res.json().await.unwrap();
    let repo_id = repo_body["repo"]["id"].as_str().unwrap().to_owned();
    let resolve_url = format!(
        "{}/api/repos/{repo_id}/pull-requests/42/resolve-conflicts",
        gateway.base
    );

    // Unauthenticated -> 401, non-owner -> 404, invalid conflict side -> 400
    assert_eq!(
        client.post(&resolve_url).send().await.unwrap().status(),
        401
    );
    assert_eq!(
        client
            .post(&resolve_url)
            .bearer_auth(&other)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(
        client
            .post(&resolve_url)
            .bearer_auth(&owner)
            .json(&json!({ "resolution": { "conflict.txt": "invalid" } }))
            .send()
            .await
            .unwrap()
            .status(),
        400
    );

    // A list has valid side names but no file names. Check ownership before
    // disclosing the shape error, and reject it before any approval request.
    for (token, expected) in [(None, 401_u16), (Some(&other), 404), (Some(&owner), 400)] {
        let request = client
            .post(&resolve_url)
            .json(&json!({ "resolution": ["theirs"] }));
        let request = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        };
        let response = request.send().await.unwrap();
        assert_eq!(response.status(), expected);
        if expected == 400 {
            let body: Value = response.json().await.unwrap();
            assert_eq!(body["error"], "Invalid conflict resolution side");
        }
    }
    let pending = client
        .get(format!("{}/api/consent/pending", gateway.base))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(pending.status(), 200);
    let pending: Value = pending.json().await.unwrap();
    assert_eq!(pending["requests"], json!([]));
    assert_eq!(
        run_git(&bare, &["rev-parse", "refs/heads/feature"]),
        head_oid
    );

    // Step 1: preview conflicts (approve PR conflict-resolution consent)
    let consent_client = client.clone();
    let consent_base = gateway.base.clone();
    let consent_token = owner.clone();
    let approve_resolve = tokio::spawn(async move {
        approve_next_consent(&consent_client, &consent_base, &consent_token).await
    });
    let preview = client
        .post(&resolve_url)
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    let preview_status = preview.status();
    let preview_body: Value = preview.json().await.unwrap();
    approve_resolve.await.unwrap();
    assert_eq!(preview_status, 200, "{preview_body}");
    assert_eq!(preview_body["status"], "conflicts", "{preview_body}");
    assert_eq!(preview_body["files"][0]["path"], "conflict.txt");
    assert_eq!(preview_body["files"][0]["binary"], false);
    assert_eq!(preview_body["files"][0]["ours"], "feature line\n");
    assert_eq!(preview_body["files"][0]["theirs"], "main line\n");

    // Step 2: resolve conflicts selecting "theirs" (reuses unexpired consent grant)
    let resolved = client
        .post(&resolve_url)
        .bearer_auth(&owner)
        .json(&json!({ "resolution": { "conflict.txt": "theirs" } }))
        .send()
        .await
        .unwrap();
    let resolved_status = resolved.status();
    let resolved_body: Value = resolved.json().await.unwrap();
    assert_eq!(resolved_status, 200, "{resolved_body}");
    assert_eq!(resolved_body["status"], "pushed", "{resolved_body}");

    // Confirm the bare remote's feature branch actually contains the resolved content
    let pushed_content = run_git(&bare, &["show", "refs/heads/feature:conflict.txt"]);
    assert_eq!(pushed_content, "main line");

    let _ = std::fs::remove_dir_all(&fixture_root);
}

#[tokio::test]
async fn gateway_update_apply_stages_validates_and_hands_off_to_systemd_through_the_binary() {
    let stub_dir = scratch_dir("batch1-update-stubs");
    let npm_bin = stub_dir.join("npm-stub");
    let systemd_run_bin = stub_dir.join("systemd-run-stub");
    let receipt = stub_dir.join("activation-args.txt");
    let linked = stub_dir.join("link-runtime-entry");
    let live = stub_dir.join("live");
    std::fs::create_dir(&live).unwrap();
    std::fs::write(
        live.join("package.json"),
        r#"{"name":"@jait/gateway","version":"8.8.8"}"#,
    )
    .unwrap();

    let (npm_bin, systemd_run_bin) =
        if let Some(fixtures) = std::env::var_os("JAIT_TEST_UPDATE_COMMAND_STUBS") {
            let fixtures = PathBuf::from(fixtures);
            (fixtures.join("npm-stub"), fixtures.join("systemd-run-stub"))
        } else {
            write_executable(
                &npm_bin,
                include_str!("fixtures/update-command-stubs/npm-stub"),
            );
            write_executable(
                &systemd_run_bin,
                include_str!("fixtures/update-command-stubs/systemd-run-stub"),
            );
            (npm_bin, systemd_run_bin)
        };
    let gateway = Gateway::spawn(
        "batch1-update-apply",
        &[
            ("INVOCATION_ID", "test-systemd-invocation".into()),
            ("JAIT_UNIT", "jait-gateway-test".into()),
            (
                "JAIT_UPDATE_NPM_BIN",
                npm_bin.to_string_lossy().into_owned(),
            ),
            (
                "JAIT_UPDATE_SYSTEMD_RUN_BIN",
                systemd_run_bin.to_string_lossy().into_owned(),
            ),
            ("JAIT_GATEWAY_LIVE_DIR", live.to_string_lossy().into_owned()),
            (
                "JAIT_TEST_UPDATE_STUBS",
                stub_dir.to_string_lossy().into_owned(),
            ),
        ],
        None,
    )
    .await;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let owner = register_user(&client, &gateway.base, "owner", None).await;

    let unauth = client
        .post(format!("{}/api/update/apply", gateway.base))
        .json(&json!({ "version": "9.9.9" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    std::fs::write(&linked, "").unwrap();
    let rejected = client
        .post(format!("{}/api/update/apply", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "version": "9.9.9" }))
        .send()
        .await
        .unwrap();
    let status = rejected.status();
    let body: Value = rejected.json().await.unwrap();
    assert_eq!(status, 500, "{body}");
    assert!(
        body["detail"]
            .as_str()
            .unwrap()
            .starts_with("dist/index.js:"),
        "{body}"
    );
    assert!(!receipt.exists());
    assert_eq!(
        std::fs::read_dir(gateway.state_dir.join("updates"))
            .unwrap()
            .count(),
        0
    );
    std::fs::remove_file(&linked).unwrap();

    let applied = client
        .post(format!("{}/api/update/apply", gateway.base))
        .bearer_auth(&owner)
        .json(&json!({ "version": "9.9.9" }))
        .send()
        .await
        .unwrap();
    let status = applied.status();
    let body: Value = applied.json().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], true);
    assert_eq!(body["newVersion"], "9.9.9");
    assert_eq!(body["message"], "Updated to 9.9.9. Restarting...");

    let recorded = std::fs::read_to_string(&receipt).unwrap();
    let args = recorded.lines().collect::<Vec<_>>();
    assert_eq!(args.len(), 9);
    assert_eq!(&args[..2], &["--user", "--collect"]);
    assert!(args[2].starts_with("--unit=jait-update-"));
    assert_eq!(args[3], "--property=Type=exec");
    assert_eq!(
        Path::new(args[4]).file_name(),
        Path::new(env!("CARGO_BIN_EXE_jait-gateway")).file_name()
    );
    assert_eq!(args[5], "__jait-activate-update");
    let plan_path = Path::new(args[6]);
    assert!(plan_path.starts_with(gateway.state_dir.join("updates")));
    let plan: Value = serde_json::from_slice(&std::fs::read(plan_path).unwrap()).unwrap();
    assert_eq!(plan["newVersion"], "9.9.9");
    assert_eq!(plan["previousVersion"], "8.8.8");
    assert_eq!(args[7], "jait-gateway-test");

    let _ = std::fs::remove_dir_all(&stub_dir);
}
