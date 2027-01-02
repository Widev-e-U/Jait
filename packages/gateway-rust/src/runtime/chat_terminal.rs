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
//!
//! A command that stops at a password, passphrase or verification-code prompt asks the owner
//! through the secret prompt, and the answer is typed into the terminal without reaching the
//! model. A cancelled or expired prompt interrupts the command.
mod device;
#[cfg(all(test, unix))]
mod private_input_tests;

use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::AuthState,
    routes::terminals::{
        TerminalCommandClaim, TerminalHandle, TerminalRoutes, TerminalRun, TerminalRunOutcome,
        exit_marker, finish_output, strip_ansi,
    },
    security::{
        consent_executor::{EffectAuthority, ToolExecutionContext, watch_project_authority},
        project_source_restrictions::ProjectSourceRestrictions,
    },
    services::{
        background_command_monitor::{BackgroundCommandMonitor, Completion, ExternalOptions},
        input_requests::{SecretInput, SecretInputService, TERMINAL_PASSWORD},
        user_secrets::{SaveSecretParams, UserSecretService},
    },
    ws::WsHub,
};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex},
    time::Duration,
};

/// The composed hub, filled in once the WebSocket transport exists.
pub(crate) type HubSlot = Arc<Mutex<Option<Arc<WsHub>>>>;

/// How often a running command's output is checked for a secret prompt.
const PROMPT_POLL: Duration = Duration::from_millis(100);
/// `terminal-tools.ts` gives the owner two minutes to answer.
const SECRET_TIMEOUT_MS: f64 = 120_000.0;
/// How long a command interrupted at a declined prompt may print before its result is taken.
const DECLINED_SETTLE: Duration = Duration::from_millis(500);
/// Output kept for prompt detection; only the last line matters.
const PROMPT_TAIL_BYTES: usize = 4096;

/// `SECRET_INPUT_PROMPT_PATTERNS`: the interactive prompts that take a secret, matched against
/// the last output line.
static SECRET_PROMPTS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)\[sudo\]\s+password\s+for\s+[^:]+:",
        r"(?im)password:\s*$",
        r"(?i)enter\s+passphrase\s+for\s+key",
        r"(?im)verification\s+code:\s*$",
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("secret prompt pattern"))
    .collect()
});
// Some challenges also end in "password:". Never offer storage for a one-time response.
static ONE_TIME_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:verification|one[\s-]*time|otp|totp|2fa|mfa)\b")
        .expect("one-time prompt pattern")
});
static SSH_COMMAND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*ssh(?:\s|$)").expect("ssh command pattern"));
static SSH_PROMPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:password|passphrase).*:\s*$").expect("ssh prompt pattern")
});

/// `getInteractivePromptLabel`: the trimmed last output line when it is a secret prompt.
fn secret_prompt(output: &str) -> Option<String> {
    let cleaned = strip_ansi(output).replace('\r', "");
    let line = cleaned.rsplit('\n').next().unwrap_or_default().trim();
    (!line.is_empty() && SECRET_PROMPTS.iter().any(|pattern| pattern.is_match(line)))
        .then(|| line.to_owned())
}

/// The prompt title Node picks for a non-elevated command.
fn secret_title(command: &str, prompt: &str) -> &'static str {
    if prompt.to_ascii_lowercase().starts_with("[sudo]") {
        "sudo password"
    } else if SSH_COMMAND.is_match(command) && SSH_PROMPT.is_match(prompt) {
        "SSH password"
    } else {
        "Terminal input required"
    }
}

/// The recent output of one command, read incrementally from its start offset.
struct PromptTail {
    next: usize,
    bytes: Vec<u8>,
}

impl PromptTail {
    fn new(start: usize) -> Self {
        Self {
            next: start,
            bytes: Vec::new(),
        }
    }

    /// Reads new output and returns the prompt when the output now ends at one.
    fn read(&mut self, handle: &dyn TerminalHandle) -> Option<String> {
        let output = handle.output_since(self.next);
        if output.bytes.is_empty() {
            return None;
        }
        self.next = output.next;
        self.bytes.extend_from_slice(&output.bytes);
        let excess = self.bytes.len().saturating_sub(PROMPT_TAIL_BYTES);
        self.bytes.drain(..excess);
        secret_prompt(&String::from_utf8_lossy(&self.bytes))
    }
}

/// Owner, session and project root of one session terminal.
type SessionKey = (String, String, String, Option<String>);

#[derive(Default)]
struct State {
    by_session: HashMap<SessionKey, String>,
}

#[derive(Clone)]
pub struct ChatTerminals {
    auth: AuthState,
    routes: TerminalRoutes,
    device: Option<device::Device>,
    hub: HubSlot,
    state: Arc<Mutex<State>>,
    secrets: Option<SecretInputService>,
    vault: Option<UserSecretService>,
    monitor: BackgroundCommandMonitor,
    authority: EffectAuthority,
    runtime: tokio::runtime::Handle,
}

struct ClaimedCommand {
    terminal_id: String,
    handle: Arc<dyn TerminalHandle>,
    _claim: TerminalCommandClaim,
    output_offset: usize,
    execution: Value,
}

struct CancelUnyielded(Option<ProcessCancellation>);

impl Drop for CancelUnyielded {
    fn drop(&mut self) {
        if let Some(cancellation) = &self.0 {
            cancellation.cancel();
        }
    }
}

pub(super) fn initial_wait(spec: &Value) -> Duration {
    if spec["background"] == true {
        Duration::from_secs(5)
    } else {
        Duration::from_millis(spec["yieldMs"].as_u64().unwrap_or(10_000))
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn execution_not_found() -> Value {
    json!({"ok": false, "message": "Tracked execution not found in this session (or expired)."})
}

impl ChatTerminals {
    pub(crate) fn new(
        auth: AuthState,
        routes: TerminalRoutes,
        hub: HubSlot,
        monitor: BackgroundCommandMonitor,
        authority: EffectAuthority,
    ) -> Self {
        Self {
            auth,
            routes,
            hub,
            state: Arc::default(),
            device: None,
            secrets: None,
            vault: None,
            monitor,
            authority,
            runtime: tokio::runtime::Handle::current(),
        }
    }

    pub(crate) fn ui_control(&self) -> Option<Arc<super::ui_control::UiControlHub>> {
        self.hub
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|hub| Arc::clone(hub.ui_control())))
    }

    fn tracked_handle(&self, ctx: &ToolExecutionContext, id: &str) -> bool {
        self.routes.owned_handle(&ctx.user_id, id).is_some()
            || self
                .routes
                .paired_handle(&ctx.user_id, &ctx.session_id, &ctx.project_root, None, id)
                .is_some()
    }

    pub(super) fn scheduler_views(
        &self,
        context: &ToolExecutionContext,
    ) -> Vec<crate::services::background_command_monitor::ExecutionSnapshot> {
        self.monitor
            .chat_executions(&context.user_id, &context.session_id)
            .into_iter()
            .filter(|s| self.tracked_handle(context, &s.terminal_id))
            .collect()
    }

    pub(crate) async fn execution(&self, input: &Value, context: &ToolExecutionContext) -> Value {
        let (Some(terminal), Some(execution)) =
            (input["terminalId"].as_str(), input["executionId"].as_str())
        else {
            return execution_not_found();
        };
        if self.tracked_handle(context, terminal) {
            match crate::tools::terminal_execution::execute(
                input,
                &context.session_id,
                &self.monitor,
            ) {
                Ok(result) if result.ok || input["action"] != "inspect" => return json!(result),
                Err(message) => return json!({"ok": false, "message": message}),
                Ok(_) => {}
            }
        }
        if input["action"] != "inspect" {
            return execution_not_found();
        }
        let owner = context.user_id.clone();
        let session = context.session_id.clone();
        let terminal = terminal.to_owned();
        let execution = execution.to_owned();
        let stored = self
            .auth
            .with_database(move |db| {
                Ok(super::chat_projection::read_terminal_output(
                    db, &owner, &session, &terminal, &execution,
                )?)
            })
            .await;
        match stored {
            Ok(Some(snapshot)) => json!(crate::tools::terminal_execution::ExecutionResult {
                ok: true,
                message: format!("Command {}", snapshot.status),
                data: Some(snapshot.into()),
            }),
            Ok(None) => execution_not_found(),
            Err(_) => json!({"ok": false, "message": "Could not read tracked execution output."}),
        }
    }

    /// Answers password prompts through the owner's secret prompt.
    pub(crate) fn with_secrets(
        mut self,
        secrets: SecretInputService,
        vault: UserSecretService,
    ) -> Self {
        self.vault = Some(vault);
        self.secrets = Some(secrets);
        self
    }

    pub(super) fn secrets(&self) -> Option<SecretInputService> {
        self.secrets.clone()
    }

    /// Run one command and return the host result `TerminalTools` shapes: `output`, `exitCode`,
    /// `timedOut`, `terminalId` and the offsets, or `error` when the command was stopped.
    pub(crate) async fn run(
        &self,
        context: &ToolExecutionContext,
        command: &str,
        preferred: Option<&str>,
        timeout: Duration,
        initial_wait: Option<Duration>,
        background: bool,
    ) -> Result<Value, String> {
        if context.cancellation.is_cancelled() {
            return Err("Command was cancelled".into());
        }
        self.check_local_source_policy(context).await?;
        if context.cancellation.is_cancelled() {
            return Err("Command was cancelled".into());
        }
        let (terminal_id, handle, claim) = self.claim(context, preferred).await?;
        let output_offset = handle.output_since(usize::MAX).next;
        let execution = json!({
            "command": command,
            "executionId": context.action_id,
            "actionId": context.action_id,
            "startedAt": now(),
            "completedAt": null,
            "outputOffset": output_offset,
            "outputEndOffset": null,
            "isBackground": background,
            "watched": null,
        });
        self.announce(context, &terminal_id, execution.clone());
        let claimed = ClaimedCommand {
            terminal_id: terminal_id.clone(),
            handle,
            _claim: claim,
            output_offset,
            execution,
        };
        let Some(initial_wait) = initial_wait.filter(|wait| *wait < timeout) else {
            return self.run_claimed(context, command, timeout, claimed).await;
        };

        let cancellation = ProcessCancellation::default();
        let mut cancel_unyielded = CancelUnyielded(Some(cancellation.clone()));
        let mut command_context = context.clone();
        command_context.cancellation = cancellation.clone();
        let terminals = self.clone();
        let cmd = command.to_owned();
        let started_at = chrono::Utc::now().timestamp_millis() as f64;
        // The per-turn registry shuts down at turn end. Run on the gateway's runtime
        // and keep checking the same authority after the tool result has returned.
        let mut job = self.runtime.spawn(async move {
            let mut running =
                std::pin::pin!(terminals.run_claimed(&command_context, &cmd, timeout, claimed));
            tokio::select! {
                biased;
                result = &mut running => result,
                Some(reason) = watch_project_authority(&terminals.authority, &command_context) => {
                    command_context.cancellation.cancel();
                    let _ = running.await;
                    Err(reason)
                }
            }
        });
        tokio::select! {
            biased;
            _ = context.cancellation.wait_cancelled() => {
                cancellation.cancel();
                return job.await.map_err(|error| error.to_string())?;
            }
            result = &mut job => return result.map_err(|error| error.to_string())?,
            _ = tokio::time::sleep(initial_wait) => {}
        }

        let (settled, completion) = tokio::sync::oneshot::channel();
        let cancel_command = cancellation.clone();
        let watched = {
            let _runtime = self.runtime.enter();
            self.monitor.track_chat_external(
                context.user_id.clone(),
                ExternalOptions {
                    session_id: context.session_id.clone(),
                    terminal_id: terminal_id.clone(),
                    command: command.to_owned(),
                    started_at,
                    should_notify: None,
                    on_cancel: Some(Arc::new(move || {
                        cancel_command.cancel();
                        Ok(())
                    })),
                    execution_id: Some(context.action_id.clone()),
                    // The live PTY stream is owner-scoped. The model receives only
                    // settled output, after the secret-answer redaction has run.
                    get_output: None,
                },
                Box::pin(async move { completion.await.map_err(|error| error.to_string()) }),
            )
        };
        if !watched {
            // Never hand out an execution reference without a watcher. The caller
            // remains responsible for cancellation until the command settles.
            return tokio::select! {
                result = &mut job => result.map_err(|error| error.to_string())?,
                _ = context.cancellation.wait_cancelled() => {
                    cancellation.cancel();
                    job.await.map_err(|error| error.to_string())?
                }
            };
        }
        self.runtime.spawn(async move {
            let Ok(Ok(result)) = job.await else { return };
            let _ = settled.send(Completion {
                exit_code: result["exitCode"].as_f64(),
                timed_out: result["timedOut"] == true,
                output: result["output"].as_str().unwrap_or_default().into(),
            });
        });
        cancel_unyielded.0 = None;
        Ok(json!({
            "pending": true,
            "watched": true,
            "terminalId": terminal_id,
            "executionId": context.action_id,
            "outputOffset": output_offset,
        }))
    }

    async fn check_local_source_policy(
        &self,
        context: &ToolExecutionContext,
    ) -> Result<(), String> {
        if self.device.is_none() {
            ProjectSourceRestrictions::require_unrestricted_reads(
                &self.auth.worker(),
                &context.user_id,
            )
            .await
            .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    async fn private_prompt(
        &self,
        context: &ToolExecutionContext,
        command: &str,
        prompt: String,
        repeated: bool,
    ) -> SecretInput {
        let title = secret_title(command, &prompt);
        let mut input = SecretInput {
            session_id: context.session_id.clone(),
            user_id: Some(context.user_id.clone()),
            requested_by: Some("terminal.run".into()),
            title: if repeated {
                format!("{title} · Try again")
            } else {
                title.into()
            },
            prompt,
            command: Some(command.into()),
            timeout_ms: Some(SECRET_TIMEOUT_MS),
            ..Default::default()
        };
        let Some(vault) = self.vault.clone() else {
            return input;
        };
        if ONE_TIME_PROMPT.is_match(&input.prompt) {
            return input;
        }

        // Restrict reuse to this exact operation without storing command text in the vault.
        // The vault additionally restricts every lookup and save to the owner.
        use sha2::{Digest, Sha256};
        let scope = json!([
            context.project_root.to_string_lossy(),
            self.device.as_ref().map(|d| &d.node),
            command,
            input.prompt
        ]);
        let key = format!("{:x}", Sha256::digest(scope.to_string().as_bytes()));
        if !repeated {
            let owner = context.user_id.clone();
            let lookup = key.clone();
            input.saved_secret_id = self
                .auth
                .with_read_database(move |db| {
                    Ok(vault
                        .list(db, Some(&owner), Some(TERMINAL_PASSWORD))?
                        .into_iter()
                        .find(|r| r.key == lookup)
                        .map(|r| r.id))
                })
                .await
                .ok()
                .flatten();
        }
        input.rememberable = Some(true);
        input.remember_label = Some(format!("{} · {}", input.prompt, &key[..8]));
        input.secret_type = Some(TERMINAL_PASSWORD.into());
        input.secret_key = Some(key);
        input
    }

    async fn run_claimed(
        &self,
        context: &ToolExecutionContext,
        command: &str,
        timeout: Duration,
        claimed: ClaimedCommand,
    ) -> Result<Value, String> {
        let ClaimedCommand {
            terminal_id,
            handle,
            _claim,
            output_offset,
            mut execution,
        } = claimed;
        let marker = exit_marker();
        if let Some(device) = &self.device
            && !(device.check)().await
        {
            let _ = handle.clone().cancel_run().await;
            self.forget(&terminal_id);
            self.announce(context, &terminal_id, Value::Null);
            return Err("The approved device is unavailable.".to_owned());
        }
        // A claimed command can wait before its task writes to the shell.
        if let Err(message) = self.check_local_source_policy(context).await {
            self.announce(context, &terminal_id, Value::Null);
            return Err(message);
        }
        let mut run = std::pin::pin!(handle.run(TerminalRun {
            command,
            marker: &marker,
            timeout_ms: timeout.as_millis() as f64,
        }));
        // Only fresh output after a submission can open the next private request.
        let mut watch = self
            .secrets
            .clone()
            .map(|secrets| (secrets, PromptTail::new(output_offset)));
        let mut answers = Vec::<String>::new();
        let mut seen = HashSet::new();
        // Keep only the most recent opt-in per prompt. Every answer still needs redaction.
        let mut pending_saves = HashMap::new();
        let device_watch = async {
            let Some(device) = &self.device else {
                return std::future::pending::<()>().await;
            };
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !(device.check)().await {
                    return;
                }
            }
        };
        tokio::pin!(device_watch);
        let outcome = loop {
            tokio::select! {
                biased;
                _ = context.cancellation.wait_cancelled() => break None,
                _=&mut device_watch=>break Some(Err("Device authority was revoked".to_owned())),
                outcome = &mut run => break Some(outcome),
                _ = tokio::time::sleep(PROMPT_POLL), if watch.is_some() => {
                    let Some((secrets, tail)) = watch.as_mut() else { continue };
                    let Some(prompt) = tail.read(handle.as_ref()) else { continue };
                    let secrets = secrets.clone();
                    let repeated = !seen.insert(prompt.clone());
                    let input = self.private_prompt(context, command, prompt, repeated).await;
                    let target = input.secret_key.clone().zip(input.remember_label.clone());
                    if let Some((key, _)) = &target {
                        pending_saves.remove(key);
                    }
                    let request = secrets.request_secret(input);
                    let Ok(request) = request else {
                        watch = None;
                        let _ = handle.write("\u{3}\r");
                        continue;
                    };
                    // A command that ends while the prompt is open withdraws the request.
                    let withdraw = |secrets: &SecretInputService| {
                        secrets.cancel(&request.id, Some(&context.user_id));
                    };
                    let answer = tokio::select! {
                        biased;
                        _ = context.cancellation.wait_cancelled() => {
                            withdraw(&secrets);
                            break None;
                        }
                        outcome = &mut run => {
                            withdraw(&secrets);
                            break Some(outcome);
                        }
                        answer = request.result => answer.ok().flatten(),
                    };
                    let remember = answer.as_ref().and_then(|a| a.get("rememberAfterSuccess")).and_then(Value::as_str);
                    match remember.or_else(|| answer.as_ref().and_then(Value::as_str)).filter(|s| !s.is_empty()) {
                        Some(secret) => {
                            *tail = PromptTail::new(handle.output_since(usize::MAX).next);
                            if let Err(error) = handle.write(&format!("{secret}\r")) {
                                break Some(Err(error));
                            }
                            if remember.is_some() && let Some((key, label)) = target {
                                pending_saves.insert(key, (label, answers.len()));
                            }
                            answers.push(secret.to_owned());
                        }
                        // Cancelled or timed out: interrupt the command. Ctrl+C also drops the
                        // status trailer, so, as in Node, the run ends 500 ms later with no exit code.
                        None => {
                            let _ = handle.interrupt();
                            handle.settle();
                            tokio::time::sleep(DECLINED_SETTLE).await;
                            let output = handle.output_since(output_offset);
                            break Some(Ok(TerminalRunOutcome {
                                raw_output: String::from_utf8_lossy(&output.bytes).into_owned(),
                                exit_code: None,
                                timed_out: false,
                            }));
                        }
                    }
                }
            }
        };
        let stopped = async |error: String| {
            let _ = handle.clone().cancel_run().await;
            self.forget(&terminal_id);
            self.announce(context, &terminal_id, Value::Null);
            error
        };
        let outcome = match outcome {
            None => return Err(stopped("Command was cancelled".into()).await),
            Some(Err(error)) => return Err(stopped(format!("Cannot run command: {error}")).await),
            Some(Ok(outcome)) if outcome.timed_out => {
                let error = format!(
                    "Command timed out after {}ms and was stopped",
                    timeout.as_millis()
                );
                return Ok(
                    json!({ "error": stopped(error).await, "timedOut": true,"executionId":context.action_id,"terminalId":terminal_id }),
                );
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
        let mut output = finish_output(&outcome.raw_output, command, &marker);
        if outcome.exit_code == Some(0)
            && let Some(vault) = self.vault.clone()
        {
            for (key, (label, index)) in pending_saves {
                let vault = vault.clone();
                let params = SaveSecretParams {
                    user_id: Some(context.user_id.clone()),
                    r#type: TERMINAL_PASSWORD.into(),
                    key,
                    label,
                    value: answers[index].clone(),
                };
                if self
                    .auth
                    .with_database(move |db| vault.save(db, params))
                    .await
                    .is_err()
                {
                    output.push_str("\nJait could not remember the password.");
                }
            }
        }
        answers.sort_by_key(|s| std::cmp::Reverse(s.len()));
        for answer in answers {
            output = output.replace(&answer, "[redacted]");
        }
        Ok(json!({
            "output": output,
            "exitCode": outcome.exit_code,
            "timedOut": false,
            "terminalId": terminal_id,
            "executionId": context.action_id,
            "outputOffset": output_offset,
            "outputEndOffset": end.next,
        }))
    }

    /// The terminal this command runs in: the one the call named, which the caller must own and
    /// which must be idle, else the session's idle terminal, else a new one.
    async fn claim(
        &self,
        context: &ToolExecutionContext,
        preferred: Option<&str>,
    ) -> Result<(String, Arc<dyn TerminalHandle>, TerminalCommandClaim), String> {
        if let Some(device) = &self.device
            && !(device.check)().await
        {
            return Err("The approved device is unavailable.".to_owned());
        }
        let live = |id: &str| {
            let handle = if let Some(device) = &self.device {
                self.routes.paired_handle(
                    &context.user_id,
                    &context.session_id,
                    &context.project_root,
                    Some(&device.node),
                    id,
                )
            } else {
                self.routes.owned_handle(&context.user_id, id)
            };
            handle.filter(|handle| !handle.output_since(usize::MAX).closed)
        };
        if let Some(id) = preferred {
            let handle =
                live(id).ok_or_else(|| format!("Requested terminal {id} is not running"))?;
            let claim = self.routes.try_claim_command(id).ok_or_else(|| {
                format!(
                    "Requested terminal {id} is still running a command. Wait for it to finish instead of sending another command to that terminal."
                )
            })?;
            handle.touch();
            return Ok((id.to_owned(), handle, claim));
        }
        let key = (
            context.user_id.clone(),
            context.session_id.clone(),
            context.project_root.to_string_lossy().into_owned(),
            self.device.as_ref().map(|d| d.node.clone()),
        );
        // A prior interactive shell may have changed directories or environment.
        let fresh =
            context.origin == crate::security::consent_executor::ExecutionOrigin::AcpTerminal;
        if !fresh {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Terminal state is unavailable")?;
            if let Some(id) = state.by_session.get(&key).cloned() {
                match live(&id) {
                    Some(handle) => {
                        if let Some(claim) = self.routes.try_claim_command(&id) {
                            handle.touch();
                            return Ok((id, handle, claim));
                        }
                    }
                    None => {
                        state.by_session.remove(&key);
                    }
                }
            }
        }
        let id = if let Some(device) = &self.device {
            let hub = self
                .hub_snapshot()
                .ok_or("Device transport is unavailable")?;
            let start = crate::surfaces::registry::SurfaceStartInput {
                session_id: context.session_id.clone(),
                project_root: key.2.clone(),
                node_id: Some(device.node.clone()),
                properties: Default::default(),
            };
            tokio::select! {biased;
                _=context.cancellation.wait_cancelled()=>return Err("Command was cancelled".into()),
                result=self.routes.start_paired(&hub,&context.user_id,start,Default::default(),Some(device.check.clone()))=>
                    result.map_err(|_|"Could not start the approved device terminal".to_owned())?.id,
            }
        } else {
            self.routes
                .spawn_for_tool(&context.user_id, &context.session_id, &key.2)?
        };
        let handle = live(&id).ok_or("Terminal runtime is not attached")?;
        let claim = self
            .routes
            .try_claim_command(&id)
            .ok_or("Terminal is still running a command")?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Terminal state is unavailable")?;
        if !fresh {
            state.by_session.entry(key).or_insert_with(|| id.clone());
        }
        Ok((id, handle, claim))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_prompts_match_only_the_last_line() {
        assert_eq!(
            secret_prompt("$ sudo ls\r\n[sudo] password for jakob: ").as_deref(),
            Some("[sudo] password for jakob:")
        );
        assert_eq!(
            secret_prompt("\u{1b}[1mPassword:\u{1b}[0m ").as_deref(),
            Some("Password:")
        );
        assert_eq!(
            secret_prompt("Enter passphrase for key '/k': ").as_deref(),
            Some("Enter passphrase for key '/k':")
        );
        assert_eq!(
            secret_prompt("Verification code:").as_deref(),
            Some("Verification code:")
        );
        // An earlier prompt that already got its answer, or plain output, is not a prompt.
        assert_eq!(secret_prompt("Password:\r\nok\r\n$ "), None);
        assert_eq!(secret_prompt("echo password is set"), None);
        // `press enter` is interactive but takes no secret.
        assert_eq!(secret_prompt("Press Enter to continue"), None);
    }

    #[test]
    fn ssh_password_prompts_get_the_ssh_title() {
        assert_eq!(
            secret_title("ssh me@host sudo id", "[sudo] password for me:"),
            "sudo password"
        );
        assert_eq!(
            secret_title("ssh me@host", "me@host's password:"),
            "SSH password"
        );
        assert_eq!(
            secret_title("sshfs me@host:/ m", "Password:"),
            "Terminal input required"
        );
        assert_eq!(
            secret_title("git push", "Password:"),
            "Terminal input required"
        );
    }
}
