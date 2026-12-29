//! Deterministic execution budgets and evidence-based recovery accounting.
use crate::{services::storage::json_text, text::js_trim};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex},
};
const MAX_CHECKPOINT_EVIDENCE: usize = 120;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionCheckpoint {
    pub calls: u64,
    pub window_calls: u64,
    pub evidence: Vec<String>,
    pub failures: HashMap<String, u64>,
    #[serde(default)]
    pub window_progress: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub infrastructure_failures: Option<u64>,
    #[serde(default)]
    pub failure_by_tool: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_action: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<String>,
}
impl ExecutionCheckpoint {
    pub(crate) fn continue_blocked(mut self) -> Option<Self> {
        if self.evidence.len() > MAX_CHECKPOINT_EVIDENCE
            || !self.stop_reason.as_deref().is_some_and(|reason| {
                reason.starts_with(super::thread_recovery::BLOCKED_ERROR_PREFIX)
            })
        {
            return None;
        }
        self.stop_reason = None;
        self.window_calls = 0;
        self.failures.clear();
        self.failure_by_tool.clear();
        self.infrastructure_failures = Some(0);
        Some(self)
    }
}

pub struct ExecutionGuard {
    state: ExecutionCheckpoint,
    seen: Vec<String>,
    max_calls: u64,
    window_size: u64,
}
fn regex(pattern: &'static str, ascii_case: bool) -> Arc<Regex> {
    type Registry = HashMap<(&'static str, bool), Arc<Regex>>;
    static PATTERNS: LazyLock<Mutex<Registry>> = LazyLock::new(|| Mutex::new(HashMap::new()));
    PATTERNS
        .lock()
        .unwrap()
        .entry((pattern, ascii_case))
        .or_insert_with(|| {
            let text = if ascii_case {
                pattern.to_ascii_lowercase()
            } else {
                pattern.into()
            };
            Arc::new(Regex::new(&text).expect("static pattern"))
        })
        .clone()
}
fn matches(pattern: &'static str, value: &str) -> bool {
    regex(pattern, false).is_match(value)
}
fn matches_ci(pattern: &'static str, value: &str) -> bool {
    regex(pattern, true).is_match(&value.to_ascii_lowercase())
}
fn hash(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}
/// Provider bookkeeping that carries no user-requested tool invocation.
pub fn is_internal_telemetry_tool(tool: &str, call_id: Option<&str>) -> bool {
    call_id.is_some_and(|id| id.starts_with("guardian_assessment:"))
        || matches_ci(
            r"^(?:guardian[_.:]assessment|context[ _.:-]*compact(?:ed|ing|ion)?$)",
            js_trim(tool),
        )
}

// Some adapters leave output empty and return two independent streams.
// Preserve that distinction from a tool with no command output fields.
fn command_output(data: Option<&Value>) -> Option<String> {
    let data = data?;
    let mut parts = ["output", "stdout", "stderr"]
        .into_iter()
        .filter_map(|field| data[field].as_str())
        .peekable();
    parts.peek()?;
    Some(
        parts
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(v) => *v,
        Value::Number(v) => v.as_f64().is_some_and(|n| n != 0.0),
        Value::String(v) => !v.is_empty(),
        Value::Object(_) | Value::Array(_) => true,
    }
}

fn coordination_mutation(tool: &str, message: &str, data: Option<&Value>, changed: bool) -> bool {
    if changed {
        return true;
    }
    let payload = data
        .and_then(|v| v["content"].as_array())
        .and_then(|parts| {
            parts.iter().find_map(|part| {
                serde_json::from_str::<Value>(part.get("text")?.as_str()?)
                    .ok()
                    .filter(Value::is_object)
            })
        });
    let raw = payload.as_ref().or(data).unwrap_or(&Value::Null);
    if raw["changeFields"]
        .as_array()
        .is_some_and(|v| !v.is_empty())
    {
        return true;
    }
    let inner = raw.get("data").filter(|v| v.is_object()).unwrap_or(raw);
    let summary = raw["message"].as_str().unwrap_or(message);
    match tool {
        "team.chat" => {
            matches!(inner["message"], Value::Object(_) | Value::Array(_))
                || matches_ci(
                    r"^(?:Posted to |Team goal recorded|Milestone updated|Team goal completed|Delivered to )",
                    summary,
                )
        }
        "thread.control" => {
            matches!(
                inner["action"].as_str(),
                Some(
                    "create"
                        | "start"
                        | "send"
                        | "steer"
                        | "stop"
                        | "interrupt"
                        | "resume"
                        | "delete"
                        | "create_pr"
                )
            ) || ((inner["prUrl"].is_string()
                || inner["threadId"].is_string()
                || matches!(
                    inner.get("thread"),
                    Some(Value::Object(_) | Value::Array(_) | Value::Null)
                ))
                && !matches_ci(
                    r"^(?:listed|fetched|retrieved|thread details|thread activities|thread status)",
                    summary,
                ))
        }
        "agent.spawn" | "agent.message" => ["threadId", "agentId", "taskId", "delivered"]
            .iter()
            .any(|key| truthy(&inner[*key])),
        "agent.profiles" => matches_ci(r"^Agent (?:created|updated|deleted)", summary),
        "agent.github" => ["url", "number", "prUrl", "issueUrl", "updated"]
            .iter()
            .any(|key| truthy(&inner[*key])),
        _ => false,
    }
}

impl Default for ExecutionGuard {
    fn default() -> Self {
        Self::for_thread(None)
    }
}
impl ExecutionGuard {
    pub(crate) fn for_thread(checkpoint: Option<ExecutionCheckpoint>) -> Self {
        Self::new(checkpoint, 120, 20)
    }

    /// Quotas and checkpoint counters are explicit nonnegative integer budgets.
    pub fn new(checkpoint: Option<ExecutionCheckpoint>, max_calls: u64, window_size: u64) -> Self {
        let state = checkpoint.unwrap_or_default();
        let mut seen = vec![];
        for item in &state.evidence {
            if !seen.contains(item) {
                seen.push(item.clone());
            }
        }
        Self {
            state,
            seen,
            max_calls,
            window_size,
        }
    }
    pub fn stop_reason(&self) -> Option<&str> {
        self.state.stop_reason.as_deref()
    }
    fn stop(&mut self, reason: String) -> Option<String> {
        self.state.stop_reason = Some(reason.clone());
        Some(reason)
    }
    pub fn before_call(&mut self) -> Option<String> {
        if let Some(reason) = self.stop_reason().filter(|s| !s.is_empty()) {
            return Some(reason.into());
        }
        if self.state.calls >= self.max_calls {
            return self.stop(format!(
                "Execution stopped at {} tool calls. Review the checkpoint before resuming.",
                self.max_calls
            ));
        }
        self.state.calls = self.state.calls.saturating_add(1);
        self.state.window_calls = self.state.window_calls.saturating_add(1);
        None
    }
    pub fn record(
        &mut self,
        tool: &str,
        ok: bool,
        message: &str,
        data: Option<&Value>,
    ) -> Option<String> {
        self.record_with_changes(tool, ok, message, data, false)
    }

    /// The caller can supply a nonempty changeFields flag from the outer result.
    pub fn record_with_changes(
        &mut self,
        tool: &str,
        ok: bool,
        message: &str,
        data: Option<&Value>,
        changed: bool,
    ) -> Option<String> {
        if let Some(reason) = self.stop_reason().filter(|s| !s.is_empty()) {
            return Some(reason.into());
        }
        let streams = command_output(data);
        let output = format!("{}\n{}", message, streams.as_deref().unwrap_or(""));
        let stripped_ns = regex(r"(?i)^(?:functions[._]|default_api:)", false).replace(tool, "");
        let canonical = regex(
            r"(?i)^(?:mcp__[^\n\r\u{2028}\u{2029}]+?__|mcp_(?:jait_core|jait)_|mcp\.(?:jait_core|jait)\.|(?:jait_core|jait)[:/])",
            false,
        )
        .replace(&stripped_ns, "")
        .replace('_', ".");
        let command = matches(r"^(?:execute|terminal\.run|jait\.terminal)$", &canonical);
        let family = if matches_ci("ENOENT|no such file or directory", &output)
            && !matches_ci("not a git repository|invalid gitfile", &output)
        {
            None
        } else {
            failure_family(&output)
        };
        let recovery_tool = if command { "command" } else { &canonical };
        let hidden = command
            && matches_ci(
                r"(?:^|[\n\r\u{2028}\u{2029}])(?:(?:bash|sh|zsh|fish|bwrap|/[^\x09-\x0d \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}:]+): [^\n\r\u{2028}\u{2029}]*?(?:command not found|permission denied|operation not permitted)|Command '[^']+' not found|Error(?: \[ERR_MODULE_NOT_FOUND\])?: Cannot find (?:module|package)|fatal: not a git repository|No test files found)",
                &output,
            );
        let failed = !ok
            || data
                .and_then(|d| d["exitCode"].as_f64().or_else(|| d["exit_code"].as_f64()))
                .is_some_and(|n| n != 0.0)
            || (hidden && family.is_some());
        self.state.last_action = Some(format!(
            "{tool}: {}",
            if failed { "failed" } else { "succeeded" }
        ));
        if failed {
            let key = family.map(str::to_string).unwrap_or_else(|| {
                let prefix =
                    String::from_utf16_lossy(&output.encode_utf16().take(4000).collect::<Vec<_>>());
                let digest = hash(
                    &regex(r"call_[A-Za-z0-9_-]+|(?-u:\b[0-9]+\b)", false)
                        .replace_all(&prefix, "#"),
                );
                format!("tool:{recovery_tool}:{digest}")
            });
            let count = self.state.failures.entry(key.clone()).or_default();
            *count = count.saturating_add(1);
            let count = *count;
            if let Some(family) = family {
                self.state
                    .failure_by_tool
                    .insert(recovery_tool.into(), family.into());
                let failures = self
                    .state
                    .infrastructure_failures
                    .unwrap_or(0)
                    .saturating_add(1);
                self.state.infrastructure_failures = Some(failures);
                if failures >= 6 {
                    return self.stop("Execution blocked: environment recovery exhausted six failed attempts. Escalate with the checkpoint before resuming.".into());
                }
            }
            if count >= 3 {
                return self.stop(format!("Execution blocked: {} persisted after two retries. Fix the underlying cause before resuming.",family.unwrap_or("the same tool failure")));
            }
        } else {
            if let Some(recovered) = self
                .state
                .failure_by_tool
                .remove(recovery_tool)
                .filter(|s| !s.is_empty())
            {
                let recovered_count = self.state.failures.remove(&recovered).unwrap_or(0);
                self.state.infrastructure_failures = Some(
                    self.state
                        .infrastructure_failures
                        .unwrap_or(0)
                        .saturating_sub(recovered_count),
                );
            }
            let prefix = format!("tool:{recovery_tool}:");
            self.state
                .failures
                .retain(|key, _| !key.starts_with(&prefix));
        }
        if !failed
            && !matches(
                r"^(?:todo|jait\.todos|memory\.|tools\.|jait\.catalog)",
                &canonical,
            )
            && (!matches(r"^(?:team\.chat|thread\.control|agent\.)", &canonical)
                || coordination_mutation(&canonical, message, data, changed))
        {
            let evidence = data
                .and_then(|d| d["content"].as_str())
                .map(str::to_string)
                .or(streams)
                .unwrap_or_else(|| {
                    data.filter(|d| !d.is_null())
                        .map(json_text)
                        .unwrap_or_else(|| json_text(&Value::String(message.into())))
                });
            let digest = hash(
                &regex(r"(?m)(^|[\r\u{2028}\u{2029}])[0-9]+\t", false).replace_all(&evidence, "$1"),
            );
            if !js_trim(&evidence).is_empty() && !self.seen.contains(&digest) {
                self.seen.push(digest);
                self.state.window_progress = true;
            }
            if let Some(family) = family {
                self.state.failures.remove(family);
            }
        }
        if self.state.window_calls >= self.window_size {
            if !self.state.window_progress {
                return self.stop(format!("Execution blocked: {} tool calls produced no new evidence, edits, or test results.",self.window_size));
            }
            self.state.window_calls = 0;
            self.state.window_progress = false;
        }
        None
    }
    pub fn snapshot(&self) -> ExecutionCheckpoint {
        let mut state = self.state.clone();
        state.evidence = self
            .seen
            .iter()
            .skip(self.seen.len().saturating_sub(MAX_CHECKPOINT_EVIDENCE))
            .cloned()
            .collect();
        state
    }
}
fn failure_family(message: &str) -> Option<&'static str> {
    for (pattern, family) in [
        (
            "preview is not shared with the agent",
            "Browser sharing required — use Share with agent in the chat browser card or preview tab",
        ),
        (
            "Executable doesn't exist|Playwright unavailable|chromium not found in playwright",
            "Browser executable unavailable — configure an installed BROWSER_CHANNEL or install the Playwright browser",
        ),
        (
            r"not a git repository|invalid gitfile|\.git[^\n\r\u{2028}\u{2029}]*(?:not found|no such file)|unable to read[^\n\r\u{2028}\u{2029}]*git",
            "Git metadata unavailable",
        ),
        (
            "source chat not found",
            "Thread sender identity unavailable",
        ),
        (
            "ENOENT|no such file or directory",
            "Project path unavailable",
        ),
        (
            r"command (?:'[^']+'[\x09-\x0d \u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}]+)?not found|not recognized as (?:an internal|the name of a cmdlet)",
            "Required executable unavailable",
        ),
        (
            "cannot find (?:module|package)|ERR_MODULE_NOT_FOUND|could not locate[^\n\r\u{2028}\u{2029}]*bindings",
            "Required dependency unavailable",
        ),
        ("no test files found", "Test configuration unavailable"),
        (
            "permission denied|operation not permitted|EACCES",
            "Execution permission denied",
        ),
        (
            "consent[^\n\r\u{2028}\u{2029}]*(?:timed? out|timeout)",
            "Tool consent unavailable",
        ),
    ] {
        if matches_ci(pattern, message) {
            return Some(family);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canonicalizes_acp_command_tool_names_for_hidden_shell_failures() {
        for tool in [
            "execute",
            "mcp__jait__jait_terminal",
            "mcp_jait_jait_terminal",
            "default_api:mcp_jait_terminal_run",
            "DEFAULT_API:MCP_JAIT_jait_terminal",
            "functions_mcp_jait_jait_terminal",
            "mcp.jait.jait_terminal",
            "jait:jait_terminal",
            "jait/terminal_run",
        ] {
            let mut guard = ExecutionGuard::new(None, 20, 20);
            let mut stopped = None;
            for _ in 0..3 {
                assert_eq!(guard.before_call(), None);
                stopped = guard.record(
                    tool,
                    true,
                    "ok",
                    Some(&json!({ "output": "bash: missing-bin: command not found" })),
                );
            }
            assert!(
                stopped
                    .as_deref()
                    .is_some_and(|reason| reason.contains("Required executable unavailable")),
                "expected hidden shell failure stop for tool `{tool}`, got {stopped:?}"
            );
        }
    }

    #[test]
    fn canonicalizes_acp_meta_tools_as_non_progress_and_file_reads_as_progress() {
        let mut meta_guard = ExecutionGuard::new(None, 20, 4);
        for (index, tool) in [
            "mcp_jait_core_todo",
            "default_api:mcp_jait_core_tools_search",
            "jait_core/todo",
            "mcp.jait.memory_search",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(meta_guard.before_call(), None);
            let stopped = meta_guard.record(
                tool,
                true,
                "ok",
                Some(&json!({ "output": format!("unique-{index}") })),
            );
            if index < 3 {
                assert_eq!(stopped, None, "unexpected early stop on `{tool}`");
            } else {
                assert!(
                    stopped
                        .as_deref()
                        .is_some_and(|reason| reason.contains("no new evidence")),
                    "expected no-progress stop after meta-only window, got {stopped:?}"
                );
            }
        }

        let mut progress_guard = ExecutionGuard::new(None, 20, 2);
        assert_eq!(progress_guard.before_call(), None);
        assert_eq!(
            progress_guard.record(
                "default_api:mcp_jait_file_read",
                true,
                "ok",
                Some(&json!({ "content": "fn main() {}" })),
            ),
            None
        );
        assert_eq!(progress_guard.before_call(), None);
        assert_eq!(
            progress_guard.record(
                "mcp_jait_core_todo",
                true,
                "ok",
                Some(&json!({ "output": "list updated" })),
            ),
            None
        );
    }
}
