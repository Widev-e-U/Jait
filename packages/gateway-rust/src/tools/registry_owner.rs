//! Serial local registry owner. The caller must supervise `run` until it exits.
//! This primitive does not grant consent and is not mounted into chat.
use super::{
    registry::{AuditPort, RegistryError, RegistryResult, ToolRegistry},
    registry_authority::RegistryAuthority,
    validate::ToolInput,
};
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    security::{
        consent_executor::{ToolDelegate, ToolDispatchPermit, ToolExecutionContext, ToolResult},
        project_source_restrictions::{ProjectSourceRestrictions, RESTRICTED},
    },
};
use serde_json::Value;
use std::{rc::Rc, sync::Arc};
use tokio::sync::{mpsc, oneshot};

const MAX_INPUT_BYTES: usize = 256 * 1024;
const MAX_NAME_BYTES: usize = 256;

struct Request {
    name: String,
    input: Value,
    context: ToolExecutionContext,
    parent: ProcessCancellation,
    reply: oneshot::Sender<Result<RegistryResult, RegistryError>>,
    permit: ToolDispatchPermit,
}

#[derive(Clone)]
pub struct RegistryOwnerHandle {
    sender: mpsc::Sender<Request>,
    shutdown: ProcessCancellation,
}

struct CancelOnDrop(ProcessCancellation);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl RegistryOwnerHandle {
    /// Fail immediately when the bounded mailbox is full or closed. The private
    /// effect cancellation is signalled if the caller drops its response future.
    pub async fn execute(
        &self,
        name: &str,
        input: &Value,
        context: &ToolExecutionContext,
        permit: ToolDispatchPermit,
    ) -> Result<Result<RegistryResult, RegistryError>, &'static str> {
        if self.shutdown.is_cancelled() || context.cancellation.is_cancelled() {
            return Err("registry unavailable or cancelled");
        }
        if name.len() > MAX_NAME_BYTES
            || serde_json::to_vec(input)
                .map_err(|_| "invalid input")?
                .len()
                > MAX_INPUT_BYTES
        {
            return Err("registry request too large");
        }
        let effect = ProcessCancellation::default();
        let guard = CancelOnDrop(effect.clone());
        let mut owned_context = context.clone();
        owned_context.cancellation = effect;
        let (reply, response) = oneshot::channel();
        self.sender
            .try_send(Request {
                name: name.to_owned(),
                input: input.clone(),
                context: owned_context,
                parent: context.cancellation.clone(),
                reply,
                permit,
            })
            .map_err(|_| "registry mailbox full or closed")?;
        let result = tokio::select! {
            biased;
            _ = context.cancellation.wait_cancelled() => return Err("registry request cancelled"),
            _ = self.shutdown.wait_cancelled() => return Err("registry owner shutting down"),
            result = response => result.map_err(|_| "registry owner stopped")?,
        };
        drop(guard);
        Ok(result)
    }

    /// Close admission and request cancellation; the supervisor must still await `run`.
    pub fn shutdown(&self) {
        self.shutdown.cancel();
    }
}

/// Internal bridge only; callers must supply server-authenticated context and supervise
/// the owner. Malformed result fields are rejected instead of granting success.
#[allow(dead_code, reason = "Staged migration code has no runtime caller yet")]
pub(crate) fn consent_delegate(handle: RegistryOwnerHandle) -> ToolDelegate {
    Arc::new(move |name, input, context, permit| {
        let handle = handle.clone();
        Box::pin(async move {
            let result = handle
                .execute(name, input, context, permit)
                .await
                .map_err(str::to_owned)?
                .map_err(|_| "registry execution failed".to_owned())?;
            convert_result(result)
        })
    })
}

// The consent executor currently exposes a boolean and a Rust String. Reject
// values it cannot preserve rather than silently changing the returned result.
// This is a compatibility restriction, so the bridge must remain unmounted
// until the executor and its clients can carry the original JSON and UTF-16.
#[allow(dead_code, reason = "Staged migration code has no runtime caller yet")]
fn convert_result(result: RegistryResult) -> Result<ToolResult, String> {
    let ok = result
        .ok
        .as_bool()
        .ok_or("invalid registry result status")?;
    let message =
        String::from_utf16(&result.message.0).map_err(|_| "invalid registry result message")?;
    Ok(ToolResult {
        ok,
        message,
        data: result.data,
    })
}

pub struct RegistryOwner {
    registry: Rc<ToolRegistry<RegistryAuthority>>,
    audit: Option<AuditPort>,
    project_source_db: Option<DatabaseWorker>,
    receiver: mpsc::Receiver<Request>,
    shutdown: ProcessCancellation,
}
impl RegistryOwner {
    pub fn new(
        registry: impl Into<Rc<ToolRegistry<RegistryAuthority>>>,
        audit: Option<AuditPort>,
        capacity: std::num::NonZeroUsize,
    ) -> (Self, RegistryOwnerHandle) {
        let (sender, receiver) = mpsc::channel(capacity.get());
        let shutdown = ProcessCancellation::default();
        (
            Self {
                registry: registry.into(),
                audit,
                project_source_db: None,
                receiver,
                shutdown: shutdown.clone(),
            },
            RegistryOwnerHandle { sender, shutdown },
        )
    }

    pub(crate) fn with_project_source_db(mut self, database: Option<DatabaseWorker>) -> Self {
        self.project_source_db = database;
        self
    }

    async fn project_sources(
        &self,
        request: &Request,
    ) -> Result<ProjectSourceRestrictions, String> {
        let Some(database) = self.project_source_db.as_ref().filter(|_| {
            matches!(
                request.name.as_str(),
                "read"
                    | "file.read"
                    | "file.list"
                    | "file.stat"
                    | "file.write"
                    | "file.patch"
                    | "search"
                    | "terminal.run"
            )
        }) else {
            return Ok(ProjectSourceRestrictions::default());
        };
        let sources = ProjectSourceRestrictions::for_owner(database, &request.context.user_id)
            .await
            .map_err(|error| error.to_string())?;
        // The live policy read yielded after consent and queue admission.
        if let Some(authority) = &request.permit.authority {
            authority(&request.context).await?;
        }
        // Commands can reach sources outside the shell's working directory.
        if request.name == "terminal.run" && !sources.is_empty() {
            return Err(RESTRICTED.to_owned());
        }
        Ok(sources)
    }

    /// Drive on a local executor and retain the task handle. Cancellation requests
    /// never drop an admitted registry future: its audit and cleanup must finish.
    pub async fn run(mut self) {
        loop {
            let request = tokio::select! {
                biased;
                _ = self.shutdown.wait_cancelled() => break,
                request = self.receiver.recv() => match request { Some(request) => request, None => break },
            };
            if request.parent.is_cancelled()
                || request.context.cancellation.is_cancelled()
                || self.shutdown.is_cancelled()
            {
                continue;
            }
            // Direct calls by name need the same owner check as discovery.
            if let Some(tool) = self.registry.get(&request.name)
                && tool.definition["source"] == "utcp"
            {
                use crate::security::consent_executor::ExecutionOrigin;
                let denial = if !tool.matches_utcp_owner(Some(&request.context.user_id)) {
                    Some("This UTCP manual belongs to a different Jait user")
                } else if matches!(
                    request.context.origin,
                    ExecutionOrigin::Mcp | ExecutionOrigin::McpAccount
                ) {
                    // Neither origin carries settings authority for a UTCP manual.
                    Some("UTCP vault access requires an authenticated Jait settings context")
                } else {
                    None
                };
                if let Some(message) = denial {
                    let _ = request.reply.send(Ok(RegistryResult {
                        ok: Value::Bool(false),
                        message: message.into(),
                        data: None,
                        change_fields: None,
                    }));
                    continue;
                }
            }
            let sources = match self.project_sources(&request).await {
                Ok(sources) => sources,
                Err(message) => {
                    let _ = request.reply.send(Ok(RegistryResult {
                        ok: Value::Bool(false),
                        message: message.into(),
                        data: None,
                        change_fields: None,
                    }));
                    continue;
                }
            };
            if request.parent.is_cancelled() || self.shutdown.is_cancelled() {
                continue;
            }
            let mut input = ToolInput::new(&request.input);
            let context = RegistryAuthority::from_execution(&request.context, sources);
            let future =
                self.registry
                    .execute(&request.name, &mut input, &context, self.audit.as_ref());
            tokio::pin!(future);
            let result = tokio::select! {
                biased;
                result = &mut future => result,
                _ = request.parent.wait_cancelled() => { request.context.cancellation.cancel(); future.await },
                _ = self.shutdown.wait_cancelled() => { request.context.cancellation.cancel(); future.await },
            };
            let _ = request.reply.send(result);
        }
        self.receiver.close();
        while self.receiver.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::{
        consent_executor::{
            ConsentAwareExecutor, ConsentExecutorOptions, ExecuteOptions, ExecutionOrigin,
            RuntimeMode, ToolTrust,
        },
        consent_manager::{ConsentManager, ConsentManagerOptions},
    };
    use futures_util::future::BoxFuture;
    use serde_json::json;
    use std::{
        cell::{Cell, RefCell},
        num::{NonZeroU16, NonZeroUsize},
        path::PathBuf,
        time::Duration,
    };
    use tokio::{sync::Notify, task::JoinHandle, time::timeout};

    const WAIT: Duration = Duration::from_secs(2);

    fn test_permit(capacity: &Arc<tokio::sync::Semaphore>) -> ToolDispatchPermit {
        ToolDispatchPermit::new(Arc::new(capacity.clone().try_acquire_owned().unwrap()), None)
    }

    #[test]
    fn result_conversion_rejects_unrepresentable_values() {
        use crate::contracts::bounded_json::Utf16Text;
        let result = |ok, units| RegistryResult {
            ok,
            message: Utf16Text(units),
            data: None,
            change_fields: None,
        };
        for status in [json!(null), json!(0), json!(1), json!("yes"), json!({})] {
            assert_eq!(
                convert_result(result(status, vec![])).unwrap_err(),
                "invalid registry result status"
            );
        }
        assert_eq!(
            convert_result(result(json!(true), vec![0xd800])).unwrap_err(),
            "invalid registry result message"
        );
        let converted =
            convert_result(result(json!(false), "hello 😀".encode_utf16().collect())).unwrap();
        assert!(!converted.ok);
        assert_eq!(converted.message, "hello 😀");
    }

    #[test]
    fn surrogate_transport_requires_more_than_json_value() {
        use crate::contracts::bounded_json::Utf16Text;
        let text = Utf16Text(vec![0xd800]);
        // Raw JSON can encode the original JavaScript code unit. Chat's Value
        // projections cannot represent it, so conversion must not be relaxed
        // until persistence, replay, and event delivery all preserve it.
        assert_eq!(serde_json::to_string(&text).unwrap(), "\"\\ud800\"");
        assert!(serde_json::to_value(&text).is_err());
    }

    fn context() -> ToolExecutionContext {
        ToolExecutionContext {
            user_id: "user".into(),
            session_id: "session".into(),
            action_id: "action".into(),
            project_root: PathBuf::from("/project"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        }
    }

    fn done() -> RegistryResult {
        RegistryResult {
            ok: json!(true),
            message: "done".into(),
            data: None,
            change_fields: None,
        }
    }

    struct TestOwner {
        handle: RegistryOwnerHandle,
        task: JoinHandle<()>,
    }

    impl TestOwner {
        fn start(registry: ToolRegistry<RegistryAuthority>, audit: Option<AuditPort>) -> Self {
            let (owner, handle) = RegistryOwner::new(registry, audit, NonZeroUsize::MIN);
            Self {
                handle,
                task: tokio::task::spawn_local(owner.run()),
            }
        }

        async fn stop(self) {
            self.handle.shutdown();
            timeout(WAIT, self.task)
                .await
                .expect("owner did not stop")
                .unwrap();
        }

        fn executor(
            &self,
            consent: ConsentManager,
            approvals: &[&str],
        ) -> Arc<ConsentAwareExecutor> {
            Arc::new(ConsentAwareExecutor::new(
                ConsentExecutorOptions {
                    user_id: "user".into(),
                    session_id: "session".into(),
                    permissions: Default::default(),
                    session_approvals: approvals.iter().map(|name| (*name).to_owned()).collect(),
                    profile_name: None,
                    max_concurrent: NonZeroU16::MIN,
                },
                consent,
                Arc::new(Trust),
                consent_delegate(self.handle.clone()),
            ))
        }
    }

    struct Trust;
    impl ToolTrust for Trust {
        fn level<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<f64, String>> {
            Box::pin(async { Ok(0.0) })
        }
        fn record_approval<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    #[derive(Default)]
    struct Gate {
        started: Notify,
        release: Notify,
    }

    // Only the tests that need to observe an in-flight call supply a gate.
    fn counting_owner(name: &str, gate: Option<Rc<Gate>>) -> (TestOwner, Rc<Cell<usize>>) {
        let calls = Rc::new(Cell::new(0));
        let observed = calls.clone();
        let mut registry = ToolRegistry::new(Rc::new(|| "id".into()));
        registry.register(
            json!({"name":name,"parameters":{"type":"object","properties":{}}}),
            Rc::new(move |_, _, _| {
                observed.set(observed.get() + 1);
                let gate = gate.clone();
                Box::pin(async move {
                    if let Some(gate) = gate {
                        gate.started.notify_one();
                        gate.release.notified().await;
                    }
                    Ok(done())
                })
            }),
        );
        (TestOwner::start(registry, None), calls)
    }

    #[derive(Default)]
    struct Cleanup {
        started: Notify,
        cancelled: Notify,
        release: Notify,
        events: RefCell<Vec<String>>,
    }

    fn cleanup_owner() -> (TestOwner, Rc<Cleanup>) {
        let cleanup = Rc::new(Cleanup::default());
        let effect = cleanup.clone();
        let mut registry: ToolRegistry<RegistryAuthority> =
            ToolRegistry::new(Rc::new(|| "id".into()));
        registry.register(
            json!({"name":"example","parameters":{"type":"object","properties":{}}}),
            Rc::new(move |_, _, ctx| {
                let effect = effect.clone();
                Box::pin(async move {
                    effect.started.notify_one();
                    ctx.capabilities
                        .execution()
                        .cancellation
                        .wait_cancelled()
                        .await;
                    effect.cancelled.notify_one();
                    effect.release.notified().await;
                    Ok(done())
                })
            }),
        );
        let log = cleanup.clone();
        let audit: AuditPort = Rc::new(move |event| {
            log.events.borrow_mut().push(event.to_owned());
            Ok(())
        });
        (TestOwner::start(registry, Some(audit)), cleanup)
    }

    struct PendingRequest {
        consent: ConsentManager,
        executor: Arc<ConsentAwareExecutor>,
        cancellation: ProcessCancellation,
        task: JoinHandle<Result<ToolResult, String>>,
        id: String,
    }

    async fn pending_terminal(owner: &TestOwner) -> PendingRequest {
        let requested = Arc::new(Notify::new());
        let notice = requested.clone();
        let consent = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |_| {
                notice.notify_one();
                Ok(())
            })),
            ..ConsentManagerOptions::default()
        });
        let executor = owner.executor(consent.clone(), &[]);
        let ctx = context();
        let cancellation = ctx.cancellation.clone();
        let task_executor = executor.clone();
        let task = tokio::task::spawn_local(async move {
            task_executor
                .execute("terminal.run", &json!({}), &ctx, ExecuteOptions::default())
                .await
        });
        timeout(WAIT, requested.notified())
            .await
            .expect("consent was not requested");
        let id = consent.list_pending(Some("session"))[0].snapshot().id;
        PendingRequest {
            consent,
            executor,
            cancellation,
            task,
            id,
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn utcp_intake_checks_authenticated_owner_before_dispatch() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let calls = Rc::new(RefCell::new(Vec::new()));
                let mut registry: ToolRegistry<RegistryAuthority> =
                    ToolRegistry::new(Rc::new(|| "id".into()));
                for (name, source, metadata) in [
                    ("utcp.test.ping", "utcp", json!({"kind":"utcp","ownerId":"user"})),
                    ("utcp.test.missing", "utcp", Value::Null),
                    ("utcp.test.invalid", "utcp", json!({"kind":"mcp","ownerId":"user"})),
                    ("local", "builtin", Value::Null),
                ] {
                    let seen = calls.clone();
                    registry.register(
                        json!({"name":name,"source":source,"sourceMetadata":metadata,
                            "parameters":{"type":"object","properties":{"userId":{"type":"string"}}}}),
                        Rc::new(move |_, _, _| {
                            seen.borrow_mut().push(name);
                            Box::pin(async { Ok(done()) })
                        }),
                    );
                }
                let owner = TestOwner::start(registry, None);
                let handle = &owner.handle;
                let capacity = Arc::new(tokio::sync::Semaphore::new(1));
                for (name, user, allowed) in [
                    ("utcp.test.ping", "other", false),
                    ("utcp.test.ping", "", false),
                    ("utcp.test.missing", "user", false),
                    ("utcp.test.invalid", "user", false),
                    ("utcp.test.ping", "user", true),
                    ("local", "other", true),
                ] {
                    let mut caller = context();
                    caller.user_id = user.into();
                    let permit = test_permit(&capacity);
                    let result = handle
                        .execute(name, &json!({"userId":"user"}), &caller, permit)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(result.ok, json!(allowed), "{name} for {user}");
                }
                let settings_error = "UTCP vault access requires an authenticated Jait settings context";
                for (origin, user, expected) in [
                    (ExecutionOrigin::Mcp, "other", "This UTCP manual belongs to a different Jait user"),
                    (ExecutionOrigin::Mcp, "user", settings_error),
                    (ExecutionOrigin::McpAccount, "user", settings_error),
                ] {
                    let mut caller = context();
                    caller.user_id = user.into();
                    caller.origin = origin;
                    let permit = test_permit(&capacity);
                    let result = handle
                        .execute("utcp.test.ping", &json!({"userId":"user","settingsAccess":true}), &caller, permit)
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(result.ok, json!(false));
                    assert_eq!(result.message, expected.into());
                }
                owner.stop().await;
                assert_eq!(*calls.borrow(), ["utcp.test.ping", "local"]);
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn dropped_caller_and_shutdown_wait_for_cleanup_and_audit() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (TestOwner { handle, task }, cleanup) = cleanup_owner();
                let capacity = Arc::new(tokio::sync::Semaphore::new(1));
                let permit = test_permit(&capacity);
                let caller_handle = handle.clone();
                let caller = tokio::task::spawn_local(async move {
                    caller_handle
                        .execute("example", &json!({}), &context(), permit)
                        .await
                });
                timeout(WAIT, cleanup.started.notified())
                    .await
                    .expect("tool did not start");
                caller.abort();
                timeout(WAIT, cleanup.cancelled.notified())
                    .await
                    .expect("effect did not receive cancellation");
                assert_eq!(
                    capacity.available_permits(),
                    0,
                    "capacity must cover cleanup"
                );
                handle.shutdown();
                tokio::task::yield_now().await;
                assert!(!task.is_finished(), "owner must wait for effect cleanup");
                assert_eq!(
                    cleanup.events.borrow().len(),
                    1,
                    "result audit must wait for cleanup"
                );
                cleanup.release.notify_one();
                timeout(WAIT, task)
                    .await
                    .expect("owner did not stop")
                    .unwrap();
                assert_eq!(
                    capacity.available_permits(),
                    1,
                    "capacity returns after audit"
                );
                assert_eq!(
                    cleanup.events.borrow().len(),
                    2,
                    "result audit must be written after cleanup"
                );
                assert!(
                    handle
                        .execute(
                            "example",
                            &json!({}),
                            &context(),
                            test_permit(&capacity)
                        )
                        .await
                        .is_err()
                );
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn consent_capacity_survives_dropped_caller_until_registry_audit() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (owner, cleanup) = cleanup_owner();
                let executor = owner.executor(ConsentManager::default(), &[]);
                let mut ctx = context();
                ctx.runtime_mode = RuntimeMode::FullAccess;
                let task_executor = executor.clone();
                let task_context = ctx.clone();
                let caller = tokio::task::spawn_local(async move {
                    task_executor
                        .execute(
                            "example",
                            &json!({}),
                            &task_context,
                            ExecuteOptions::default(),
                        )
                        .await
                });
                timeout(WAIT, cleanup.started.notified())
                    .await
                    .expect("tool did not start");
                caller.abort();
                timeout(WAIT, cleanup.cancelled.notified())
                    .await
                    .expect("cancellation was not delivered");
                assert_eq!(
                    executor
                        .execute("other", &json!({}), &ctx, ExecuteOptions::default())
                        .await
                        .unwrap_err(),
                    "tool execution capacity unavailable"
                );
                assert_eq!(cleanup.events.borrow().len(), 1);
                cleanup.release.notify_one();
                timeout(WAIT, async {
                    loop {
                        if cleanup.events.borrow().len() == 2 {
                            match executor
                                .execute("other", &json!({}), &ctx, ExecuteOptions::default())
                                .await
                            {
                                Ok(result) => {
                                    assert!(!result.ok);
                                    break;
                                }
                                Err(error) => {
                                    assert_eq!(error, "tool execution capacity unavailable")
                                }
                            }
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("capacity did not return after audit");
                owner.stop().await;
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn queued_cancelled_request_never_reaches_registry() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let gate = Rc::new(Gate::default());
                let (owner, calls) = counting_owner("example", Some(gate.clone()));
                let handle = &owner.handle;
                let permits = Arc::new(tokio::sync::Semaphore::new(2));
                let delegate = consent_delegate(handle.clone());
                let first_delegate = delegate.clone();
                let first_permit = test_permit(&permits);
                let first = tokio::task::spawn_local(async move {
                    first_delegate("example", &json!({}), &context(), first_permit).await
                });
                timeout(WAIT, gate.started.notified()).await.unwrap();
                let second_ctx = context();
                let cancellation = second_ctx.cancellation.clone();
                let second_delegate = delegate.clone();
                let second_permit = test_permit(&permits);
                let second = tokio::task::spawn_local(async move {
                    second_delegate("example", &json!({}), &second_ctx, second_permit).await
                });
                timeout(WAIT, async {
                    while handle.sender.capacity() != 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                cancellation.cancel();
                assert!(
                    timeout(WAIT, second)
                        .await
                        .expect("queued cancellation did not return promptly")
                        .unwrap()
                        .is_err()
                );
                assert_eq!(
                    permits.available_permits(),
                    0,
                    "queued request retains capacity until drained"
                );
                assert_eq!(calls.get(), 1);
                gate.release.notify_one();
                assert!(timeout(WAIT, first).await.unwrap().unwrap().is_ok());
                assert_eq!(calls.get(), 1);
                assert_eq!(permits.available_permits(), 2);
                owner.stop().await;
            })
            .await;
    }

    /// Reference consent-executor.ts: scheduled executions do not inherit chat trust, full
    /// access or approve-all; they need the scheduler's owner approval and never ask.
    #[tokio::test(flavor = "current_thread")]
    async fn scheduled_effects_need_owner_review_and_never_request_consent() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let consent = ConsentManager::default();
                consent.enable_approve_all_for_session("session").unwrap();
                let (owner, calls) = counting_owner("terminal.run", None);
                let executor = owner.executor(consent.clone(), &["terminal.run"]);
                let mut scheduled = context();
                scheduled.origin = ExecutionOrigin::Scheduler;
                scheduled.runtime_mode = RuntimeMode::FullAccess;
                let approved = ExecuteOptions {
                    scheduler_approved: true,
                    ..ExecuteOptions::default()
                };
                let listing = json!({"command":"ls"});
                let unreviewed = executor
                    .execute("terminal.run", &listing, &scheduled, ExecuteOptions::default())
                    .await
                    .unwrap();
                assert!(!unreviewed.ok);
                assert_eq!(unreviewed.message, "Review this job's action in Jobs before it can run.");
                assert_eq!(unreviewed.data, Some(json!({"scheduleReviewRequired":true})));
                let irreversible = executor
                    .execute("terminal.run", &json!({"command":"git reset --hard"}), &scheduled, approved)
                    .await
                    .unwrap();
                assert_eq!(
                    irreversible,
                    crate::security::consent_executor::ToolResult::message(
                        false,
                        "This action requires interactive approval and cannot run as a scheduled job."
                    )
                );
                assert!(consent.list_pending(Some("session")).is_empty());
                assert_eq!(calls.get(), 0);
                let reviewed = executor
                    .execute("terminal.run", &listing, &scheduled, approved)
                    .await
                    .unwrap();
                assert!(reviewed.ok, "{reviewed:?}");
                assert_eq!(calls.get(), 1);
                owner.stop().await;
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancelled_pending_consent_cleans_up_without_registry_dispatch() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (owner, calls) = counting_owner("terminal.run", None);
                let PendingRequest {
                    consent,
                    executor,
                    cancellation,
                    task,
                    id,
                } = pending_terminal(&owner).await;
                cancellation.cancel();
                assert!(!timeout(WAIT, task).await.unwrap().unwrap().unwrap().ok);
                timeout(WAIT, async {
                    while !consent.list_pending(Some("session")).is_empty() {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
                assert!(!consent.approve(&id, None, None).unwrap());
                timeout(WAIT, async {
                    loop {
                        match executor
                            .execute(
                                "terminal.run",
                                &json!({}),
                                &context(),
                                ExecuteOptions {
                                    dry_run: true,
                                    ..ExecuteOptions::default()
                                },
                            )
                            .await
                        {
                            Ok(_) => break,
                            Err(error) => assert_eq!(error, "tool execution capacity unavailable"),
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("capacity was not returned");
                assert_eq!(calls.get(), 0);
                owner.stop().await;
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn approved_pending_consent_dispatches_and_retains_capacity() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let gate = Rc::new(Gate::default());
                let (owner, calls) = counting_owner("terminal.run", Some(gate.clone()));
                let PendingRequest {
                    consent,
                    executor,
                    task,
                    id,
                    ..
                } = pending_terminal(&owner).await;
                assert!(consent.approve(&id, None, None).unwrap());
                timeout(WAIT, gate.started.notified())
                    .await
                    .expect("approved tool did not start");
                assert_eq!(calls.get(), 1);
                assert_eq!(
                    executor
                        .execute(
                            "terminal.run",
                            &json!({}),
                            &context(),
                            ExecuteOptions::default()
                        )
                        .await
                        .unwrap_err(),
                    "tool execution capacity unavailable"
                );
                gate.release.notify_one();
                let result = timeout(WAIT, task).await.unwrap().unwrap().unwrap();
                assert!(result.ok);
                assert_eq!(result.message, "done");
                assert!(consent.list_pending(Some("session")).is_empty());
                assert_eq!(calls.get(), 1);
                owner.stop().await;
            })
            .await;
    }

    #[tokio::test(flavor = "current_thread")]
    async fn cancellation_wins_when_approval_and_cancellation_are_ready() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let (owner, calls) = counting_owner("terminal.run", Some(Rc::new(Gate::default())));
                let PendingRequest {
                    consent,
                    executor,
                    cancellation,
                    task,
                    id,
                } = pending_terminal(&owner).await;
                assert!(consent.approve(&id, None, None).unwrap());
                cancellation.cancel();
                let result = timeout(WAIT, task).await.unwrap().unwrap().unwrap();
                assert!(!result.ok);
                assert_eq!(calls.get(), 0);
                assert!(consent.list_pending(Some("session")).is_empty());
                let probe = executor
                    .execute(
                        "terminal.run",
                        &json!({}),
                        &context(),
                        ExecuteOptions {
                            dry_run: true,
                            ..ExecuteOptions::default()
                        },
                    )
                    .await;
                assert!(probe.is_ok(), "admission must be returned");
                owner.stop().await;
            })
            .await;
    }
}
