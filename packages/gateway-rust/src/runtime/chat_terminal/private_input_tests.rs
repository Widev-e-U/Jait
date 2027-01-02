//! Drive the real terminal and private HTTP handlers without binding a gateway socket.
use super::*;
use crate::{
    routes::secrets::SecretRoutes,
    security::{
        consent_executor::{ExecutionOrigin, RuntimeMode},
        http_auth::{AuthUser, sign_auth_token},
    },
    services::{
        input_requests::InputRequest,
        sessions::{CreateSession, SessionService},
        users::UserService,
    },
    surfaces::local_terminal::LocalTerminalControl,
};
use axum::{Router, body::Body, http::Request};
use tokio::sync::mpsc;
use tower::ServiceExt;

struct Fixture {
    terminal: ChatTerminals,
    context: ToolExecutionContext,
    requests: mpsc::UnboundedReceiver<InputRequest>,
    router: Router,
    token: String,
}

impl Fixture {
    fn new() -> Self {
        const KEY: &str = "private-terminal-input-test-fixture";
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let user = UserService::new(&db)
            .create_user_with_hash("owner", "fixture")
            .unwrap();
        let token = sign_auth_token(
            &AuthUser {
                id: user.id.clone(),
                username: user.username,
            },
            KEY,
        )
        .unwrap();
        let session = SessionService::new(&db)
            .create(CreateSession {
                user_id: Some(user.id.clone()),
                ..Default::default()
            })
            .unwrap();
        let auth = AuthState::new(db, KEY.into()).unwrap();
        let vault = UserSecretService::new(KEY);
        let (tx, requests) = mpsc::unbounded_channel();
        let input = SecretInputService::new(
            crate::time::default_clock(),
            120_000.0,
            Some(Arc::new(move |request| {
                tx.send(request).unwrap();
            })),
            None,
        );
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let terminal = ChatTerminals::new(
            auth.clone(),
            TerminalRoutes::new(auth.clone()).with_control(LocalTerminalControl::new()),
            Arc::default(),
            BackgroundCommandMonitor::new(),
            crate::runtime::chat_tools::session_effect_authority(auth.clone(), root.clone()),
        )
        .with_secrets(input.clone(), vault.clone());
        let router = SecretRoutes {
            auth,
            secret_input: input,
            user_secrets: Some(vault),
        }
        .router();
        let context = ToolExecutionContext {
            user_id: user.id,
            session_id: session.id,
            action_id: uuid::Uuid::new_v4().to_string(),
            project_root: root,
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: Default::default(),
            on_output: None,
            on_nested_event: None,
        };
        Self {
            terminal,
            context,
            requests,
            router,
            token,
        }
    }

    fn run(&self, command: &'static str) -> tokio::task::JoinHandle<Value> {
        let terminal = self.terminal.clone();
        let mut context = self.context.clone();
        context.action_id = uuid::Uuid::new_v4().to_string();
        tokio::spawn(async move {
            terminal
                .run(
                    &context,
                    command,
                    None,
                    Duration::from_secs(12),
                    None,
                    false,
                )
                .await
                .unwrap()
        })
    }

    async fn next(&mut self) -> InputRequest {
        tokio::time::timeout(Duration::from_secs(6), self.requests.recv())
            .await
            .expect("missing private request")
            .unwrap()
    }

    async fn answer(&self, request: &InputRequest, payload: Value) -> u16 {
        let operation = if payload.is_null() {
            "cancel"
        } else {
            "submit"
        };
        let request = Request::post(format!("/api/secrets/requests/{}/{operation}", request.id))
            .header("authorization", format!("Bearer {}", self.token))
            .header("content-type", "application/json")
            .body(Body::from(if payload.is_null() {
                "{}".into()
            } else {
                payload.to_string()
            }))
            .unwrap();
        self.router
            .clone()
            .oneshot(request)
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn saved(&self, request: &InputRequest) -> Option<String> {
        let vault = self.terminal.vault.clone().unwrap();
        let key = request.details["secretKey"].as_str().unwrap().to_owned();
        let owner = self.context.user_id.clone();
        self.terminal
            .auth
            .with_database(move |db| vault.get_value(db, Some(&owner), "terminal-password", &key))
            .await
            .unwrap()
    }
}

// Simulate a program that accepts a correction and deliberately echoes both test values.
// A second invocation accepts the previously saved correction on its first prompt.
const LOGIN: &str = r#"(stty -echo; p=Pass; printf '%sword: ' "$p"; read -r a; echo; echo "$a"; if [ "$a" != "sample-ok" ]; then echo "Sorry, try again."; printf '%sword: ' "$p"; read -r a; echo; echo "$a"; fi; stty echo; [ "$a" = "sample-ok" ] && echo accepted)"#;

#[tokio::test]
async fn retry_is_private_and_only_the_correction_can_be_saved_and_reused() {
    let mut f = Fixture::new();
    let run = f.run(LOGIN);
    let first = f.next().await;
    assert_eq!(first.details["rememberable"], true);
    assert_eq!(
        f.answer(
            &first,
            json!({"value":"line-one\r\nline-two","remember":true})
        )
        .await,
        400
    );
    assert_eq!(
        f.answer(&first, json!({"value":"sample-bad","remember":true}))
            .await,
        200
    );
    let retry = f.next().await;
    assert_ne!(first.id, retry.id);
    assert_eq!(retry.title, "Terminal input required · Try again");
    assert_eq!(retry.details["secretKey"], first.details["secretKey"]);
    assert!(!retry.details.contains_key("savedSecretId"));
    assert!(f.saved(&retry).await.is_none());
    assert_eq!(f.answer(&first, json!({"value":"late"})).await, 404);
    assert_eq!(
        f.answer(&retry, json!({"value":"sample-ok","remember":true}))
            .await,
        200
    );
    let result = run.await.unwrap();
    assert_eq!(result["exitCode"], 0);
    let output = result["output"].as_str().unwrap();
    assert!(output.contains("accepted"));
    assert!(!output.contains("sample-bad") && !output.contains("sample-ok"));
    assert_eq!(output.matches("[redacted]").count(), 2);
    assert_eq!(f.saved(&retry).await.as_deref(), Some("sample-ok"));

    // Even an identical prompt cannot select that credential in another command or project.
    let other_command = f
        .terminal
        .private_prompt(&f.context, "other", "Password:".into(), false)
        .await;
    assert!(other_command.saved_secret_id.is_none());
    let mut other_project = f.context.clone();
    other_project.project_root.push("other");
    let other_scope = f
        .terminal
        .private_prompt(&other_project, LOGIN, "Password:".into(), false)
        .await;
    assert!(other_scope.saved_secret_id.is_none());

    let run = f.run(LOGIN);
    let saved = f.next().await;
    assert!(saved.details["savedSecretId"].is_string());
    assert_eq!(f.answer(&saved, json!({"useSaved":true})).await, 200);
    let result = run.await.unwrap();
    assert_eq!(result["exitCode"], 0);
    assert!(!result.to_string().contains("sample-ok"));
}

#[tokio::test]
async fn rejected_password_does_not_replace_a_saved_one_or_reappear_on_retry() {
    let mut f = Fixture::new();
    let run = f.run(LOGIN);
    let first = f.next().await;
    assert_eq!(
        f.answer(&first, json!({"value":"sample-ok","remember":true}))
            .await,
        200
    );
    assert_eq!(run.await.unwrap()["exitCode"], 0);
    for correction in ["sample-ok", "sample-wrong"] {
        let run = f.run(LOGIN);
        let attempt = f.next().await;
        assert!(attempt.details.contains_key("savedSecretId"));
        assert_eq!(
            f.answer(&attempt, json!({"value":"sample-bad","remember":true}))
                .await,
            200
        );
        let retry = f.next().await;
        assert!(!retry.details.contains_key("savedSecretId"));
        assert_eq!(f.answer(&retry, json!({"useSaved":true})).await, 400);
        let failure = correction == "sample-wrong";
        assert_eq!(
            f.answer(&retry, json!({"value":correction,"remember":failure}))
                .await,
            200
        );
        let result = run.await.unwrap();
        assert_eq!(result["exitCode"], if failure { 1 } else { 0 });
        assert_eq!(f.saved(&retry).await.as_deref(), Some("sample-ok"));
    }
}

#[tokio::test]
async fn yielded_terminal_still_accepts_corrections_and_redacts_the_receipt() {
    let mut f = Fixture::new();
    let (send, mut receipts) = mpsc::unbounded_channel();
    f.terminal
        .monitor
        .set_settlement_handler(Arc::new(move |receipt| {
            let _ = send.send(receipt);
            Box::pin(async {})
        }));
    let started = f
        .terminal
        .run(
            &f.context,
            LOGIN,
            None,
            Duration::from_secs(12),
            Some(Duration::ZERO),
            false,
        )
        .await
        .unwrap();
    assert_eq!(started["watched"], true);
    for value in ["sample-typo", "sample-ok"] {
        let request = f.next().await;
        assert_eq!(request.session_id, f.context.session_id);
        assert_eq!(f.answer(&request, json!({"value":value})).await, 200);
    }
    let receipt = tokio::time::timeout(Duration::from_secs(6), receipts.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.owner_id, f.context.user_id);
    assert_eq!(
        started["executionId"],
        receipt.snapshot.execution_id.as_str()
    );
    assert_eq!(started["terminalId"], receipt.snapshot.terminal_id.as_str());
    assert_eq!(receipt.snapshot.exit_code, Some(0.0));
    let output = String::from_utf16_lossy(&receipt.snapshot.output.0);
    assert!(output.contains("accepted"));
    assert!(!output.contains("sample-typo") && !output.contains("sample-ok"));
    assert_eq!(output.matches("[redacted]").count(), 2);
}

#[tokio::test]
async fn distinct_prompts_and_cancellation_do_not_save_secrets() {
    let mut f = Fixture::new();
    let run = f.run(r#"(stty -echo; printf 'Password: '; read -r a; echo; printf '[sudo] password for me: '; read -r b; echo; printf 'One-time password: '; read -r c; stty echo)"#);
    let login = f.next().await;
    assert_eq!(
        f.answer(&login, json!({"value":"sample-a","remember":true}))
            .await,
        200
    );
    let sudo = f.next().await;
    assert_eq!(sudo.title, "sudo password");
    assert_ne!(login.details["secretKey"], sudo.details["secretKey"]);
    assert_eq!(
        f.answer(&sudo, json!({"value":"sample-b","remember":true}))
            .await,
        200
    );
    let code = f.next().await;
    assert!(!code.details.contains_key("secretKey"));
    assert!(!code.details.contains_key("rememberable"));
    assert_eq!(f.answer(&code, Value::Null).await, 200);
    let result = run.await.unwrap();
    assert_ne!(result["exitCode"], 0);
    assert!(f.saved(&login).await.is_none() && f.saved(&sudo).await.is_none());
    assert!(
        f.terminal
            .secrets()
            .unwrap()
            .list_pending(None, None)
            .is_empty()
    );
}
