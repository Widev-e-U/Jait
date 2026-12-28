//! Native port of `packages/gateway/src/tools/terminal-tools.ts` — the
//! `terminal.run` command tool.
//!
//! The TypeScript module owns an in-process PTY/surface layer (`SurfaceRegistry`,
//! node-pty, the OSC-633 completion sentinel, the background command monitor and
//! the managed-execution history). None of that has a native equivalent, so the
//! tool layer keeps what belongs to the tool — schema, validation, timeout/yield
//! resolution, output compaction and result shaping — and delegates execution to
//! two host-port methods:
//!
//! * `terminalRun [spec]` → `{ output, exitCode, timedOut, terminalId,
//!   outputOffset, outputEndOffset, needsInteraction, pagerEscaped,
//!   outputFilter, cancelled, isBackground, watched, startupTimedOut,
//!   executionId }`
//! * `terminalExecutionStop [terminalId]`
//!
//! `exitCode` is JSON `null` when the shell never reported one (killed, timed
//! out, still running).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::routes::terminals::strip_ansi;

use crate::services::calendar::{js_text, truthy};
use crate::text::{js_trim, js_whitespace};
use crate::tools::core_io::HostError;
use crate::tools::core_jait::JaitPort;

// ── Constants (mirrors terminal-tools.ts) ─────────────────────────

/// `MAX_TERMINAL_TOOL_OUTPUT_CHARS`.
pub const MAX_TERMINAL_TOOL_OUTPUT_CHARS: usize = 16_000;
/// `MAX_TERMINAL_TOOL_LINE_CHARS`.
pub const MAX_TERMINAL_TOOL_LINE_CHARS: usize = 2_000;
const TERMINAL_LINE_HEAD_CHARS: usize = 700;
const TERMINAL_LINE_TAIL_CHARS: usize = 200;
const TERMINAL_OUTPUT_TRUNCATION_MARKER: &str = "\n…(middle truncated)…\n";
const TERMINAL_OUTPUT_STATS_MIN_CHARS: usize = 8_000;
const TERMINAL_OUTPUT_FLOOD_CHARS: usize = 60_000;
const TERMINAL_OUTPUT_FLOOD_LINE_CHARS: usize = 5_000;
/// `MAX_TERMINAL_UI_ECHO_CHARS` — ceiling for the ANSI chat-card replay.
pub const MAX_TERMINAL_UI_ECHO_CHARS: usize = 200_000;
const MAX_TERMINAL_UI_ECHO_LINE_CHARS: usize = 8_000;

/// `DEFAULT_COMMAND_TIMEOUT_MS` — one hour.
pub const DEFAULT_COMMAND_TIMEOUT_MS: i64 = 3_600_000;
/// `MAX_COMMAND_TIMEOUT_MS` — one day.
pub const MAX_COMMAND_TIMEOUT_MS: i64 = 86_400_000;
/// `DEFAULT_COMMAND_YIELD_MS`.
pub const DEFAULT_COMMAND_YIELD_MS: i64 = 10_000;
/// `MAX_COMMAND_YIELD_MS`.
pub const MAX_COMMAND_YIELD_MS: i64 = 30_000;

/// Default container memory limit for `terminal.run` with `sandbox: true` (`terminal-tools.ts`).
pub const DEFAULT_SANDBOX_MEMORY_MB: u64 = 4096;
/// Default container CPU limit for `terminal.run` with `sandbox: true` (`terminal-tools.ts`).
pub const DEFAULT_SANDBOX_CPU_LIMIT: &str = "2.0";
const SANDBOX_PROJECT_PATH: &str = "/project";

/// `resolveSandboxMemoryLimitMb()`: reads `JAIT_SANDBOX_MEMORY_MB`, requiring >= 256 MiB.
///
/// TS uses `Number.parseInt(raw, 10)`: leading whitespace and an optional
/// sign are skipped, then the longest ASCII digit prefix wins (`"512.9"`
/// → 512, `"2048MiB"` → 2048). A negative result is below the 256 floor
/// and falls back; accumulation saturates instead of overflowing.
pub fn resolve_sandbox_memory_limit_mb(env: impl Fn(&str) -> Option<String>) -> u64 {
    env("JAIT_SANDBOX_MEMORY_MB")
        .and_then(|raw| parse_int_prefix(&raw))
        .filter(|mb| *mb >= 256)
        .unwrap_or(DEFAULT_SANDBOX_MEMORY_MB)
}

fn parse_int_prefix(raw: &str) -> Option<u64> {
    let trimmed = raw.trim_start_matches(js_whitespace);
    let digits = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if digits.starts_with('-') {
        return None;
    }
    let mut value: u64 = 0;
    let mut seen = false;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        seen = true;
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
    }
    seen.then_some(value)
}

/// `resolveSandboxCpuLimit()`: reads `JAIT_SANDBOX_CPU_LIMIT` matching `^\d+(?:\.\d+)?$`.
pub fn resolve_sandbox_cpu_limit(env: impl Fn(&str) -> Option<String>) -> String {
    env("JAIT_SANDBOX_CPU_LIMIT")
        .map(|raw| js_trim(&raw).to_string())
        .filter(|value| is_valid_cpu_limit(value))
        .unwrap_or_else(|| DEFAULT_SANDBOX_CPU_LIMIT.to_string())
}

fn is_valid_cpu_limit(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    let mut parts = value.split('.');
    let Some(whole) = parts.next() else {
        return false;
    };
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    match parts.next() {
        None => true,
        Some(frac) => {
            !frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit()) && parts.next().is_none()
        }
    }
}

/// `rewriteProjectPathForSandboxCommand(command, projectRoot)`: rewrites standalone
/// occurrences of the host project root to `/project` inside the sandbox container.
pub fn rewrite_project_path_for_sandbox_command(command: &str, project_root: &str) -> String {
    let root = js_trim(project_root);
    if root.is_empty() || !command.contains(root) {
        return command.to_string();
    }
    let is_prev_disallowed =
        |ch: char| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '~' | '\\' | '/' | '-');
    let is_next_allowed = |ch: char| {
        js_whitespace(ch)
            || matches!(
                ch,
                '\\' | '/'
                    | '"'
                    | '\''
                    | '`'
                    | ':'
                    | ';'
                    | ','
                    | '|'
                    | '&'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
            )
    };
    let mut out = String::with_capacity(command.len());
    let mut index = 0;
    while index < command.len() {
        if command[index..].starts_with(root) {
            let prev_ok = command[..index]
                .chars()
                .next_back()
                .is_none_or(|ch| !is_prev_disallowed(ch));
            let after = index + root.len();
            let next_ok = command[after..].chars().next().is_none_or(is_next_allowed);
            if prev_ok && next_ok {
                out.push_str(SANDBOX_PROJECT_PATH);
                index = after;
                continue;
            }
        }
        let ch = command[index..].chars().next().unwrap();
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

// ── Helpers ──────────────────────────────────────────────────────

/// `resolveCommandTimeoutMs(value)`.
///
/// Delegates to the shared execution policy so this copy cannot drift from
/// the route layer: JS `Number(...)` coercion for string/bool/array inputs,
/// the `JAIT_TERMINAL_TIMEOUT_MS` default and `JAIT_TERMINAL_TIMEOUT_MAX_MS`
/// cap env knobs, the clamp warning, and `ceil` with a 1ms floor. The
/// `f64 -> i64` cast truncates a fractional env default, which the TS float
/// timeout would keep as-is; requested values are already ceiled integral.
pub fn resolve_command_timeout_ms(value: Option<&Value>) -> i64 {
    crate::execution::command_timeout::resolve_command_timeout_ms(value) as i64
}

/// `resolveCommandYieldMs(value, timeoutMs)`.
pub fn resolve_command_yield_ms(value: Option<&Value>, timeout_ms: i64) -> i64 {
    crate::execution::command_wait::resolve_command_yield_ms(value, timeout_ms as f64) as i64
}

/// Length in UTF-16 code units, matching JS `string.length`.
fn utf16_len(value: &str) -> usize {
    value.encode_utf16().count()
}

/// First `limit` UTF-16 code units of `value` (JS `slice(0, limit)`),
/// dropping a straddling character whole rather than splitting a surrogate
/// pair, which a Rust `String` cannot represent.
fn take_utf16_units(value: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in value.chars() {
        let width = ch.len_utf16();
        if units + width > limit {
            break;
        }
        units += width;
        out.push(ch);
    }
    out
}

/// Last `limit` UTF-16 code units of `value` (JS `slice(length - limit)`).
fn take_last_utf16_units(value: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut units = 0usize;
    for ch in value.chars().rev() {
        let width = ch.len_utf16();
        if units + width > limit {
            break;
        }
        units += width;
        out.push(ch);
    }
    out.chars().rev().collect()
}

/// `collapseLongTerminalLines(output, maxLineChars, elisionSuffix)`.
///
/// All lengths and slices are in UTF-16 code units, mirroring TS
/// `line.length` / `line.slice(...)`; counting chars would keep astral
/// lines TS collapses and understate the elided count.
pub fn collapse_long_terminal_lines(
    output: &str,
    max_line_chars: usize,
    elision_suffix: &str,
) -> String {
    if max_line_chars == 0 || utf16_len(output) <= max_line_chars {
        return output.to_string();
    }
    let mut changed = false;
    let lines: Vec<String> = output
        .split('\n')
        .map(|line| {
            let line_len = utf16_len(line);
            if line_len <= max_line_chars {
                return line.to_string();
            }
            changed = true;
            let head_chars = TERMINAL_LINE_HEAD_CHARS.min(max_line_chars.saturating_sub(40));
            let mut budget = max_line_chars - head_chars;
            let tail_chars = if budget > 0 {
                TERMINAL_LINE_TAIL_CHARS.min(budget - 1)
            } else {
                0
            };
            budget -= tail_chars;
            let _ = budget;
            let elided = line_len - head_chars - tail_chars;
            let marker = format!("…(line truncated: {elided} chars elided)…");
            let head = take_utf16_units(line, head_chars);
            let tail = take_last_utf16_units(line, tail_chars);
            format!("{head}{marker}{elision_suffix}{tail}")
        })
        .collect();
    if changed {
        lines.join("\n")
    } else {
        output.to_string()
    }
}

/// `truncateMiddleChars(output, maxChars)`.
///
/// Lengths and slices are UTF-16 code units, as in TS; the marker is
/// BMP-only, so its char and unit counts agree.
pub fn truncate_middle_chars(output: &str, max_chars: usize) -> String {
    if utf16_len(output) <= max_chars {
        return output.to_string();
    }
    if max_chars == 0 {
        return String::new();
    }
    let marker_len = utf16_len(TERMINAL_OUTPUT_TRUNCATION_MARKER);
    if max_chars <= marker_len {
        return take_utf16_units(output, max_chars);
    }
    let retained = max_chars - marker_len;
    let head_chars = retained.div_ceil(2);
    let tail_chars = retained - head_chars;
    let head = take_utf16_units(output, head_chars);
    let tail = take_last_utf16_units(output, tail_chars);
    format!("{head}{TERMINAL_OUTPUT_TRUNCATION_MARKER}{tail}")
}

/// `truncateTerminalToolOutput(output, maxChars)`.
pub fn truncate_terminal_tool_output(output: &str, max_chars: usize) -> String {
    truncate_middle_chars(
        &collapse_long_terminal_lines(output, MAX_TERMINAL_TOOL_LINE_CHARS, ""),
        max_chars,
    )
}

/// `truncateTerminalAnsiEcho(output, maxChars)`: same bounding for the ANSI
/// copy replayed into the chat card; the elision suffix resets SGR state so
/// a slice through a colour sequence cannot bleed into the rest of the card.
pub fn truncate_terminal_ansi_echo(output: &str, max_chars: usize) -> String {
    truncate_middle_chars(
        &collapse_long_terminal_lines(output, MAX_TERMINAL_UI_ECHO_LINE_CHARS, "\u{1b}[0m"),
        max_chars,
    )
}

/// JS `String.prototype.trimEnd` (ECMAScript whitespace, unlike Rust's).
fn js_trim_end(value: &str) -> &str {
    value.trim_end_matches(js_whitespace)
}

fn strip_osc633_sequences(value: &str) -> String {
    static OSC633: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\x1b\]633;[A-Z][^\x07]*(?:\x07|\x1b\\)").unwrap());
    OSC633.replace_all(value, "").into_owned()
}

/// `cleanChunk(s)`: strip OSC 633 + ANSI + stray BEL for plain display, and
/// normalize carriage returns (`\r\n` → `\n`, lone `\r` dropped).
pub fn clean_chunk(value: &str) -> String {
    let without_osc = strip_osc633_sequences(value);
    let without_ansi = strip_ansi(&without_osc);
    without_ansi
        .replace('\u{7}', "")
        .replace("\r\n", "\n")
        .replace('\r', "")
}

/// `cleanChunkPreservingSgr(s)`: drop only OSC 633 markers and stray BELs,
/// preserving SGR/CR/OSC-title sequences for xterm replay in the chat card.
pub fn clean_chunk_preserving_sgr(value: &str) -> String {
    strip_osc633_sequences(value).replace('\u{7}', "")
}

/// `dedupeTerminalEchoForModel(terminalOutput, output)`: when the PTY
/// capture provably ends with exactly the command output the result already
/// carries, keep only the echo prefix; otherwise return the capture as-is.
pub fn dedupe_terminal_echo_for_model(terminal_output: &str, output: &str) -> String {
    let body = js_trim_end(output);
    if body.is_empty() {
        return terminal_output.to_string();
    }
    let capture = js_trim_end(terminal_output);
    if capture == body {
        return String::new();
    }
    match capture.strip_suffix(body) {
        // `capture` and `body` are suffix-aligned strings, so the prefix
        // slice is on a char boundary exactly as in JS.
        Some(prefix) => prefix.to_string(),
        None => terminal_output.to_string(),
    }
}

/// `measureTerminalOutput(output)`.
pub fn measure_terminal_output(output: &str) -> (usize, usize, usize) {
    let mut total_chars = 0usize;
    let mut line_count = 1usize;
    let mut longest = 0usize;
    let mut current = 0usize;
    for unit in output.encode_utf16() {
        total_chars += 1;
        if unit == u16::from(b'\n') {
            longest = longest.max(current);
            line_count += 1;
            current = 0;
        } else {
            current += 1;
        }
    }
    longest = longest.max(current);
    (total_chars, line_count, longest)
}

/// `describeTerminalOutputFlood(stats)` — `None` when the output is modest.
pub fn describe_terminal_output_flood(
    total_chars: usize,
    line_count: usize,
    longest_line: usize,
) -> Option<String> {
    let too_long = longest_line > TERMINAL_OUTPUT_FLOOD_LINE_CHARS;
    if !too_long && total_chars <= TERMINAL_OUTPUT_FLOOD_CHARS {
        return None;
    }
    let mut parts = vec![
        format!("{} chars", thousands(total_chars)),
        format!("{} lines", thousands(line_count)),
    ];
    if too_long {
        parts.push(format!("longest line {} chars", thousands(longest_line)));
    }
    let hint = if too_long {
        " — that is a generated/minified or single-line file; narrow the command (paths, --include/--exclude, per-file head) or use the search/read tools instead of dumping it"
    } else {
        " — scope the command with paths, --include/--exclude, or head/tail"
    };
    Some(format!("output flood ({}){hint}", parts.join(", ")))
}

/// `detectInteractivePrompt(output)` — tested against the raw output.
pub fn detect_interactive_prompt(output: &str) -> bool {
    if output.is_empty() {
        return false;
    }
    static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i)\[sudo\]\s+password\s+for\s+[^:]+:",
            r"(?im)password:\s*$",
            r"(?i)enter\s+passphrase\s+for\s+key",
            r"(?im)verification\s+code:\s*$",
            r"(?i)press\s+enter\s+to\s+continue",
        ]
        .iter()
        .map(|pattern| Regex::new(pattern).expect("interactive prompt pattern"))
        .collect()
    });
    PATTERNS.iter().any(|pattern| pattern.is_match(output))
}

/// `detectPagerPrompt(output)` — tested against ANSI-stripped, CR-free text.
pub fn detect_pager_prompt(output: &str) -> bool {
    if output.is_empty() {
        return false;
    }
    static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?m)\(END\)\s*$",
            r"(?i)press\s+RETURN",
            r"(?i)No\s+next\s+tag",
            r"(?i)Use\s+old\s+bottom",
            r"(?i)\.{3}skipping\.{3}",
            r"(?i)lines?\s+\d+-\d+",
            r"(?m):\s*$",
        ]
        .iter()
        .map(|pattern| Regex::new(pattern).expect("pager prompt pattern"))
        .collect()
    });
    let cleaned = strip_ansi(output).replace('\r', "");
    PATTERNS.iter().any(|pattern| pattern.is_match(&cleaned))
}

/// `inferFallbackExitCode(rawOutput)` — the exit code the TS host settles
/// with when a returned shell prompt (no OSC 633 D marker) ends the command.
pub fn infer_fallback_exit_code(raw_output: &str) -> i64 {
    static NOT_FOUND: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)command (?:'[^']+'\s+)?not found|not recognized as (?:an internal|the name of a cmdlet)|no such file or directory")
            .expect("not-found pattern")
    });
    static NOT_ALLOWED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)permission denied|access is denied").expect("permission pattern")
    });
    let cleaned = strip_ansi(raw_output).replace('\r', "");
    if NOT_FOUND.is_match(&cleaned) {
        127
    } else if NOT_ALLOWED.is_match(&cleaned) {
        126
    } else {
        0
    }
}

/// `n.toLocaleString("en-US")`.
fn thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn string_field(input: &Value, key: &str) -> String {
    input.get(key).map(js_text).unwrap_or_default()
}

fn fail(message: impl Into<String>) -> Value {
    json!({ "ok": false, "message": message.into() })
}

// ── Tool struct ──────────────────────────────────────────────────

pub struct TerminalTools<C> {
    pub service: JaitPort<C>,
}

impl<C: Send + Sync> TerminalTools<C> {
    pub fn new(service: JaitPort<C>) -> Self {
        Self { service }
    }

    /// Bundled `terminal-tools-metadata.json` (one entry: `terminal.run`).
    pub fn metadata() -> &'static Value {
        static DATA: LazyLock<Value> = LazyLock::new(|| {
            serde_json::from_str(include_str!("terminal-tools-metadata.json"))
                .expect("terminal-tools-metadata.json must be valid JSON")
        });
        &DATA
    }

    /// The `terminal.run` definition, if present in the metadata bundle.
    pub fn definition(&self) -> Option<&'static Value> {
        Self::metadata()
            .as_array()?
            .iter()
            .find(|entry| entry.get("name").and_then(Value::as_str) == Some("terminal.run"))
    }

    async fn call(&self, method: &str, args: Vec<Value>, host: &C) -> Result<Value, HostError> {
        Ok((self.service)(method, args, host)
            .await?
            .unwrap_or(Value::Null))
    }

    /// `createTerminalRunTool(...).execute`.
    pub async fn run(&self, input: &Value, context: &Value, host: &C) -> Value {
        match self.run_inner(input, context, host).await {
            Ok(value) => value,
            Err(HostError::Error(message)) => fail(message),
            Err(HostError::Thrown(value)) => fail(match value.as_str() {
                Some(message) => message.to_string(),
                None => "Failed to run command".to_string(),
            }),
        }
    }

    async fn run_inner(
        &self,
        input: &Value,
        context: &Value,
        host: &C,
    ) -> Result<Value, HostError> {
        let elevated =
            input.get("elevated").is_some_and(truthy) || input.get("sudo").is_some_and(truthy);
        let sandbox = input.get("sandbox").is_some_and(truthy);
        if elevated && sandbox {
            return Ok(fail("elevated cannot be combined with sandbox"));
        }
        let raw_command = string_field(input, "command");
        let command = js_trim(&raw_command).to_string();
        if command.is_empty() {
            let message = if elevated {
                "command is required"
            } else {
                "Missing required parameter: command"
            };
            return Ok(fail(message));
        }

        // The public schema and older in-process adapters use different names.
        // Keep the process deadline separate from the initial tool wait.
        let timeout_ms =
            resolve_command_timeout_ms(input.get("timeout").or_else(|| input.get("timeoutMs")));
        let yield_ms = resolve_command_yield_ms(
            input.get("yieldTimeMs").or_else(|| input.get("yieldMs")),
            timeout_ms,
        );
        // TS `workflowRun` (requestedBy "workflow" / "loop.check"): gate
        // commands run in the foreground to completion or deadline, so the
        // initial wait is the full timeout budget instead of the short
        // yield — a yielded command would report ok while still running.
        // The abort-race/hard-stop halves live in the host layer; the
        // shared chat wiring does not forward `requestedBy` yet (Track 1),
        // so this applies whenever a caller supplies it in context.
        let workflow_run = matches!(
            context.get("requestedBy").and_then(Value::as_str),
            Some("workflow" | "loop.check")
        );
        let yield_ms = if workflow_run { timeout_ms } else { yield_ms };
        let is_background = input
            .get("isBackground")
            .or_else(|| input.get("background"))
            .is_some_and(truthy);
        let sudo = elevated;
        let workdir = match input.get("workdir") {
            Some(value) if !value.is_null() => js_text(value),
            _ => String::new(),
        };
        let terminal_id = match input.get("terminalId") {
            Some(value) if !value.is_null() => js_text(value),
            _ => String::new(),
        };
        let description = match input.get("description") {
            Some(value) if !value.is_null() => js_text(value),
            _ => String::new(),
        };

        if context.get("signal").and_then(Value::as_bool) == Some(true) {
            return Ok(fail("Cancelled"));
        }

        let mut spec = Map::new();
        spec.insert("command".into(), json!(command));
        spec.insert("timeoutMs".into(), json!(timeout_ms));
        spec.insert("yieldMs".into(), json!(yield_ms));
        spec.insert("background".into(), json!(is_background));
        spec.insert("sudo".into(), json!(sudo));
        if elevated {
            spec.insert("elevated".into(), json!(true));
        }
        if let Some(value) = input.get("sandbox").filter(|value| !value.is_null()) {
            spec.insert("sandbox".into(), json!(truthy(value)));
        }
        for key in ["username", "reason", "sandboxMountMode"] {
            if let Some(value) = input.get(key).filter(|value| !value.is_null()) {
                spec.insert(key.into(), value.clone());
            }
        }
        if !workdir.is_empty() {
            spec.insert("workdir".into(), json!(workdir));
        }
        if !terminal_id.is_empty() {
            spec.insert("terminalId".into(), json!(terminal_id));
        }
        if !description.is_empty() {
            spec.insert("description".into(), json!(description));
        }
        for key in [
            "userId",
            "sessionId",
            "actionId",
            "projectRoot",
            "sandboxed",
            "agentId",
        ] {
            if let Some(value) = context.get(key) {
                spec.insert(key.into(), value.clone());
            }
        }

        let result = self
            .call("terminalRun", vec![Value::Object(spec)], host)
            .await?;

        if result.get("cancelled").map(truthy).unwrap_or(false) {
            return Ok(fail("Cancelled"));
        }
        if let Some(error) = result.get("error").filter(|value| !value.is_null()) {
            let mut failed = fail(js_text(error));
            if result["timedOut"] == true {
                failed["data"] = result;
            }
            return Ok(failed);
        }

        let raw_output = result.get("output").map(js_text).unwrap_or_default();
        let output = truncate_terminal_tool_output(&raw_output, MAX_TERMINAL_TOOL_OUTPUT_CHARS);
        let exit_code = result.get("exitCode").cloned().unwrap_or(Value::Null);
        let timed_out = result.get("timedOut").map(truthy).unwrap_or(false);
        let result_terminal = result.get("terminalId").cloned().unwrap_or(Value::Null);
        let execution_id = result.get("executionId").cloned().unwrap_or(Value::Null);
        let watched = result.get("watched").map(truthy).unwrap_or(false);
        let startup_timed_out = result.get("startupTimedOut").map(truthy).unwrap_or(false);
        let host_needs_interaction = result.get("needsInteraction").map(truthy).unwrap_or(false);
        let interaction_required = result
            .get("interactionRequired")
            .map(truthy)
            .unwrap_or(false);
        let pager_escaped = result.get("pagerEscaped").map(truthy).unwrap_or(false);

        let stats = if raw_output.encode_utf16().count() >= TERMINAL_OUTPUT_STATS_MIN_CHARS {
            let (total, lines, longest) = measure_terminal_output(&raw_output);
            Some((total, lines, longest))
        } else {
            None
        };

        let mut data = Map::new();
        data.insert("output".into(), json!(output));
        data.insert("exitCode".into(), exit_code.clone());
        data.insert("timedOut".into(), json!(timed_out));
        data.insert("terminalId".into(), result_terminal.clone());
        data.insert("executionId".into(), execution_id.clone());
        if let Some(value) = result.get("outputOffset") {
            data.insert("outputOffset".into(), value.clone());
        }
        if let Some(value) = result.get("outputEndOffset") {
            data.insert("outputEndOffset".into(), value.clone());
        }
        if let Some(value) = result.get("outputFilter") {
            data.insert("outputFilter".into(), value.clone());
        }
        for key in [
            "sandbox",
            "containerName",
            "threadSandbox",
            "hostUnaffected",
        ] {
            if let Some(value) = result.get(key) {
                data.insert(key.into(), value.clone());
            }
        }
        if let Some((total, lines, longest)) = stats {
            data.insert(
                "outputStats".into(),
                json!({
                    "totalChars": total,
                    "lineCount": lines,
                    "longestLineChars": longest,
                }),
            );
            if let Some(flood) = describe_terminal_output_flood(total, lines, longest) {
                data.insert("outputFlood".into(), json!(flood));
            }
        }

        // TS derives `terminalOutput`/`terminalOutputAnsi` from the PTY
        // capture slice since `outputOffset` (cleaned, echo-deduped for the
        // model, ANSI twin for the chat card). The native host does not
        // produce those captures yet; shape them here when it does, and
        // omit the keys (as the model-result stripper expects) until then.
        if let Some(capture) = result.get("terminalOutput").and_then(Value::as_str) {
            let cleaned_owned = clean_chunk(capture);
            let cleaned = js_trim_end(&cleaned_owned);
            let deduped = dedupe_terminal_echo_for_model(cleaned, &raw_output);
            data.insert(
                "terminalOutput".into(),
                json!(truncate_terminal_tool_output(
                    &deduped,
                    MAX_TERMINAL_TOOL_OUTPUT_CHARS
                )),
            );
        }
        if let Some(capture) = result.get("terminalOutputAnsi").and_then(Value::as_str) {
            let cleaned_owned = clean_chunk_preserving_sgr(capture);
            let cleaned = js_trim_end(&cleaned_owned);
            data.insert(
                "terminalOutputAnsi".into(),
                json!(truncate_terminal_ansi_echo(
                    cleaned,
                    MAX_TERMINAL_UI_ECHO_CHARS
                )),
            );
        }

        let pending = result.get("pending").is_some_and(truthy) && !timed_out && !startup_timed_out;
        if pending {
            data.insert("isBackground".into(), json!(true));
            data.insert("watched".into(), json!(watched));
        }
        if pending {
            let message = if is_background && watched {
                format!(
                    "Command is running in terminal {}. Completion will be reported automatically.",
                    js_text(&result_terminal)
                )
            } else if !watched {
                format!(
                    "Command is running in terminal {} without a completion notification.",
                    js_text(&result_terminal)
                )
            } else {
                format!(
                    "Command is still running after the {yield_ms}ms initial wait. Continue independent work or await automatic completion. Use terminal.execution with terminalId and executionId to inspect progress or cancel; do not rerun it."
                )
            };
            return Ok(json!({"ok":true,"message":message,"data":Value::Object(data)}));
        }
        let timed_out = timed_out || startup_timed_out;
        data.insert("timedOut".into(), json!(timed_out));
        if is_background {
            data.insert("isBackground".into(), json!(false));
        }
        // TS: pager/interaction detection runs only on a timed-out result,
        // over the raw host output; needsInteraction/pagerEscaped are data.
        let pager_detected = (timed_out && detect_pager_prompt(&raw_output)) || pager_escaped;
        let needs_interaction = host_needs_interaction
            || interaction_required
            || (timed_out && (detect_interactive_prompt(&raw_output) || pager_detected));
        data.insert("needsInteraction".into(), json!(needs_interaction));
        data.insert("pagerEscaped".into(), json!(pager_escaped));
        // A settled, non-timed-out result with no host exit code takes the
        // TS prompt-fallback inference (`inferFallbackExitCode`): the host
        // settle path that would report it has no native counterpart yet,
        // and shaping applies the same inference the TS settle used.
        let effective_exit_code = if exit_code.is_null() && !timed_out {
            let inferred = infer_fallback_exit_code(&raw_output);
            data.insert("exitCode".into(), json!(inferred));
            Value::from(inferred)
        } else {
            exit_code.clone()
        };
        let ok = !timed_out && effective_exit_code.as_i64() == Some(0) && !interaction_required;
        let reason = if timed_out {
            format!("timed out after {timeout_ms}ms")
        } else if effective_exit_code.is_null() {
            "exit code unavailable".to_string()
        } else {
            format!("exit code {}", js_text(&effective_exit_code))
        };
        let mut message = if ok {
            "Command completed (exit code 0)".to_string()
        } else {
            format!("Command failed ({reason})")
        };
        if let Some(flood) = data.get("outputFlood").and_then(Value::as_str) {
            message.push_str(&format!("\n\n{flood}"));
        }
        if pager_detected {
            message.push_str(" [pager detected — auto-exited]");
        } else if needs_interaction {
            message.push_str(" [user interaction required in terminal]");
        }

        Ok(json!({
            "ok": ok,
            "message": message,
            "data": Value::Object(data),
        }))
    }

    /// Stop a running managed execution (`terminal.execution` cancel path).
    pub async fn stop_execution(&self, terminal_id: &str, host: &C) -> Result<Value, HostError> {
        self.call("terminalExecutionStop", vec![json!(terminal_id)], host)
            .await
    }
}

#[cfg(test)]
mod timing_tests {
    use super::*;
    use std::sync::Arc;

    #[tokio::test]
    async fn terminal_wait_matches_both_callers_and_uses_public_fields_first() {
        for input in [
            json!({"command":"test","timeout":3100,"yieldTimeMs":0,"isBackground":true}),
            json!({"command":"test","timeoutMs":3100,"yieldMs":0,"background":true}),
            json!({"command":"test","timeout":3100,"timeoutMs":100,"yieldTimeMs":0,"yieldMs":100,"isBackground":true,"background":false}),
        ] {
            let tools = TerminalTools::<()>::new(Arc::new(|_, args, _| {
                let options = &args[0];
                assert_eq!(options["timeoutMs"], 3100);
                assert_eq!(options["yieldMs"], 1);
                assert_eq!(options["background"], true);
                Box::pin(async { Ok(Some(json!({"exitCode":3,"output":"failure"}))) })
            }));
            let result = tools.run(&input, &json!({}), &()).await;
            assert_eq!(result["ok"], false);
            assert_eq!(result["data"]["isBackground"], false);
        }
        assert_eq!(resolve_command_yield_ms(Some(&json!(-1)), 20000), 10000);
        assert_eq!(resolve_command_yield_ms(Some(&json!(1000)), 250), 250);
    }

    #[tokio::test]
    async fn workflow_context_waits_the_full_timeout_like_ts() {
        for requested_by in ["workflow", "loop.check"] {
            let captured = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
            let sink = captured.clone();
            let tools = TerminalTools::<()>::new(Arc::new(move |_, args, _| {
                sink.lock().unwrap().push(args[0].clone());
                Box::pin(async { Ok(Some(json!({"exitCode":0,"output":"ok"}))) })
            }));
            let result = tools
                .run(
                    &json!({"command":"test","timeout":3100,"yieldTimeMs":10}),
                    &json!({"requestedBy":requested_by}),
                    &(),
                )
                .await;
            assert_eq!(result["ok"], true, "{requested_by}");
            let calls = captured.lock().unwrap();
            assert_eq!(calls[0]["yieldMs"], 3100, "{requested_by}");
            assert_eq!(calls[0]["timeoutMs"], 3100, "{requested_by}");
        }
        // Ordinary callers keep the short yield.
        let captured = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let sink = captured.clone();
        let tools = TerminalTools::<()>::new(Arc::new(move |_, args, _| {
            sink.lock().unwrap().push(args[0].clone());
            Box::pin(async { Ok(Some(json!({"exitCode":0,"output":"ok"}))) })
        }));
        let _ = tools
            .run(
                &json!({"command":"test","timeout":3100,"yieldTimeMs":10}),
                &json!({}),
                &(),
            )
            .await;
        assert_eq!(captured.lock().unwrap()[0]["yieldMs"], 10);
    }

    #[test]
    fn timeout_resolution_coerces_like_js_number_and_ceils() {
        // TS resolveCommandTimeoutMs applies Number(...) to the raw value:
        // numeric strings and booleans coerce instead of falling back.
        assert_eq!(resolve_command_timeout_ms(Some(&json!("5000"))), 5000);
        assert_eq!(resolve_command_timeout_ms(Some(&json!(true))), 1);
        assert_eq!(resolve_command_timeout_ms(Some(&json!(1500.2))), 1501);
        let env_default = crate::execution::command_timeout::default_command_timeout_ms() as i64;
        assert_eq!(
            resolve_command_timeout_ms(Some(&json!("not-a-number"))),
            env_default
        );
        assert_eq!(resolve_command_timeout_ms(None), env_default);
    }

    #[test]
    fn output_compaction_counts_utf16_units_like_ts() {
        // 1500 astral chars = 3000 UTF-16 units: over the 2000 line ceiling
        // TS collapses it; char counting would have kept it whole.
        let line = "\u{1F600}".repeat(1500);
        let collapsed = collapse_long_terminal_lines(&line, 2_000, "");
        assert!(collapsed.contains("chars elided"), "{collapsed}");
        // head 700 units = 350 emoji, tail 200 units = 100 emoji,
        // elided = 3000 - 700 - 200 = 2100 units.
        assert!(collapsed.contains("2100 chars elided"), "{collapsed}");
        assert_eq!(collapsed.chars().filter(|c| *c == '\u{1F600}').count(), 450);
        // Middle truncation budgets in units too: retained 978 units split
        // 489/489 around the 22-unit marker; each side holds 244 whole
        // emoji (488 units), so the total is 998 units, not 1000.
        let middle = truncate_middle_chars(&line, 1_000);
        assert_eq!(middle.encode_utf16().count(), 998);
        assert_eq!(middle.chars().filter(|c| *c == '\u{1F600}').count(), 488);
    }

    #[test]
    fn dedupe_terminal_echo_matches_ts_cases() {
        // TS dedupeTerminalEchoForModel (terminal-tools.test.ts).
        let capture = "$ grep -n foo src/a.ts\n3:foo\n7:foo\n";
        assert_eq!(
            dedupe_terminal_echo_for_model(capture, "3:foo\n7:foo\n"),
            "$ grep -n foo src/a.ts\n"
        );
        assert_eq!(
            dedupe_terminal_echo_for_model("same body\n", "same body\n"),
            ""
        );
        let screen = "$ git log\ncommit abc\n--More--";
        assert_eq!(dedupe_terminal_echo_for_model(screen, ""), screen);
        assert_eq!(
            dedupe_terminal_echo_for_model(screen, "commit abc\n"),
            screen
        );
        // JS trimEnd also strips BOM/NEL, which Rust trim_end would keep:
        // a BOM-only suffix difference must not defeat the suffix match.
        assert_eq!(
            dedupe_terminal_echo_for_model("echo\nbody\u{feff}", "body"),
            "echo\n"
        );
    }

    #[test]
    fn clean_chunk_variants_match_ts_stripping() {
        let raw = "\u{1b}]633;A\u{7}$ cmd\r\n\u{1b}[31mred\u{1b}[0m\u{7} tail\r\x1b]633;D;0\u{7}";
        assert_eq!(clean_chunk(raw), "$ cmd\nred tail");
        // The ANSI twin keeps SGR, CR and OSC titles; only OSC 633 + BEL go.
        assert_eq!(
            clean_chunk_preserving_sgr(raw),
            "$ cmd\r\n\u{1b}[31mred\u{1b}[0m tail\r"
        );
        assert_eq!(
            clean_chunk_preserving_sgr("\u{1b}]0;title\u{7}body"),
            "\u{1b}]0;titlebody"
        );
        // Elided ANSI lines carry the SGR reset suffix (TS truncateTerminalAnsiEcho).
        let long = "\u{1b}[31m".repeat(3_000);
        let echoed = truncate_terminal_ansi_echo(&long, 500);
        assert!(echoed.contains("\u{1b}[0m"), "{echoed:?}");
    }

    #[test]
    fn prompt_detection_matches_ts_patterns() {
        assert!(detect_interactive_prompt("[sudo] password for jakob: "));
        assert!(detect_interactive_prompt(
            "Enter passphrase for key 'id_rsa':"
        ));
        assert!(detect_interactive_prompt("Press ENTER to continue"));
        assert!(!detect_interactive_prompt("all done\n"));
        assert!(!detect_interactive_prompt(""));
        assert!(detect_pager_prompt("\u{1b}[31m(END)\u{1b}[0m"));
        assert!(detect_pager_prompt("lines 1-20"));
        assert!(!detect_pager_prompt("ordinary output\nmore"));
        assert!(!detect_pager_prompt(""));
    }

    #[test]
    fn infer_fallback_exit_code_matches_ts_patterns() {
        assert_eq!(
            infer_fallback_exit_code("bash: foo: command not found"),
            127
        );
        assert_eq!(infer_fallback_exit_code("zsh: command not found: foo"), 127);
        assert_eq!(
            infer_fallback_exit_code("-bash: /x/y: No such file or directory"),
            127
        );
        assert_eq!(
            infer_fallback_exit_code("'foo' is not recognized as an internal or external command"),
            127
        );
        assert_eq!(
            infer_fallback_exit_code("'foo' is not recognized as the name of a cmdlet"),
            127
        );
        assert_eq!(
            infer_fallback_exit_code("mkdir: /root/x: Permission denied"),
            126
        );
        assert_eq!(infer_fallback_exit_code("Access is denied."), 126);
        assert_eq!(infer_fallback_exit_code("all done"), 0);
        assert_eq!(infer_fallback_exit_code(""), 0);
        // ANSI and CR are stripped before matching, as in TS.
        assert_eq!(
            infer_fallback_exit_code("\u{1b}[31mcommand not found\r"),
            127
        );
    }

    #[tokio::test]
    async fn settled_null_exit_code_takes_fallback_inference() {
        let tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async move {
                Ok(Some(
                    json!({"output": "-bash: foo: command not found", "exitCode": null, "timedOut": false, "terminalId": "t1"}),
                ))
            })
        }));
        let result = tools.run(&json!({"command": "foo"}), &json!({}), &()).await;
        assert_eq!(result["ok"], false);
        assert_eq!(result["data"]["exitCode"], 127);
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("exit code 127"),
            "{result}"
        );

        let ok_tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async move {
                Ok(Some(
                    json!({"output": "hello", "exitCode": null, "timedOut": false, "terminalId": "t1"}),
                ))
            })
        }));
        let ok_result = ok_tools
            .run(&json!({"command": "echo hello"}), &json!({}), &())
            .await;
        assert_eq!(ok_result["ok"], true);
        assert_eq!(ok_result["data"]["exitCode"], 0);
    }

    #[tokio::test]
    async fn timed_out_prompts_shape_ts_tags_and_data() {
        // Timed out on a pager prompt: pager tag wins, both data keys set.
        let pager_tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async move {
                Ok(Some(
                    json!({"output": "file contents\n(END)", "exitCode": null, "timedOut": true, "terminalId": "t1"}),
                ))
            })
        }));
        let pager = pager_tools
            .run(&json!({"command": "man ls"}), &json!({}), &())
            .await;
        assert_eq!(pager["ok"], false);
        assert!(
            pager["message"]
                .as_str()
                .unwrap()
                .contains("[pager detected — auto-exited]"),
            "{pager}"
        );
        assert_eq!(pager["data"]["needsInteraction"], true);
        assert_eq!(pager["data"]["pagerEscaped"], false);

        // Timed out on a non-pager interactive prompt: interaction tag.
        let prompt_tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async move {
                Ok(Some(
                    json!({"output": "Press ENTER to continue", "exitCode": null, "timedOut": true, "terminalId": "t1"}),
                ))
            })
        }));
        let prompt = prompt_tools
            .run(&json!({"command": "read x"}), &json!({}), &())
            .await;
        assert!(
            prompt["message"]
                .as_str()
                .unwrap()
                .contains("[user interaction required in terminal]"),
            "{prompt}"
        );
        assert_eq!(prompt["data"]["needsInteraction"], true);

        // Detection is gated on the timeout: the same text settling normally
        // carries no tag and no interaction flag.
        let settled_tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async move {
                Ok(Some(
                    json!({"output": "Password: ", "exitCode": 0, "timedOut": false, "terminalId": "t1"}),
                ))
            })
        }));
        let settled = settled_tools
            .run(&json!({"command": "true"}), &json!({}), &())
            .await;
        assert_eq!(settled["ok"], true);
        assert_eq!(settled["data"]["needsInteraction"], false);
        assert!(
            !settled["message"]
                .as_str()
                .unwrap()
                .contains("interaction required")
        );

        // A host interactionRequired flag fails the result even at exit 0.
        let host_tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async move {
                Ok(Some(
                    json!({"output": "done", "exitCode": 0, "timedOut": false, "interactionRequired": true, "terminalId": "t1"}),
                ))
            })
        }));
        let host = host_tools
            .run(&json!({"command": "sudo x"}), &json!({}), &())
            .await;
        assert_eq!(host["ok"], false);
        assert_eq!(host["data"]["needsInteraction"], true);
    }

    #[tokio::test]
    async fn sandbox_and_elevation_are_forwarded_without_silent_fallback() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
        let sink = captured.clone();
        let tools = TerminalTools::<()>::new(Arc::new(move |_, args, _| {
            sink.lock().unwrap().push(args[0].clone());
            Box::pin(async move { Ok(Some(json!({"exitCode": 0, "output": "ok"}))) })
        }));
        let sandboxed = tools
            .run(
                &json!({"command":"pwd","sandbox":true,"sandboxMountMode":"read-only"}),
                &json!({}),
                &(),
            )
            .await;
        assert_eq!(sandboxed["ok"], true);
        {
            let calls = captured.lock().unwrap();
            assert_eq!(calls.len(), 1);
            assert_eq!(calls[0]["sandbox"], true);
            assert_eq!(calls[0]["sandboxMountMode"], "read-only");
        }

        let elevated = tools
            .run(
                &json!({"command":"id","elevated":true,"reason":"test"}),
                &json!({}),
                &(),
            )
            .await;
        assert_eq!(elevated["ok"], true);
        {
            let calls = captured.lock().unwrap();
            assert_eq!(calls.len(), 2);
            assert_eq!(calls[1]["elevated"], true);
            assert_eq!(calls[1]["sudo"], true);
            assert_eq!(calls[1]["reason"], "test");
        }

        let conflict = tools
            .run(
                &json!({"command":"id","elevated":true,"sandbox":true}),
                &json!({}),
                &(),
            )
            .await;
        assert_eq!(conflict["ok"], false);
        assert!(
            conflict["message"]
                .as_str()
                .unwrap()
                .contains("elevated cannot be combined with sandbox")
        );
        assert_eq!(captured.lock().unwrap().len(), 2);

        let explicit_no_sandbox = tools
            .run(&json!({"command":"pwd","sandbox":false}), &json!({}), &())
            .await;
        assert_eq!(explicit_no_sandbox["ok"], true);
        {
            let calls = captured.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[2]["sandbox"], false);
        }
    }

    #[test]
    fn sandbox_path_rewrite_and_resource_limits_match_ts_bounds() {
        let rewritten = rewrite_project_path_for_sandbox_command(
            "cat /home/jakob/proj/a.txt && ls '/home/jakob/proj' && echo /home/jakob/proj-extra /x/home/jakob/proj",
            "/home/jakob/proj",
        );
        assert_eq!(
            rewritten,
            "cat /project/a.txt && ls '/project' && echo /home/jakob/proj-extra /x/home/jakob/proj"
        );
        assert_eq!(
            rewrite_project_path_for_sandbox_command("pwd", "   "),
            "pwd"
        );
        // JS trim on the root and JS `\s` boundary (TS regex): a BOM root
        // trims and matches; a BOM after the root is a boundary, NEL is not.
        assert_eq!(
            rewrite_project_path_for_sandbox_command(
                "cat /home/jakob/proj/a.txt",
                "\u{feff}/home/jakob/proj"
            ),
            "cat /project/a.txt"
        );
        assert_eq!(
            rewrite_project_path_for_sandbox_command(
                "cat /home/jakob/proj\u{feff}rest",
                "/home/jakob/proj"
            ),
            "cat /project\u{feff}rest"
        );
        assert_eq!(
            rewrite_project_path_for_sandbox_command(
                "cat /home/jakob/proj\u{85}rest",
                "/home/jakob/proj"
            ),
            "cat /home/jakob/proj\u{85}rest"
        );
        assert_eq!(resolve_sandbox_memory_limit_mb(|_| None), 4096);
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("128".into())),
            4096
        );
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("2048".into())),
            2048
        );
        assert_eq!(resolve_sandbox_cpu_limit(|_| None), "2.0");
        assert_eq!(resolve_sandbox_cpu_limit(|_| Some("1.5".into())), "1.5");
        assert_eq!(resolve_sandbox_cpu_limit(|_| Some("bad".into())), "2.0");
        // Memory parsing mirrors TS Number.parseInt prefix semantics.
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("512.9".into())),
            512
        );
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some(" 2048MiB".into())),
            2048
        );
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("+1024".into())),
            1024
        );
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("-4096".into())),
            4096
        );
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("99999999999999999999".into())),
            u64::MAX
        );
        // JS whitespace leading parseInt/trim: BOM is skipped/trimmed, U+0085 is not.
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("\u{feff}2048".into())),
            2048
        );
        assert_eq!(
            resolve_sandbox_memory_limit_mb(|_| Some("\u{85}2048".into())),
            4096
        );
        assert_eq!(
            resolve_sandbox_cpu_limit(|_| Some("\u{feff}1.5\u{feff}".into())),
            "1.5"
        );
        assert_eq!(
            resolve_sandbox_cpu_limit(|_| Some("\u{85}1.5\u{85}".into())),
            "2.0"
        );
    }

    #[tokio::test]
    async fn sandbox_metadata_is_preserved_in_tool_data() {
        let tools = TerminalTools::<()>::new(Arc::new(|_, _, _| {
            Box::pin(async {
                Ok(Some(json!({
                    "exitCode": 0,
                    "output": "ok",
                    "sandbox": true,
                    "containerName": "jait-cmd-1",
                    "hostUnaffected": true
                })))
            })
        }));
        let result = tools
            .run(&json!({"command":"pwd","sandbox":true}), &json!({}), &())
            .await;
        assert_eq!(result["ok"], true);
        assert_eq!(result["data"]["sandbox"], true);
        assert_eq!(result["data"]["containerName"], "jait-cmd-1");
        assert_eq!(result["data"]["hostUnaffected"], true);
    }

    #[tokio::test]
    async fn a_finished_timeout_cannot_be_reported_as_running() {
        for response in [
            json!({"timedOut":true,"exitCode":null}),
            json!({"timedOut":true,"pending":true,"exitCode":0}),
            json!({"startupTimedOut":true,"exitCode":null}),
            json!({"timedOut":true,"error":"Deadline reached"}),
        ] {
            let tools = TerminalTools::<()>::new(Arc::new(move |_, _, _| {
                let value = response.clone();
                Box::pin(async move { Ok(Some(value)) })
            }));
            let result = tools.run(&json!({"command":"test"}), &json!({}), &()).await;
            assert_eq!(result["ok"], false);
            assert_eq!(result["data"]["timedOut"], true);
            assert!(
                !result["message"]
                    .as_str()
                    .unwrap()
                    .contains("still running")
            );
        }
    }
}
