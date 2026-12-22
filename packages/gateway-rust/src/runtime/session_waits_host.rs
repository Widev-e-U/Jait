//! Per-chat waiting state on the socket (`session-wait.updated` / `session-wait.snapshot`).
//!
//! `services::session_waits::SessionWaitService` is the reference's registry, kept single
//! threaded like the Node event loop it mirrors. This host gives it one dedicated thread and
//! a `Send` handle, so consent and question callbacks from any runtime worker raise and clear
//! waits in the order they happened. Every change sends the session's full list to the
//! session's owners, as `index.ts` does through `sessionWaits.setBroadcaster`.
use std::sync::{Arc, mpsc};

use serde_json::{Value, json};

use tokio::sync::broadcast::error::RecvError;

use crate::contracts::bounded_json::Utf16Text;
use crate::execution::process_runner::ProcessCancellation;
use crate::security::consent_manager::{
    ConsentManager, ConsentQueueEvent, ConsentRequest, ConsentStatus, DecisionVia, PendingIdentity,
};
use crate::security::contracts::Risk;
use crate::security::control_access::{
    REPOSITORY_GENERATION_CONSENT_PREFIX, is_virtual_consent_session,
};
use crate::services::attention::{
    AttentionActionKind, AttentionClearedReason, AttentionData, AttentionKind, AttentionQuestion,
    AttentionService, AttentionSink, AttentionTransport, RaiseInput, SinkFuture,
    attention_actions_for_question, attention_key, consent_attention_actions,
};
use crate::services::session_waits::{
    RaiseSessionWaitInput, SessionWait, SessionWaitKind, SessionWaitService,
};

/// Receives `(sessionId, {sessionId, waits})` for each committed change, in order.
pub(crate) type WaitSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

#[derive(Default)]
pub(crate) struct ConsentAttentionTarget {
    pub(crate) user_id: Option<String>,
    pub(crate) origin_session_id: Option<String>,
}

/// Resolve an approval's audience and originating chat, including virtual workflows.
pub(crate) type ConsentAttentionResolver = Arc<
    dyn Fn(String) -> futures_util::future::BoxFuture<'static, ConsentAttentionTarget>
        + Send
        + Sync,
>;

enum Command {
    Raise(RaiseSessionWaitInput),
    Clear(String),
    /// Replace every consent wait and consent attention item with these pending requests
    /// (after a lost transition).
    SyncConsent(Vec<(RaiseSessionWaitInput, RaiseInput)>),
    Snapshot(tokio::sync::oneshot::Sender<Vec<SessionWait>>),
    AttentionRaise(Box<RaiseInput>),
    AttentionClear(AttentionKind, String, AttentionClearedReason),
}

/// `encodeURIComponent` for attention links.
const URI_COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

fn attention_link(session: &str, param: &str, request_id: &str) -> String {
    format!(
        "/?session={}&{param}={}",
        percent_encoding::utf8_percent_encode(session, URI_COMPONENT),
        percent_encoding::utf8_percent_encode(request_id, URI_COMPONENT)
    )
}

/// The consent attention item `index.ts` raises in `ConsentManager.onRequest`.
fn consent_attention(request: &ConsentRequest, target: ConsentAttentionTarget) -> RaiseInput {
    let mut actions = consent_attention_actions();
    if request.individual_approval == Some(true) || request.session_id.starts_with("workflow:") {
        actions.retain(|action| action.kind != AttentionActionKind::ApproveAll);
    }
    let link = if request
        .session_id
        .starts_with(REPOSITORY_GENERATION_CONSENT_PREFIX)
    {
        format!(
            "/?consent={}",
            percent_encoding::utf8_percent_encode(&request.id, URI_COMPONENT)
        )
    } else {
        let session = target
            .origin_session_id
            .as_deref()
            .unwrap_or(&request.session_id);
        attention_link(session, "consent", &request.id)
    };
    RaiseInput {
        data: AttentionData {
            kind: AttentionKind::Consent,
            request_id: request.id.clone(),
            session_id: request.session_id.clone(),
            title: "Approval needed".into(),
            body: if request.summary.is_empty() {
                format!("{} wants to run.", request.tool_name)
            } else {
                request.summary.clone()
            },
            // High-risk actions block the agent on a timer, so they get heads-up treatment.
            urgent: request.risk == Risk::High,
            actions,
            link,
            detail: Some(json!(request)),
            expires_at: Some(request.expires_at.clone()),
        },
        user_id: target.user_id,
        created_at: None,
    }
}

/// The question attention item `index.ts` raises in `UserQuestionService.onRequest`.
fn question_attention(request: &crate::services::input_requests::InputRequest) -> RaiseInput {
    let questions: Vec<AttentionQuestion> = request
        .details
        .get("questions")
        .cloned()
        .and_then(|questions| serde_json::from_value(questions).ok())
        .unwrap_or_default();
    let body = request
        .details
        .get("questions")
        .and_then(|questions| questions.get(0))
        .and_then(|first| first.get("question"))
        .and_then(Value::as_str)
        .unwrap_or("Jait needs your input to continue.");
    RaiseInput {
        data: AttentionData {
            kind: AttentionKind::Question,
            request_id: request.id.clone(),
            session_id: request.session_id.clone(),
            title: request.title.clone(),
            body: body.into(),
            urgent: request.details.get("attention").and_then(Value::as_str) == Some("urgent"),
            actions: attention_actions_for_question(&questions),
            link: attention_link(&request.session_id, "question", &request.id),
            detail: Some(json!(request)),
            expires_at: request.expires_at.clone(),
        },
        user_id: request.user_id.clone().filter(|user| !user.is_empty()),
        created_at: None,
    }
}

pub(crate) struct AttentionHost {
    pub(crate) transport: Box<dyn AttentionTransport + Send>,
    pub(crate) sink: Option<Arc<dyn AttentionSink>>,
    pub(crate) spawn: Box<dyn Fn(SinkFuture) + Send>,
}

/// Persists attention receipts and delivers events once the composed hub is mounted.
pub(crate) struct HubAttention {
    pub(crate) hub: std::sync::Weak<std::sync::Mutex<Option<Arc<crate::ws::WsHub>>>>,
    pub(crate) database: crate::db::worker::DatabaseWorker,
    pub(crate) runtime: tokio::runtime::Handle,
}

impl HubAttention {
    fn hub(&self) -> Option<Arc<crate::ws::WsHub>> {
        self.hub.upgrade()?.lock().ok()?.clone()
    }

    fn send(&self, user_id: Option<&str>, event: Value) {
        if let Some(hub) = self.hub() {
            let session = event["sessionId"].as_str().unwrap_or_default().to_owned();
            hub.broadcast_attention(user_id, &session, &|_| event.clone());
        }
    }
}

impl AttentionTransport for HubAttention {
    fn track_notification(&self, user: &str, key: &str) -> Result<bool, String> {
        let (user, key) = (user.to_owned(), key.to_owned());
        self.runtime
            .block_on(self.database.run(move |db| {
                Ok(crate::services::notification_delivery::track(
                    db, &user, &key,
                )?)
            }))
            .map_err(|error| error.to_string())
    }

    fn read_notification(&self, user: &str, key: &str) -> Result<(), String> {
        let (owner, id) = (user.to_owned(), key.to_owned());
        let changed = self
            .runtime
            .block_on(self.database.run(move |db| {
                Ok(crate::services::notification_delivery::read(
                    db, &owner, &id,
                )?)
            }))
            .map_err(|error| error.to_string())?;
        if changed && let Some(hub) = self.hub() {
            // The read callback can spawn a mobile push task from this registry thread.
            let _runtime = self.runtime.enter();
            hub.publish_notification_cleared(
                user,
                "",
                crate::services::notification_delivery::receipt(key),
            );
        }
        Ok(())
    }

    fn live_surfaces(&self, user_id: Option<&str>) -> Result<Vec<String>, String> {
        Ok(self
            .hub()
            .map(|hub| hub.live_surfaces(user_id))
            .unwrap_or_default())
    }

    fn broadcast_by_surface(
        &self,
        user_id: Option<&str>,
        event: &dyn Fn(&str) -> Value,
    ) -> Result<(), String> {
        if let Some(hub) = self.hub() {
            let session = event("unknown")["sessionId"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            hub.broadcast_attention(user_id, &session, event);
        }
        Ok(())
    }

    fn broadcast_to_user(&self, user_id: &str, event: Value) -> Result<(), String> {
        self.send(Some(user_id), event);
        Ok(())
    }

    fn broadcast_all(&self, event: Value) -> Result<(), String> {
        self.send(None, event);
        Ok(())
    }
}

fn consent_wait(request_id: &str, session: &str, tool: &str) -> RaiseSessionWaitInput {
    RaiseSessionWaitInput {
        key: attention_key(AttentionKind::Consent, request_id).into(),
        kind: SessionWaitKind::Consent,
        session_id: session.into(),
        label: None,
        // An empty detail is left out, as `input.detail ? {...} : {}` does.
        detail: Some(tool).filter(|tool| !tool.is_empty()).map(Into::into),
        blocking: None,
    }
}

/// Cloneable handle to the registry thread. The thread ends when the last handle drops.
#[derive(Clone)]
pub struct SessionWaits {
    commands: mpsc::Sender<Command>,
}

impl std::fmt::Debug for SessionWaits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionWaits").finish_non_exhaustive()
    }
}

fn text(value: &Utf16Text) -> String {
    String::from_utf16_lossy(&value.0)
}

impl SessionWaits {
    /// Start the registry thread. With an `attention` transport the same thread also keeps
    /// the attention layer (`attention.raised` / `attention.cleared`), raised and cleared on
    /// the same question and consent transitions as the waits, as in `index.ts`.
    pub(crate) fn spawn(sink: WaitSink, attention: Option<AttentionHost>) -> std::io::Result<Self> {
        let (commands, receive) = mpsc::channel::<Command>();
        std::thread::Builder::new()
            .name("session-waits".into())
            .spawn(move || {
                let mut attention = attention.map(|host| {
                    let mut attention = AttentionService::new(
                        host.transport,
                        None,
                        Box::new(crate::security::protocols::now_iso8601),
                        host.spawn,
                    );
                    if let Some(sink) = host.sink {
                        attention.add_sink(sink);
                    }
                    attention
                });
                let service = SessionWaitService::new();
                service.set_broadcaster(Some(std::rc::Rc::new(move |change| {
                    let change = change.borrow();
                    let session = text(&change.session_id);
                    let waits: Vec<SessionWait> = change
                        .waits
                        .iter()
                        .map(|wait| wait.borrow().clone())
                        .collect();
                    sink(&session, json!({"sessionId": session, "waits": waits}));
                    Ok(())
                })));
                while let Ok(command) = receive.recv() {
                    match command {
                        Command::Raise(input) => {
                            let _ = service.raise(input);
                        }
                        Command::Clear(key) => {
                            let _ = service.clear(&Utf16Text::from(key));
                        }
                        Command::AttentionRaise(input) => {
                            if let Some(attention) = attention.as_mut() {
                                let _ = attention.raise(*input);
                            }
                        }
                        Command::AttentionClear(kind, request_id, reason) => {
                            if let Some(attention) = attention.as_mut() {
                                let _ = attention.clear(kind, &request_id, reason, None);
                            }
                        }
                        Command::SyncConsent(pending) => {
                            let (pending, items): (Vec<_>, Vec<_>) = pending.into_iter().unzip();
                            if let Some(attention) = attention.as_mut() {
                                let keep: std::collections::HashSet<String> = items
                                    .iter()
                                    .map(|item: &RaiseInput| item.data.request_id.clone())
                                    .collect();
                                let stale: Vec<String> = attention
                                    .list(None)
                                    .into_iter()
                                    .filter(|item| {
                                        item.data.kind == AttentionKind::Consent
                                            && !keep.contains(&item.data.request_id)
                                    })
                                    .map(|item| item.data.request_id)
                                    .collect();
                                for request_id in stale {
                                    let _ = attention.clear(
                                        AttentionKind::Consent,
                                        &request_id,
                                        AttentionClearedReason::Cancelled,
                                        None,
                                    );
                                }
                                // An item still open is not raised (and notified) again.
                                for item in items {
                                    let key = attention_key(
                                        AttentionKind::Consent,
                                        &item.data.request_id,
                                    );
                                    if attention.get(&key).is_none() {
                                        let _ = attention.raise(item);
                                    }
                                }
                            }
                            let keep: std::collections::HashSet<String> =
                                pending.iter().map(|input| text(&input.key)).collect();
                            let stale: Vec<Utf16Text> = service
                                .snapshot()
                                .iter()
                                .map(|wait| wait.borrow().clone())
                                .filter(|wait| {
                                    wait.kind == SessionWaitKind::Consent
                                        && !keep.contains(&text(&wait.key))
                                })
                                .map(|wait| wait.key)
                                .collect();
                            for key in stale {
                                let _ = service.clear(&key);
                            }
                            for input in pending {
                                let _ = service.raise(input);
                            }
                        }
                        Command::Snapshot(reply) => {
                            let waits = service
                                .snapshot()
                                .iter()
                                .map(|wait| wait.borrow().clone())
                                .collect();
                            let _ = reply.send(waits);
                        }
                    }
                }
            })?;
        Ok(Self { commands })
    }

    fn raise(&self, key: String, kind: SessionWaitKind, session: &str, detail: Option<&str>) {
        let _ = self.commands.send(Command::Raise(RaiseSessionWaitInput {
            key: key.into(),
            kind,
            session_id: session.into(),
            label: None,
            // An empty detail is left out, as `input.detail ? {...} : {}` does.
            detail: detail.filter(|detail| !detail.is_empty()).map(Into::into),
            blocking: None,
        }));
    }

    fn clear(&self, key: String) {
        let _ = self.commands.send(Command::Clear(key));
    }

    /// A `user.ask` question is waiting (`index.ts` `UserQuestionService.onRequest`).
    pub(crate) fn question_requested(
        &self,
        request: &crate::services::input_requests::InputRequest,
    ) {
        let question = request
            .details
            .get("questions")
            .and_then(|questions| questions.get(0))
            .and_then(|first| first.get("question"))
            .and_then(Value::as_str);
        self.raise(
            attention_key(AttentionKind::Question, &request.id),
            SessionWaitKind::Question,
            &request.session_id,
            Some(question.unwrap_or(&request.title)),
        );
        let _ = self
            .commands
            .send(Command::AttentionRaise(Box::new(question_attention(
                request,
            ))));
    }

    /// The question was answered (`submitted`) or ended otherwise (`onResolved`).
    pub(crate) fn question_resolved(&self, request_id: &str, submitted: bool) {
        self.clear(attention_key(AttentionKind::Question, request_id));
        let _ = self.commands.send(Command::AttentionClear(
            AttentionKind::Question,
            request_id.into(),
            if submitted {
                AttentionClearedReason::Answered
            } else {
                AttentionClearedReason::Cancelled
            },
        ));
    }

    /// A command waits for a secret (`index.ts` `SecretInputService.onRequest`). Node keys it
    /// like a question and shows the request title.
    pub(crate) fn secret_requested(&self, request: &crate::services::input_requests::InputRequest) {
        self.raise(
            attention_key(AttentionKind::Question, &request.id),
            SessionWaitKind::Secret,
            &request.session_id,
            Some(&request.title),
        );
    }

    /// The secret was submitted, cancelled or timed out (`onResolved`).
    pub(crate) fn secret_resolved(&self, request_id: &str) {
        self.clear(attention_key(AttentionKind::Question, request_id));
    }

    /// A tool waits for consent (`index.ts` `ConsentManager.onRequest`).
    pub(crate) fn consent_required(&self, request_id: &str, session: &str, tool: &str) {
        let _ = self
            .commands
            .send(Command::Raise(consent_wait(request_id, session, tool)));
    }

    pub(crate) fn consent_resolved(&self, request_id: &str) {
        self.clear(attention_key(AttentionKind::Consent, request_id));
    }

    /// Raise the attention item and then the wait for a pending request, as `onRequest` does.
    fn consent_raised(&self, request: &ConsentRequest, target: ConsentAttentionTarget) {
        let _ = self
            .commands
            .send(Command::AttentionRaise(Box::new(consent_attention(
                request, target,
            ))));
        self.consent_required(&request.id, &request.session_id, &request.tool_name);
    }

    /// Clear the wait and the attention item for a decided request (`onDecision`).
    fn consent_decided(&self, request_id: &str, via: &DecisionVia) {
        self.consent_resolved(request_id);
        let _ = self.commands.send(Command::AttentionClear(
            AttentionKind::Consent,
            request_id.into(),
            if *via == DecisionVia::Timeout {
                AttentionClearedReason::Timeout
            } else {
                AttentionClearedReason::Answered
            },
        ));
    }

    /// Rebuild the consent waits and attention items from the queue's still-pending requests.
    async fn sync_consent(
        &self,
        consent: &ConsentManager,
        owner: Option<&ConsentAttentionResolver>,
        pending: Vec<PendingIdentity>,
    ) {
        let mut rebuilt = Vec::new();
        for identity in pending {
            let Some(request) = consent.get_request(&identity.id) else {
                continue;
            };
            let request = request.snapshot();
            if request.status != ConsentStatus::Pending {
                continue;
            }
            let target = match owner {
                Some(owner) => owner(request.session_id.clone()).await,
                None => ConsentAttentionTarget::default(),
            };
            if is_virtual_consent_session(&request.session_id) && target.user_id.is_none() {
                continue;
            }
            rebuilt.push((
                consent_wait(&request.id, &request.session_id, &request.tool_name),
                consent_attention(&request, target),
            ));
        }
        let _ = self.commands.send(Command::SyncConsent(rebuilt));
    }

    /// Mirror the consent queue into consent waits and attention items (`index.ts`
    /// `ConsentManager.onRequest` / `onDecision`) until `stop` is cancelled. A lost transition
    /// resubscribes and rebuilds both from the pending queue, so no stale "Waiting for
    /// approval" or notification remains. `owner` names each item's user.
    pub(crate) fn spawn_consent_bridge(
        &self,
        consent: ConsentManager,
        owner: Option<ConsentAttentionResolver>,
        stop: ProcessCancellation,
    ) -> Result<(), &'static str> {
        let (initial, mut events) = consent.try_subscribe_pending_changes()?;
        let waits = self.clone();
        tokio::spawn(async move {
            waits.sync_consent(&consent, owner.as_ref(), initial).await;
            loop {
                let event = tokio::select! {
                    _ = stop.wait_cancelled() => return,
                    event = events.recv() => event,
                };
                match event {
                    Ok(ConsentQueueEvent::Required(request)) => {
                        let target = match &owner {
                            Some(owner) => owner(request.session_id.clone()).await,
                            None => ConsentAttentionTarget::default(),
                        };
                        if is_virtual_consent_session(&request.session_id)
                            && target.user_id.is_none()
                        {
                            continue;
                        }
                        // A request resolved before this event was read stays cleared.
                        if consent.get_request(&request.id).is_some() {
                            waits.consent_raised(&request, target);
                        }
                    }
                    Ok(ConsentQueueEvent::Resolved { decision, .. }) => {
                        waits.consent_decided(&decision.request_id, &decision.decided_via);
                    }
                    Ok(ConsentQueueEvent::FinalizationComplete) => {}
                    Ok(ConsentQueueEvent::SnapshotRequired) | Err(RecvError::Lagged(_)) => loop {
                        match consent.try_subscribe_pending_changes() {
                            Ok((pending, receiver)) => {
                                events = receiver;
                                waits.sync_consent(&consent, owner.as_ref(), pending).await;
                                break;
                            }
                            Err(_) => tokio::select! {
                                _ = stop.wait_cancelled() => return,
                                _ = tokio::time::sleep(std::time::Duration::from_millis(50)) => {}
                            },
                        }
                    },
                    Err(RecvError::Closed) => return,
                }
            }
        });
        Ok(())
    }

    /// Every outstanding wait, blocking kinds first, for the reconnect snapshot.
    /// `None` when the registry thread is gone.
    pub(crate) async fn snapshot(&self) -> Option<Vec<SessionWait>> {
        let (reply, receive) = tokio::sync::oneshot::channel();
        self.commands.send(Command::Snapshot(reply)).ok()?;
        receive.await.ok()
    }

    /// Blocking snapshot for synchronous callers on non-runtime threads (the
    /// database worker running loop checks). Empty when the registry is gone.
    pub(crate) fn snapshot_blocking(&self) -> Vec<SessionWait> {
        let (reply, receive) = tokio::sync::oneshot::channel();
        if self.commands.send(Command::Snapshot(reply)).is_err() {
            return Vec::new();
        }
        receive.blocking_recv().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[tokio::test]
    async fn changes_reach_the_sink_in_order_and_the_snapshot_lists_open_waits() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let seen = seen.clone();
            Arc::new(move |session: &str, payload: Value| {
                seen.lock().unwrap().push((session.to_owned(), payload));
            }) as WaitSink
        };
        let waits = SessionWaits::spawn(sink, None).unwrap();
        waits.consent_required("c1", "s1", "file.write");
        // An identical raise does not broadcast again.
        waits.consent_required("c1", "s1", "file.write");
        waits.consent_required("c2", "s2", "terminal.run");
        waits.consent_resolved("c1");
        waits.consent_resolved("missing");
        let snapshot = waits.snapshot().await.unwrap();
        assert_eq!(
            serde_json::to_value(&snapshot).unwrap(),
            json!([{"key": "consent:c2", "kind": "consent", "sessionId": "s2",
                "label": "Waiting for approval", "detail": "terminal.run", "blocking": true}])
        );
        let seen = seen.lock().unwrap().clone();
        let sessions: Vec<_> = seen.iter().map(|(session, _)| session.as_str()).collect();
        assert_eq!(sessions, ["s1", "s2", "s1"]);
        assert_eq!(seen[0].1["waits"][0]["key"], "consent:c1");
        assert_eq!(seen[2].1, json!({"sessionId": "s1", "waits": []}));
    }

    fn consent_request(action: &str) -> crate::security::consent_manager::RequestConsent {
        use crate::security::{
            consent_manager::{ConsentRequestPolicy, RequestConsent},
            contracts::Risk,
            tool_permissions::{ConsentLevel, PolicySource},
        };
        RequestConsent {
            action_id: action.into(),
            tool_name: "terminal.run".into(),
            summary: "approve".into(),
            preview: Default::default(),
            risk: Risk::High,
            policy: ConsentRequestPolicy {
                consent_level: ConsentLevel::Always,
                description: "fixture".into(),
                known_tool: true,
                source: PolicySource::Profile,
            },
            session_id: "s1".into(),
            timeout_ms: None,
        }
    }

    #[tokio::test]
    async fn workflow_attention_links_to_origin_and_offers_individual_decisions() {
        let consent = ConsentManager::default();
        let pending = consent
            .request_consent(crate::security::consent_manager::RequestConsent {
                session_id: "workflow:run".into(),
                ..consent_request("verify")
            })
            .unwrap();
        let request = consent.get_request(&pending.id).unwrap().snapshot();
        let attention = consent_attention(
            &request,
            ConsentAttentionTarget {
                user_id: Some("owner".into()),
                origin_session_id: Some("origin chat".into()),
            },
        );
        assert_eq!(attention.user_id.as_deref(), Some("owner"));
        assert_eq!(attention.data.session_id, "workflow:run");
        assert_eq!(
            attention.data.link,
            format!("/?session=origin%20chat&consent={}", pending.id)
        );
        assert_eq!(
            attention
                .data
                .actions
                .iter()
                .map(|action| &action.kind)
                .collect::<Vec<_>>(),
            [&AttentionActionKind::Approve, &AttentionActionKind::Reject]
        );
    }

    #[tokio::test]
    async fn repository_consent_links_to_request_and_omits_bulk_attention_action() {
        let consent = ConsentManager::default();
        let pending = consent
            .request_individual_consent(crate::security::consent_manager::RequestConsent {
                session_id: "repository-generation:owner:repo:turn".into(),
                ..consent_request("generate")
            })
            .unwrap();
        let request = consent.get_request(&pending.id).unwrap().snapshot();
        let attention = consent_attention(
            &request,
            ConsentAttentionTarget {
                user_id: Some("owner".into()),
                origin_session_id: None,
            },
        );
        assert_eq!(attention.user_id.as_deref(), Some("owner"));
        assert_eq!(attention.data.link, format!("/?consent={}", pending.id));
        assert_eq!(
            attention
                .data
                .actions
                .into_iter()
                .map(|action| action.kind)
                .collect::<Vec<_>>(),
            [AttentionActionKind::Approve, AttentionActionKind::Reject]
        );
    }

    /// The open wait keys, sorted (the snapshot orders by kind, not by raise order).
    async fn keys_until(waits: &SessionWaits, expected: &[String]) -> Vec<String> {
        let mut expected = expected.to_vec();
        expected.sort();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let mut keys: Vec<String> = waits
                .snapshot()
                .await
                .unwrap()
                .iter()
                .map(|wait| text(&wait.key))
                .collect();
            keys.sort();
            if keys == expected || tokio::time::Instant::now() > deadline {
                return keys;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn consent_bridge_mirrors_the_queue_and_drops_stale_consent_waits() {
        let consent = ConsentManager::default();
        let earlier = consent.request_consent(consent_request("earlier")).unwrap();
        let waits = SessionWaits::spawn(Arc::new(|_: &str, _: Value| {}), None).unwrap();
        // A consent wait the queue no longer holds is cleared; other kinds stay.
        waits.consent_required("gone", "s1", "file.write");
        waits.raise(
            "question:q1".into(),
            SessionWaitKind::Question,
            "s1",
            Some("why?"),
        );
        let stop = ProcessCancellation::default();
        waits
            .spawn_consent_bridge(consent.clone(), None, stop.clone())
            .unwrap();
        let earlier_key = format!("consent:{}", earlier.id);
        assert_eq!(
            keys_until(&waits, &["question:q1".into(), earlier_key.clone()]).await,
            [earlier_key.clone(), "question:q1".to_owned()]
        );
        let later = consent.request_consent(consent_request("later")).unwrap();
        assert!(consent.approve(&earlier.id, None, None).unwrap());
        let later_key = format!("consent:{}", later.id);
        assert_eq!(
            keys_until(&waits, &["question:q1".into(), later_key.clone()]).await,
            [later_key, "question:q1".to_owned()]
        );
        assert!(consent.approve(&later.id, None, None).unwrap());
        assert_eq!(
            keys_until(&waits, &["question:q1".into()]).await,
            ["question:q1"]
        );
        stop.cancel();
    }
}
