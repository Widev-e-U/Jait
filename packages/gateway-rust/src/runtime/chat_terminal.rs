//! PTY-backed `terminal.run` for chat turns: the session terminals of the reference
//! `terminal-tools.ts`.
//!
//! A chat command runs in a real terminal the owner can see, not in a hidden one-shot shell. Each
//! owner, session and project root keeps one terminal that later commands reuse, so `cd` and
//! exported variables carry over the way they do for a user typing. A command claims its terminal
//! for as long as it runs. A second command that arrives meanwhile gets a terminal of its own.
//!
//! The tool card needs the terminal id and the output offset while the command runs, so the claim
//! is pushed on `terminal.execution` before the command reaches the PTY, and the completion
//! follows with the end offset. A call that ends without a retainable slice (cancelled, timed out,
//! failed) releases the terminal with `execution: null`. Only the owner's clients receive these
//! frames. Cancellation and timeouts kill the terminal's foreground job, and that terminal is not
//! reused afterwards.
use crate::{
    routes::terminals::{TerminalHandle, TerminalRoutes, TerminalRun, exit_marker, finish_output},
    security::consent_executor::ToolExecutionContext,
    ws::WsHub,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

/// The composed hub, filled in once the WebSocket transport exists.
pub(crate) type HubSlot = Arc<Mutex<Option<Arc<WsHub>>>>;

/// Owner, session and project root of one session terminal.
type SessionKey = (String, String, String);

#[derive(Default)]
struct State {
    by_session: HashMap<SessionKey, String>,
    busy: HashSet<String>,
}

#[derive(Clone)]
pub struct ChatTerminals {
    routes: TerminalRoutes,
    hub: HubSlot,
    state: Arc<Mutex<State>>,
}

/// Releases a terminal claim when the command ends, however it ends.
struct Claim {
    state: Arc<Mutex<State>>,
    terminal_id: String,
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.busy.remove(&self.terminal_id);
        }
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl ChatTerminals {
    pub(crate) fn new(routes: TerminalRoutes, hub: HubSlot) -> Self {
        Self {
            routes,
            hub,
            state: Arc::default(),
        }
    }

    /// Run one command and return the host result `TerminalTools` shapes: `output`, `exitCode`,
    /// `timedOut`, `terminalId` and the offsets, or `error` when the command was stopped.
    pub(crate) async fn run(
        &self,
        context: &ToolExecutionContext,
        command: &str,
        preferred: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (terminal_id, handle, _claim) = self.claim(context, preferred)?;
        let output_offset = handle.output_since(usize::MAX).next;
        let mut execution = json!({
            "command": command,
            "actionId": context.action_id,
            "startedAt": now(),
            "completedAt": null,
            "outputOffset": output_offset,
            "outputEndOffset": null,
            "isBackground": false,
            "watched": null,
        });
        self.announce(context, &terminal_id, execution.clone());
        let marker = exit_marker();
        let run = handle.run(TerminalRun {
            command,
            marker: &marker,
            timeout_ms: timeout.as_millis() as f64,
        });
        let outcome = tokio::select! {
            biased;
            _ = context.cancellation.wait_cancelled() => None,
            outcome = run => Some(outcome),
        };
        let stopped = |error: String| {
            let _ = handle.interrupt();
            self.forget(&terminal_id);
            self.announce(context, &terminal_id, Value::Null);
            error
        };
        let outcome = match outcome {
            None => return Err(stopped("Command was cancelled".into())),
            Some(Err(error)) => return Err(stopped(format!("Cannot run command: {error}"))),
            Some(Ok(outcome)) if outcome.timed_out => {
                let error = format!(
                    "Command timed out after {}ms and was stopped",
                    timeout.as_millis()
                );
                return Ok(json!({ "error": stopped(error) }));
            }
            Some(Ok(outcome)) => outcome,
        };
        let end = handle.output_since(usize::MAX);
        if end.closed {
            self.forget(&terminal_id);
        }
        execution["completedAt"] = json!(now());
        execution["outputEndOffset"] = json!(end.next);
        self.announce(context, &terminal_id, execution);
        Ok(json!({
            "output": finish_output(&outcome.raw_output, command, &marker),
            "exitCode": outcome.exit_code,
            "timedOut": false,
            "terminalId": terminal_id,
            "outputOffset": output_offset,
            "outputEndOffset": end.next,
        }))
    }

    /// The terminal this command runs in: the one the call named, which the caller must own and
    /// which must be idle, else the session's idle terminal, else a new one.
    fn claim(
        &self,
        context: &ToolExecutionContext,
        preferred: Option<&str>,
    ) -> Result<(String, Arc<dyn TerminalHandle>, Claim), String> {
        let live = |id: &str| {
            self.routes
                .owned_handle(&context.user_id, id)
                .filter(|handle| !handle.output_since(usize::MAX).closed)
        };
        let claim = |id: String| Claim {
            state: self.state.clone(),
            terminal_id: id,
        };
        if let Some(id) = preferred {
            let handle =
                live(id).ok_or_else(|| format!("Requested terminal {id} is not running"))?;
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Terminal state is unavailable")?;
            if !state.busy.insert(id.to_owned()) {
                return Err(format!(
                    "Requested terminal {id} is still running a command. Wait for it to finish instead of sending another command to that terminal."
                ));
            }
            return Ok((id.to_owned(), handle, claim(id.to_owned())));
        }
        let key = (
            context.user_id.clone(),
            context.session_id.clone(),
            context.project_root.to_string_lossy().into_owned(),
        );
        {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Terminal state is unavailable")?;
            if let Some(id) = state.by_session.get(&key).cloned() {
                match live(&id) {
                    Some(handle) if !state.busy.contains(&id) => {
                        state.busy.insert(id.clone());
                        return Ok((id.clone(), handle, claim(id)));
                    }
                    Some(_) => {}
                    None => {
                        state.by_session.remove(&key);
                    }
                }
            }
        }
        let id = self
            .routes
            .spawn_for_tool(&context.user_id, &context.session_id, &key.2)?;
        let handle = live(&id).ok_or("Terminal runtime is not attached")?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Terminal state is unavailable")?;
        state.by_session.entry(key).or_insert_with(|| id.clone());
        state.busy.insert(id.clone());
        Ok((id.clone(), handle, claim(id)))
    }

    /// Stop reusing a terminal whose command was stopped or whose shell has ended.
    fn forget(&self, terminal_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.by_session.retain(|_, id| id != terminal_id);
        }
    }

    /// `broadcastTerminalExecution`: the owner's clients, labelled with the session.
    fn announce(&self, context: &ToolExecutionContext, terminal_id: &str, execution: Value) {
        if let Ok(slot) = self.hub.lock()
            && let Some(hub) = slot.as_ref()
        {
            hub.broadcast_to_user_session(
                &context.user_id,
                &context.session_id,
                "terminal.execution",
                json!({ "terminalId": terminal_id, "execution": execution }),
            );
        }
    }
}
