//! Native port of `packages/gateway/src/tools/work-ledger.ts`.
//!
//! Tracks yielded/background terminal executions and ready todo items across
//! agent-loop rounds so duplicate inspect polls are bounded and final answers
//! do not abandon independent ready work while a turn's own command is running.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Rounds without output progress before a running execution reads as stalled.
pub const STALLED_AFTER_ROUNDS: usize = 3;
/// Consecutive unchanged inspect polls after which the loop answers locally.
pub const UNCHANGED_POLL_LIMIT: usize = 2;

const TERMINAL_TOOLS: &[&str] = &[
    "execute",
    "terminal.run",
    "jait.terminal",
    "terminal",
    "os.tool",
];
const POLL_TOOLS: &[&str] = &["terminal.execution", "terminal_execution"];
const WORKSPACE_MUTATING_TOOLS: &[&str] = &[
    "edit",
    "file.write",
    "file.patch",
    "file_write",
    "file_patch",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackedExecutionStatus {
    Running,
    Completed,
    Failed,
    TimedOut,
    Cancelled,
}

impl TrackedExecutionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::TimedOut => "timed_out",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "timed_out" => Some(Self::TimedOut),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingExecutionView {
    pub terminal_id: String,
    pub execution_id: String,
    pub status: TrackedExecutionStatus,
    pub output: Option<String>,
    pub exit_code: Option<i64>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TodoItemView {
    pub id: i64,
    pub title: String,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackedExecution {
    pub terminal_id: String,
    pub execution_id: String,
    pub command: String,
    pub tool: String,
    pub status: TrackedExecutionStatus,
    pub exit_code: Option<i64>,
    pub started_round: usize,
    pub started_this_turn: bool,
    pub last_seen_round: usize,
    pub last_progress_round: usize,
    pub output_hash: String,
    pub output_length: usize,
    pub polls: usize,
    pub unchanged_polls: usize,
    pub poll_state_version: usize,
    pub settled_round: Option<usize>,
}

pub fn is_workspace_mutating_tool(tool_name: &str) -> bool {
    WORKSPACE_MUTATING_TOOLS.contains(&tool_name)
}

/// True for a `terminal.execution` inspect (a poll), false for cancel/other tools.
pub fn is_execution_poll(tool_name: &str, args: Option<&Value>) -> bool {
    if !POLL_TOOLS.contains(&tool_name) {
        return false;
    }
    let Some(obj) = args.and_then(Value::as_object) else {
        return true;
    };
    match obj.get("action") {
        None => true,
        Some(Value::String(action)) => action == "inspect",
        Some(_) => false,
    }
}

fn hash_output(output: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(output.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn slice_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

struct UpsertView<'a> {
    terminal_id: &'a str,
    execution_id: &'a str,
    status: TrackedExecutionStatus,
    output: Option<&'a str>,
    exit_code: Option<i64>,
    command: Option<&'a str>,
    tool: Option<&'a str>,
}

#[derive(Clone, Debug, Default)]
pub struct WorkLedger {
    /// Insertion-ordered tracked executions.
    executions: Vec<TrackedExecution>,
    /// Bumped by every successful workspace edit; guards reset against it.
    pub state_version: usize,
}

impl WorkLedger {
    pub fn new() -> Self {
        Self::default()
    }

    fn find_index(&self, terminal_id: &str, execution_id: &str) -> Option<usize> {
        self.executions.iter().position(|entry| {
            entry.terminal_id == terminal_id && entry.execution_id == execution_id
        })
    }

    fn upsert(
        &mut self,
        view: UpsertView<'_>,
        round: usize,
        started_this_turn: bool,
        poll: bool,
    ) -> &TrackedExecution {
        let output = view.output.unwrap_or("");
        let output_hash = hash_output(output);
        if let Some(index) = self.find_index(view.terminal_id, view.execution_id) {
            let existing = &mut self.executions[index];
            let progressed = output_hash != existing.output_hash;
            if progressed {
                existing.last_progress_round = round;
                existing.unchanged_polls = 0;
                existing.output_hash = output_hash;
                existing.output_length = output.chars().count();
            } else if poll {
                existing.unchanged_polls += 1;
            }
            if poll {
                existing.polls += 1;
                existing.poll_state_version = self.state_version;
            }
            if let Some(command) = view.command
                && !command.is_empty()
            {
                existing.command = command.to_owned();
            }
            existing.last_seen_round = round;
            if existing.status == TrackedExecutionStatus::Running
                && view.status != TrackedExecutionStatus::Running
            {
                existing.settled_round = Some(round);
            }
            existing.status = view.status;
            if view.exit_code.is_some() {
                existing.exit_code = view.exit_code;
            }
            if started_this_turn {
                existing.started_this_turn = true;
            }
            return &self.executions[index];
        }

        let entry = TrackedExecution {
            terminal_id: view.terminal_id.to_owned(),
            execution_id: view.execution_id.to_owned(),
            command: view
                .command
                .filter(|c| !c.is_empty())
                .or(view.tool)
                .unwrap_or("command")
                .to_owned(),
            tool: view.tool.unwrap_or("terminal").to_owned(),
            status: view.status,
            exit_code: view.exit_code,
            started_round: round,
            started_this_turn,
            last_seen_round: round,
            last_progress_round: round,
            output_hash,
            output_length: output.chars().count(),
            polls: usize::from(poll),
            unchanged_polls: 0,
            poll_state_version: self.state_version,
            settled_round: (view.status != TrackedExecutionStatus::Running).then_some(round),
        };
        self.executions.push(entry);
        self.executions.last().unwrap()
    }

    pub fn record_tool_result(
        &mut self,
        tool: &str,
        data: Option<&Value>,
        args: Option<&Value>,
        round: usize,
    ) -> Option<&TrackedExecution> {
        let obj = data?.as_object()?;
        let terminal_id = obj.get("terminalId").and_then(Value::as_str).unwrap_or("");
        let execution_id = obj.get("executionId").and_then(Value::as_str).unwrap_or("");
        if terminal_id.is_empty() || execution_id.is_empty() {
            return None;
        }
        let output = obj.get("output").and_then(Value::as_str);
        let exit_code = obj.get("exitCode").and_then(Value::as_i64);

        if POLL_TOOLS.contains(&tool) {
            let status = obj
                .get("status")
                .and_then(Value::as_str)
                .and_then(TrackedExecutionStatus::parse)
                .unwrap_or(TrackedExecutionStatus::Running);
            return Some(self.upsert(
                UpsertView {
                    terminal_id,
                    execution_id,
                    status,
                    output,
                    exit_code,
                    command: None,
                    tool: None,
                },
                round,
                false,
                is_execution_poll(tool, args),
            ));
        }

        let yielded = obj.get("yielded").and_then(Value::as_bool) == Some(true)
            || obj.get("isBackground").and_then(Value::as_bool) == Some(true);
        let running = yielded && exit_code.is_none();
        let status = if running {
            TrackedExecutionStatus::Running
        } else if obj.get("timedOut").and_then(Value::as_bool) == Some(true) {
            TrackedExecutionStatus::TimedOut
        } else if exit_code.is_none() || exit_code == Some(0) {
            TrackedExecutionStatus::Completed
        } else {
            TrackedExecutionStatus::Failed
        };

        let tracked = self.find_index(terminal_id, execution_id).is_some();
        if !running && !TERMINAL_TOOLS.contains(&tool) && !tracked {
            return None;
        }
        if !running && !tracked && exit_code.is_some() {
            return None;
        }
        let command = obj
            .get("command")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .unwrap_or(tool);
        Some(self.upsert(
            UpsertView {
                terminal_id,
                execution_id,
                status,
                output,
                exit_code,
                command: Some(command),
                tool: Some(tool),
            },
            round,
            running,
            false,
        ))
    }

    pub fn record_snapshot(
        &mut self,
        view: &PendingExecutionView,
        round: usize,
    ) -> &TrackedExecution {
        self.upsert(
            UpsertView {
                terminal_id: &view.terminal_id,
                execution_id: &view.execution_id,
                status: view.status,
                output: view.output.as_deref(),
                exit_code: view.exit_code,
                command: None,
                tool: None,
            },
            round,
            false,
            false,
        )
    }

    pub fn note_state_change(&mut self) {
        self.state_version += 1;
        for entry in &mut self.executions {
            entry.unchanged_polls = 0;
        }
    }

    pub fn get(&self, terminal_id: &str, execution_id: &str) -> Option<&TrackedExecution> {
        self.find_index(terminal_id, execution_id)
            .map(|idx| &self.executions[idx])
    }

    pub fn running(&self) -> Vec<&TrackedExecution> {
        self.executions
            .iter()
            .filter(|entry| entry.status == TrackedExecutionStatus::Running)
            .collect()
    }

    pub fn running_this_turn(&self) -> Vec<&TrackedExecution> {
        self.executions
            .iter()
            .filter(|entry| {
                entry.status == TrackedExecutionStatus::Running && entry.started_this_turn
            })
            .collect()
    }

    pub fn settled_unconsumed(&self) -> Vec<&TrackedExecution> {
        self.executions
            .iter()
            .filter(|entry| entry.settled_round.is_some())
            .collect()
    }

    fn consume_settled(&mut self) {
        for entry in &mut self.executions {
            entry.settled_round = None;
        }
    }

    pub fn is_stalled(&self, entry: &TrackedExecution, round: usize) -> bool {
        entry.status == TrackedExecutionStatus::Running
            && round.saturating_sub(entry.last_progress_round) >= STALLED_AFTER_ROUNDS
    }

    pub fn poll_would_repeat(&self, entry: Option<&TrackedExecution>) -> bool {
        entry.is_some_and(|e| {
            e.status == TrackedExecutionStatus::Running
                && e.unchanged_polls >= UNCHANGED_POLL_LIMIT
                && e.poll_state_version == self.state_version
        })
    }

    pub fn ready_todos(todos: &[TodoItemView]) -> Vec<&TodoItemView> {
        todos
            .iter()
            .filter(|todo| todo.status != "completed")
            .collect()
    }

    pub fn should_block_final_answer(&self, todos: &[TodoItemView]) -> bool {
        !self.running_this_turn().is_empty() && !Self::ready_todos(todos).is_empty()
    }

    pub fn idle(&self) -> bool {
        self.running().is_empty()
    }

    pub fn render(&mut self, todos: &[TodoItemView], round: usize) -> Option<String> {
        let running: Vec<TrackedExecution> = self.running().into_iter().cloned().collect();
        let settled: Vec<TrackedExecution> =
            self.settled_unconsumed().into_iter().cloned().collect();
        if running.is_empty() && settled.is_empty() {
            return None;
        }
        self.consume_settled();

        let ready = Self::ready_todos(todos);
        let mut lines =
            vec!["[WORK LEDGER — loop-generated, trust this over remembered ids]".to_owned()];
        if !running.is_empty() {
            lines.push(
                "BLOCKED (still running; completion is automatic — do not rerun the command, do not poll terminal.execution, and do not end the turn just to wait while READY work remains):"
                    .to_owned(),
            );
            for entry in &running {
                let stalled = if self.is_stalled(entry, round) {
                    format!(
                        ", no new output for {} rounds (stalled — keep doing READY work; inspect once or cancel only if the result is truly needed and output has not moved)",
                        round.saturating_sub(entry.last_progress_round)
                    )
                } else {
                    String::new()
                };
                lines.push(format!(
                    "- `{}` terminal {}, execution {}, running since round {}{}",
                    slice_chars(&entry.command, 120),
                    entry.terminal_id,
                    entry.execution_id,
                    entry.started_round + 1,
                    stalled
                ));
            }
        }
        if !settled.is_empty() {
            lines.push("SETTLED since the last update (use this result; do not rerun):".to_owned());
            for entry in &settled {
                let exit = entry
                    .exit_code
                    .map(|code| format!(" (exit {code})"))
                    .unwrap_or_default();
                lines.push(format!(
                    "- `{}` terminal {}, execution {}: {}{}",
                    slice_chars(&entry.command, 120),
                    entry.terminal_id,
                    entry.execution_id,
                    entry.status.as_str(),
                    exit
                ));
            }
        }
        if !ready.is_empty() {
            lines.push("READY (independent work you can do now, in order):".to_owned());
            for todo in ready.iter().take(10) {
                let mark = if todo.status == "in-progress" {
                    "~"
                } else {
                    " "
                };
                lines.push(format!("- [{mark}] {}", todo.title));
            }
            lines.push(
                "Pick the next READY item and make its tool call now. If a READY item actually depends on a BLOCKED result, update the todo list to say so instead of waiting silently."
                    .to_owned(),
            );
        } else if !running.is_empty() {
            lines.push(
                "READY: none tracked. If every remaining step needs a BLOCKED result, you may end the turn as a wait — completion will resume you automatically. Otherwise do the untracked next step now."
                    .to_owned(),
            );
        }
        Some(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tracks_yielded_commands_polls_state_changes_and_settlement() {
        assert!(is_workspace_mutating_tool("file.patch"));
        assert!(!is_workspace_mutating_tool("file.read"));
        assert!(is_execution_poll(
            "terminal.execution",
            Some(&json!({"action": "inspect"}))
        ));
        assert!(!is_execution_poll(
            "terminal.execution",
            Some(&json!({"action": "cancel"}))
        ));

        for name in POLL_TOOLS {
            assert!(is_execution_poll(name, Some(&json!({}))));
            assert!(!is_execution_poll(name, Some(&json!({"action": null}))));
        }

        let mut ledger = WorkLedger::new();
        // Fast synchronous completion does not clutter the ledger.
        let fast = ledger.record_tool_result(
            "jait.terminal",
            Some(&json!({"terminalId": "t1", "executionId": "e0", "exitCode": 0, "output": "ok"})),
            None,
            0,
        );
        assert!(fast.is_none());
        assert!(ledger.idle());

        let started = ledger
            .record_tool_result(
                "jait.terminal",
                Some(&json!({
                    "terminalId": "t1",
                    "executionId": "e1",
                    "command": "cargo test",
                    "yielded": true,
                    "output": "compiling..."
                })),
                None,
                0,
            )
            .unwrap()
            .clone();
        assert_eq!(started.status, TrackedExecutionStatus::Running);
        assert!(started.started_this_turn);

        let todos = vec![TodoItemView {
            id: 1,
            title: "Audit routes".into(),
            status: "in-progress".into(),
        }];
        assert!(ledger.should_block_final_answer(&todos));

        // Two unchanged polls trigger repeat short-circuit until a workspace edit resets it.
        ledger.record_tool_result(
            "terminal.execution",
            Some(&json!({"terminalId": "t1", "executionId": "e1", "status": "running", "output": "compiling..."})),
            Some(&json!({"action": "inspect"})),
            1,
        );
        assert!(!ledger.poll_would_repeat(ledger.get("t1", "e1")));
        ledger.record_tool_result(
            "terminal.execution",
            Some(&json!({"terminalId": "t1", "executionId": "e1", "status": "running", "output": "compiling..."})),
            Some(&json!({"action": "inspect"})),
            2,
        );
        assert!(ledger.poll_would_repeat(ledger.get("t1", "e1")));

        ledger.note_state_change();
        assert!(!ledger.poll_would_repeat(ledger.get("t1", "e1")));

        let rendered_stalled = ledger.render(&todos, 3).unwrap();
        assert!(rendered_stalled.contains("stalled"));
        assert!(rendered_stalled.contains("- [~] Audit routes"));

        ledger.record_snapshot(
            &PendingExecutionView {
                terminal_id: "t1".into(),
                execution_id: "e1".into(),
                status: TrackedExecutionStatus::Completed,
                output: Some("test result: ok".into()),
                exit_code: Some(0),
                duration_ms: Some(1200),
            },
            4,
        );
        assert!(ledger.idle());
        let settled_prompt = ledger.render(&[], 4).unwrap();
        assert!(settled_prompt.contains("SETTLED since the last update"));
        assert!(settled_prompt.contains("completed (exit 0)"));
        // Settled announcements are consumed once.
        assert!(ledger.render(&[], 5).is_none());
    }
}
