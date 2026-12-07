//! Repository routes through the production binary.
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
        Self::start_with_gh(None)
    }

    fn start_with_gh(gh: Option<&str>) -> Self {
        Self::start_with_environment(gh, &[])
    }

    fn start_with_environment(gh: Option<&str>, environment: &[(&str, &str)]) -> Self {
        let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/binary-repos-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).unwrap();
        let directory = directory.canonicalize().unwrap();
        std::fs::write(directory.join("notes.txt"), "binary-policy-marker").unwrap();
        let mut search_path = std::env::var_os("PATH").unwrap_or_default();
        if let Some(script) = gh {
            let stub = directory.join("gh");
            std::fs::write(&stub, script).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o700)).unwrap();
            }
            search_path = std::env::join_paths(
                std::iter::once(directory.clone()).chain(std::env::split_paths(&search_path)),
            )
            .unwrap();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_jait-gateway"))
            .env_clear()
            .env("HOME", &directory)
            .env("PATH", search_path)
            .env("JAIT_RUST_APPLICATION", "1")
            .env("JAIT_RUST_PORT", "0")
            .env("JAIT_RUST_PROJECT_ROOT", &directory)
            .env("JAIT_RUST_DB", directory.join("gateway.sqlite"))
            .env("JWT_SECRET", "isolated-repos-secret")
            .envs(environment.iter().copied())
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
async fn repository_crud_and_strategy_are_owned_through_the_binary() {
    let gateway = Gateway::start();
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let register = |name: &'static str, invitation: Option<Value>| {
        let client = client.clone();
        let target = url("/api/auth/register");
        async move {
            let mut body = json!({"username":name, "password":"owner-pass-123"});
            if let Some(invitation) = invitation {
                body["invitation"] = invitation;
            }
            let response = client.post(target).json(&body).send().await.unwrap();
            assert_eq!(response.status(), 200);
            response.json::<Value>().await.unwrap()["access_token"]
                .as_str()
                .unwrap()
                .to_owned()
        }
    };
    let owner = register("owner", None).await;
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(&owner)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = register("other", Some(invite["invitation"].clone())).await;
    let call = |method: reqwest::Method, path: String, token: String, body: Option<Value>| {
        let client = client.clone();
        let target = url(&path);
        async move {
            let mut request = client.request(method, target).bearer_auth(token);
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

    let local = gateway
        .directory
        .join("repo-one")
        .to_string_lossy()
        .into_owned();
    let (status, body) = call(
        M::POST,
        "/api/repos".into(),
        owner.clone(),
        Some(json!({"name":"x"})),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    let (status, created) = call(
        M::POST,
        "/api/repos".into(),
        owner.clone(),
        Some(json!({"name":"One","localPath":local})),
    )
    .await;
    assert_eq!(status, 200, "{created}");
    let id = created["repo"]["id"].as_str().unwrap().to_owned();
    // Ownership is enforced before validation or the forge adapter runs.
    for (method, suffix, owned_status) in [
        (M::GET, "", 502),
        (M::GET, "/1", 502),
        (M::GET, "/1/diff", 502),
        (M::PATCH, "/1", 400),
        (M::POST, "/1/comments", 400),
        (M::POST, "/1/reviews", 400),
        (M::POST, "/1/merge", 502),
        (M::POST, "/1/resolve-conflicts", 502),
    ] {
        let path = format!("/api/repos/{id}/pull-requests{suffix}");
        for (token, expected) in [("", 401), (&other, 404), (&owner, owned_status)] {
            let (status, body) = call(method.clone(), path.clone(), token.to_owned(), None).await;
            assert_eq!(status, expected, "{method} {path}: {body}");
            if expected == 503 {
                assert_eq!(body["error"], "GitHub pull request service is unavailable");
            }
        }
    }

    // Same path for the same user returns the existing repository.
    let (_, again) = call(
        M::POST,
        "/api/repos".into(),
        owner.clone(),
        Some(json!({"name":"Two","localPath":local})),
    )
    .await;
    assert_eq!(again["repo"]["id"], id.as_str(), "{again}");
    let (_, list) = call(M::GET, "/api/repos".into(), owner.clone(), None).await;
    assert!(list.to_string().contains(&id), "{list}");
    let (_, other_list) = call(M::GET, "/api/repos".into(), other.clone(), None).await;
    assert!(!other_list.to_string().contains(&id), "{other_list}");

    let (status, patched) = call(
        M::PATCH,
        format!("/api/repos/{id}"),
        owner.clone(),
        Some(json!({"name":"Renamed"})),
    )
    .await;
    assert_eq!(status, 200, "{patched}");
    assert_eq!(patched["repo"]["name"], "Renamed", "{patched}");
    let (status, _) = call(
        M::PATCH,
        format!("/api/repos/{id}"),
        other.clone(),
        Some(json!({"name":"stolen"})),
    )
    .await;
    assert_eq!(status, 404);

    // Strategy is owner-scoped and must be a string.
    let (status, strategy) = call(
        M::GET,
        format!("/api/repos/{id}/strategy"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{strategy}");
    assert_eq!(strategy["strategy"], "", "{strategy}");
    let (status, _) = call(
        M::GET,
        format!("/api/repos/{id}/strategy"),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::PUT,
        format!("/api/repos/{id}/strategy"),
        other.clone(),
        Some(json!({"strategy":"stolen"})),
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = call(
        M::PUT,
        format!("/api/repos/{id}/strategy"),
        owner.clone(),
        Some(json!({"strategy":7})),
    )
    .await;
    assert_eq!(status, 400);
    let (status, put) = call(
        M::PUT,
        format!("/api/repos/{id}/strategy"),
        owner.clone(),
        Some(json!({"strategy":"# Plan"})),
    )
    .await;
    assert_eq!(status, 200, "{put}");
    let (_, strategy) = call(
        M::GET,
        format!("/api/repos/{id}/strategy"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(strategy["strategy"], "# Plan", "{strategy}");

    let (status, _) = call(M::DELETE, format!("/api/repos/{id}"), other.clone(), None).await;
    assert_eq!(status, 404);
    let (status, deleted) = call(M::DELETE, format!("/api/repos/{id}"), owner.clone(), None).await;
    assert_eq!(status, 200, "{deleted}");
    let (_, list) = call(M::GET, "/api/repos".into(), owner.clone(), None).await;
    assert!(!list.to_string().contains(&id), "{list}");
    let (status, _) = call(M::DELETE, format!("/api/repos/{id}"), owner.clone(), None).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn stage_option_like_filename_does_not_stage_other_files() {
    let gateway = Gateway::start();
    let repo = gateway.directory.join("repo");
    std::fs::create_dir(&repo).unwrap();
    assert!(
        Command::new("git")
            .arg("init")
            .arg(&repo)
            .output()
            .unwrap()
            .status
            .success()
    );
    std::fs::write(repo.join("-A"), "selected").unwrap();
    std::fs::write(repo.join("other.txt"), "unselected").unwrap();
    let client = reqwest::Client::new();
    let registration: Value = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = registration["access_token"].as_str().unwrap();
    let project = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title": "Git test", "rootPath": repo}))
        .send()
        .await
        .unwrap();
    assert_eq!(project.status(), 201, "{}", project.text().await.unwrap());
    let body = json!({"cwd": repo, "paths": ["-A"]});
    let response = client
        .post(format!("{}/api/git/stage", gateway.base))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    let response = client
        .post(format!("{}/api/git/stage", gateway.base))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    let output = Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "-A\n");
    let response = client
        .post(format!("{}/api/git/stage", gateway.base))
        .bearer_auth(token)
        .json(&json!({"cwd": repo, "paths": []}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    let output = Command::new("git")
        .args(["diff", "--cached", "--name-only"])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "-A\nother.txt\n");
}

#[cfg(unix)]
#[tokio::test]
async fn pull_request_reads_need_owner_credentials_and_consent_through_the_binary() {
    use jait_gateway::services::user_secrets::{SaveSecretParams, UserSecretService};

    let gateway = Gateway::start_with_gh(Some(
        r#"#!/bin/sh
set -eu
[ "$GH_HOST" = github.com ] && [ "$GH_TOKEN" = test-owner-token ] || exit 1
printf '%s\n' "$2" >> "$HOME/forge-calls.txt"
case "$2" in
list)
    [ "$3" = --repo ] && [ "$4" = github.com/octo/repo ] && [ "$6" = closed ] && [ "$8" = 100 ] || exit 1
    printf '%s' '[{"number":7,"url":"https://github.com/octo/repo/pull/7","title":"Stub PR"}]'
    ;;
view)
    [ "$3" = 7 ] && [ "$5" = github.com/octo/repo ] || exit 1
    printf '%s' '{"number":7,"url":"https://github.com/octo/repo/pull/7","body":"Stub detail"}'
    ;;
diff)
    [ "$3" = 7 ] && [ "$5" = github.com/octo/repo ] && [ "$6" = --patch ] || exit 1
    printf '%s' 'stub patch'
    ;;
*) exit 1 ;;
esac
"#,
    ));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let registered = client
        .post(format!("{}/api/auth/register", gateway.base))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = registered["access_token"].as_str().unwrap();
    let project_root = gateway.directory.join("repo");
    std::fs::create_dir(&project_root).unwrap();
    let project = client
        .post(format!("{}/api/projects", gateway.base))
        .bearer_auth(token)
        .json(&json!({"title":"Forge project", "rootPath":project_root}))
        .send()
        .await
        .unwrap();
    assert_eq!(project.status(), 201, "{}", project.text().await.unwrap());
    let repo = client.post(format!("{}/api/repos", gateway.base)).bearer_auth(token)
        .json(&json!({"name":"Forge repo", "localPath":project_root, "githubUrl":"https://github.com/octo/repo"}))
        .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
    let endpoint = format!(
        "{}/api/repos/{}/pull-requests",
        gateway.base,
        repo["repo"]["id"].as_str().unwrap()
    );
    let list = || {
        client
            .get(format!("{endpoint}?state=closed&limit=1000"))
            .bearer_auth(token)
    };
    let missing = list().send().await.unwrap();
    assert_eq!(missing.status(), 502);
    assert_eq!(
        missing.json::<Value>().await.unwrap()["error"],
        "Connect GitHub before reading pull requests"
    );

    // Seed through the native encrypted store so this request obtains its own network grant.
    let db = rusqlite::Connection::open(gateway.directory.join("gateway.sqlite")).unwrap();
    let owner: String = db
        .query_row("SELECT id FROM users WHERE username = 'owner'", [], |row| {
            row.get(0)
        })
        .unwrap();
    let secrets = UserSecretService::new("isolated-repos-secret");
    secrets
        .save(
            &db,
            SaveSecretParams {
                user_id: Some(owner),
                r#type: "forge-token".into(),
                key: "github.com".into(),
                label: "Fixture".into(),
                value: "test-owner-token".into(),
            },
        )
        .unwrap();
    drop(db);
    let marker = gateway.directory.join("forge-calls.txt");
    for (action, status) in [("reject", 502), ("approve", 200)] {
        let request = list();
        let pending = tokio::spawn(async move { request.send().await.unwrap() });
        let consent_id = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let queue = client
                    .get(format!("{}/api/consent/pending", gateway.base))
                    .bearer_auth(token)
                    .send()
                    .await
                    .unwrap()
                    .error_for_status()
                    .unwrap()
                    .json::<Value>()
                    .await
                    .unwrap();
                if let Some(entry) = queue["requests"].as_array().unwrap().first() {
                    // Pull-request reads use their own per-repository consent
                    // scope (`git_network::PR_READ_OPERATION`).
                    assert_eq!(entry["toolName"], "git.forge-pr-read");
                    break entry["id"].as_str().unwrap().to_owned();
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("pull request read must wait for consent");
        assert!(!marker.exists());
        client
            .post(format!(
                "{}/api/consent/{consent_id}/{action}",
                gateway.base
            ))
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let response = pending.await.unwrap();
        assert_eq!(response.status(), status);
        if status == 200 {
            assert_eq!(
                response.json::<Value>().await.unwrap()["pullRequests"][0]["title"],
                "Stub PR"
            );
        }
    }
    let detail = client
        .get(format!("{endpoint}/7"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(detail["pullRequest"]["body"], "Stub detail");
    let diff = client
        .get(format!("{endpoint}/7/diff"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(diff, json!({"patch":"stub patch", "truncated":false}));
    // Conflict resolution is now native and requires its own write consent (read approval never grants it).
    let resolve_req = client
        .post(format!("{endpoint}/7/resolve-conflicts"))
        .bearer_auth(token)
        .json(&json!({}));
    let pending_resolve = tokio::spawn(async move { resolve_req.send().await.unwrap() });
    let resolve_consent_id = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let queue = client
                .get(format!("{}/api/consent/pending", gateway.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(entry) = queue["requests"].as_array().unwrap().first() {
                assert_ne!(entry["toolName"], "git.forge-pr-read");
                break entry["id"].as_str().unwrap().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("resolve-conflicts must wait for its own consent");
    client
        .post(format!(
            "{}/api/consent/{resolve_consent_id}/reject",
            gateway.base
        ))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let unresolved = pending_resolve.await.unwrap();
    assert!(
        unresolved.status().as_u16() >= 400,
        "rejected resolve-conflicts should fail: {}",
        unresolved.status()
    );
    // Pull-request writes require a separate consent decision (read approval never grants writes).
    let comment_req = client
        .post(format!("{endpoint}/7/comments"))
        .bearer_auth(token)
        .json(&json!({"body":"do not send"}));
    let pending_comment = tokio::spawn(async move { comment_req.send().await.unwrap() });
    let write_consent_id = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let queue = client
                .get(format!("{}/api/consent/pending", gateway.base))
                .bearer_auth(token)
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            if let Some(entry) = queue["requests"].as_array().unwrap().first() {
                assert_ne!(entry["toolName"], "git.forge-pr-read");
                break entry["id"].as_str().unwrap().to_owned();
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("pull request write must wait for its own consent");
    client
        .post(format!(
            "{}/api/consent/{write_consent_id}/reject",
            gateway.base
        ))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let refused = pending_comment.await.unwrap();
    assert_eq!(refused.status(), 502);
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        "list\nview\ndiff\n"
    );
}

#[tokio::test]
async fn repository_strategy_generation_uses_the_owners_model_and_scoped_context() {
    use axum::{Json, Router, http::HeaderMap, routing::post};

    let gateway = Gateway::start();
    let (observed, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let model_base = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = Router::new().route(
        "/v1/chat/completions",
        post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
            observed.send((headers, body)).unwrap();
            Json(json!({"choices":[{"message":{"content":"  # Repository strategy\nRun the test suite.  "}}]}))
        }),
    );
    tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    let url = |path: &str| format!("{}{path}", gateway.base);
    let owner = client
        .post(url("/api/auth/register"))
        .json(&json!({"username":"owner", "password":"owner-pass-123"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let token = owner["access_token"].as_str().unwrap();
    let invite = client
        .post(url("/api/auth/invitations"))
        .bearer_auth(token)
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let other = client.post(url("/api/auth/register"))
        .json(&json!({"username":"other", "password":"other-pass-123", "invitation":invite["invitation"]}))
        .send().await.unwrap().error_for_status().unwrap().json::<Value>().await.unwrap();
    client.patch(url("/api/auth/settings")).bearer_auth(token)
        .json(&json!({"api_keys":{"OPENAI_BASE_URL":model_base, "OPENAI_API_KEY":"test-strategy-key", "OPENAI_MODEL":"strategy-model"}}))
        .send().await.unwrap().error_for_status().unwrap();

    let repo_path = gateway.directory.join("strategy-repo");
    std::fs::create_dir(&repo_path).unwrap();
    std::fs::write(
        repo_path.join("README.md"),
        format!("allowed-readme\n{}beyond-read-limit", "r".repeat(8000)),
    )
    .unwrap();
    std::fs::write(
        gateway.directory.join("outside.md"),
        "outside-repository-content",
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        gateway.directory.join("outside.md"),
        repo_path.join("AGENTS.md"),
    )
    .unwrap();
    client
        .post(url("/api/projects"))
        .bearer_auth(token)
        .json(&json!({"title":"Strategy project", "rootPath":repo_path}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let repo = client
        .post(url("/api/repos"))
        .bearer_auth(token)
        .json(&json!({"name":"Strategy repo", "localPath":repo_path}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let strategy = url(&format!(
        "/api/repos/{}/strategy",
        repo["repo"]["id"].as_str().unwrap()
    ));
    let generate = format!("{strategy}/generate");
    assert_eq!(client.post(&generate).send().await.unwrap().status(), 401);
    assert_eq!(
        client
            .post(&generate)
            .bearer_auth(other["access_token"].as_str().unwrap())
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert!(requests.try_recv().is_err());

    let response = client
        .post(&generate)
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response.json::<Value>().await.unwrap();
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body,
        json!({"strategy":"# Repository strategy\nRun the test suite."})
    );
    let (headers, body) = requests.try_recv().unwrap();
    assert_eq!(headers["authorization"], "Bearer test-strategy-key");
    assert_eq!(body["model"], "strategy-model");
    let prompt = body["messages"][1]["content"].as_str().unwrap();
    assert!(prompt.contains("Strategy repo") && prompt.contains("allowed-readme"));
    assert!(
        !prompt.contains("outside-repository-content") && !prompt.contains("beyond-read-limit")
    );
    let saved = client
        .get(&strategy)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(saved, json!({"strategy":""}));

    // A device-bound row with a coincidentally identical local path has no local context.
    let repo_url = strategy.strip_suffix("/strategy").unwrap();
    client
        .patch(repo_url)
        .bearer_auth(token)
        .json(&json!({"deviceId":"paired-node"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    client
        .post(&generate)
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let (_, body) = requests.try_recv().unwrap();
    let prompt = body["messages"][1]["content"].as_str().unwrap();
    assert!(prompt.contains("sensible default template"));
    assert!(!prompt.contains("allowed-readme"));
}

#[tokio::test]
async fn repository_strategy_generation_supports_ollama_and_requires_a_configured_openai_key() {
    use axum::{Json, Router, http::HeaderMap, routing::post};

    let (observed, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let model = Router::new().route(
        "/api/chat",
        post(
            move |headers: HeaderMap, Json(body): Json<Value>| async move {
                observed.send((headers, body)).unwrap();
                Json(json!({"message":{"content":"# Ollama strategy"}}))
            },
        ),
    );
    tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .unwrap();
    for (provider, expected) in [("ollama", 200), ("openai", 400)] {
        let gateway = Gateway::start_with_environment(
            None,
            &[
                ("LLM_PROVIDER", provider),
                ("OLLAMA_URL", &endpoint),
                ("OLLAMA_MODEL", "fixture-ollama"),
                ("OPENAI_BASE_URL", &endpoint),
            ],
        );
        let owner = client
            .post(format!("{}/api/auth/register", gateway.base))
            .json(&json!({"username":"owner", "password":"owner-pass-123"}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let token = owner["access_token"].as_str().unwrap();
        let local_path = gateway.directory.join("unregistered");
        std::fs::create_dir(&local_path).unwrap();
        std::fs::write(local_path.join("README.md"), "unregistered-readme").unwrap();
        let repo = client
            .post(format!("{}/api/repos", gateway.base))
            .bearer_auth(token)
            .json(&json!({"name":"Strategy repo", "localPath":local_path}))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        let id = repo["repo"]["id"].as_str().unwrap();
        let response = client
            .post(format!("{}/api/repos/{id}/strategy/generate", gateway.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let body = response.json::<Value>().await.unwrap();
        assert_eq!(status, expected, "{body}");
        if provider == "ollama" {
            assert_eq!(body, json!({"strategy":"# Ollama strategy"}));
            let (headers, body) = requests.try_recv().unwrap();
            assert!(!headers.contains_key("authorization"));
            assert_eq!(body["model"], "fixture-ollama");
            assert_eq!(body["stream"], false);
            let prompt = body["messages"][1]["content"].as_str().unwrap();
            assert!(prompt.contains("sensible default template"));
            assert!(!prompt.contains("unregistered-readme"));
        } else {
            assert_eq!(
                body["error"],
                "No API key configured. Set an OpenAI API key in settings."
            );
            assert!(requests.try_recv().is_err());
        }
    }
}
