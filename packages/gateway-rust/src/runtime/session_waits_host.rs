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
    ConsentManager, ConsentQueueEvent, ConsentStatus, PendingIdentity,
};
use crate::services::attention::{AttentionKind, attention_key};
use crate::services::session_waits::{
    RaiseSessionWaitInput, SessionWait, SessionWaitKind, SessionWaitService,
};

/// Receives `(sessionId, {sessionId, waits})` for each committed change, in order.
pub(crate) type WaitSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

enum Command {
    Raise(RaiseSessionWaitInput),
    Clear(String),
    /// Replace every consent wait with these pending requests (after a lost transition).
    SyncConsent(Vec<RaiseSessionWaitInput>),
    Snapshot(tokio::sync::oneshot::Sender<Vec<SessionWait>>),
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
    pub(crate) fn spawn(sink: WaitSink) -> std::io::Result<Self> {
        let (commands, receive) = mpsc::channel::<Command>();
        std::thread::Builder::new()
            .name("session-waits".into())
            .spawn(move || {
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
                        Command::SyncConsent(pending) => {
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
    }

    pub(crate) fn question_resolved(&self, request_id: &str) {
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

    /// Rebuild the consent waits from the queue's still-pending requests.
    fn sync_consent(&self, consent: &ConsentManager, pending: Vec<PendingIdentity>) {
        let pending = pending
            .into_iter()
            .filter_map(|identity| {
                let request = consent.get_request(&identity.id)?.snapshot();
                (request.status == ConsentStatus::Pending)
                    .then(|| consent_wait(&request.id, &request.session_id, &request.tool_name))
            })
            .collect();
        let _ = self.commands.send(Command::SyncConsent(pending));
    }

    /// Mirror the consent queue into consent waits (`index.ts` `ConsentManager.onRequest` /
    /// `onDecision`) until `stop` is cancelled. A lost transition resubscribes and rebuilds
    /// the consent waits from the pending queue, so no stale "Waiting for approval" remains.
    pub(crate) fn spawn_consent_bridge(
        &self,
        consent: ConsentManager,
        stop: ProcessCancellation,
    ) -> Result<(), &'static str> {
        let (initial, mut events) = consent.try_subscribe_pending_changes()?;
        let waits = self.clone();
        tokio::spawn(async move {
            waits.sync_consent(&consent, initial);
            loop {
                let event = tokio::select! {
                    _ = stop.wait_cancelled() => return,
                    event = events.recv() => event,
                };
                match event {
                    Ok(ConsentQueueEvent::Required(request)) => {
                        // A request resolved before this event was read stays cleared.
                        if consent.get_request(&request.id).is_some() {
                            waits.consent_required(
                                &request.id,
                                &request.session_id,
                                &request.tool_name,
                            );
                        }
                    }
                    Ok(ConsentQueueEvent::Resolved { decision, .. }) => {
                        waits.consent_resolved(&decision.request_id);
                    }
                    Ok(ConsentQueueEvent::FinalizationComplete) => {}
                    Ok(ConsentQueueEvent::SnapshotRequired) | Err(RecvError::Lagged(_)) => loop {
                        match consent.try_subscribe_pending_changes() {
                            Ok((pending, receiver)) => {
                                events = receiver;
                                waits.sync_consent(&consent, pending);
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
        let waits = SessionWaits::spawn(sink).unwrap();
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
        let waits = SessionWaits::spawn(Arc::new(|_: &str, _: Value| {})).unwrap();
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
            .spawn_consent_bridge(consent.clone(), stop.clone())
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
