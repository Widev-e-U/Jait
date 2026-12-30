//! Project filesystem routes through the production binary, confined to the project root.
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
            .join(format!("binary-project-files-{}", uuid::Uuid::new_v4()));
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
            .env("JWT_SECRET", "isolated-repos-secret")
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
async fn project_files_are_confined_and_owned_through_the_binary() {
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
    // The production mount must reject unauthenticated access before dispatching
    // both known and unknown project filesystem paths.
    for path in ["/api/project/list", "/api/project/not-a-route"] {
        let response = client.get(url(path)).send().await.unwrap();
        assert_eq!(response.status(), 401, "{path}");
    }
    let owner = register("owner", None).await;
    let unknown = client
        .get(url("/api/project/not-a-route"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), 404);
    let no_project = client
        .get(url("/api/project/info"))
        .bearer_auth(&owner)
        .send()
        .await
        .unwrap();
    assert_eq!(no_project.status(), 404);
    assert_eq!(
        no_project.json::<Value>().await.unwrap(),
        json!({
            "error": "NO_PROJECT", "message": "No filesystem surface is running"
        })
    );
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

    let work = gateway.directory.join("work");
    std::fs::create_dir_all(work.join("sub")).unwrap();
    std::fs::write(work.join("hello.txt"), "hello needle").unwrap();
    std::fs::write(work.join("sub/inner.txt"), "inner").unwrap();
    std::fs::write(gateway.directory.join("secret.txt"), "outside").unwrap();
    let (status, project) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title":"Files","rootPath": work.to_string_lossy()})),
    )
    .await;
    assert_eq!(status, 201, "{project}");
    let pid = project["id"].as_str().unwrap().to_owned();
    let q = |route: &str, extra: &str| format!("/api/project/{route}?projectId={pid}{extra}");

    let (status, listing) = call(M::GET, q("list", ""), owner.clone(), None).await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(listing["path"], work.to_string_lossy().as_ref());
    assert_eq!(listing["entries"], json!(["hello.txt", "sub/"]));
    let (status, nested) = call(M::GET, q("list", "&path=sub"), owner.clone(), None).await;
    assert_eq!(status, 200, "{nested}");
    assert_eq!(nested, json!({"path":"sub", "entries":["inner.txt"]}));
    let (status, file) = call(M::GET, q("read", "&path=hello.txt"), owner.clone(), None).await;
    assert_eq!(status, 200, "{file}");
    assert_eq!(file["content"], "hello needle");
    #[cfg(any(target_os = "linux", windows))]
    {
        let fixture = work.join("image.SVG");
        std::fs::write(&fixture, b"<svg/>").unwrap();
        let (status, image) = call(
            M::GET,
            q("read", "&path=image.SVG&format=image"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(status, 200, "{image}");
        assert_eq!(image["content"], "data:image/svg+xml;base64,PHN2Zy8+");
        assert_eq!(image["size"], 6);
        assert!(image["modified"].as_str().is_some());
        let (status, body) = call(
            M::GET,
            q("read", "&path=image.SVG&format=image"),
            other.clone(),
            None,
        )
        .await;
        assert_eq!(status, 404, "{body}");
        std::fs::remove_file(fixture).unwrap();
        #[cfg(target_os = "linux")]
        {
            let link = work.join("outside.svg");
            std::os::unix::fs::symlink(gateway.directory.join("secret.txt"), &link).unwrap();
            let (status, body) = call(
                M::GET,
                q("read", "&path=outside.svg&format=image"),
                owner.clone(),
                None,
            )
            .await;
            assert_eq!(status, 400, "{body}");
            assert_eq!(body["error"], "INVALID_PATH");
            std::fs::remove_file(link).unwrap();
        }
        let (status, body) = call(
            M::GET,
            q("read", "&path=hello.txt&format=image"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "UNSUPPORTED_IMAGE");
        let oversized = work.join("large.pdf");
        std::fs::File::create(&oversized)
            .unwrap()
            .set_len(20 * 1024 * 1024 + 1)
            .unwrap();
        let (status, body) = call(
            M::GET,
            q("read", "&path=large.pdf&format=image"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(status, 413, "{body}");
        assert_eq!(body["error"], "IMAGE_TOO_LARGE");
        std::fs::remove_file(oversized).unwrap();
    }
    for route in ["list", "read"] {
        let (status, body) =
            call(M::GET, q(route, "&path=../secret.txt"), owner.clone(), None).await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "INVALID_PATH");
    }

    for (payload, message) in [
        (json!({}), "path is required"),
        (json!({"path": "/some/path"}), "sessionId is required"),
    ] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            owner.clone(),
            Some(payload),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "VALIDATION_ERROR");
        assert_eq!(body["message"], message);
    }

    let (status, session) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, 201, "{session}");
    let session_id = session["id"].as_str().unwrap();
    for (token, sid) in [(owner.clone(), "missing"), (other.clone(), session_id)] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            token,
            Some(json!({"path": work.to_string_lossy(), "sessionId": sid})),
        )
        .await;
        assert_eq!(status, 404, "{body}");
    }
    // Session authorization must precede filesystem metadata checks: a caller
    // cannot distinguish an existing file from a missing path using another
    // user's session.
    for path in [work.join("hello.txt"), work.join("absent")] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            other.clone(),
            Some(json!({"path": path.to_string_lossy(), "sessionId": session_id})),
        )
        .await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(body["error"], "NOT_FOUND");
    }
    for (path, expected) in [
        (work.join("absent"), "PATH_NOT_FOUND"),
        (work.join("hello.txt"), "NOT_A_DIRECTORY"),
    ] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            owner.clone(),
            Some(json!({"path": path.to_string_lossy(), "sessionId": session_id})),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], expected);
    }
    // Malformed node selectors must not fall back to gateway-local metadata.
    for node in [json!(42), json!(false), json!({"id": "remote"})] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            owner.clone(),
            Some(json!({"path": work.join("absent").to_string_lossy(), "sessionId": session_id, "nodeId": node})),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert_eq!(body["error"], "VALIDATION_ERROR");
        assert_eq!(body["message"], "nodeId must be a string");
    }
    // A remote path must not be checked against the gateway filesystem, even
    // when the same path happens to name a local file or directory.
    for path in [work.join("absent"), work.join("hello.txt"), work.clone()] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            owner.clone(),
            Some(json!({"path": path.to_string_lossy(), "sessionId": session_id, "nodeId": "remote"})),
        )
        .await;
        assert_eq!(status, 501, "{body}");
        assert_eq!(body["error"], "NOT_IMPLEMENTED");
    }
    // A valid path/session open starts the session's own filesystem surface. A
    // payload that also names a project follows the same lifecycle, and each open
    // replaces the session's previous surface.
    let work_path = work.to_string_lossy().into_owned();
    let mut surface_ids = Vec::new();
    for payload in [
        json!({"path": work_path, "sessionId": session_id}),
        json!({"projectId": pid, "path": work_path, "sessionId": session_id}),
    ] {
        let (status, body) = call(
            M::POST,
            "/api/project/open".into(),
            owner.clone(),
            Some(payload),
        )
        .await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["projectRoot"], work_path, "{body}");
        assert_eq!(body["nodeId"], "gateway", "{body}");
        assert_eq!(body["panelOpen"], false, "{body}");
        // The session has no project of its own, so the response names none.
        assert!(body["projectId"].is_null(), "{body}");
        surface_ids.push(body["surfaceId"].as_str().unwrap().to_owned());
    }
    let (first, current) = (surface_ids[0].clone(), surface_ids[1].clone());
    assert_ne!(first, current);
    // The replaced surface is gone; the current one serves its owner only.
    let (status, body) = call(
        M::GET,
        format!("/api/project/list?surfaceId={first}&path="),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"], "NO_PROJECT");
    let (status, listing) = call(
        M::GET,
        format!("/api/project/list?surfaceId={current}&path="),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{listing}");
    assert_eq!(listing["path"], work_path);
    assert_eq!(listing["entries"], json!(["hello.txt", "sub/"]));
    let (status, body) = call(
        M::GET,
        format!("/api/project/list?surfaceId={current}&path="),
        other.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"], "NO_PROJECT");
    let (status, file) = call(
        M::GET,
        format!("/api/project/read?surfaceId={current}&path=hello.txt"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{file}");
    assert_eq!(file["content"], "hello needle");
    let (status, body) = call(
        M::GET,
        format!("/api/project/read?surfaceId={current}&path=../secret.txt"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"], "INVALID_PATH");
    // The session records the panel for the surface it started.
    let (status, session_state) = call(
        M::GET,
        format!("/api/sessions/{session_id}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{session_state}");
    assert_eq!(
        session_state["project.panel"]["surfaceId"], current,
        "{session_state}"
    );
    assert_eq!(
        session_state["project.panel"]["remotePath"], work_path,
        "{session_state}"
    );

    // Another user cannot resolve the project: no root, no access.
    let (status, body) = call(M::GET, q("list", ""), other.clone(), None).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = call(M::GET, q("info", ""), other.clone(), None).await;
    assert_eq!(status, 404, "{body}");
    let (status, body) = call(
        M::POST,
        "/api/project/open".into(),
        other.clone(),
        Some(json!({"projectId": pid})),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    let (status, state) = call(
        M::GET,
        format!("/api/projects/{pid}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    assert!(state.get("project.ui").is_none(), "{state}");
    let (status, body) = call(
        M::POST,
        "/api/project/write".into(),
        other.clone(),
        Some(json!({"projectId": pid, "path":"x.txt","content":"no"})),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert!(!work.join("x.txt").exists());

    // Legacy project opens still report a missing root after it disappears.
    let vanished = work.join("vanished-project");
    std::fs::create_dir(&vanished).unwrap();
    let (status, vanished_project) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title": "Vanished", "rootPath": vanished.to_string_lossy()})),
    )
    .await;
    assert_eq!(status, 201, "{vanished_project}");
    std::fs::remove_dir(&vanished).unwrap();
    let (status, body) = call(
        M::POST,
        "/api/project/open".into(),
        owner.clone(),
        Some(json!({"projectId": vanished_project["id"]})),
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"], "NO_PROJECT");

    // A remote project's coincidentally existing local path must never be opened locally.
    let (status, remote) = call(
        M::POST,
        "/api/projects".into(),
        owner.clone(),
        Some(json!({"title":"Remote", "rootPath": work.to_string_lossy(), "nodeId":"remote-node"})),
    )
    .await;
    assert_eq!(status, 201, "{remote}");
    let remote_id = remote["id"].as_str().unwrap();
    let (status, body) = call(
        M::POST,
        "/api/project/open".into(),
        owner.clone(),
        Some(json!({"projectId": remote_id})),
    )
    .await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["error"], "NODE_OFFLINE");
    for route in ["list", "read", "download", "stat", "backup", "search"] {
        let (status, body) = call(
            M::GET,
            format!("/api/project/{route}?projectId={remote_id}&path=hello.txt&query=hello"),
            owner.clone(),
            None,
        )
        .await;
        assert_eq!(status, 400, "{route}: {body}");
        assert_eq!(body["error"], "NODE_OFFLINE", "{route}");
    }
    // An explicit surface is independently authorized, even when the selected
    // project root belongs to a remote node.
    let (status, body) = call(
        M::GET,
        format!("/api/project/search?projectId={remote_id}&surfaceId=missing&query=hello"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 404, "{body}");
    assert_eq!(body["error"], "NO_PROJECT");
    for route in [
        "write",
        "delete",
        "rename",
        "move",
        "create-file",
        "create-directory",
        "undo",
        "undo-all",
        "apply-diff",
        "reveal",
    ] {
        let (status, body) = call(
            M::POST,
            format!("/api/project/{route}"),
            owner.clone(),
            Some(
                json!({"projectId": remote_id, "path": "hello.txt", "content": "remote overwrite"}),
            ),
        )
        .await;
        assert_eq!(status, 400, "{route}: {body}");
        assert_eq!(body["error"], "NODE_OFFLINE", "{route}");
    }
    assert_eq!(
        std::fs::read_to_string(work.join("hello.txt")).unwrap(),
        "hello needle"
    );
    let (status, state) = call(
        M::GET,
        format!("/api/projects/{remote_id}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    assert!(state.get("project.ui").is_none(), "{state}");

    // Info, open, list, stat, read.
    let (status, info) = call(M::GET, q("info", ""), owner.clone(), None).await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(info["open"], true);
    let (status, body) = call(
        M::PATCH,
        format!("/api/projects/{pid}/state"),
        owner.clone(),
        Some(json!({"project.ui": {"tabs": ["hello.txt"], "panel": {"width": 320}}})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, body) = call(
        M::POST,
        "/api/project/open".into(),
        owner.clone(),
        Some(json!({"projectId": pid})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, state) = call(
        M::GET,
        format!("/api/projects/{pid}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["project.ui"]["tabs"], json!(["hello.txt"]));
    assert_eq!(
        state["project.ui"]["panel"],
        json!({"width": 320, "open": true})
    );
    // A session bound to the project mirrors its panel into project UI state and keeps
    // the saved tabs. An explicit openPanel overrides the saved panel preference.
    let (status, linked) = call(
        M::POST,
        "/api/sessions".into(),
        owner.clone(),
        Some(json!({"projectId": pid})),
    )
    .await;
    assert_eq!(status, 201, "{linked}");
    let linked_id = linked["id"].as_str().unwrap().to_owned();
    let (status, body) = call(
        M::POST,
        "/api/project/open".into(),
        owner.clone(),
        Some(json!({"path": work_path, "sessionId": linked_id, "openPanel": false})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["projectId"], pid, "{body}");
    assert_eq!(body["panelOpen"], false, "{body}");
    let linked_surface = body["surfaceId"].as_str().unwrap().to_owned();
    let (status, state) = call(
        M::GET,
        format!("/api/projects/{pid}/state"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{state}");
    assert_eq!(state["project.ui"]["tabs"], json!(["hello.txt"]), "{state}");
    assert_eq!(state["project.ui"]["panel"]["open"], false, "{state}");
    assert_eq!(
        state["project.ui"]["panel"]["surfaceId"], linked_surface,
        "{state}"
    );
    assert_eq!(state["project.ui"]["panel"]["nodeId"], "gateway", "{state}");
    // Without openPanel the saved preference (closed) decides.
    let (status, body) = call(
        M::POST,
        "/api/project/open".into(),
        owner.clone(),
        Some(json!({"path": work_path, "sessionId": linked_id})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["panelOpen"], false, "{body}");
    let (status, list) = call(M::GET, q("list", ""), owner.clone(), None).await;
    assert_eq!(status, 200, "{list}");
    assert!(list.to_string().contains("hello.txt"), "{list}");
    let (status, stat) = call(M::GET, q("stat", "&path=hello.txt"), owner.clone(), None).await;
    assert_eq!(status, 200, "{stat}");
    assert_eq!(stat["isFile"], true);
    let (status, read) = call(M::GET, q("read", "&path=hello.txt"), owner.clone(), None).await;
    assert_eq!(status, 200, "{read}");
    assert_eq!(read["content"], "hello needle");
    let (status, _) = call(
        M::GET,
        q("read", "&path=../secret.txt"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 400);
    let (status, _) = call(
        M::GET,
        q("download", "&path=../secret.txt"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = call(
        M::GET,
        q("download", "&path=hello.txt"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200);
    let (status, found) = call(
        M::GET,
        q("search", "&query=needle&mode=content"),
        owner.clone(),
        None,
    )
    .await;
    assert_eq!(status, 200, "{found}");
    assert!(found.to_string().contains("hello.txt"), "{found}");

    // Write, backup, undo, apply-diff.
    let write = |path: &str, content: &str| {
        Some(json!({"projectId": pid, "path": path, "content": content}))
    };
    let (status, body) = call(
        M::POST,
        "/api/project/write".into(),
        owner.clone(),
        write("hello.txt", "changed"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        std::fs::read_to_string(work.join("hello.txt")).unwrap(),
        "changed"
    );
    let (status, backup) = call(M::GET, q("backup", "&path=hello.txt"), owner.clone(), None).await;
    assert_eq!(status, 200, "{backup}");
    assert_eq!(backup["originalContent"], "hello needle");
    for (route, request) in [
        ("undo", json!({"projectId": pid, "path":"hello.txt"})),
        ("undo-all", json!({"projectId": pid, "paths":["hello.txt"]})),
    ] {
        let (status, body) = call(
            M::POST,
            format!("/api/project/{route}"),
            other.clone(),
            Some(request),
        )
        .await;
        assert_eq!(status, 404, "{body}");
        assert_eq!(
            std::fs::read_to_string(work.join("hello.txt")).unwrap(),
            "changed"
        );
    }
    let (status, body) = call(
        M::POST,
        "/api/project/undo".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"hello.txt"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        std::fs::read_to_string(work.join("hello.txt")).unwrap(),
        "hello needle"
    );
    let (status, _) = call(
        M::POST,
        "/api/project/write".into(),
        owner.clone(),
        write("hello.txt", "v2"),
    )
    .await;
    assert_eq!(status, 200);
    let (status, body) = call(
        M::POST,
        "/api/project/undo-all".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "paths":["hello.txt"]})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        std::fs::read_to_string(work.join("hello.txt")).unwrap(),
        "hello needle"
    );
    let (status, body) = call(
        M::POST,
        "/api/project/apply-diff".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"hello.txt", "content":"applied"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        std::fs::read_to_string(work.join("hello.txt")).unwrap(),
        "applied"
    );

    // Path confinement on every mutation.
    let (status, _) = call(
        M::POST,
        "/api/project/write".into(),
        owner.clone(),
        write("../escape.txt", "x"),
    )
    .await;
    assert_eq!(status, 400);
    assert!(!gateway.directory.join("escape.txt").exists());
    let (status, _) = call(
        M::POST,
        "/api/project/delete".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"../secret.txt"})),
    )
    .await;
    assert_eq!(status, 400);
    assert!(gateway.directory.join("secret.txt").exists());
    let (status, _) = call(
        M::POST,
        "/api/project/delete".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"."})),
    )
    .await;
    assert_eq!(status, 400);
    assert!(work.exists());

    // Create, rename, move, delete.
    let (status, body) = call(
        M::POST,
        "/api/project/create-file".into(),
        owner.clone(),
        write("new.txt", "fresh"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, _) = call(
        M::POST,
        "/api/project/create-file".into(),
        owner.clone(),
        write("new.txt", "again"),
    )
    .await;
    assert_eq!(status, 400);
    let (status, body) = call(
        M::POST,
        "/api/project/create-directory".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"made"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(work.join("made").is_dir());
    let (status, body) = call(
        M::POST,
        "/api/project/rename".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"new.txt","name":"renamed.txt"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let (status, _) = call(
        M::POST,
        "/api/project/rename".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"renamed.txt","name":"../out.txt"})),
    )
    .await;
    assert_eq!(status, 400);
    let (status, body) = call(
        M::POST,
        "/api/project/move".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"renamed.txt","directory":"made"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(work.join("made/renamed.txt").is_file());
    let (status, body) = call(
        M::POST,
        "/api/project/delete".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"made"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert!(!work.join("made").exists());
    let (status, body) = call(
        M::POST,
        "/api/project/reveal".into(),
        owner.clone(),
        Some(json!({"projectId": pid, "path":"hello.txt"})),
    )
    .await;
    assert_eq!(status, 200, "{body}");
}

struct OpenWorkspace {
    gateway: Gateway,
    client: reqwest::Client,
    token: String,
    surface_id: String,
    root: PathBuf,
}

impl OpenWorkspace {
    async fn start() -> Self {
        let gateway = Gateway::start();
        let root = gateway.directory.join("work");
        std::fs::create_dir(&root).unwrap();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap();
        let registration = expect_json(
            client
                .post(format!("{}/api/auth/register", gateway.base))
                .json(&json!({"username":"owner", "password":"owner-pass-123"})),
            200,
        )
        .await;
        let token = registration["access_token"].as_str().unwrap().to_owned();
        let session = expect_json(
            client
                .post(format!("{}/api/sessions", gateway.base))
                .bearer_auth(&token)
                .json(&json!({})),
            201,
        )
        .await;
        let open = expect_json(
            client
                .post(format!("{}/api/project/open", gateway.base))
                .bearer_auth(&token)
                .json(&json!({"path": root, "sessionId": session["id"]})),
            200,
        )
        .await;
        let surface_id = open["surfaceId"].as_str().unwrap().to_owned();
        Self {
            gateway,
            client,
            token,
            surface_id,
            root,
        }
    }

    fn get(&self, route: &str, query: &[(&str, &str)]) -> reqwest::RequestBuilder {
        self.client
            .get(format!("{}/api/project/{route}", self.gateway.base))
            .bearer_auth(&self.token)
            .query(&[("surfaceId", self.surface_id.as_str())])
            .query(query)
    }

    fn post(&self, route: &str, mut body: Value) -> reqwest::RequestBuilder {
        body["surfaceId"] = json!(self.surface_id);
        self.client
            .post(format!("{}/api/project/{route}", self.gateway.base))
            .bearer_auth(&self.token)
            .json(&body)
    }
}

async fn expect_json(request: reqwest::RequestBuilder, expected_status: u16) -> Value {
    let response = request.send().await.unwrap();
    let status = response.status();
    let url = response.url().clone();
    let body = response.text().await.unwrap();
    assert_eq!(status, expected_status, "{url}\n{body}");
    serde_json::from_str(&body).unwrap_or_else(|error| panic!("{url}: {error}\n{body}"))
}

#[tokio::test]
async fn project_panel_creates_and_reads_a_nested_unicode_file() {
    let workspace = OpenWorkspace::start().await;
    let path = "release notes/café #1 + review.txt";
    let content = "Café handoff\nReady for review.\n";
    let created = expect_json(
        workspace.post("create-file", json!({"path": path, "content": content})),
        200,
    )
    .await;
    assert_eq!(created["path"], path);
    let tree = expect_json(workspace.get("list", &[("path", "release notes")]), 200).await;
    assert_eq!(
        tree,
        json!({"path": "release notes", "entries": ["café #1 + review.txt"]})
    );
    let stat = expect_json(workspace.get("stat", &[("path", path)]), 200).await;
    assert_eq!(stat["path"], path);
    assert_eq!(stat["isFile"], true);
    assert_eq!(stat["isDirectory"], false);
    assert_eq!(stat["size"], content.len());
    assert_eq!(
        expect_json(workspace.get("read", &[("path", path)]), 200).await,
        json!({"path": path, "content": content})
    );
}

#[tokio::test]
async fn project_panel_download_preserves_bytes_and_decodes_the_selected_path() {
    let workspace = OpenWorkspace::start().await;
    let path = "exports/café + #1 & draft (final).bin";
    let bytes = b"\x00\xff\x80draft\r\n";
    std::fs::create_dir(workspace.root.join("exports")).unwrap();
    std::fs::write(workspace.root.join(path), bytes).unwrap();
    let response = workspace
        .get("download", &[("path", path)])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let headers = response.headers();
    assert_eq!(headers["content-type"], "application/octet-stream");
    assert_eq!(
        headers["content-disposition"],
        "attachment; filename=\"download\"; filename*=UTF-8''caf%C3%A9%20%2B%20%231%20%26%20draft%20%28final%29.bin"
    );
    assert_eq!(headers["cache-control"], "no-store");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(response.bytes().await.unwrap().as_ref(), bytes);
}

#[tokio::test]
async fn project_panel_download_reports_empty_missing_directory_and_oversized_paths() {
    let workspace = OpenWorkspace::start().await;
    std::fs::create_dir(workspace.root.join("exports")).unwrap();
    std::fs::File::create(workspace.root.join("exports/oversized.bin"))
        .unwrap()
        .set_len(50 * 1024 * 1024 + 1)
        .unwrap();

    for (path, status, code) in [
        ("", 400, "VALIDATION_ERROR"),
        ("exports/missing.bin", 400, "DOWNLOAD_FAILED"),
        ("exports", 400, "NOT_A_FILE"),
        ("exports/oversized.bin", 413, "FILE_TOO_LARGE"),
    ] {
        let error = expect_json(workspace.get("download", &[("path", path)]), status).await;
        assert_eq!(error["error"], code, "{path}: {error}");
    }
}

#[tokio::test]
async fn project_panel_undo_restores_the_original_across_repeated_edits() {
    let workspace = OpenWorkspace::start().await;
    let path = "handoff.md";
    std::fs::write(workspace.root.join(path), "original\n").unwrap();
    for draft in ["first draft\n", "revised draft\n"] {
        expect_json(
            workspace.post("write", json!({"path": path, "content": draft})),
            200,
        )
        .await;
    }
    assert_eq!(
        expect_json(workspace.get("backup", &[("path", path)]), 200).await,
        json!({
            "path": path,
            "originalContent": "original\n",
            "currentContent": "revised draft\n",
            "hasBackup": true
        })
    );
    expect_json(workspace.post("undo", json!({"path": path})), 200).await;
    assert_eq!(
        expect_json(workspace.get("read", &[("path", path)]), 200).await["content"],
        "original\n"
    );
    assert_eq!(
        expect_json(workspace.get("backup", &[("path", path)]), 404).await["error"],
        "NO_BACKUP"
    );
}

#[tokio::test]
async fn project_panel_undo_all_restores_old_files_and_removes_new_drafts() {
    let workspace = OpenWorkspace::start().await;
    std::fs::write(workspace.root.join("outline.md"), "Approved outline").unwrap();
    std::fs::write(workspace.root.join("agenda.md"), "Unchanged agenda").unwrap();
    for (path, content) in [("outline.md", "Edited outline"), ("draft.md", "New draft")] {
        expect_json(
            workspace.post("write", json!({"path": path, "content": content})),
            200,
        )
        .await;
    }
    let draft = expect_json(workspace.get("backup", &[("path", "draft.md")]), 200).await;
    assert_eq!(draft["hasBackup"], true);
    assert_eq!(draft["originalContent"], Value::Null);
    let restored = expect_json(
        workspace.post(
            "undo-all",
            json!({"paths": ["draft.md", "agenda.md", "outline.md"]}),
        ),
        200,
    )
    .await;
    assert_eq!(
        restored,
        json!({"ok": true, "results": [
            {"path": "draft.md", "restored": true},
            {"path": "agenda.md", "restored": false},
            {"path": "outline.md", "restored": true}
        ]})
    );
    assert!(!workspace.root.join("draft.md").exists());
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("outline.md")).unwrap(),
        "Approved outline"
    );
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("agenda.md")).unwrap(),
        "Unchanged agenda"
    );
}

#[tokio::test]
async fn project_panel_recovery_preserves_files_changed_after_the_gateway_edit() {
    let workspace = OpenWorkspace::start().await;
    for path in ["changed.md", "deleted.md", "safe.md"] {
        std::fs::write(workspace.root.join(path), "Original").unwrap();
    }
    for path in [
        "changed.md",
        "deleted.md",
        "safe.md",
        "draft.md",
        "removed-draft.md",
    ] {
        expect_json(
            workspace.post("write", json!({"path": path, "content": "Gateway edit"})),
            200,
        )
        .await;
    }
    std::fs::write(workspace.root.join("changed.md"), "Another edit").unwrap();
    std::fs::write(
        workspace.root.join("draft.md"),
        "Gateway edit with a later addition",
    )
    .unwrap();
    std::fs::remove_file(workspace.root.join("deleted.md")).unwrap();
    std::fs::remove_file(workspace.root.join("removed-draft.md")).unwrap();

    let current = expect_json(
        workspace.post(
            "write",
            json!({"path": "changed.md", "content": "Second edit"}),
        ),
        409,
    )
    .await;
    assert_eq!(current["error"], "FILE_CHANGED");
    for path in ["changed.md", "deleted.md", "draft.md"] {
        let conflict = expect_json(workspace.post("undo", json!({"path": path})), 409).await;
        assert_eq!(conflict["error"], "FILE_CHANGED");
    }

    let result = expect_json(
        workspace.post(
            "undo-all",
            json!({"paths": ["changed.md", "deleted.md", "safe.md", "draft.md", "removed-draft.md"]}),
        ),
        200,
    )
    .await;
    let results = result["results"].as_array().unwrap();
    assert_eq!(results.len(), 5);
    for position in [0, 1, 3] {
        assert_eq!(results[position]["restored"], false);
        assert_eq!(results[position]["error"], "FILE_CHANGED");
    }
    for position in [2, 4] {
        assert_eq!(results[position]["restored"], true);
    }
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("changed.md")).unwrap(),
        "Another edit"
    );
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("draft.md")).unwrap(),
        "Gateway edit with a later addition"
    );
    assert!(!workspace.root.join("deleted.md").exists());
    assert!(!workspace.root.join("removed-draft.md").exists());
    assert_eq!(
        std::fs::read_to_string(workspace.root.join("safe.md")).unwrap(),
        "Original"
    );
    let retained = expect_json(workspace.get("backup", &[("path", "changed.md")]), 200).await;
    assert_eq!(retained["originalContent"], "Original");
    assert_eq!(retained["currentContent"], "Another edit");
    assert_eq!(
        expect_json(
            workspace.get("backup", &[("path", "removed-draft.md")]),
            404
        )
        .await["error"],
        "NO_BACKUP"
    );

    let changed = workspace.root.join("changed.md");
    std::fs::write(&changed, b"\xff").unwrap();
    let conflict = expect_json(workspace.post("undo", json!({"path": "changed.md"})), 409).await;
    assert_eq!(conflict["error"], "FILE_CHANGED");
    assert_eq!(std::fs::read(&changed).unwrap(), b"\xff");
    assert_eq!(
        expect_json(workspace.get("backup", &[("path", "changed.md")]), 200).await["originalContent"],
        "Original"
    );
}

#[tokio::test]
async fn project_panel_accepting_a_diff_starts_a_new_undo_baseline() {
    let workspace = OpenWorkspace::start().await;
    let path = "outline.md";
    std::fs::write(workspace.root.join(path), "Original outline").unwrap();
    expect_json(
        workspace.post(
            "write",
            json!({"path": path, "content": "Suggested outline"}),
        ),
        200,
    )
    .await;
    expect_json(
        workspace.post(
            "apply-diff",
            json!({"path": path, "content": "Accepted outline"}),
        ),
        200,
    )
    .await;
    assert_eq!(
        expect_json(workspace.post("undo", json!({"path": path})), 404).await["error"],
        "NO_BACKUP"
    );
    expect_json(
        workspace.post("write", json!({"path": path, "content": "Later edit"})),
        200,
    )
    .await;
    expect_json(workspace.post("undo", json!({"path": path})), 200).await;
    assert_eq!(
        expect_json(workspace.get("read", &[("path", path)]), 200).await["content"],
        "Accepted outline"
    );
}

#[tokio::test]
async fn project_panel_content_search_can_include_ignored_files() {
    let workspace = OpenWorkspace::start().await;
    std::fs::write(workspace.root.join(".ignore"), "scratch.txt\n").unwrap();
    std::fs::write(
        workspace.root.join("notes.md"),
        "Heading\nHandoff checklist\n",
    )
    .unwrap();
    std::fs::write(
        workspace.root.join("scratch.txt"),
        "Draft handoff checklist\n",
    )
    .unwrap();
    let query = [("mode", "content"), ("query", "handoff checklist")];
    let ordinary = expect_json(workspace.get("search", &query), 200).await;
    let notes_match = json!({"file": "notes.md", "line": 2, "content": "Handoff checklist"});
    assert_eq!(ordinary["query"], "handoff checklist");
    assert_eq!(ordinary["mode"], "content");
    assert_eq!(ordinary["matches"], json!([notes_match]));

    let expanded = expect_json(
        workspace
            .get("search", &query)
            .query(&[("includeIgnoredFiles", "true")]),
        200,
    )
    .await;
    let matches = expanded["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 2, "{expanded}");
    assert!(matches.contains(&notes_match), "{expanded}");
    assert!(
        matches.contains(
            &json!({"file": "scratch.txt", "line": 1, "content": "Draft handoff checklist"})
        ),
        "{expanded}"
    );
}
