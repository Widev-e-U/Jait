use super::{fixture, imap, imap_id, protocol, service::EmailService};
use crate::{
    db::migrate_database,
    execution::process_runner::ProcessCancellation,
    routes::auth::AuthState,
    runtime::mail_tools::MailTools,
    security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ExecutionOrigin, RuntimeMode,
            ToolExecutionContext, ToolTrust,
        },
        consent_manager::{ConsentManager, ConsentManagerOptions, ConsentRequest},
    },
    services::{user_secrets::UserSecretService, users::UserService},
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    num::NonZeroU16,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::mpsc;

#[derive(Default)]
pub(super) struct MailboxFixture {
    pub(super) original: Mutex<Option<imap::HostMessage>>,
    pub(super) sent: Mutex<Vec<imap::SmtpMessage>>,
    on_resolution: Mutex<Option<BoxFuture<'static, ()>>>,
    pub(super) submissions: AtomicUsize,
    pub(super) fetches: AtomicUsize,
}

fn original(reply_to: Option<&str>, subject: &str, message_id: &str) -> imap::HostMessage {
    let reply_header = reply_to.map_or_else(String::new, |to| format!("Reply-To: {to}\r\n"));
    let source = format!(
        "From: sender@example.test\r\n{reply_header}To: user@example.com\r\nSubject: {subject}\r\nMessage-ID: {message_id}\r\n\r\nOriginal private message.\r\n"
    )
    .into_bytes();
    imap::HostMessage {
        uid: 1,
        envelope: imap::Envelope {
            from: "sender@example.test".into(),
            to: "user@example.com".into(),
            subject: subject.into(),
            date: "2026-01-01T00:00:00Z".into(),
        },
        flags: Vec::new(),
        size: Some(source.len()),
        has_attachments: false,
        source: Some(source),
    }
}

struct Untrusted;
impl ToolTrust for Untrusted {
    fn level<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<f64, String>> {
        Box::pin(async { Ok(0.0) })
    }

    fn record_approval<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

struct ReviewFixture {
    auth: AuthState,
    executor: ConsentAwareExecutor,
    consent: ConsentManager,
    questions: crate::services::input_requests::UserQuestionService,
    pending: mpsc::UnboundedReceiver<ConsentRequest>,
    mailbox: Arc<MailboxFixture>,
    context: ToolExecutionContext,
    account: String,
    foreign_account: String,
}

impl ReviewFixture {
    async fn new() -> Self {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        migrate_database(&db).unwrap();
        let users = UserService::new(&db);
        let owner = users.create_user("owner", "fixture-password").unwrap().id;
        let foreign = users.create_user("foreign", "fixture-password").unwrap().id;
        db.execute(
            "INSERT INTO sessions (id, user_id, created_at, last_active_at, status)
             VALUES ('session', ?1, '2026-01-01', '2026-01-01', 'active')",
            [&owner],
        )
        .unwrap();
        let auth = AuthState::new(db, "fixture-secret".into()).unwrap();
        let mailbox = Arc::new(MailboxFixture::default());
        let mut host = protocol(false, "1");
        Arc::get_mut(&mut host).unwrap().reply = Some(mailbox.clone());
        let (http, _) = fixture(Vec::new());
        let resolver = mailbox.clone();
        let email = Arc::new(EmailService::new(
            auth.worker(),
            UserSecretService::new("fixture-secret"),
            http,
            host,
            Arc::new(move |host| {
                let resolver = resolver.clone();
                Box::pin(async move {
                    if host == "smtp.example.com" {
                        let action = resolver.on_resolution.lock().unwrap().take();
                        if let Some(action) = action {
                            action.await;
                        }
                    }
                    Ok(vec!["8.8.8.8".into()])
                })
            }),
        ));
        let connect = |address: &str| {
            json!({
                "email": address,
                "imap": {"host":"mail.example.com","port":993,"secure":true,"user":"fixture","password":"fixture"},
                "smtp": {"host":"smtp.example.com","port":587,"secure":false,"user":"fixture","password":"fixture"}
            })
        };
        let account = email
            .connect_mailbox(Some(&owner), connect("user@example.com"))
            .await
            .unwrap()
            .id;
        let foreign_account = email
            .connect_mailbox(Some(&foreign), connect("foreign@example.com"))
            .await
            .unwrap()
            .id;
        email
            .update_account(
                Some(&owner),
                &account,
                json!({"signatureEnabled":true,"signature":"Fixture signature"}),
            )
            .await
            .unwrap();

        let root = PathBuf::from("/project");
        let mail = MailTools {
            paired: None,
            auth: auth.clone(),
            root: root.clone(),
            email,
            hub: Arc::new(Mutex::new(None)),
        };
        let (requests, pending) = mpsc::unbounded_channel();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |request| {
                requests.send(request.snapshot()).unwrap();
                Ok(())
            })),
            ..Default::default()
        });
        let questions = crate::services::input_requests::UserQuestionService::default();
        let executor = ConsentAwareExecutor::new(
            ConsentExecutorOptions {
                user_id: owner.clone(),
                session_id: "session".into(),
                permissions: Default::default(),
                session_approvals: Default::default(),
                profile_name: None,
                max_concurrent: NonZeroU16::MIN,
            },
            consent.clone(),
            Arc::new(Untrusted),
            Arc::new(|_, _, _, _| panic!("unreviewed mail delegate")),
        )
        .with_mail_questions(Some(questions.clone()))
        .with_personal_reviewer(Some(mail.reviewer()));
        Self {
            auth,
            executor,
            consent,
            pending,
            questions,
            mailbox,
            account,
            foreign_account,
            context: ToolExecutionContext {
                user_id: owner,
                session_id: "session".into(),
                action_id: String::new(),
                project_root: root,
                origin: ExecutionOrigin::Agent,
                runtime_mode: RuntimeMode::FullAccess,
                cancellation: ProcessCancellation::default(),
                on_output: None,
                on_nested_event: None,
            },
        }
    }

    fn input(&self) -> Value {
        json!({
            "accountId": self.account,
            "replyToMessageId": imap_id(),
            "body": "Thanks for your message.\nI appreciate the update.",
            "cc": "copy@example.test",
            "bcc": "hidden@example.test"
        })
    }

    async fn review(
        &mut self,
        input: Value,
        decide: impl FnOnce(&Value, &MailboxFixture) -> bool,
    ) -> crate::security::consent_executor::ToolResult {
        self.context.action_id = uuid::Uuid::new_v4().to_string();
        let execution =
            self.executor
                .execute("email_send", &input, &self.context, Default::default());
        tokio::pin!(execution);
        let owner = Some(self.context.user_id.as_str());
        let request = tokio::select! {
            result = &mut execution => panic!("Email ended before question: {:?}", result),
            _ = self.pending.recv() => panic!("Unexpected approval dialog"),
            question = tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let Some(request) = self.questions.list_pending(Some("session"), owner).pop() {
                        break request;
                    }
                    tokio::task::yield_now().await;
                }
            }) => question.expect("email question missing"),
        };
        assert!(self.mailbox.sent.lock().unwrap().is_empty());
        let text = request.details["questions"][0]["question"]
            .as_str()
            .unwrap();
        let preview: Value = serde_json::from_str(text.split_once("\n\n").unwrap().1).unwrap();
        assert_eq!(preview["mailbox"]["email"], "user@example.com");
        assert_eq!(preview["cc"], "copy@example.test");
        assert_eq!(preview["bcc"], "hidden@example.test");
        assert!(!text.contains("Original private message"));
        let choice = if decide(&preview, &self.mailbox) {
            "Send"
        } else {
            "Cancel"
        };
        let answer = json!({"answers":{"delivery":{"selected":[choice],"skipped":false}}});
        assert!(
            !self
                .questions
                .submit(&request.id, answer.clone(), Some("other"))
        );
        assert!(self.questions.submit(&request.id, answer, owner));
        let result = execution.await;
        assert_eq!(self.consent.pending_count(), 0);
        result.unwrap()
    }
}

#[tokio::test]
async fn imap_review_shows_and_sends_the_same_effective_reply() {
    let mut fixture = ReviewFixture::new().await;
    for (reply_to, to, subject, expected_to, expected_subject) in [
        (
            Some("reply@example.test"),
            None,
            None,
            "reply@example.test",
            "Re: Original",
        ),
        (
            None,
            None,
            Some("My subject"),
            "sender@example.test",
            "My subject",
        ),
        (
            Some("reply@example.test"),
            Some("explicit@example.test"),
            None,
            "explicit@example.test",
            "Re: Original",
        ),
    ] {
        *fixture.mailbox.original.lock().unwrap() = Some(original(
            reply_to,
            "re: Original",
            "<original@example.test>",
        ));
        let mut input = fixture.input();
        if let Some(to) = to {
            input["to"] = json!(to);
        }
        if let Some(subject) = subject {
            input["subject"] = json!(subject);
        }
        let mut reviewed_body = String::new();
        let result = fixture
            .review(input, |prompt, _| {
                assert_eq!(prompt["to"], expected_to);
                assert_eq!(prompt["subject"], expected_subject);
                reviewed_body = prompt["body"].as_str().unwrap().to_owned();
                assert!(reviewed_body.contains("Fixture signature"));
                true
            })
            .await;
        assert!(result.ok, "{}", result.message);
        let sent = std::mem::take(&mut *fixture.mailbox.sent.lock().unwrap());
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].from_address, "user@example.com");
        assert_eq!(sent[0].to, expected_to);
        assert_eq!(sent[0].subject, expected_subject);
        assert_eq!(sent[0].cc.as_deref(), Some("copy@example.test"));
        assert_eq!(sent[0].bcc.as_deref(), Some("hidden@example.test"));
        assert_eq!(sent[0].body, reviewed_body);
        assert_eq!(
            sent[0].in_reply_to.as_deref(),
            Some("<original@example.test>")
        );
    }
    assert_eq!(fixture.mailbox.fetches.load(Ordering::SeqCst), 12);
}

#[tokio::test]
async fn imap_review_blocks_changed_missing_rejected_and_foreign_replies() {
    let mut fixture = ReviewFixture::new().await;
    let baseline = original(
        Some("reply@example.test"),
        "Original",
        "<original@example.test>",
    );
    for (replacement, approve) in [
        (
            Some(original(
                Some("other@example.test"),
                "Original",
                "<original@example.test>",
            )),
            true,
        ),
        (
            Some(original(
                Some("reply@example.test"),
                "Changed",
                "<original@example.test>",
            )),
            true,
        ),
        (
            Some(original(
                Some("reply@example.test"),
                "Original",
                "<other@example.test>",
            )),
            true,
        ),
        (None, true),
        (Some(baseline.clone()), false),
    ] {
        *fixture.mailbox.original.lock().unwrap() = Some(baseline.clone());
        let input = fixture.input();
        let result = fixture
            .review(input, |_, mailbox| {
                *mailbox.original.lock().unwrap() = replacement;
                approve
            })
            .await;
        assert!(!result.ok);
        if approve {
            assert!(
                result.message.contains("Review the current reply"),
                "{}",
                result.message
            );
        }
        assert!(fixture.mailbox.sent.lock().unwrap().is_empty());
    }

    let read_count = fixture.mailbox.fetches.load(Ordering::SeqCst);
    let mut foreign_input = fixture.input();
    foreign_input["accountId"] = json!(fixture.foreign_account);
    let result = fixture
        .executor
        .execute(
            "email_send",
            &foreign_input,
            &fixture.context,
            Default::default(),
        )
        .await
        .unwrap();
    assert!(!result.ok);
    assert!(result.message.ends_with("not found."));
    assert!(fixture.pending.try_recv().is_err());
    assert_eq!(fixture.mailbox.fetches.load(Ordering::SeqCst), read_count);
    assert!(fixture.mailbox.sent.lock().unwrap().is_empty());
}

#[tokio::test]
async fn imap_review_rechecks_chat_tool_and_mailbox_after_smtp_resolution() {
    for (reply, change) in [(false, "disable"), (true, "move"), (true, "mailbox")] {
        let mut fixture = ReviewFixture::new().await;
        let mut input = fixture.input();
        if reply {
            *fixture.mailbox.original.lock().unwrap() = Some(original(
                Some("reply@example.test"),
                "Original",
                "<original@example.test>",
            ));
        } else {
            input.as_object_mut().unwrap().remove("replyToMessageId");
            input["to"] = json!("receiver@example.test");
            input["subject"] = json!("New message");
        }
        let owner = fixture.context.user_id.clone();
        let account = fixture.account.clone();
        let auth = fixture.auth.clone();
        let result = fixture.review(input.clone(), move |_,mailbox| {
            *mailbox.on_resolution.lock().unwrap() = Some(Box::pin(async move {
                auth.with_database(move |db| {
                    let changed = match change {
                        "disable" => db.execute(r#"UPDATE user_settings SET disabled_tools='["email_send"]' WHERE user_id=?1"#,[owner])?,
                        "move" => db.execute("UPDATE sessions SET project_path='/different' WHERE id='session' AND user_id=?1",[owner])?,
                        _ => db.execute("UPDATE email_accounts SET display_name='Changed mailbox' WHERE id=?1 AND user_id=?2",[account,owner])?,
                    };
                    assert_eq!(changed,1);
                    Ok(())
                }).await.unwrap();
            }));
            true
        }).await;
        assert!(fixture.mailbox.on_resolution.lock().unwrap().is_none());
        assert!(!result.ok);
        assert_eq!(
            result.message,
            "Email approval is no longer valid. Review the current message and try again."
        );
        assert_eq!(fixture.mailbox.submissions.load(Ordering::SeqCst), 0);
        assert!(fixture.mailbox.sent.lock().unwrap().is_empty());
        fixture
            .auth
            .with_database(|db| {
                db.execute("UPDATE user_settings SET disabled_tools='[]'", [])?;
                db.execute(
                    "UPDATE sessions SET project_path=NULL WHERE id='session'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
        let mut approved_body = String::new();
        let result = fixture
            .review(input, |prompt, _| {
                approved_body = prompt["body"].as_str().unwrap().to_owned();
                true
            })
            .await;
        assert!(result.ok, "{}", result.message);
        assert_eq!(fixture.mailbox.submissions.load(Ordering::SeqCst), 1);
        let sent = fixture.mailbox.sent.lock().unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].body, approved_body);
        assert_eq!(
            sent[0].to,
            if reply {
                "reply@example.test"
            } else {
                "receiver@example.test"
            }
        );
    }
}
