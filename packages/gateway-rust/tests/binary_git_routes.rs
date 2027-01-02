//! Git routes through the production binary, on real repositories inside an isolated directory.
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
    fn start() -> Self {
        Self::start_with_tools(|_| None)
    }

    /// `tools` may install executables into the isolated directory and return a
    /// directory to put first on the gateway's PATH.
    fn start_with_tools(tools: impl FnOnce(&Path) -> Option<PathBuf>) -> Self {
        // The system temp directory is outside any repository, so "not a repository" stays true.
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("jait-git-routes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        let inherited = std::env::var("PATH").unwrap_or_default();
        let path = match tools(&directory) {
            Some(first) => format!("{}:{inherited}", first.display()),
            None => inherited,
        };
        // The gateway needs git on PATH. Its HOME is isolated, so its global git config is empty.
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("PATH", path)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-binary-git-routes-test-secret")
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

struct Api {
    client: reqwest::Client,
    base: String,
    token: String,
}

impl Api {
    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let response = self
            .client
            .post(format!("{}{path}", self.base))
            .bearer_auth(&self.token)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }
}

/// Repository setup uses the git CLI, so these commits are not part of the routes under test.
fn git_cli(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// Git routes act only on the exact root of an active project the caller owns, so every
/// repository the test uses is registered as a project before any git call.
async fn register_project(api: &Api, title: &str, root: &Path) {
    let (status, body) = api
        .post("/api/projects", json!({"title": title, "rootPath": root}))
        .await;
    assert_eq!(status, 201, "{body}");
}

#[tokio::test]
async fn git_routes_operate_on_owned_repositories_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registered: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let api = Api {
        client: client.clone(),
        base: gateway.base.clone(),
        token: registered["access_token"].as_str().unwrap().to_owned(),
    };
    let anonymous = client
        .post(format!("{}/api/git/status", gateway.base))
        .json(&json!({"cwd": "/"}))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
    let (status, body) = api.post("/api/git/status", json!({})).await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("Missing cwd")),
        "{body}"
    );

    // A directory that is not a repository reports the empty status.
    let plain = gateway.directory.join("plain");
    std::fs::create_dir(&plain).unwrap();
    register_project(&api, "plain", &plain).await;
    let (status, body) = api.post("/api/git/status", json!({"cwd": plain})).await;
    assert_eq!(status, 200, "{body}");
    assert!(
        body["branch"].is_null() && body["hasWorkingTreeChanges"] == false,
        "{body}"
    );

    // Initialise a repository and set its identity through the routes.
    let repo = gateway.directory.join("repo");
    std::fs::create_dir(&repo).unwrap();
    register_project(&api, "repo", &repo).await;
    let (status, body) = api.post("/api/git/init", json!({"cwd": repo})).await;
    assert!(status == 200 && body["ok"] == true, "{body}");
    assert!(repo.join(".git").is_dir());
    let (status, body) = api
        .post(
            "/api/git/identity",
            json!({"cwd": repo, "name": "Ada Tester", "email": "ada@example.test"}),
        )
        .await;
    assert!(
        status == 200 && body["name"] == "Ada Tester" && body["email"] == "ada@example.test",
        "{body}"
    );
    let (status, body) = api.post("/api/git/identity", json!({"cwd": repo})).await;
    assert!(
        status == 200 && body["name"] == "Ada Tester" && body["email"] == "ada@example.test",
        "{body}"
    );
    let (status, body) = api
        .post("/api/git/identity", json!({"cwd": repo, "name": "Ada"}))
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("Both name and email are required")),
        "{body}"
    );

    // The first commit comes from the git CLI, not from a route.
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git_cli(&repo, &["add", "-A"]);
    git_cli(&repo, &["commit", "-q", "-m", "Initial commit"]);
    let default_branch = git_cli(&repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_owned();

    // Status, branch listing, and branch switching.
    let (status, body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["branch"], default_branch.as_str(), "{body}");
    assert_eq!(body["hasWorkingTreeChanges"], false, "{body}");
    let (status, body) = api.post("/api/git/branches", json!({"cwd": repo})).await;
    assert!(
        status == 200
            && body["isRepo"] == true
            && body["branches"]
                .as_array()
                .unwrap()
                .iter()
                .any(|name| name == default_branch.as_str()),
        "{body}"
    );
    let (status, body) = api
        .post("/api/git/create-branch", json!({"cwd": repo}))
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("Missing cwd or branch")),
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/create-branch",
            json!({"cwd": repo, "branch": "feature/notes"}),
        )
        .await;
    assert!(
        status == 200 && body["ok"] == true && body["branch"] == "feature/notes",
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/checkout",
            json!({"cwd": repo, "branch": default_branch}),
        )
        .await;
    assert!(status == 200 && body["ok"] == true, "{body}");
    let (_, body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(body["branch"], default_branch.as_str(), "{body}");
    let (status, body) = api
        .post(
            "/api/git/checkout",
            json!({"cwd": repo, "branch": "no-such-branch"}),
        )
        .await;
    assert!(
        status == 500
            && body["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty()),
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/checkout",
            json!({"cwd": repo, "branch": "feature/notes"}),
        )
        .await;
    assert!(status == 200 && body["ok"] == true, "{body}");

    // A tracked edit and an untracked file, through the diff views.
    std::fs::write(repo.join("README.md"), "changed\n").unwrap();
    std::fs::write(repo.join("notes.txt"), "todo\n").unwrap();
    let (status, body) = api.post("/api/git/diff", json!({"cwd": repo})).await;
    assert!(status == 200 && body["hasChanges"] == true, "{body}");
    assert!(
        body["diff"].as_str().unwrap().contains("+changed"),
        "{body}"
    );
    let (status, body) = api.post("/api/git/diff-stats", json!({"cwd": repo})).await;
    assert!(
        status == 200
            && body["files"] == 2
            && body["insertions"] == 1
            && body["deletions"] == 1
            && body["hasChanges"] == true,
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/file-diffs",
            json!({"cwd": repo, "paths": ["README.md", "notes.txt"]}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{body}");
    // The reference trims one terminal newline from blob reads (`trimCommandOutput` in
    // services/git.ts) but not from working-tree reads, so `original` has no trailing newline.
    assert!(
        files.iter().any(|file| file["path"] == "README.md"
            && file["status"] == "M"
            && file["original"] == "hello"
            && file["modified"] == "changed\n"),
        "{body}"
    );
    assert!(
        files.iter().any(|file| file["path"] == "notes.txt"
            && file["status"] == "?"
            && file["original"] == ""
            && file["modified"] == "todo\n"),
        "{body}"
    );

    // Staging moves the tracked file into the index, and unstaging moves it back.
    let (status, body) = api
        .post(
            "/api/git/stage",
            json!({"cwd": repo, "paths": ["README.md"]}),
        )
        .await;
    assert!(status == 200 && body["ok"] == true, "{body}");
    let (_, body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(
        body["index"]["files"].as_array().unwrap().len(),
        1,
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/unstage",
            json!({"cwd": repo, "paths": ["README.md"]}),
        )
        .await;
    assert!(status == 200 && body["ok"] == true, "{body}");
    let (_, body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(
        body["index"]["files"].as_array().unwrap().len(),
        0,
        "{body}"
    );
    assert_eq!(
        body["workingTree"]["files"].as_array().unwrap().len(),
        2,
        "{body}"
    );

    // Discard restores a tracked file. Removing an untracked file runs `git clean`, which the
    // authority does not allow (`permitted` in runtime/git_mount.rs), so the route refuses it.
    // This asserts the current policy. Allowing `git clean -f -- <paths>` inside owned roots is
    // an owner decision.
    let (status, body) = api
        .post(
            "/api/git/discard",
            json!({"cwd": repo, "paths": ["README.md"]}),
        )
        .await;
    assert!(
        status == 200 && body["ok"] == true && body["discardedCount"] == 1,
        "{body}"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("README.md")).unwrap(),
        "hello\n"
    );
    let (status, body) = api
        .post(
            "/api/git/discard",
            json!({"cwd": repo, "paths": ["notes.txt"]}),
        )
        .await;
    let refused = body["error"]
        .as_str()
        .is_some_and(|error| error.contains("not authorized"));
    assert_eq!((status, refused), (500, true), "{body}");
    assert_eq!(
        std::fs::read_to_string(repo.join("notes.txt")).unwrap(),
        "todo\n"
    );
    std::fs::remove_file(repo.join("notes.txt")).unwrap();
    let (_, body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(body["hasWorkingTreeChanges"], false, "{body}");

    // A committed change on the feature branch, compared with the default branch.
    std::fs::write(repo.join("README.md"), "branch edit\n").unwrap();
    git_cli(
        &repo,
        &["commit", "-q", "-am", "Edit on the feature branch"],
    );
    let (status, body) = api
        .post(
            "/api/git/diff-stats",
            json!({"cwd": repo, "baseBranch": default_branch, "branch": "feature/notes"}),
        )
        .await;
    assert!(
        status == 200 && body["files"] == 1 && body["insertions"] == 1 && body["deletions"] == 1,
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/file-diffs",
            json!({"cwd": repo, "baseBranch": default_branch, "branch": "feature/notes"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    // Both sides of a between-refs diff are blob reads, so both lose one terminal newline.
    let files = body["files"].as_array().unwrap();
    assert!(
        files.len() == 1
            && files[0]["path"] == "README.md"
            && files[0]["status"] == "M"
            && files[0]["original"] == "hello"
            && files[0]["modified"] == "branch edit",
        "{body}"
    );

    let (status, body) = api.post("/api/git/sync", json!({"cwd": repo})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({
            "branch": "feature/notes",
            "upstreamBranch": null,
            "pull": {"status": "skipped_no_upstream"},
            "push": {"status": "skipped_no_upstream"},
        })
    );

    std::fs::write(repo.join("README.md"), "staged content\n").unwrap();
    git_cli(&repo, &["add", "README.md"]);
    std::fs::write(repo.join("README.md"), "unstaged content\n").unwrap();
    let (status, body) = api
        .post(
            "/api/git/run-stacked-action",
            json!({"cwd": repo, "action": "commit", "commitMessage": "Record staged content"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let head = git_cli(&repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        body,
        json!({
            "commit": {"status": "created", "commitSha": head.trim(), "subject": "Record staged content"},
            "push": {"status": "skipped_not_requested"},
            "branch": {"status": "skipped_not_requested"},
            "pr": {"status": "skipped_not_requested"},
        })
    );
    assert_eq!(
        git_cli(&repo, &["show", "HEAD:README.md"]),
        "staged content\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("README.md")).unwrap(),
        "unstaged content\n"
    );

    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;

        let source = repo.join("README.md");
        let metadata = std::fs::metadata(&source).unwrap();
        let database =
            rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
        assert_eq!(
            database
                .execute(
                    "INSERT INTO project_source_restrictions
                     (user_id, project_id, source_path, is_directory, device, inode)
                     SELECT user_id, id, ?1, 0, ?2, ?3 FROM projects WHERE root_path = ?4",
                    rusqlite::params![
                        source.to_str().unwrap(),
                        metadata.dev() as i64,
                        metadata.ino() as i64,
                        repo.to_str().unwrap(),
                    ],
                )
                .unwrap(),
            1,
        );
        let restricted =
            json!({"error":"Reading this project source is restricted by account policy"});
        for path in [
            "/api/git/status",
            "/api/git/diff",
            "/api/git/diff-stats",
            "/api/git/file-diffs",
        ] {
            assert_eq!(
                api.post(path, json!({"cwd": repo})).await,
                (403, restricted.clone()),
                "{path}"
            );
        }
        let renamed = repo.join("renamed.md");
        std::fs::rename(source, renamed).unwrap();
        let request = json!({"cwd": repo, "paths": ["renamed.md"]});
        assert_eq!(
            api.post("/api/git/file-diffs", request).await,
            (403, restricted)
        );
    }
}

/// A stand-in `gh`: it logs its argv and the token it was given, answers the version
/// probe, accepts only `good-token`, and reports one pull request with one check.
const FAKE_GH: &str = include_str!("fixtures/offline-commands/forge/gh");

fn consent_command(bin: PathBuf, relative: &str, script: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    if let Some(path) = std::env::var_os("JAIT_TEST_GIT_CONSENT_COMMAND") {
        let path = PathBuf::from(path);
        assert_eq!(
            path,
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/offline-commands")
                .join(relative)
        );
        assert_eq!(std::fs::read(&path).unwrap(), script.as_bytes());
        return path.parent().unwrap().to_path_buf();
    }
    let file = bin.join(Path::new(relative).file_name().unwrap());
    std::fs::write(&file, script).unwrap();
    std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o700)).unwrap();
    bin
}

/// Approves the caller's next pending consent request, checking that it names `tool`.
async fn approve_next_consent(api: &Api, tool: &str) {
    decide_next_consent(api, tool, "approve", None).await;
}

async fn decide_next_consent(api: &Api, tool: &str, decision: &str, repository: Option<&str>) {
    for _ in 0..200 {
        let listed: Value = api
            .client
            .get(format!("{}/api/consent/pending", api.base))
            .bearer_auth(&api.token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(first) = listed["requests"].as_array().and_then(|r| r.first()) {
            assert_eq!(first["toolName"], tool, "{first}");
            if let Some(repository) = repository {
                assert!(
                    first["summary"].as_str().unwrap().contains(repository),
                    "{first}"
                );
            }
            let decided = api
                .client
                .post(format!(
                    "{}/api/consent/{}/{decision}",
                    api.base,
                    first["id"].as_str().unwrap()
                ))
                .bearer_auth(&api.token)
                .json(&json!({}))
                .send()
                .await
                .unwrap();
            assert_eq!(decided.status(), 200);
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no consent request for {tool}");
}

#[tokio::test]
async fn github_forge_routes_use_the_owner_token_after_network_consent_through_the_binary() {
    let gateway = Gateway::start_with_tools(|directory| {
        let bin = directory.join("fake-bin");
        std::fs::create_dir(&bin).unwrap();
        Some(consent_command(bin, "forge/gh", FAKE_GH))
    });
    let log = gateway.directory.join("fake-bin/gh-calls.log");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let base = gateway.base.clone();
        async move {
            let mut body = json!({"username": name, "password": "owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let registered: Value = client
                .post(format!("{base}/api/auth/register"))
                .json(&body)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            Api {
                client: client.clone(),
                base,
                token: registered["access_token"].as_str().unwrap().to_owned(),
            }
        }
    };
    let api = register("owner", None).await;
    let invitation: Value = api
        .client
        .post(format!("{}/api/auth/invitations", api.base))
        .bearer_auth(&api.token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = register("other", Some(invitation["invitation"].clone())).await;

    let repo = gateway.directory.join("widget");
    std::fs::create_dir(&repo).unwrap();
    git_cli(&repo, &["init", "-q", "-b", "feature"]);
    git_cli(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/acme/widget.git",
        ],
    );
    register_project(&api, "widget", &repo).await;

    let routes = [
        "/api/git/gh-status",
        "/api/git/forge-status",
        "/api/git/gh-auth",
        "/api/git/forge-auth",
        "/api/git/pr-checks",
        "/api/git/forge-pr-checks",
    ];
    for route in routes {
        let anonymous = client
            .post(format!("{}{route}", gateway.base))
            .json(&json!({"cwd": repo}))
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous.status(), 401, "{route}");
        let (status, body) = api.post(route, json!({})).await;
        assert_eq!(
            (status, &body["error"]),
            (400, &json!("Missing cwd")),
            "{route}"
        );
    }

    // Without a stored token only the local version probe runs.
    let (status, body) = api.post("/api/git/gh-status", json!({"cwd": repo})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        (
            &body["installed"],
            &body["authenticated"],
            &body["username"]
        ),
        (&json!(true), &json!(false), &Value::Null),
        "{body}"
    );
    let (status, body) = api
        .post("/api/git/forge-status", json!({"cwd": repo}))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["provider"], "github", "{body}");
    assert_eq!(body["forgeName"], "GitHub", "{body}");
    assert_eq!(body["installed"], true, "{body}");
    assert_eq!(body["authenticated"], false, "{body}");
    assert!(
        body["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/forge-status",
            json!({"cwd": repo, "remoteUrl": "https://gitlab.com/acme/widget.git"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["provider"], "gitlab", "{body}");
    assert_eq!(body["installed"], false, "{body}");
    assert_eq!(
        body["error"], "This gateway supports GitHub forges only.",
        "{body}"
    );
    for route in ["/api/git/pr-checks", "/api/git/forge-pr-checks"] {
        let (status, body) = api
            .post(route, json!({"cwd": repo, "branch": "feature"}))
            .await;
        assert_eq!(status, 401, "{route} {body}");
        let (status, body) = api.post(route, json!({"cwd": repo})).await;
        assert_eq!(
            (status, &body["error"]),
            (400, &json!("Missing branch parameter")),
            "{route}"
        );
    }
    assert!(
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .all(|line| line.ends_with("|--version")),
        "only the version probe may run without a token"
    );

    // Authentication needs a token, a github.com remote and the owner's network consent.
    let (status, body) = api.post("/api/git/gh-auth", json!({"cwd": repo})).await;
    assert_eq!(
        (status, &body["error"]),
        (400, &json!("Missing token")),
        "{body}"
    );
    let (status, body) = api
        .post(
            "/api/git/forge-auth",
            json!({"cwd": repo, "token": "good-token", "remoteUrl": "https://example.invalid/x.git"}),
        )
        .await;
    assert_eq!(status, 400, "{body}");
    let rejected = tokio::spawn({
        let api = Api {
            client: api.client.clone(),
            base: api.base.clone(),
            token: api.token.clone(),
        };
        let repo = repo.clone();
        async move {
            api.post(
                "/api/git/gh-auth",
                json!({"cwd": repo, "token": "bad-token"}),
            )
            .await
        }
    });
    approve_next_consent(&api, "git.forge").await;
    let (status, body) = rejected.await.unwrap();
    assert_eq!(status, 401, "{body}");
    let (status, body) = api
        .post(
            "/api/git/forge-auth",
            json!({"cwd": repo, "token": "good-token"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"ok": true, "username": "octo-owner"}));

    // The stored token now authenticates status and check reads for the owner only.
    let (status, body) = api.post("/api/git/gh-status", json!({"cwd": repo})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"installed": true, "authenticated": true, "username": "octo-owner"})
    );
    let (status, body) = api
        .post("/api/git/forge-status", json!({"cwd": repo}))
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["authenticated"], true, "{body}");
    assert_eq!(body["username"], "octo-owner", "{body}");
    for route in ["/api/git/pr-checks", "/api/git/forge-pr-checks"] {
        let (status, body) = api
            .post(route, json!({"cwd": repo, "branch": "feature"}))
            .await;
        assert_eq!(status, 200, "{route} {body}");
        assert_eq!(body[0]["name"], "ci", "{route} {body}");
        assert_eq!(body[0]["conclusion"], "SUCCESS", "{route} {body}");
        let (status, body) = api
            .post(
                route,
                json!({"cwd": repo, "branch": "feature", "remoteUrl": "https://gitlab.com/acme/widget.git"}),
            )
            .await;
        assert_eq!((status, body), (200, json!([])), "{route}");
    }
    let (status, record) = api
        .post(
            "/api/repos",
            json!({"name":"widget","localPath":repo,"githubUrl":"https://github.com/acme/widget.git"}),
        )
        .await;
    assert_eq!(status, 200, "{record}");
    let id = record["repo"]["id"].as_str().unwrap();
    let pull_requests = format!("{}/api/repos/{id}/pull-requests", api.base);
    let assert_private = |response: &reqwest::Response| {
        let mut policies = response.headers().get_all("cache-control").iter();
        assert_eq!(
            policies.next().map(|value| value.as_bytes()),
            Some(&b"private, no-store"[..]),
            "{}",
            response.url()
        );
        assert!(policies.next().is_none());
    };
    let pr_calls = || {
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter_map(|line| line.split_once('|'))
            .filter(|(_, args)| args.starts_with("pr "))
            .map(|(token, args)| {
                assert_eq!(token, "good-token");
                args.to_owned()
            })
            .collect::<Vec<_>>()
    };
    for (suffix, pointer, expected) in [
        ("?state=all&limit=1", "/pullRequests/0/number", json!(7)),
        ("/7", "/pullRequest/body", json!("Feature notes")),
        (
            "/7/diff",
            "/patch",
            json!("diff --git a/example.txt b/example.txt"),
        ),
    ] {
        let url = format!("{pull_requests}{suffix}");
        let before = pr_calls();
        let before_denials = std::fs::read(&log).unwrap();
        let response = client.get(&url).send().await.unwrap();
        assert_eq!(response.status(), 401, "{url}");
        assert_private(&response);
        let response = client
            .get(&url)
            .bearer_auth(&other.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 404, "{url}");
        assert_private(&response);
        for (request, status) in [
            (client.head(&url), 401),
            (client.head(&url).bearer_auth(&other.token), 404),
        ] {
            let response = request.send().await.unwrap();
            assert_eq!(response.status(), status, "{url}");
            assert_private(&response);
            assert!(response.bytes().await.unwrap().is_empty());
        }
        assert_eq!(std::fs::read(&log).unwrap(), before_denials);
        let request = client.get(&url).bearer_auth(&api.token).send();
        let response = if suffix.starts_with('?') {
            let (response, ()) = tokio::join!(
                request,
                decide_next_consent(
                    &api,
                    "git.forge-pr-read",
                    "approve",
                    Some("github.com/acme/widget")
                ),
            );
            response.unwrap()
        } else {
            request.await.unwrap()
        };
        assert_eq!(response.status(), 200, "{url}");
        assert_private(&response);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body.pointer(pointer), Some(&expected), "{url}: {body}");
        if suffix.ends_with("/diff") {
            assert_eq!(body["truncated"], false);
        }
        let after_get = pr_calls();
        assert_eq!(after_get.len(), before.len() + 1);
        assert!(after_get.starts_with(&before));
        let read = after_get.last().unwrap();
        let prefix = match suffix {
            "/7" => "pr view 7 --repo github.com/acme/widget ",
            "/7/diff" => "pr diff 7 --repo github.com/acme/widget ",
            _ => "pr list --repo github.com/acme/widget ",
        };
        assert!(read.starts_with(prefix), "{read}");
        let mut expected_calls = after_get.clone();
        let mut headers = vec![client.head(&url)];
        if suffix == "/7" {
            headers.push(client.head(&url).json(&json!({
                "title":"must not edit", "body":"ignored", "state":"closed"
            })));
        }
        for request in headers {
            let response = request.bearer_auth(&api.token).send().await.unwrap();
            assert_eq!(response.status(), 200, "{url}");
            assert_private(&response);
            assert!(response.bytes().await.unwrap().is_empty());
            expected_calls.push(read.clone());
            assert_eq!(pr_calls(), expected_calls);
        }
    }

    for (method, suffix, tool, payload, expected_args) in [
        (
            reqwest::Method::POST,
            "/7/comments",
            "git.forge-pr-comment",
            json!({"body":"  Nice work  "}),
            "pr comment 7 --repo github.com/acme/widget --body-file -",
        ),
        (
            reqwest::Method::POST,
            "/7/reviews",
            "git.forge-pr-review",
            json!({"event":"request_changes","body":"Fix the edge case"}),
            "pr review 7 --repo github.com/acme/widget --request-changes --body-file -",
        ),
        (
            reqwest::Method::PATCH,
            "/7",
            "git.forge-pr-edit",
            json!({"title":"--repo example.invalid/other","body":"Updated notes","state":"closed"}),
            "pr edit 7 --repo github.com/acme/widget --title=--repo example.invalid/other --body-file -",
        ),
        (
            reqwest::Method::POST,
            "/7/merge",
            "git.forge-pr-merge",
            json!({"method":"rebase","deleteBranch":false}),
            "pr merge 7 --repo github.com/acme/widget --rebase",
        ),
    ] {
        let url = format!("{pull_requests}{suffix}");
        let request = || client.request(method.clone(), &url).json(&payload);
        assert_eq!(request().send().await.unwrap().status(), 401, "{url}");
        assert_eq!(
            request()
                .bearer_auth(&other.token)
                .send()
                .await
                .unwrap()
                .status(),
            404,
            "{url}"
        );

        let before = std::fs::read_to_string(&log).unwrap();
        let (response, ()) = tokio::join!(
            request().bearer_auth(&api.token).send(),
            decide_next_consent(&api, tool, "reject", Some("github.com/acme/widget")),
        );
        assert_eq!(response.unwrap().status(), 502, "{url}");
        assert_eq!(std::fs::read_to_string(&log).unwrap(), before, "{url}");

        let (response, ()) = tokio::join!(
            request().bearer_auth(&api.token).send(),
            decide_next_consent(&api, tool, "approve", Some("github.com/acme/widget")),
        );
        let response = response.unwrap();
        assert_eq!(
            response.status(),
            200,
            "{url}: {}",
            response.text().await.unwrap()
        );
        assert_eq!(response.json::<Value>().await.unwrap(), json!({"ok":true}));
        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(
            calls
                .lines()
                .any(|line| line == format!("good-token|{expected_args}")),
            "{calls}"
        );
    }

    for (file, expected) in [
        ("comment-body", "Nice work"),
        ("review-body", "Fix the edge case"),
        ("edit-body", "Updated notes"),
    ] {
        assert_eq!(
            std::fs::read_to_string(gateway.directory.join("fake-bin").join(file)).unwrap(),
            expected
        );
    }
    let calls = std::fs::read_to_string(&log).unwrap();
    assert!(
        calls.contains("good-token|pr close 7 --repo github.com/acme/widget"),
        "{calls}"
    );
    assert!(
        calls.contains("bad-token|api --hostname github.com user"),
        "{calls}"
    );
    assert!(
        calls.contains(
            "good-token|pr view 7 --repo github.com/acme/widget --json statusCheckRollup"
        ),
        "{calls}"
    );

    assert!(
        calls.contains(
            "good-token|pr list --repo github.com/acme/widget --state all --limit 1 --json"
        ),
        "{calls}"
    );
    assert!(
        calls.contains("good-token|pr diff 7 --repo github.com/acme/widget --patch"),
        "{calls}"
    );

    // Another user cannot use the owner's project or token.
    let (status, body) = other.post("/api/git/gh-status", json!({"cwd": repo})).await;
    assert_ne!(status, 200, "{body}");
    let (status, body) = other
        .post(
            "/api/git/pr-checks",
            json!({"cwd": repo, "branch": "feature"}),
        )
        .await;
    assert_ne!(status, 200, "{body}");
    let (status, body) = api
        .post(
            "/api/repos",
            json!({"name":"widget", "localPath":gateway.directory.join("unavailable"),
                "githubUrl":"https://github.com/acme/widget.git"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let id = body["repo"]["id"].as_str().unwrap();
    let path = format!("/api/repos/{id}/pull-requests");
    let get = |api: &Api, path: String| {
        let request = api
            .client
            .get(format!("{}{path}", api.base))
            .bearer_auth(&api.token);
        async move {
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json::<Value>().await.unwrap(),
            )
        }
    };
    assert_eq!(get(&other, path.clone()).await.0, 404);
    let (status, body) = get(&api, format!("{path}?state=all&limit=1")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["pullRequests"][0]["number"], 7, "{body}");
    let (status, body) = get(&api, format!("{path}/7")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["pullRequest"]["body"], "Feature notes", "{body}");
    let (status, body) = get(&api, format!("{path}/7/diff")).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"patch":"diff --git a/example.txt b/example.txt","truncated":false})
    );

    let calls = std::fs::read_to_string(&log).unwrap();
    let (status, body) = api
        .post(
            "/api/repos",
            json!({"name":"other", "localPath":gateway.directory.join("also-unavailable"),
                "githubUrl":"https://github.com/acme/other.git"}),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    let id = body["repo"]["id"].as_str().unwrap();
    let ((status, body), ()) = tokio::join!(
        get(&api, format!("/api/repos/{id}/pull-requests")),
        decide_next_consent(
            &api,
            "git.forge-pr-read",
            "reject",
            Some("github.com/acme/other")
        ),
    );
    assert_eq!(status, 502, "{body}");
    assert_eq!(body["error"], "GitHub network access was not approved");
    assert_eq!(std::fs::read_to_string(&log).unwrap(), calls);
}

#[tokio::test]
async fn git_fetch_and_pull_require_destination_consent_through_the_binary() {
    let gateway = Gateway::start_with_tools(|directory| {
        use std::os::unix::fs::symlink;
        let bin = directory.join("fake-bin");
        std::fs::create_dir(&bin).unwrap();
        let executable = std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|path| path.join("git"))
            .find(|path| path.is_file())
            .unwrap();
        symlink(executable, bin.join("real-git")).unwrap();
        Some(consent_command(
            bin,
            "network/git",
            include_str!("fixtures/offline-commands/network/git"),
        ))
    });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registered: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let api = Api {
        client,
        base: gateway.base.clone(),
        token: registered["access_token"].as_str().unwrap().to_owned(),
    };
    let repo = gateway.directory.join("repo");
    std::fs::create_dir(&repo).unwrap();
    git_cli(&repo, &["init", "-q", "-b", "feature"]);
    git_cli(&repo, &["config", "user.name", "Fixture"]);
    git_cli(&repo, &["config", "user.email", "fixture@example.test"]);
    for message in ["base", "upstream"] {
        git_cli(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
    }
    let upstream = git_cli(&repo, &["rev-parse", "HEAD"]);
    register_project(&api, "repo", &repo).await;
    let payload = json!({"cwd": repo});
    assert_eq!(
        api.post("/api/git/fetch", payload.clone()).await,
        (
            200,
            json!({"status":"skipped_no_remote", "remote":null, "allRemotes":false})
        )
    );
    assert_eq!(
        api.post("/api/git/pull", payload.clone()).await,
        (200, json!({"status":"skipped_no_upstream"}))
    );

    git_cli(
        &repo,
        &[
            "remote",
            "add",
            "origin",
            "https://example.test/fixture/repo.git",
        ],
    );
    git_cli(
        &repo,
        &["update-ref", "refs/remotes/origin/feature", upstream.trim()],
    );
    git_cli(
        &repo,
        &["branch", "--set-upstream-to=origin/feature", "feature"],
    );
    git_cli(&repo, &["reset", "--hard", "HEAD^"]);
    let log = gateway.directory.join("fake-bin/network.log");
    let approve = async {
        assert!(!log.exists());
        approve_next_consent(&api, "git.fetch").await;
    };
    let (fetched, ()) = tokio::join!(api.post("/api/git/fetch", payload.clone()), approve);
    assert_eq!(
        fetched,
        (200, json!({"ok":true, "output":"fixture fetched"}))
    );
    assert_eq!(
        api.post("/api/git/pull", payload.clone()).await,
        (200, json!({"status":"pulled", "commits":1}))
    );
    assert_eq!(git_cli(&repo, &["rev-parse", "HEAD"]), upstream);
    assert_eq!(
        api.post("/api/git/pull", payload).await,
        (200, json!({"status":"skipped_up_to_date"}))
    );
    assert_eq!(
        std::fs::read_to_string(log).unwrap(),
        "fetch --prune origin\npull --ff-only origin\n"
    );
}

#[tokio::test]
async fn git_worktree_routes_create_and_remove_sibling_worktrees_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registered: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"wt-owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let api = Api {
        client: client.clone(),
        base: gateway.base.clone(),
        token: registered["access_token"].as_str().unwrap().to_owned(),
    };

    let repo = gateway.directory.join("wt-repo");
    std::fs::create_dir(&repo).unwrap();
    git_cli(&repo, &["init", "-b", "main"]);
    git_cli(&repo, &["config", "user.name", "Owner"]);
    git_cli(&repo, &["config", "user.email", "owner@example.com"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git_cli(&repo, &["add", "README.md"]);
    git_cli(&repo, &["commit", "-m", "initial"]);
    register_project(&api, "wt-repo", &repo).await;

    // Creating a sibling worktree succeeds for an owned project root.
    let (status, body) = api
        .post(
            "/api/git/create-worktree",
            json!({
                "cwd": repo,
                "baseBranch": "main",
                "newBranch": "feat-wt"
            }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], json!(true));
    let worktree = gateway.directory.join("wt-repo-feat-wt");
    assert_eq!(body["path"], json!(worktree));
    assert_eq!(body["branch"], json!("feat-wt"));
    assert!(
        worktree.is_dir(),
        "expected sibling worktree at {worktree:?}"
    );

    // Ref aliases are excluded and worktree paths survive NUL-delimited parsing.
    let head = git_cli(&repo, &["rev-parse", "HEAD"]);
    let head = head.trim();
    git_cli(&repo, &["update-ref", "refs/remotes/origin/main", head]);
    git_cli(
        &repo,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    let detached = gateway.directory.join("detached worktree\nnotes");
    git_cli(
        &repo,
        &["worktree", "add", "--detach", detached.to_str().unwrap()],
    );
    git_cli(
        &repo,
        &[
            "worktree",
            "lock",
            "--reason",
            "fixture",
            detached.to_str().unwrap(),
        ],
    );
    let (status, body) = api.post("/api/git/inventory", json!({"cwd": repo})).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["branches"],
        json!([
            {"name": "feat-wt", "remote": false, "head": head},
            {"name": "main", "remote": false, "head": head},
            {"name": "origin/main", "remote": true, "head": head},
        ])
    );
    let trees = body["worktrees"].as_array().unwrap();
    assert_eq!(trees.len(), 3, "{body}");
    for (path, branch, current, locked) in [
        (&repo, Some("main"), true, false),
        (&worktree, Some("feat-wt"), false, false),
        (&detached, None, false, true),
    ] {
        let path = path.canonicalize().unwrap();
        assert!(
            trees.contains(&json!({
                "path": path, "branch": branch, "head": head, "current": current,
                "bare": false, "locked": locked, "prunable": false,
            })),
            "{body}"
        );
    }
    let (status, _) = api
        .post("/api/git/inventory", json!({"cwd": detached}))
        .await;
    assert_eq!(status, 403);
    let (status, _) = api
        .post(
            "/api/git/inventory",
            json!({"cwd": repo, "nodeId": "remote"}),
        )
        .await;
    assert_eq!(status, 403);

    // A device-owned project may have a matching directory on the gateway. An omitted
    // nodeId must not cause the gateway to read that directory as a local project.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let repo_path = repo.to_str().unwrap();
    assert_eq!(
        db.execute(
            "UPDATE projects SET node_id='remote' WHERE root_path=?1",
            [repo_path]
        )
        .unwrap(),
        1
    );
    let (status, body) = api.post("/api/git/inventory", json!({"cwd": repo})).await;
    assert_eq!(status, 403, "{body}");
    assert_eq!(
        db.execute(
            "UPDATE projects SET node_id='gateway' WHERE root_path=?1",
            [repo_path]
        )
        .unwrap(),
        1
    );

    // Path traversal outside the sibling directory is refused.
    let (status, _) = api
        .post(
            "/api/git/remove-worktree",
            json!({
                "cwd": repo,
                "path": gateway.directory.join("other-dir")
            }),
        )
        .await;
    assert_ne!(status, 200);

    // Removing the created sibling worktree succeeds and cleans up the directory.
    let (status, body) = api
        .post(
            "/api/git/remove-worktree",
            json!({
                "cwd": repo,
                "path": worktree
            }),
        )
        .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["ok"], json!(true));
    assert!(!worktree.exists(), "worktree should be removed");
}

#[tokio::test]
async fn git_checkout_local_branch_matches_typescript_contract() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap();
    let registered: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username": "owner", "password": "owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let api = Api {
        client,
        base: gateway.base.clone(),
        token: registered["access_token"].as_str().unwrap().to_owned(),
    };
    let repo = gateway.directory.join("local-branch-repo");
    std::fs::create_dir(&repo).unwrap();
    register_project(&api, "local-branch-repo", &repo).await;
    git_cli(&repo, &["init", "-q"]);
    git_cli(&repo, &["config", "user.name", "Ada Tester"]);
    git_cli(&repo, &["config", "user.email", "ada@example.test"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    git_cli(&repo, &["add", "-A"]);
    git_cli(&repo, &["commit", "-q", "-m", "Initial commit"]);
    let default_branch = git_cli(&repo, &["rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_owned();
    git_cli(&repo, &["branch", "feature/local"]);

    // TS rejects unsafe local branch names before invoking git.
    let (status, body) = api
        .post(
            "/api/git/checkout",
            json!({"cwd": repo, "branch": "bad name", "localBranch": true}),
        )
        .await;
    assert_eq!(
        (status, body["error"].as_str()),
        (400, Some("Invalid local branch name")),
        "{body}"
    );
    let (_, status_body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(
        status_body["branch"],
        default_branch.as_str(),
        "{status_body}"
    );

    // Known local branch switches; TS returns `{ ok: true }` for localBranch.
    let (status, body) = api
        .post(
            "/api/git/checkout",
            json!({"cwd": repo, "branch": "feature/local", "localBranch": true}),
        )
        .await;
    assert!(status == 200 && body == json!({"ok": true}), "{body}");
    let (_, status_body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(status_body["branch"], "feature/local", "{status_body}");

    // An unknown branch fails with `--no-guess` rather than being created.
    let (status, body) = api
        .post(
            "/api/git/checkout",
            json!({"cwd": repo, "branch": "feature/missing", "localBranch": true}),
        )
        .await;
    assert!(
        status == 500
            && body["error"]
                .as_str()
                .is_some_and(|error| !error.is_empty()),
        "{body}"
    );
    let (_, status_body) = api.post("/api/git/status", json!({"cwd": repo})).await;
    assert_eq!(status_body["branch"], "feature/local", "{status_body}");
    let branches = git_cli(&repo, &["branch", "--list", "feature/missing"]);
    assert!(
        branches.trim().is_empty(),
        "should not create a branch: {branches}"
    );
}
