use super::*;
use crate::{
    runtime::{browser_tools::BrowserTools, preview_chat},
    security::consent_executor::{
        ExecutionOrigin, RuntimeMode, ToolDispatchPermit, ToolExecutionContext,
    },
    services::{
        browser_profiles::BrowserProfiles,
        projects::{CreateProject, ProjectService},
        sessions::{CreateSession, SessionService},
        users::UserService,
    },
};
use std::fs;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        // Keep the entire per-session Unix socket path below the platform limit.
        let id = uuid::Uuid::new_v4().simple().to_string();
        let base = std::env::var_os("JAIT_PREVIEW_TEST_ARTIFACTS")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.jait/artifacts/disposable")
            });
        fs::create_dir_all(&base).unwrap();
        let path = base
            .canonicalize()
            .unwrap()
            .join(format!("pb-{}", &id[..12]));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Exercise the post-consent tools, actual Docker command builder and CDP pipe.
// The fixture simulates the private control pipe without running a project or contacting a site.
#[tokio::test]
async fn public_browser_opens_once_reuses_the_pipe_and_honors_takeover() {
    const FIRST: &str = "https://public.example.test/start";
    const SECOND: &str = "https://public.example.test/next";
    const OTHER: &str = "https://another.example.test/";
    let fixture = Fixture::new();
    let state = &fixture.0;
    let project_root = state.join("project");
    fs::create_dir(&project_root).unwrap();
    let db = rusqlite::Connection::open_in_memory().unwrap();
    crate::db::migrate_database(&db).unwrap();
    let owner = UserService::new(&db)
        .create_user_with_hash("browser-owner", "fixture")
        .unwrap();
    let root = project_root.to_str().unwrap();
    let project = ProjectService::new(&db)
        .create(CreateProject {
            user_id: Some(owner.id.clone()),
            title: Some("Browser fixture".into()),
            root_path: Some(root.into()),
            node_id: Some("gateway".into()),
            ..Default::default()
        })
        .unwrap();
    let private = SessionService::new(&db)
        .create(CreateSession {
            user_id: Some(owner.id.clone()),
            project_id: Some(project.id.clone()),
            project_path: Some(root.into()),
            metadata: Some([("secretSafe".into(), json!(true))].into_iter().collect()),
            ..Default::default()
        })
        .unwrap();
    let session = SessionService::new(&db)
        .create(CreateSession {
            user_id: Some(owner.id.clone()),
            project_id: Some(project.id),
            project_path: Some(root.into()),
            ..Default::default()
        })
        .unwrap();
    let ctx = ToolExecutionContext {
        user_id: owner.id,
        session_id: session.id,
        action_id: "approved-open".into(),
        project_root,
        origin: ExecutionOrigin::Agent,
        runtime_mode: RuntimeMode::Guarded,
        cancellation: Default::default(),
        on_output: None,
        on_nested_event: None,
    };
    let auth = AuthState::new(db, "public-browser-fixture".repeat(2)).unwrap();
    let executable =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-managed-preview-docker.py");
    let config = ManagedPreviewConfig::new(state, &executable, &state.join("fake.sock")).unwrap();
    let hub = Arc::new(Mutex::new(None));
    let (routes, _, runtime) = preview_routes_with_host(
        auth.clone(),
        ConsentManager::default(),
        Default::default(),
        Default::default(),
        hub.clone(),
        Some(config),
    );
    let tools = BrowserTools::new(BrowserProfiles::new(state), auth.worker());
    tools.attach(&runtime, Default::default());
    tools.attach_preview_tools(preview_chat::new(
        routes,
        auth.clone(),
        Arc::downgrade(&hub),
    ));

    let private_ctx = ToolExecutionContext {
        session_id: private.id,
        ..ctx.clone()
    };
    let blocked = tools
        .execute("browser.open", json!({"url": FIRST}), &private_ctx)
        .await;
    assert_eq!(blocked["ok"], false, "{blocked}");
    assert!(blocked.get("data").is_none());
    assert!(!state.join("page-attachments").exists());

    let opened = tools
        .execute("browser.open", json!({"url": FIRST}), &ctx)
        .await;
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(opened["data"]["documentUrl"], FIRST);
    assert_eq!(opened["data"]["title"], "Fixture page");
    let browser = opened["data"]["browserId"].as_str().unwrap();
    assert_eq!(opened["data"]["browserSession"]["publicBrowser"], true);
    assert_eq!(
        opened["data"]["browserSession"]["sessionId"],
        ctx.session_id
    );
    // The chat panel gets the live viewer from the owner's authenticated
    // session. The tool result only carries a page URL and a session hint.
    let owner_request = |operation| {
        runtime.clone().handle(
            PreviewCall {
                owner_id: ctx.user_id.clone(),
                session_id: ctx.session_id.clone(),
                operation,
            },
            ProcessCancellation::default(),
        )
    };
    let PreviewReply::Value(live) = owner_request(PreviewOperation::Session).await.unwrap() else {
        panic!("missing owner session");
    };
    assert_eq!(live["status"], "ready");
    assert_eq!(live["sessionId"], ctx.session_id);
    assert_eq!(live["browserId"], browser);
    assert_eq!(live["publicBrowser"], true);
    assert_eq!(live["sharedWithAgent"], true);
    assert_eq!(live["metrics"]["url"], FIRST);
    assert_eq!(live["url"], live["remoteBrowser"]["novncUrl"]);
    let handle = browser
        .strip_prefix("preview-")
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert_eq!(
        live["url"],
        format!("/noVNC/vnc_lite.html?path=api/live-view/{handle}/websockify")
    );
    assert!(!opened.to_string().contains("websockify"));
    assert!(matches!(
        owner_request(PreviewOperation::Restart).await,
        Ok(PreviewReply::Value(Value::Null))
    ));

    let network = tools
        .execute("browser.network", json!({"includeBodies":false}), &ctx)
        .await;
    assert_eq!(network["data"]["entries"][0]["url"], FIRST, "{network}");
    assert!(!network.to_string().contains("token=private"));
    let PreviewReply::Value(logs) = runtime
        .tool_capture(&ctx.user_id, &ctx.session_id, None)
        .await
    else {
        panic!("missing public browser logs");
    };
    assert!(
        logs["browserEvents"]
            .to_string()
            .contains("shared fixture event"),
        "{logs}"
    );
    assert_eq!(logs["browserEvents"][0]["url"], FIRST);
    assert!(!logs.to_string().contains("token=private"));
    for rejected in [
        json!({"url":"https://127.0.0.1/"}),
        json!({"url":"http://169.254.169.254/"}),
        json!({"url":"https://wrong:credentials@example.test/"}),
        json!({"url":SECOND,"browserId":"wrong-viewer"}),
    ] {
        let response = tools.execute("browser.open", rejected, &ctx).await;
        assert_eq!(response["ok"], false, "{response}");
    }
    let reviewer = tools.browser_action_reviewer();
    let expression = json!({"expression":"document.title", "browserId":browser});
    let stale_review = reviewer("browser.eval", &expression, &ctx).await.unwrap();
    assert_eq!(stale_review.preview["url"], FIRST);
    assert_eq!(stale_review.preview["expression"], "document.title");
    let permit = || {
        let capacity = Arc::new(tokio::sync::Semaphore::new(1))
            .try_acquire_owned()
            .unwrap();
        ToolDispatchPermit::new(Arc::new(capacity), None)
    };
    let next = tools
        .execute(
            "browser.navigate",
            json!({"url": SECOND, "browserId": browser}),
            &ctx,
        )
        .await;
    assert_eq!(next["ok"], true, "{next}");
    assert_eq!(next["data"]["browserId"], browser);
    assert_eq!(next["data"]["documentUrl"], SECOND);
    let stale_result = (stale_review.effect)("browser.eval", &expression, &ctx, permit())
        .await
        .unwrap();
    assert!(!stale_result.ok);
    assert!(!state.join("public-evaluated").exists());
    let review = reviewer("browser.eval", &expression, &ctx).await.unwrap();
    assert_eq!(review.preview["url"], SECOND);
    let result = (review.effect)("browser.eval", &expression, &ctx, permit())
        .await
        .unwrap();
    assert!(result.ok);
    assert_eq!(result.data.unwrap()["result"]["value"], "Fixture page");
    assert!(state.join("public-evaluated").exists());
    let scrolled = tools
        .execute("browser.scroll", json!({"x":0,"y":125}), &ctx)
        .await;
    assert_eq!(scrolled["data"]["scrollPosition"]["y"], 125, "{scrolled}");

    let password =
        json!({"browserId":browser,"selector":"#fixture-password","password":" fixture value "});
    let filled = tools.execute("browser.type", password.clone(), &ctx).await;
    assert_eq!(filled["ok"], true, "{filled}");
    assert_eq!(
        filled["data"]["actionResult"],
        json!({"selector":"#fixture-password"})
    );
    assert!(!filled.to_string().contains("fixture value"));
    let mut invalid = password.clone();
    invalid["text"] = json!("ordinary text");
    assert_eq!(
        tools.execute("browser.type", invalid, &ctx).await["ok"],
        false
    );

    let share = |shared_with_agent| owner_request(PreviewOperation::Share { shared_with_agent });
    // Retrying the current share state preserves the grant and eligibility
    // for a separately reviewed evaluation until the first private takeover.
    let click = json!({"browserId":browser,"selector":"#save-draft"});
    let reviewed = reviewer("browser.click", &click, &ctx).await.unwrap();
    assert_eq!(reviewed.preview["action"], "Save draft");
    assert!(!state.join("public-clicked").exists());
    share(true).await.unwrap();
    assert!(reviewer("browser.eval", &expression, &ctx).await.is_some());
    let clicked = (reviewed.effect)("browser.click", &click, &ctx, permit())
        .await
        .unwrap();
    assert!(clicked.ok, "{}", clicked.message);
    assert_eq!(clicked.data.unwrap()["documentUrl"], SECOND);
    assert!(state.join("public-clicked").exists());
    let stale_click = reviewer("browser.click", &click, &ctx).await.unwrap();
    let PreviewReply::Value(taken) = share(false).await.unwrap() else {
        panic!("missing private viewer");
    };
    assert_eq!(taken["publicBrowser"], true);
    assert_eq!(taken["sharedWithAgent"], false);
    assert_eq!(taken["url"], live["url"]);
    for (name, args) in [
        ("browser.snapshot", json!({})),
        ("browser.type", password.clone()),
        ("browser.close", json!({})),
        ("preview.stop", json!({})),
        ("browser.navigate", json!({"url": FIRST})),
        ("browser.open", json!({"url": OTHER})),
    ] {
        let denied = tools.execute(name, args, &ctx).await;
        assert_eq!(denied["ok"], false, "{denied}");
        assert!(denied.get("data").is_none());
    }
    fs::write(state.join("delayed-private-log"), "").unwrap();
    share(true).await.unwrap();
    assert!(reviewer("browser.eval", &expression, &ctx).await.is_none());
    assert!(stale_click.revoked.is_cancelled());
    let denied_click = (stale_click.effect)("browser.click", &click, &ctx, permit())
        .await
        .unwrap();
    assert!(!denied_click.ok);
    let resumed = tools.execute("browser.snapshot", json!({}), &ctx).await;
    assert_eq!(resumed["data"]["documentUrl"], SECOND, "{resumed}");
    assert_eq!(resumed["data"]["browserId"], browser);
    let network = tools
        .execute("browser.network", json!({"includeBodies":false}), &ctx)
        .await;
    assert_eq!(network["data"]["entries"], json!([]), "{network}");
    let PreviewReply::Value(logs) = runtime
        .tool_capture(&ctx.user_id, &ctx.session_id, None)
        .await
    else {
        panic!("missing reshared browser logs");
    };
    assert_eq!(logs["browserEvents"], json!([]), "{logs}");
    assert!(logs["metrics"].is_null());
    // A separate approved origin gets a new viewer, grant, and empty history.
    let grant = runtime.task_grant(&ctx).await.unwrap();
    let replacement = tools
        .execute("browser.open", json!({"url": OTHER}), &ctx)
        .await;
    assert_eq!(replacement["ok"], true, "{replacement}");
    assert_eq!(replacement["data"]["documentUrl"], OTHER);
    assert_ne!(replacement["data"]["browserId"], browser);
    let stale_fill = tools.execute("browser.type", password, &ctx).await;
    assert_eq!(stale_fill["ok"], false);
    assert!(!stale_fill.to_string().contains("fixture value"));
    assert!(grant.is_cancelled());
    let stale = tools
        .execute("browser.open", json!({"browserId": browser}), &ctx)
        .await;
    assert_eq!(stale["ok"], false, "{stale}");
    let log = tools
        .execute("browser.network", json!({"includeBodies":false}), &ctx)
        .await;
    assert_eq!(log["data"]["entries"].as_array().unwrap().len(), 1);
    assert_eq!(log["data"]["entries"][0]["url"], OTHER);
    let closed = tools.execute("browser.close", json!({}), &ctx).await;
    assert_eq!(closed["ok"], true, "{closed}");
    assert!(matches!(
        owner_request(PreviewOperation::Session).await,
        Ok(PreviewReply::Value(Value::Null))
    ));
    let stale = tools
        .execute(
            "browser.open",
            json!({"browserId": replacement["data"]["browserId"]}),
            &ctx,
        )
        .await;
    assert_eq!(stale["ok"], false);
    runtime.shutdown().await;
    auth.shutdown().await.unwrap();

    assert_eq!(
        fs::read_to_string(state.join("page-attachments")).unwrap(),
        "attached\nattached\n"
    );
    assert_eq!(
        fs::read_to_string(state.join("public-navigations")).unwrap(),
        format!("{FIRST}\n{SECOND}\n{OTHER}\n")
    );
    assert_eq!(
        fs::read_dir(state)
            .unwrap()
            .flatten()
            .filter(|entry| entry.file_name().to_string_lossy().starts_with("removed-"))
            .count(),
        2
    );
}
