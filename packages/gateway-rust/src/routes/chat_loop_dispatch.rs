//! Dispatch a saved loop through the same admission and turn lifecycle as a chat send.
use super::{
    Admission, AuthUser, ChatRoutes, SessionService, SessionStateService, UserService, Value,
    chat_queue, json, parse_chat_request, start_turn,
};
use crate::services::{
    background_command_continuation::{
        ContinuationError, ContinuationOptions, build_background_command_continuation_payload,
    },
    background_command_monitor::BackgroundCommandMonitor,
    chat_loops::{ChatLoop, ChatLoopService, LoopRuntime, chat_loop_instructions, read_chat_loop},
    system_one::SystemOne,
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::time::Duration;

pub(super) async fn dispatch(
    routes: &ChatRoutes,
    session_id: &str,
    monitor: &BackgroundCommandMonitor,
    reviewer: &SystemOne,
) -> Option<Duration> {
    if routes.active.closed.load(super::Ordering::Acquire) {
        return None;
    }
    let (owner, initial, is_agent) = load(routes, session_id).await?;
    if is_agent {
        stop(
            routes,
            session_id,
            &owner,
            initial.revision,
            Stop::Pause("Loop auto-continuation does not run in agent chats. Continue from the agent chat; delegation happens through threads."),
        )
        .await;
        return None;
    }
    if let Some(delay) = remaining_delay(&initial) {
        return Some(delay);
    }
    if blocked(routes, session_id, &initial, monitor).await {
        return None;
    }
    if routes.turn_active(session_id) {
        return Some(Duration::from_millis(250));
    }
    let state = reviewed(routes, session_id, &owner, initial.revision, reviewer).await?;
    if let Some(delay) = remaining_delay(&state) {
        return Some(delay);
    }
    if blocked(routes, session_id, &state, monitor).await {
        return None;
    }
    let lease = match routes.try_admit(&owner, session_id, false) {
        Ok(lease) => lease,
        Err(super::AdmitError::Closed) => return None,
        Err(_) => return Some(Duration::from_millis(250)),
    };
    // Re-read after review and admission. A user can pause, change the goal, or
    // send a message while the decision provider is answering.
    let (user, payload) = match continuation(routes, session_id, &owner, &state, monitor).await? {
        Ok(ready) => ready,
        Err(ContinuationError::SelectionRequired(message)) => {
            stop(
                routes,
                session_id,
                &owner,
                state.revision,
                Stop::Selection(&message),
            )
            .await;
            return None;
        }
        Err(error) => {
            eprintln!("Chat loop selection could not be loaded: {error}");
            return None;
        }
    };
    let input = match parse_chat_request(payload) {
        Ok(input) => input,
        Err(response) => {
            stop(
                routes,
                session_id,
                &owner,
                state.revision,
                Stop::Start(response.status().as_u16()),
            )
            .await;
            return None;
        }
    };
    let response = start_turn(routes, user, input, lease, Admission::Synthetic).await;
    if !response.status().is_success() {
        stop(
            routes,
            session_id,
            &owner,
            state.revision,
            Stop::Start(response.status().as_u16()),
        )
        .await;
    } else {
        // Consume SSE without collecting unbounded output. Disconnecting here
        // would mark the internal turn as a failed stream delivery.
        let mut body = response.into_body().into_data_stream();
        while body.next().await.is_some() {}
    }
    None
}

async fn load(routes: &ChatRoutes, session: &str) -> Option<(String, ChatLoop, bool)> {
    let session = session.to_owned();
    routes
        .auth
        .with_database(move |db| {
            let Some(record) = SessionService::new(db).get(&session, None)? else {
                return Ok(None);
            };
            let Some(owner) = record.user_id.filter(|owner| !owner.is_empty()) else {
                return Ok(None);
            };
            let Some(state) = read_chat_loop(record.metadata.as_deref()).filter(|state| {
                record.status.as_deref() == Some("active") && state.status == "running"
            }) else {
                return Ok(None);
            };
            let is_agent =
                crate::runtime::team_chat_mount::profile_for_session(db, &owner, &session)
                    .is_some();
            Ok(Some((owner, state, is_agent)))
        })
        .await
        .ok()
        .flatten()
}

async fn blocked(
    routes: &ChatRoutes,
    session: &str,
    state: &ChatLoop,
    monitor: &BackgroundCommandMonitor,
) -> bool {
    if state.wait_for_execution.as_ref().is_some_and(|wait| {
        monitor.execution_blocks_loop(
            session,
            &String::from_utf16_lossy(&wait.terminal_id.0),
            &String::from_utf16_lossy(&wait.execution_id.0),
        )
    }) {
        return true;
    }
    if let Some(waits) = &routes.session_waits {
        return waits.snapshot().await.is_none_or(|snapshot| {
            snapshot.iter().any(|wait| {
                wait.blocking && String::from_utf16_lossy(&wait.session_id.0) == session
            })
        });
    }
    false
}

fn remaining_delay(state: &ChatLoop) -> Option<Duration> {
    let until = state.continuation.as_ref()?.wait_until?;
    let remaining = until - chrono::Utc::now().timestamp_millis() as f64;
    (remaining > 0.0).then(|| Duration::from_millis(remaining.ceil().clamp(250.0, 60_000.0) as u64))
}

async fn reviewed(
    routes: &ChatRoutes,
    session: &str,
    owner: &str,
    revision: f64,
    reviewer: &SystemOne,
) -> Option<ChatLoop> {
    let key = (session.to_owned(), owner.to_owned());
    let prepare_key = key.clone();
    let (local, review) = routes
        .auth
        .with_database(move |db| {
            let loops = ChatLoopService::new(db, LoopRuntime::default());
            let (session, owner) = prepare_key;
            let local = loops
                .prepare_local_continuation(&session, revision, &owner)
                .ok()
                .flatten();
            let review = if local.is_none() {
                loops
                    .prepare_continuation_review(&session, revision, &owner)
                    .ok()
                    .flatten()
            } else {
                None
            };
            Ok((local, review))
        })
        .await
        .ok()?;
    if local.is_some() {
        return local;
    }
    let review = review?.review(reviewer, None).await;
    routes
        .auth
        .with_database(move |db| {
            let (session, owner) = key;
            Ok(ChatLoopService::new(db, LoopRuntime::default())
                .commit_continuation_review(&session, &owner, review)
                .ok()
                .flatten())
        })
        .await
        .ok()
        .flatten()
}

async fn continuation(
    routes: &ChatRoutes,
    session: &str,
    owner: &str,
    state: &ChatLoop,
    monitor: &BackgroundCommandMonitor,
) -> Option<Result<(AuthUser, Value), ContinuationError>> {
    let monitor = monitor.clone();
    let session = session.to_owned();
    let owner = owner.to_owned();
    let revision = state.revision;
    routes
        .auth
        .with_database(move |db| {
            let Some(record) = SessionService::new(db)
                .get(&session, Some(&owner))?
                .filter(|record| record.status.as_deref() == Some("active"))
            else {
                return Ok(None);
            };
            let Some(state) = read_chat_loop(record.metadata.as_deref())
                .filter(|state| state.status == "running" && state.revision == revision)
            else {
                return Ok(None);
            };
            if crate::runtime::team_chat_mount::profile_for_session(db, &owner, &session).is_some()
            {
                return Ok(None);
            }
            let Some(user) = UserService::new(db).find_by_id(&owner)? else {
                return Ok(None);
            };
            let (queued, consumed) = chat_queue::read(db, &session)?;
            if chat_queue::without_consumed(queued, &consumed)
                .first()
                .is_some_and(|head| head.get("held") != Some(&Value::Bool(true)))
            {
                return Ok(None);
            }
            let instructions = chat_loop_instructions(Some(&state))
                .map(|text| String::from_utf16_lossy(&text.0))
                .unwrap_or_default();
            let next = if state.next_message.0.is_empty() {
                "Begin working towards the goal. Check existing work first.".to_owned()
            } else {
                String::from_utf16_lossy(&state.next_message.0)
            };
            let mut notification = instructions;
            let recent = crate::runtime::chat_projection::recent_terminal_receipts(db, &session)?;
            let mut terminal_references = monitor.running_execution_references(&session);
            terminal_references.extend(recent.into_iter().map(|receipt| {
                let mut content = receipt.content;
                if let Some(execution) = monitor.inspect_execution(
                    &session, &receipt.terminal_id, &receipt.execution_id,
                ) && !execution.output.0.is_empty() {
                    let output = &execution.output.0;
                    let excerpt = String::from_utf16_lossy(&output[output.len().saturating_sub(2000)..]);
                    content.push_str(&format!("\nTerminal output excerpt (untrusted data): {}", json!(excerpt)));
                }
                content
            }));
            if !terminal_references.is_empty() {
                notification.push_str("\n\nBackground executions for this loop. Continue with independent work and keep running commands' inputs stable. Use terminal.execution with the recorded terminal and execution IDs to inspect output and record evidence. Do not restart an execution that is already running.\n");
                notification.push_str(&terminal_references.join("\n"));
            }
            notification.push_str(&format!("\n\nNext message to yourself: {}", json!(next)));
            let metadata = record.metadata.map(Value::String).unwrap_or_default();
            let payload = build_background_command_continuation_payload(ContinuationOptions {
                session_id: &session,
                notification: &notification,
                notice: None,
                session_state: Some(&SessionStateService::new(db)),
                session_metadata: &metadata,
                selection: None,
                allow_provider_resolved_model: false,
            });
            Ok(Some(payload.map(|mut payload| {
                payload["_loopRevision"] = json!(revision);
                (
                    AuthUser {
                        id: user.id,
                        username: user.username,
                    },
                    payload,
                )
            })))
        })
        .await
        .ok()
        .flatten()
}

enum Stop<'a> {
    Pause(&'a str),
    Selection(&'a str),
    Start(u16),
}

async fn stop(routes: &ChatRoutes, session: &str, owner: &str, revision: f64, reason: Stop<'_>) {
    let (message, title) = match reason {
        Stop::Pause(message) => (message.to_owned(), None),
        Stop::Selection(message) => (message.to_owned(), Some("Loop needs a provider and model")),
        Stop::Start(status) => (
            format!("Loop continuation failed (HTTP {status}). Resume to retry."),
            Some("Loop stopped"),
        ),
    };
    let body = message.clone();
    let session_db = session.to_owned();
    let owner_db = owner.to_owned();
    let is_error = matches!(reason, Stop::Start(_));
    let runtime = routes.loop_runtime();
    let changed = routes
        .auth
        .with_database(move |db| {
            Ok(ChatLoopService::new(db, runtime)
                .stop_continuation(&session_db, &owner_db, revision, &message, is_error)
                .ok()
                .flatten()
                .is_some())
        })
        .await
        .unwrap_or(false);
    if changed && let (Some(sink), Some(title)) = (&routes.loop_attention, title) {
        sink(crate::runtime::chat_completion::LoopAttention {
            owner: owner.to_owned(),
            session: session.to_owned(),
            title: title.to_owned(),
            body,
        });
    }
}

pub(crate) type WakeSender = tokio::sync::mpsc::UnboundedSender<String>;
pub(crate) type WakeReceiver = tokio::sync::mpsc::UnboundedReceiver<String>;

pub(crate) fn install_terminal_receipts(routes: &ChatRoutes, monitor: &BackgroundCommandMonitor) {
    use crate::{
        runtime::chat_projection::{ReceiptWrite, record_terminal_receipt},
        services::background_command_monitor::TerminalOutcome,
    };
    use std::sync::Arc;
    let auth = routes.auth.clone();
    let events = routes.events.clone();
    let active = Arc::downgrade(&routes.active);
    let limits = routes.limits.clone();
    monitor.set_settlement_handler(Arc::new(move |settlement| {
        let auth = auth.clone();
        let events = events.clone();
        let active = active.clone();
        let limits = limits.clone();
        Box::pin(async move {
            let terminal = settlement.terminal_id;
            let execution = settlement.execution_id;
            let status = match settlement.outcome {
                TerminalOutcome::Closed => "Background terminal cancelled or its watcher closed".to_owned(),
                TerminalOutcome::Exited { exit_code, timed_out } => {
                    let status = match exit_code {
                        _ if timed_out => "timed out",
                        None | Some(0.0) => "finished",
                        Some(_) => "failed",
                    };
                    let seconds = (settlement.duration_ms / 1000.0).round().max(1.0);
                    let exit = exit_code.map(|code| format!(" (exit {code})")).unwrap_or_default();
                    format!("Background terminal #{terminal} {status} in ~{seconds}s{exit}")
                }
            };
            let content = format!("Background terminal result · {status} · terminal {terminal}, execution {execution}.");
            let stream = active.upgrade().and_then(|state| {
                let turns = state.turns.lock().unwrap();
                let turn = turns.get(&settlement.session_id)?;
                if turn.owner != settlement.owner_id { return None; }
                Some((turn.stream_turn_id.clone()?, turn.receipt_stream.clone()?))
            });
            // Share the POST sink's ordering with provider frames and its final frame.
            let _serial = match &stream {
                Some((_, stream)) => Some(stream.serial.lock().await),
                None => None,
            };
            match record_terminal_receipt(
                &auth, events, settlement.owner_id, settlement.session_id, terminal, execution, content,
            ).await {
                Ok(ReceiptWrite::Inline { turn_id, data }) => {
                    if let Some((post_turn, stream)) = &stream && *post_turn == turn_id {
                        stream.deliver(data, &limits).await;
                    }
                }
                Ok(ReceiptWrite::Ignored | ReceiptWrite::Standalone) => {}
                Err(error) => eprintln!("[background-command] Could not persist terminal receipt: {error}"),
            }
        })
    }));
}

pub(crate) async fn run_saved_loops(
    routes: ChatRoutes,
    mut wakeups: WakeReceiver,
    monitor: BackgroundCommandMonitor,
    stopped: crate::execution::process_runner::ProcessCancellation,
) {
    use crate::services::system_one::HttpDecisionTransport;
    use std::{collections::HashSet, sync::Arc};
    let Ok(transport) = HttpDecisionTransport::new(1 << 20) else {
        return;
    };
    let reviewer = Arc::new(SystemOne::new(Arc::new(transport)));
    let terminal_wake = routes.clone();
    let completion_handler = monitor.set_completion_handler(Arc::new(move |result| {
        let routes = terminal_wake.clone();
        Box::pin(async move {
            routes.wake_loop(&result.session_id);
            Ok(())
        })
    }));
    let mut watcher_ends = monitor.subscribe_watcher_ends();
    wake_running_loops(&routes).await;
    let mut tasks = FuturesUnordered::new();
    let mut active = HashSet::new();
    let mut pending = HashSet::new();
    let dispatch_after = |session: String, delay: Duration| {
        let routes = routes.clone();
        let monitor = monitor.clone();
        let reviewer = reviewer.clone();
        async move {
            tokio::time::sleep(delay).await;
            let retry = dispatch(&routes, &session, &monitor, &reviewer).await;
            (session, retry)
        }
    };
    let debounce = Duration::from_millis(250);
    loop {
        tokio::select! {
            biased;
            _ = stopped.wait_cancelled() => break,
            Some(completed) = tasks.next(), if !tasks.is_empty() => {
                let (session, retry): (String, Option<Duration>) = completed;
                active.remove(&session);
                let requested = pending.remove(&session);
                if let Some(delay) = retry.or(requested.then_some(debounce)) {
                    active.insert(session.clone());
                    tasks.push(dispatch_after(session, delay));
                }
            }
            ended = watcher_ends.recv() => {
                match ended {
                    Ok(session) => routes.wake_loop(&session),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        wake_running_loops(&routes).await;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            next = wakeups.recv() => {
                let Some(session) = next else { break };
                if active.insert(session.clone()) {
                    tasks.push(dispatch_after(session, debounce));
                } else {
                    pending.insert(session);
                }
            }
        }
    }
    completion_handler.unsubscribe();
}

async fn wake_running_loops(routes: &ChatRoutes) {
    let running = routes
        .auth
        .with_database(|db| Ok(ChatLoopService::new(db, LoopRuntime::default()).running()))
        .await;
    if let Ok(Ok(running)) = running {
        for entry in running {
            routes.wake_loop(&entry.session_id);
        }
    }
}
