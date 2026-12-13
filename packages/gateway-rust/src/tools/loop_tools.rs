//! Chat loop presentation adapter. Context comes from authenticated dispatch;
//! workers cannot use a tool to create or control another chat's autorun state.
use crate::services::chat_loops::{ChatLoop, ChatLoopService};
use serde::Serialize;
use serde_json::Value;
use std::sync::LazyLock;
pub fn metadata() -> &'static Value {
    static DATA: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!("loop-tools-metadata.json")).expect("loop metadata")
    });
    &DATA
}
#[derive(Clone, Default)]
pub struct LoopContext {
    pub session_id: String,
    pub user_id: Option<String>,
    pub thread_id: Option<String>,
    /// Project directory of the turn, from authenticated dispatch (the
    /// reference ToolContext.projectRoot). Checks run here and the
    /// protected-file guard snapshots it.
    pub project_root: Option<std::path::PathBuf>,
    /// Execution node of the turn, from authenticated dispatch; never tool input.
    pub execution_node_id: Option<String>,
    /// Credentials from authenticated dispatch, never tool input.
    pub api_keys: Option<std::collections::HashMap<String, String>>,
    /// Turn runtime mode for consent, from authenticated dispatch.
    pub runtime_mode: crate::security::consent_executor::RuntimeMode,
    /// Turn cancellation for gateway check processes.
    pub gate_cancellation: crate::execution::process_runner::ProcessCancellation,
}
#[derive(Serialize)]
pub struct LoopToolResult {
    pub ok: bool,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Option<ChatLoop>>,
}
fn clip(text: &str) -> String {
    if text.chars().count() > 240 {
        format!("{}…", text.chars().take(239).collect::<String>())
    } else {
        text.to_owned()
    }
}
/// Human-readable loop summary for tool cards; the full state stays in data.
pub fn describe_loop(tool: &str, state: Option<&ChatLoop>) -> String {
    let action = match tool {
        "loop.goal" => "Loop goal set. ",
        "loop.check" => "Loop checked. ",
        "loop.resume" => "Loop resumed. ",
        _ => "",
    };
    let Some(value) = state.and_then(|s| serde_json::to_value(s).ok()) else {
        return format!("{action}No loop goal is set for this chat.");
    };
    let text = |key: &str| value[key].as_str().unwrap_or_default().to_owned();
    let count = |key: &str| value[key].as_array().map_or(0, Vec::len);
    let mut lines = vec![
        format!(
            "{action}Status: {} · revision {} · turn {}",
            value["status"].as_str().unwrap_or("unknown"),
            value["revision"].as_f64().unwrap_or(0.),
            value["iteration"].as_f64().unwrap_or(0.)
        ),
        format!("Goal: {}", clip(&text("goal"))),
        format!(
            "Criteria: {} · evidence: {}",
            count("criteria"),
            count("evidence")
        ),
    ];
    if let Some(milestones) = value["milestones"]
        .as_array()
        .filter(|items| !items.is_empty())
    {
        let done = if state.is_some_and(|loop_state| loop_state.status == "completed") {
            milestones.len()
        } else {
            state
                .and_then(|loop_state| loop_state.completed_milestones)
                .unwrap_or(0)
        };
        let mut line = format!("Milestones: {done}/{} completed", milestones.len());
        if let Some(current) = milestones
            .get(done)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            line.push_str(&format!(" · Current: {}", clip(current)));
        }
        lines.push(line);
    }
    if !text("summary").is_empty() {
        lines.push(format!("Progress: {}", clip(&text("summary"))));
    }
    if !text("nextMessage").is_empty() {
        lines.push(format!("Next: {}", clip(&text("nextMessage"))));
    }
    lines.join("\n")
}
pub fn execute(
    name: &str,
    input: &Value,
    context: &LoopContext,
    service: &ChatLoopService<'_>,
) -> LoopToolResult {
    let result = (|| {
        let user = context.user_id.as_deref().filter(|s| !s.is_empty());
        if user.is_none()
            || context
                .thread_id
                .as_deref()
                .is_some_and(|s| !s.is_empty() && s != context.session_id)
        {
            return Err(
                "Loop tools require an authenticated chat; thread workers cannot start chat loops"
                    .into(),
            );
        }
        let id = &context.session_id;
        match name {
            "loop.goal" => {
                if input
                    .get("executionCriteria")
                    .is_some_and(|value| value.as_array().is_none_or(|items| !items.is_empty()))
                {
                    return Err(
                        "Tracked execution criteria are not supported by the native gateway".into(),
                    );
                }
                service
                    .goal_with_options(
                        id,
                        input.get("goal"),
                        input.get("criteria"),
                        user,
                        input.get("checks"),
                        context.project_root.as_deref(),
                        context.execution_node_id.as_deref(),
                        match input.get("maxTurns") {
                            Some(value) => match value.as_f64() {
                                Some(turns) => Some(turns),
                                None => return Err("maxTurns must be a number".into()),
                            },
                            None => None,
                        },
                        match input.get("steering") {
                            Some(value) => match value.as_str() {
                                Some(mode) => Some(mode),
                                None => return Err("steering must be review or off".into()),
                            },
                            None => None,
                        },
                        input.get("milestones"),
                    )
                    .map(Some)
            }
            "loop.status" => service.get(id, user),
            "loop.check" => {
                if crate::services::system_one::system_one_enabled(context.api_keys.as_ref()) {
                    return Err("Configured loop review requires asynchronous dispatch".into());
                }
                service.check_unmonitored(id, input, user).map(Some)
            }
            "loop.resume" => service
                .control_saved(
                    id,
                    "resume",
                    user,
                    input.get("loopId").and_then(Value::as_str),
                )
                .map(Some),
            _ => Err("Unknown loop tool".into()),
        }
    })();
    match result {
        Ok(data) => LoopToolResult {
            ok: true,
            message: {
                let mut message = describe_loop(name, data.as_ref());
                if name == "loop.status"
                    && let Some(current) = &data
                {
                    let history = service
                        .history(&context.session_id, context.user_id.as_deref())
                        .unwrap_or_default();
                    message.push_str("\nSaved loops (loopId · status · goal):");
                    for entry in std::iter::once(current).chain(&history) {
                        message.push_str(&format!(
                            "\n{} · {} · {}",
                            String::from_utf16_lossy(&entry.id.0),
                            entry.status,
                            clip(&String::from_utf16_lossy(&entry.goal.0))
                        ));
                    }
                }
                message
            },
            data: Some(data),
        },
        Err(message) => LoopToolResult {
            ok: false,
            message,
            data: None,
        },
    }
}

/// Host composition uses the shared database worker in two short phases. The
/// decision request never occupies the SQL mailbox, and stale reviews cannot
/// overwrite pause, replacement, answer or a competing checkpoint.
pub struct MonitoredLoopTools {
    pub database: crate::db::worker::DatabaseWorker,
    pub terminal_monitor: crate::services::background_command_monitor::BackgroundCommandMonitor,
    pub runtime: crate::services::chat_loops::LoopRuntime,
    pub engine: std::sync::Arc<crate::services::system_one::SystemOne>,
    #[cfg(target_os = "linux")]
    pub(crate) gate: Option<std::sync::Arc<crate::runtime::chat_loop_gate::LoopGateRunner>>,
}
impl MonitoredLoopTools {
    pub fn new(
        database: crate::db::worker::DatabaseWorker,
        terminal_monitor: crate::services::background_command_monitor::BackgroundCommandMonitor,
        runtime: crate::services::chat_loops::LoopRuntime,
        engine: std::sync::Arc<crate::services::system_one::SystemOne>,
    ) -> Self {
        Self {
            database,
            terminal_monitor,
            runtime,
            engine,
            #[cfg(target_os = "linux")]
            gate: None,
        }
    }

    pub async fn execute(
        &self,
        name: &str,
        input: &Value,
        context: &LoopContext,
        signal: Option<&crate::services::system_one::Cancellation>,
    ) -> LoopToolResult {
        if name == "loop.goal" {
            return self.goal(input, context).await;
        }
        if name != "loop.check" {
            let name = name.to_owned();
            let input = input.clone();
            let context = context.clone();
            let runtime = self.runtime.clone();
            return match self
                .database
                .run(move |db| {
                    Ok(execute(
                        &name,
                        &input,
                        &context,
                        &ChatLoopService::new(db, runtime),
                    ))
                })
                .await
            {
                Ok(value) => value,
                Err(error) => LoopToolResult {
                    ok: false,
                    message: error.to_string(),
                    data: None,
                },
            };
        }
        let result = self.check(input, context, signal).await;
        match result {
            Ok(state) => LoopToolResult {
                ok: true,
                message: describe_loop(name, Some(&state)),
                data: Some(Some(state)),
            },
            Err(message) => LoopToolResult {
                ok: false,
                message,
                data: None,
            },
        }
    }
    /// Create a goal; when it carries checks, snapshot the protected test
    /// files afterwards, mirroring the reference `goalWithGuard`.
    async fn goal(&self, input: &Value, context: &LoopContext) -> LoopToolResult {
        let has_checks = input
            .get("checks")
            .and_then(Value::as_array)
            .is_some_and(|checks| !checks.is_empty());
        let name = "loop.goal".to_owned();
        let input = input.clone();
        let context = context.clone();
        let phase_context = context.clone();
        let runtime = self.runtime.clone();
        let created = match self
            .database
            .run(move |db| {
                Ok(execute(
                    &name,
                    &input,
                    &context,
                    &ChatLoopService::new(db, runtime),
                ))
            })
            .await
        {
            Ok(value) => value,
            Err(error) => {
                return LoopToolResult {
                    ok: false,
                    message: error.to_string(),
                    data: None,
                };
            }
        };
        if !created.ok || !has_checks {
            return created;
        }
        self.goal_guard_phase(created, &phase_context).await
    }
    #[cfg(target_os = "linux")]
    async fn goal_guard_phase(
        &self,
        created: LoopToolResult,
        context: &LoopContext,
    ) -> LoopToolResult {
        let unavailable = "Checks need a gateway-local project directory";
        let fail = |message: String| LoopToolResult {
            ok: false,
            message,
            data: None,
        };
        let Some(gate) = &self.gate else {
            return fail(unavailable.into());
        };
        let Some(state) = created.data.clone().flatten() else {
            return fail(unavailable.into());
        };
        let (Some(owner), Some(root)) = (
            context.user_id.clone().filter(|user| !user.is_empty()),
            context.project_root.clone(),
        ) else {
            return fail("Checks need the chat's project directory".into());
        };
        let guard = match gate.capture_guard(&owner, &context.session_id, root).await {
            Ok(guard) => guard,
            Err(message) => return fail(message),
        };
        let goal_id = String::from_utf16_lossy(&state.id.0);
        let revision = state.revision;
        let session_id = context.session_id.clone();
        let user = context.user_id.clone();
        let runtime = self.runtime.clone();
        match self
            .database
            .run(move |db| {
                Ok(ChatLoopService::new(db, runtime).attach_created_guard(
                    &session_id,
                    user.as_deref(),
                    &goal_id,
                    revision,
                    &guard,
                ))
            })
            .await
        {
            Ok(Ok(state)) => LoopToolResult {
                ok: true,
                message: describe_loop("loop.goal", Some(&state)),
                data: Some(Some(state)),
            },
            Ok(Err(message)) => fail(message),
            Err(error) => fail(error.to_string()),
        }
    }
    #[cfg(not(target_os = "linux"))]
    async fn goal_guard_phase(
        &self,
        _created: LoopToolResult,
        _context: &LoopContext,
    ) -> LoopToolResult {
        LoopToolResult {
            ok: false,
            message: "Checks need a gateway-local project directory".into(),
            data: None,
        }
    }
    async fn check(
        &self,
        input: &Value,
        context: &LoopContext,
        signal: Option<&crate::services::system_one::Cancellation>,
    ) -> Result<ChatLoop, String> {
        if context.user_id.as_deref().is_none_or(str::is_empty)
            || context
                .thread_id
                .as_deref()
                .is_some_and(|s| !s.is_empty() && s != context.session_id)
        {
            return Err(
                "Loop tools require an authenticated chat; thread workers cannot start chat loops"
                    .into(),
            );
        }
        let id = context.session_id.clone();
        let user = context.user_id.clone();
        let input = input.clone();
        let runtime = self.runtime.clone();
        let terminal_monitor = self.terminal_monitor.clone();
        // Return domain errors as values so DatabaseError does not erase their text.
        let prepared = self
            .database
            .run(move |db| {
                Ok(ChatLoopService::new(db, runtime)
                    .with_background_monitor(&terminal_monitor)
                    .prepare_check(&id, &input, user.as_deref()))
            })
            .await
            .map_err(|e| e.to_string())??;
        if let Some(signal) = signal.filter(|signal| signal.is_aborted()) {
            return Err(signal.reason());
        }
        #[cfg(target_os = "linux")]
        let mut prepared = prepared;
        #[cfg(target_os = "linux")]
        if prepared.is_gate_prepared() {
            let plan = prepared.gate_plan()?;
            let Some(gate) = &self.gate else {
                return Err(
                    "This goal requires verification checks that the Rust gateway cannot run"
                        .into(),
                );
            };
            let run = gate
                .run_gate(
                    &prepared,
                    &plan,
                    context.runtime_mode,
                    context.gate_cancellation.clone(),
                )
                .await?;
            prepared.apply_gate(
                run,
                chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            )?;
        }
        let reviewed = prepared
            .review(&self.engine, context.api_keys.as_ref(), signal)
            .await;
        let runtime = self.runtime.clone();
        let signal = signal.cloned();
        self.database
            .run(move |db| {
                if let Some(signal) = signal.filter(|signal| signal.is_aborted()) {
                    return Ok(Err(signal.reason()));
                }
                Ok(ChatLoopService::new(db, runtime).commit_review(reviewed))
            })
            .await
            .map_err(|e| e.to_string())?
    }
}
