//! Native port of `packages/gateway/src/surfaces/playwright-node-bridge.cjs`.
//!
//! The original file is a Node script that the gateway spawns as a child process
//! (`child_process.spawn`) and drives over an unbuffered line protocol on
//! stdin/stdout. Reproducing it natively means reproducing *the protocol and every
//! non-DOM behaviour that lives in that script*:
//!
//! * the one-time `ready` event (including which launch strategy won),
//! * the `runtime` event stream (console / pageerror / requestfailed / response),
//! * the bounded runtime-event buffer and the console flood guard,
//! * the request/response envelope (`{"id":…,"method":…,"params":…}` in,
//!   `{"id":…,"ok":true,"result":…}` / `{"id":…,"ok":false,"error":…}` out),
//! * error propagation (`Invalid JSON command`, `Unknown method: <name>`,
//!   normalised Playwright error text),
//! * `ready`/`fatal`/`disconnected` lifecycle events,
//! * the `close` command, which answers and then ends the process,
//! * environment-driven launch configuration (`BROWSER_CDP_URL`,
//!   `BROWSER_CHANNEL`, `BROWSER_FALLBACK_CHANNELS`, `BROWSER_HEADLESS`,
//!   `BROWSER_LAUNCH_TIMEOUT_MS`, `BROWSER_IGNORE_HTTPS_ERRORS`,
//!   `BROWSER_COMPACT_VIEW`, `BROWSER_CONSOLE_FLOOD_*`).
//!
//! **Injected boundary.** Everything that is unavoidably "a real Chromium driven by
//! Playwright" sits behind [`BridgePage`]: navigation, the DOM probes that produce
//! the snapshot/diagnostics/metrics payloads, screenshots, and DevTools target
//! lookup. That trait is the exact seam where the Node process used to be, so a
//! host can back it with Playwright (via CDP), with a headless browser, or with a
//! test double — while the protocol layer in this module stays byte-compatible
//! with the original script. Nothing about the protocol is faked: unknown methods,
//! malformed lines, handler failures and lifecycle events all round-trip through
//! the same public entry point ([`run_bridge`]).
//!
//! The launch strategy machinery is modelled as [`LaunchPlan`] rather than "spawn a
//! browser", because the choice of executable/channel is the part of the script the
//! gateway observes (it ends up in the `ready` event) and the part that decides the
//! `Playwright launch failed after N attempt(s): …` error text.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

use super::browser::{
    CONSOLE_EVENT_TYPE, CONSOLE_FLOOD_COOLDOWN_MS, CONSOLE_FLOOD_THRESHOLD,
    CONSOLE_FLOOD_WINDOW_MS, ConsoleFloodGuard, FloodClock, MAX_BROWSER_RUNTIME_EVENTS,
};

/// Environment variable holding a CDP websocket endpoint to attach to.
pub const ENV_BROWSER_CDP_URL: &str = "BROWSER_CDP_URL";
/// Preferred browser channel (for example `chrome`).
pub const ENV_BROWSER_CHANNEL: &str = "BROWSER_CHANNEL";
/// Comma separated fallback channels.
pub const ENV_BROWSER_FALLBACK_CHANNELS: &str = "BROWSER_FALLBACK_CHANNELS";
/// `"false"` disables headless mode (the reference defaults to headless).
pub const ENV_BROWSER_HEADLESS: &str = "BROWSER_HEADLESS";
/// Launch timeout in milliseconds.
pub const ENV_BROWSER_LAUNCH_TIMEOUT_MS: &str = "BROWSER_LAUNCH_TIMEOUT_MS";
/// `"true"` tolerates invalid TLS certificates.
pub const ENV_BROWSER_IGNORE_HTTPS_ERRORS: &str = "BROWSER_IGNORE_HTTPS_ERRORS";
/// `"true"` keeps the browser window compact.
pub const ENV_BROWSER_COMPACT_VIEW: &str = "BROWSER_COMPACT_VIEW";
/// Overrides [`CONSOLE_FLOOD_WINDOW_MS`].
pub const ENV_CONSOLE_FLOOD_WINDOW_MS: &str = "BROWSER_CONSOLE_FLOOD_WINDOW_MS";
/// Overrides [`CONSOLE_FLOOD_THRESHOLD`].
pub const ENV_CONSOLE_FLOOD_THRESHOLD: &str = "BROWSER_CONSOLE_FLOOD_THRESHOLD";
/// Overrides [`CONSOLE_FLOOD_COOLDOWN_MS`].
pub const ENV_CONSOLE_FLOOD_COOLDOWN_MS: &str = "BROWSER_CONSOLE_FLOOD_COOLDOWN_MS";

/// Default launch timeout, matching the reference's `45_000`.
pub const DEFAULT_BROWSER_LAUNCH_TIMEOUT_MS: u64 = 45_000;
/// Default channels tried by the launch strategy, in reference order.
pub const DEFAULT_FALLBACK_CHANNELS: [&str; 3] = ["chromium", "chrome", "msedge"];
/// Default `waitFor` timeout used by the command handler.
pub const DEFAULT_WAIT_FOR_TIMEOUT_MS: u64 = 10_000;
/// Strategy name reported by the `ready` event when attaching over CDP.
pub const STRATEGY_CDP: &str = "cdp";
/// Strategy name reported by the `ready` event when launching a browser.
pub const STRATEGY_LAUNCH: &str = "launch";
/// Error text returned for a line that is not valid JSON.
pub const INVALID_JSON_ERROR: &str = "Invalid JSON command";

/// Boxed future used by [`BridgePage`] implementations.
pub type BridgeFuture<'a> = Pin<Box<dyn Future<Output = Result<Value, String>> + Send + 'a>>;

/// The browser operations the bridge exposes as JSON-RPC style commands.
///
/// This is the injected boundary described in the module docs: the reference script
/// implements these directly against Playwright; a native host supplies them however
/// it can reach a browser.
pub trait BridgePage: Send + Sync {
    /// Navigate to `url`; result is `{"url": …}`.
    fn navigate<'a>(&'a self, url: String) -> BridgeFuture<'a>;
    /// Reload the current page; result is `{"url": …}`.
    fn reload<'a>(&'a self) -> BridgeFuture<'a>;
    /// Click `selector`; result is `{"url": …}`.
    fn click<'a>(&'a self, selector: String) -> BridgeFuture<'a>;
    /// Type `text` into `selector`.
    fn type_text<'a>(&'a self, selector: String, text: String) -> BridgeFuture<'a>;
    /// Scroll by `x`/`y` pixels.
    fn scroll<'a>(&'a self, x: f64, y: f64) -> BridgeFuture<'a>;
    /// Choose `value` in the `<select>` matched by `selector`.
    fn select<'a>(&'a self, selector: String, value: String) -> BridgeFuture<'a>;
    /// Wait until `selector` is visible (TS `waitForSelector` default state).
    fn wait_for<'a>(&'a self, selector: String, timeout_ms: u64) -> BridgeFuture<'a>;
    /// Capture a screenshot; returns the absolute path that was written.
    fn screenshot<'a>(&'a self, path: Option<String>, full_page: bool) -> BridgeFuture<'a>;
    /// Page snapshot payload (url/title/text/elements/active element/dialogs).
    fn snapshot<'a>(&'a self) -> BridgeFuture<'a>;
    /// Performance metrics payload.
    fn metrics<'a>(&'a self) -> BridgeFuture<'a>;
    /// Diagnostics for `selector` (or the whole viewport when absent).
    fn diagnose<'a>(&'a self, selector: Option<String>) -> BridgeFuture<'a>;
    /// DevTools target identifier for the active page.
    fn dev_tools_target<'a>(&'a self) -> BridgeFuture<'a>;
    /// Close the browser and release resources.
    fn close<'a>(&'a self) -> BridgeFuture<'a>;

    /// Navigate browser history (`"back"` or `"forward"`), skipping redirect hops.
    /// Implementations should select each hop with
    /// `crate::runtime::playwright_node_bridge::history_target_index` within
    /// `HISTORY_MAX_HOPS`, treating a further navigation within
    /// `HISTORY_BOUNCE_WINDOW_MS` of landing as a bounce hop (TS
    /// `navigateHistory` semantics).
    fn history<'a>(&'a self, _direction: String) -> BridgeFuture<'a> {
        Box::pin(async { Err("history is not supported by this browser driver".to_string()) })
    }

    /// Inspect `selector` for interactive click approval without dispatching a click.
    fn review_click<'a>(&'a self, _selector: String) -> BridgeFuture<'a> {
        Box::pin(async { Err("The browser cannot verify this target.".to_string()) })
    }

    /// Click `selector` with an optional page/element identity guard. Fails closed if
    /// the driver does not override guard verification.
    fn click_with_guard<'a>(&'a self, selector: String, guard: Option<Value>) -> BridgeFuture<'a> {
        if guard.is_some() {
            Box::pin(async { Err("The browser cannot verify this target.".to_string()) })
        } else {
            self.click(selector)
        }
    }

    /// Fill `selector` with `text`, enforcing an optional identity guard when provided.
    fn type_text_with_guard<'a>(
        &'a self,
        selector: String,
        text: String,
        guard: Option<Value>,
    ) -> BridgeFuture<'a> {
        if guard.is_some() {
            Box::pin(async { Err("The browser cannot verify this target.".to_string()) })
        } else {
            self.type_text(selector, text)
        }
    }

    /// Choose `value` in `<select>` `selector`, enforcing an optional identity guard.
    fn select_with_guard<'a>(
        &'a self,
        selector: String,
        value: String,
        guard: Option<Value>,
    ) -> BridgeFuture<'a> {
        if guard.is_some() {
            Box::pin(async { Err("The browser cannot verify this target.".to_string()) })
        } else {
            self.select(selector, value)
        }
    }

    /// Capture a snapshot, optionally filtered for fast-click target discovery.
    fn snapshot_with_target<'a>(&'a self, _fast_target: Option<String>) -> BridgeFuture<'a> {
        self.snapshot()
    }

    /// Evaluate a script expression via CDP `Runtime.evaluate`.
    fn evaluate<'a>(
        &'a self,
        _expression: String,
        _timeout_ms: u64,
        _return_by_value: bool,
    ) -> BridgeFuture<'a> {
        Box::pin(async { Err("evaluate is not supported by this browser driver".to_string()) })
    }

    /// Query or clear captured CDP network log entries.
    fn network_log<'a>(&'a self, _params: Map<String, Value>) -> BridgeFuture<'a> {
        Box::pin(async { Err("networkLog is not supported by this browser driver".to_string()) })
    }

    /// Send a raw CDP command on the active page session.
    fn cdp<'a>(&'a self, _method: String, _params: Map<String, Value>) -> BridgeFuture<'a> {
        Box::pin(async { Err("cdp is not supported by this browser driver".to_string()) })
    }
}

/// Parses a positive integer environment override.
///
/// Mirrors the reference helper: non-numeric, zero and negative values fall back to
/// `default`.
pub fn parse_positive_integer_env(raw: Option<&str>, default: u64) -> u64 {
    let Some(raw) = raw else {
        return default;
    };
    // Mirror `Number.parseInt(raw, 10)`: leading whitespace and an optional
    // sign, then the longest ASCII digit prefix wins (`"45abc"` → 45,
    // `"4.9"` → 4); no digits, zero, or a negative sign fall back. Digit
    // overflow saturates instead of falling back (TS yields a huge float).
    let trimmed = raw.trim_start_matches(crate::text::js_whitespace);
    let (negative, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    let mut value: u64 = 0;
    let mut seen_digit = false;
    for byte in digits.bytes() {
        if !byte.is_ascii_digit() {
            break;
        }
        seen_digit = true;
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
    }
    if negative || !seen_digit || value == 0 {
        default
    } else {
        value
    }
}

/// Parses a comma separated environment list, trimming entries and dropping blanks.
pub fn parse_csv_env(raw: Option<&str>, default: &[&str]) -> Vec<String> {
    let entries: Vec<String> = raw
        .unwrap_or_default()
        .split(',')
        .map(crate::text::js_trim)
        .filter(|entry| !entry.is_empty())
        .map(str::to_string)
        .collect();
    if entries.is_empty() {
        return default.iter().map(|entry| entry.to_string()).collect();
    }
    entries
}

/// Resolves the console flood guard configuration from the environment.
pub fn console_flood_guard_from_env<F>(lookup: F) -> ConsoleFloodGuard
where
    F: Fn(&str) -> Option<String>,
{
    let window_ms = parse_positive_integer_env(
        lookup(ENV_CONSOLE_FLOOD_WINDOW_MS).as_deref(),
        CONSOLE_FLOOD_WINDOW_MS,
    );
    let threshold = parse_positive_integer_env(
        lookup(ENV_CONSOLE_FLOOD_THRESHOLD).as_deref(),
        CONSOLE_FLOOD_THRESHOLD as u64,
    ) as usize;
    let cooldown_ms = parse_positive_integer_env(
        lookup(ENV_CONSOLE_FLOOD_COOLDOWN_MS).as_deref(),
        CONSOLE_FLOOD_COOLDOWN_MS,
    );
    let now: FloodClock = Arc::new(|| chrono::Utc::now().timestamp_millis().max(0) as u64);
    ConsoleFloodGuard::with_clock(window_ms, threshold.max(1), cooldown_ms, now)
}

/// How the bridge intends to obtain a browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchPlan {
    /// Attach to an already-running browser over CDP.
    Cdp {
        /// Websocket endpoint.
        url: String,
    },
    /// Launch a browser, trying channels in order.
    Launch {
        /// Preferred channel (tried first when present).
        preferred_channel: Option<String>,
        /// Remaining channels, in order.
        fallback_channels: Vec<String>,
        /// Headless mode; the reference defaults to headless.
        headless: bool,
        /// Launch timeout in milliseconds.
        timeout_ms: u64,
        /// Whether invalid TLS certificates are tolerated.
        ignore_https_errors: bool,
        /// Whether the browser window is kept compact.
        compact_view: bool,
    },
}

impl LaunchPlan {
    /// Builds the plan from an environment lookup (the reference reads `process.env`).
    pub fn from_env<F>(lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        let cdp_url = lookup(ENV_BROWSER_CDP_URL)
            .map(|value| crate::text::js_trim(&value).to_string())
            .filter(|value| !value.is_empty());
        if let Some(url) = cdp_url {
            return LaunchPlan::Cdp { url };
        }
        LaunchPlan::Launch {
            preferred_channel: lookup(ENV_BROWSER_CHANNEL)
                .map(|value| crate::text::js_trim(&value).to_string())
                .filter(|value| !value.is_empty()),
            fallback_channels: parse_csv_env(
                lookup(ENV_BROWSER_FALLBACK_CHANNELS).as_deref(),
                &DEFAULT_FALLBACK_CHANNELS,
            ),
            headless: lookup(ENV_BROWSER_HEADLESS).as_deref() != Some("false"),
            timeout_ms: parse_positive_integer_env(
                lookup(ENV_BROWSER_LAUNCH_TIMEOUT_MS).as_deref(),
                DEFAULT_BROWSER_LAUNCH_TIMEOUT_MS,
            ),
            ignore_https_errors: lookup(ENV_BROWSER_IGNORE_HTTPS_ERRORS).as_deref() == Some("true"),
            compact_view: lookup(ENV_BROWSER_COMPACT_VIEW).as_deref() == Some("true"),
        }
    }

    /// Reads the plan from the process environment.
    pub fn from_process_env() -> Self {
        Self::from_env(|key| std::env::var(key).ok())
    }

    /// Strategy name reported by the `ready` event.
    pub fn strategy(&self) -> &'static str {
        match self {
            LaunchPlan::Cdp { .. } => STRATEGY_CDP,
            LaunchPlan::Launch { .. } => STRATEGY_LAUNCH,
        }
    }

    /// Every channel that will be attempted, preferred channel first.
    pub fn channels(&self) -> Vec<String> {
        match self {
            LaunchPlan::Cdp { .. } => Vec::new(),
            LaunchPlan::Launch {
                preferred_channel,
                fallback_channels,
                ..
            } => {
                // TS `buildLaunchStrategies` skips a fallback equal to the
                // preferred channel and dedupes identical options, so each
                // channel is attempted once, preferred first.
                let mut channels: Vec<String> = Vec::new();
                if let Some(preferred) = preferred_channel {
                    channels.push(preferred.clone());
                }
                for channel in fallback_channels {
                    if !channels.contains(channel) {
                        channels.push(channel.clone());
                    }
                }
                channels
            }
        }
    }
}

/// Builds the aggregated launch failure message used when every channel
/// failed, mirroring TS `launchWithFallback`:
/// `` `Playwright launch failed after ${n} attempt(s): ${errors.join(" | ")}` ``
/// where each entry is already formatted as `"<label>: <message>"`.
pub fn launch_failure_message(errors: &[String]) -> String {
    let attempts = errors.len();
    let detail = errors.join(" | ");
    format!("Playwright launch failed after {attempts} attempt(s): {detail}")
}

/// Normalises an error message the way the reference does at its send sites:
/// `normalizeText(errorMessage(err))` — whitespace runs collapse to single
/// spaces and the result is trimmed. There is no fallback text: an empty
/// error stays empty, matching the TS bridge envelopes.
pub fn normalize_error_message(error: &str) -> String {
    error
        .split(crate::text::js_whitespace)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A runtime event destined for the gateway's `runtime` stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeEventInput {
    /// Event type (`console`, `pageerror`, `requestfailed`, `response`).
    pub event_type: String,
    /// Severity (`log`, `info`, `warn`, `error`, …).
    pub level: Option<String>,
    /// Human readable text.
    pub text: Option<String>,
    /// Related URL, when the source has one.
    pub url: Option<String>,
    /// HTTP method for request/response events.
    pub method: Option<String>,
    /// HTTP status for response events.
    pub status: Option<u16>,
}

impl RuntimeEventInput {
    /// A `console` event.
    pub fn console(level: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            event_type: CONSOLE_EVENT_TYPE.to_string(),
            level: Some(level.into()),
            text: Some(text.into()),
            url: None,
            method: None,
            status: None,
        }
    }

    /// A `pageerror` event.
    pub fn page_error(text: impl Into<String>) -> Self {
        Self {
            event_type: "pageerror".to_string(),
            level: Some("error".to_string()),
            text: Some(text.into()),
            url: None,
            method: None,
            status: None,
        }
    }

    /// A `requestfailed` event.
    pub fn request_failed(
        text: impl Into<String>,
        url: Option<String>,
        method: Option<String>,
    ) -> Self {
        Self {
            event_type: "requestfailed".to_string(),
            level: Some("error".to_string()),
            text: Some(text.into()),
            url,
            method,
            status: None,
        }
    }

    /// A `response` event carrying `status`.
    pub fn response(status: u16, url: Option<String>, method: Option<String>) -> Self {
        Self {
            event_type: "response".to_string(),
            level: Some(response_level(status).to_string()),
            text: Some(format!("HTTP {status}")),
            url,
            method,
            status: Some(status),
        }
    }

    /// The payload embedded in a `runtime` bridge event.
    pub fn payload(&self) -> Value {
        let mut map = Map::new();
        map.insert("type".into(), Value::String(self.event_type.clone()));
        if let Some(level) = &self.level {
            map.insert("level".into(), Value::String(level.clone()));
        }
        if let Some(text) = &self.text {
            map.insert("text".into(), Value::String(text.clone()));
        }
        if let Some(url) = &self.url {
            map.insert("url".into(), Value::String(url.clone()));
        }
        if let Some(method) = &self.method {
            map.insert("method".into(), Value::String(method.clone()));
        }
        if let Some(status) = self.status {
            map.insert("status".into(), Value::Number(status.into()));
        }
        Value::Object(map)
    }
}

/// Maps an HTTP status to the reference's runtime event severity.
pub fn response_level(status: u16) -> &'static str {
    if status >= 500 {
        "error"
    } else if status >= 400 {
        "warn"
    } else {
        "info"
    }
}

/// A numbered runtime event as the gateway receives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeRuntimeEvent {
    /// Monotonic id starting at 1.
    pub id: u64,
    /// Payload produced by [`RuntimeEventInput::payload`].
    pub payload: Value,
}

/// Bounded buffer with the console flood guard applied, mirroring the reference.
#[derive(Debug)]
pub struct BridgeEventBuffer {
    events: VecDeque<BridgeRuntimeEvent>,
    guard: ConsoleFloodGuard,
    dropped: u64,
}

impl BridgeEventBuffer {
    /// Creates an empty buffer.
    pub fn new(guard: ConsoleFloodGuard) -> Self {
        Self {
            events: VecDeque::new(),
            guard,
            dropped: 0,
        }
    }

    /// Creates a buffer using the default guard configuration.
    pub fn with_default_guard() -> Self {
        Self::new(ConsoleFloodGuard::default())
    }

    /// Pushes one runtime event, applying the flood guard and the size cap.
    ///
    /// Returns the events that were appended (zero, one, or — when a pause or resume
    /// notice is due — two).
    pub fn push(&mut self, input: RuntimeEventInput) -> Vec<BridgeRuntimeEvent> {
        let is_console = input.event_type == CONSOLE_EVENT_TYPE;
        let mut appended = Vec::new();
        if is_console {
            let outcome = self.guard.record();
            if outcome.drop {
                self.dropped += 1;
            }
            if let Some(notice) = outcome.notice {
                let events = self.append(RuntimeEventInput {
                    event_type: notice.event_type,
                    level: notice.level,
                    text: notice.text,
                    url: notice.url,
                    method: notice.method,
                    status: notice.status,
                });
                appended.extend(events);
            }
            if outcome.drop {
                return appended;
            }
        }
        appended.extend(self.append(input));
        appended
    }

    fn append(&mut self, input: RuntimeEventInput) -> Vec<BridgeRuntimeEvent> {
        let next_id = self
            .events
            .back()
            .map(|event| event.id)
            .unwrap_or(0)
            .saturating_add(1);
        let event = BridgeRuntimeEvent {
            id: next_id,
            payload: input.payload(),
        };
        self.events.push_back(event.clone());
        while self.events.len() > MAX_BROWSER_RUNTIME_EVENTS {
            self.events.pop_front();
        }
        vec![event]
    }

    /// Buffered events, oldest first.
    pub fn events(&self) -> Vec<BridgeRuntimeEvent> {
        self.events.iter().cloned().collect()
    }

    /// Number of buffered events.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Whether the buffer is empty.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// How many console events the guard dropped.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Shared handle to the flood guard (for clock-driven tests).
    pub fn guard(&mut self) -> &mut ConsoleFloodGuard {
        &mut self.guard
    }
}

/// A parsed inbound command.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeRequest {
    /// Correlation id; `Value::Null` when the caller omitted it or sent bad JSON.
    pub id: Value,
    /// Method name.
    pub method: String,
    /// Method parameters.
    pub params: Map<String, Value>,
}

/// Why a line could not be parsed into a [`BridgeRequest`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestParseError {
    /// The line was not valid JSON.
    InvalidJson,
    /// The line was valid JSON but not an object.
    NotAnObject,
}

impl RequestParseError {
    /// Error text returned to the caller, matching the reference.
    pub fn message(&self) -> &'static str {
        match self {
            RequestParseError::InvalidJson => INVALID_JSON_ERROR,
            RequestParseError::NotAnObject => INVALID_JSON_ERROR,
        }
    }
}

/// Parses one protocol line, mirroring the TS bridge loop:
/// `JSON.parse` failure is the only parse error; a non-object payload has
/// no `id`/`method` (method coerces via `String(parsed.method || "")`, so
/// numbers/booleans stringify while `0`/`false`/null/missing become `""`),
/// and non-object `params` become `{}`. Downstream, an unrecognised method
/// (including `""`) is reported as `Unknown method: <method>`.
pub fn parse_request(line: &str) -> Result<BridgeRequest, RequestParseError> {
    let value: Value = serde_json::from_str(line).map_err(|_| RequestParseError::InvalidJson)?;
    let mut object = match value {
        Value::Object(object) => object,
        _ => {
            return Ok(BridgeRequest {
                id: Value::Null,
                method: String::new(),
                params: Map::new(),
            });
        }
    };
    let id = object.remove("id").unwrap_or(Value::Null);
    let method = match object.remove("method") {
        Some(Value::String(method)) => method,
        Some(Value::Number(number)) if number.as_f64().is_some_and(|n| n != 0.0) => {
            js_number_string(&number)
        }
        Some(Value::Bool(true)) => "true".to_string(),
        _ => String::new(),
    };
    let params = match object.remove("params") {
        Some(Value::Object(params)) => params,
        _ => Map::new(),
    };
    Ok(BridgeRequest { id, method, params })
}

/// Builds a success envelope.
pub fn ok_response(id: Value, result: Value) -> Value {
    json!({ "id": id, "ok": true, "result": result })
}

/// Builds a failure envelope.
pub fn error_response(id: Value, error: impl Into<String>) -> Value {
    json!({ "id": id, "ok": false, "error": normalize_error_message(&error.into()) })
}

/// JS `String(number)` for a JSON number param: ECMAScript formatting
/// (`1e+21`), not serde's preserved input lexeme (`1e21`).
fn js_number_string(value: &serde_json::Number) -> String {
    match value.as_f64() {
        Some(n) => ryu_js::Buffer::new().format(n).to_owned(),
        None => value.to_string(),
    }
}

fn required_string(params: &Map<String, Value>, key: &str, method: &str) -> Result<String, String> {
    match params.get(key) {
        Some(Value::String(value)) if !value.is_empty() => Ok(value.clone()),
        // TS `String(params.key || "")`: numeric 0 collapses to "" exactly
        // like an empty string, so it takes the same required-param error.
        Some(Value::Number(value)) if value.as_f64().is_some_and(|n| n != 0.0) => {
            Ok(js_number_string(value))
        }
        _ => Err(format!("{method} requires params.{key}")),
    }
}

fn optional_string(params: &Map<String, Value>, key: &str) -> Option<String> {
    match params.get(key) {
        Some(Value::String(value)) => Some(value.clone()),
        Some(Value::Number(value)) => Some(js_number_string(value)),
        _ => None,
    }
}

/// JS truthiness for JSON values: `false`, `0`, `""`, and null/missing are
/// falsy; every other value (including empty arrays/objects) is truthy.
fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// The `guard` param, present only when JS-truthy — TS branches on
/// `if (params.guard)` / `if (guard)`, so `false`/`0`/`""`/null all mean
/// unguarded.
fn guard_param(params: &Map<String, Value>) -> Option<Value> {
    params
        .get("guard")
        .filter(|value| js_truthy(value))
        .cloned()
}

fn number_param(params: &Map<String, Value>, key: &str) -> Option<f64> {
    match params.get(key) {
        Some(Value::Number(value)) => value.as_f64(),
        // TS wraps params in `Number(...)` (`playwright-node-bridge.cjs:539,551,736`),
        // so a numeric string parses like JS `Number(string)`: JS-whitespace
        // padding and radix literals count, empty/whitespace-only is 0. Rust's
        // `f64` parse rejects all of those. NaN stays `None` (callers fall back
        // to their defaults), matching the recorded safer-boundary shape.
        Some(Value::String(value)) => {
            let parsed = crate::text::parse_js_number_string(value);
            if parsed.is_nan() { None } else { Some(parsed) }
        }
        _ => None,
    }
}

/// Dispatches one parsed request against `page`.
///
/// Returns the response envelope and whether the bridge should exit afterwards (the
/// `close` command answers first, exactly like the reference).
pub async fn dispatch(page: &Arc<dyn BridgePage>, request: BridgeRequest) -> (Value, bool) {
    let BridgeRequest { id, method, params } = request;
    let result = match method.as_str() {
        "navigate" => match required_string(&params, "url", &method) {
            Ok(url) => page.navigate(url).await,
            Err(error) => Err(error),
        },
        "reload" => page.reload().await,
        "history" => match optional_string(&params, "direction").as_deref() {
            Some("back") => page.history("back".to_string()).await,
            Some("forward") => page.history("forward".to_string()).await,
            _ => Err("Invalid history direction".to_string()),
        },
        "reviewClick" => match required_string(&params, "selector", &method) {
            Ok(selector) => page.review_click(selector).await,
            Err(error) => Err(error),
        },
        "click" => match required_string(&params, "selector", &method) {
            Ok(selector) => {
                let guard = guard_param(&params);
                page.click_with_guard(selector, guard).await
            }
            Err(error) => Err(error),
        },
        "typeText" => {
            let selector = required_string(&params, "selector", &method);
            let text = required_string(&params, "text", &method);
            let guard = guard_param(&params);
            match (selector, text) {
                (Ok(selector), Ok(text)) => page.type_text_with_guard(selector, text, guard).await,
                (Err(error), _) | (_, Err(error)) => Err(error),
            }
        }
        "scroll" => {
            let x = number_param(&params, "x").unwrap_or(0.0);
            let y = number_param(&params, "y").unwrap_or(0.0);
            page.scroll(x, y).await
        }
        "select" => {
            let selector = required_string(&params, "selector", &method);
            // TS `String(params.value || "")`: nonzero numbers format as JS
            // `String(number)` and `true` as `"true"`; falsy values (0, false,
            // null, missing) collapse to "" in TS and fail inside the driver,
            // so the Rust port keeps its required-param error for them.
            let value = match params.get("value") {
                Some(Value::String(value)) => Ok(value.clone()),
                Some(Value::Number(value)) if value.as_f64().is_some_and(|n| n != 0.0) => {
                    Ok(js_number_string(value))
                }
                Some(Value::Bool(true)) => Ok("true".to_string()),
                _ => Err(format!("{method} requires params.value")),
            };
            let guard = guard_param(&params);
            match (selector, value) {
                (Ok(selector), Ok(value)) => page.select_with_guard(selector, value, guard).await,
                (Err(error), _) | (_, Err(error)) => Err(error),
            }
        }
        "waitFor" => match required_string(&params, "selector", &method) {
            Ok(selector) => {
                // TS `Number(params.timeoutMs || 10000)`: 0 (and other
                // falsy/non-numeric values) fall back to the default.
                let timeout_ms = number_param(&params, "timeoutMs")
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .map(|value| value as u64);
                page.wait_for(selector, timeout_ms.unwrap_or(DEFAULT_WAIT_FOR_TIMEOUT_MS))
                    .await
            }
            Err(error) => Err(error),
        },
        "screenshot" => {
            // TS: `params.path ? resolve(String(params.path)) : <default
            // .jait/shots path>` and `fullPage: !params.viewportOnly` —
            // both JS-truthiness tests ("" and 0 fall back to defaults).
            let path = match params.get("path") {
                Some(Value::String(value)) if !value.is_empty() => Some(value.clone()),
                Some(Value::Number(number)) if number.as_f64().is_some_and(|n| n != 0.0) => {
                    Some(js_number_string(number))
                }
                _ => None,
            };
            let full_page = !matches!(params.get("viewportOnly"), Some(value) if js_truthy(value));
            page.screenshot(path, full_page).await
        }
        "snapshot" => {
            page.snapshot_with_target(optional_string(&params, "fastTarget"))
                .await
        }
        "getMetrics" => page.metrics().await,
        "diagnose" => page.diagnose(optional_string(&params, "selector")).await,
        "evaluate" => {
            let expression = optional_string(&params, "expression").unwrap_or_default();
            if crate::text::js_trim(&expression).is_empty() {
                Err("Expression is required".to_string())
            } else {
                // TS `Math.max(1000, Math.min(300000, Number(timeoutMs ?? 30000) || 30000))`:
                // 0/non-numeric → 30000; negative values clamp to the 1000 floor.
                let timeout_ms = number_param(&params, "timeoutMs")
                    .filter(|v| v.is_finite() && *v != 0.0)
                    .map(|v| (v as i64).clamp(1_000, 300_000) as u64)
                    .unwrap_or(30_000);
                let return_by_value = params
                    .get("returnByValue")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                page.evaluate(expression, timeout_ms, return_by_value).await
            }
        }
        "networkLog" => page.network_log(params).await,
        "cdp" => {
            let cdp_method = optional_string(&params, "method")
                .map(|m| crate::text::js_trim(&m).to_string())
                .unwrap_or_default();
            if cdp_method.is_empty() {
                Err("CDP method is required".to_string())
            } else {
                let cdp_params = params
                    .get("params")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                page.cdp(cdp_method, cdp_params).await
            }
        }
        "devToolsTarget" => page.dev_tools_target().await,
        "close" => match page.close().await {
            Ok(result) => return (ok_response(id, result), true),
            Err(error) => return (error_response(id, error), true),
        },
        other => {
            return (
                // Unknown methods are echoed verbatim by the protocol.
                // Only errors from a dispatched handler are normalized.
                json!({ "id": id, "ok": false, "error": format!("Unknown method: {other}") }),
                false,
            );
        }
    };
    match result {
        Ok(result) => (ok_response(id, result), false),
        Err(error) => (error_response(id, error), false),
    }
}

/// A line written by the bridge.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeEvent {
    /// Sent once the browser is usable.
    Ready {
        /// `cdp` or `launch`.
        strategy: &'static str,
    },
    /// A runtime event from the page.
    Runtime {
        /// Event payload.
        payload: Value,
    },
    /// The underlying browser went away.
    Disconnected,
    /// Startup failed; the process should exit non-zero.
    Fatal {
        /// Error text.
        error: String,
    },
}

impl BridgeEvent {
    /// JSON representation written as one line on stdout.
    pub fn to_json(&self) -> Value {
        match self {
            BridgeEvent::Ready { strategy } => {
                json!({ "event": "ready", "strategy": strategy })
            }
            BridgeEvent::Runtime { payload } => {
                json!({ "event": "runtime", "payload": payload })
            }
            BridgeEvent::Disconnected => json!({ "event": "disconnected" }),
            BridgeEvent::Fatal { error } => {
                json!({ "event": "fatal", "error": normalize_error_message(error) })
            }
        }
    }
}

/// How [`run_bridge`] terminated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeExit {
    /// stdin closed.
    Eof,
    /// A `close` command was handled.
    Closed,
}

/// I/O or protocol failure inside [`run_bridge`].
#[derive(Debug)]
pub struct BridgeIoError {
    message: String,
}

impl BridgeIoError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// Human readable description.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for BridgeIoError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.message)
    }
}

impl std::error::Error for BridgeIoError {}

async fn write_line<W>(writer: &mut W, value: &Value) -> Result<(), BridgeIoError>
where
    W: AsyncWrite + Unpin,
{
    let mut line = serde_json::to_string(value)
        .map_err(|error| BridgeIoError::new(format!("failed to encode frame: {error}")))?;
    line.push('\n');
    writer
        .write_all(line.as_bytes())
        .await
        .map_err(|error| BridgeIoError::new(format!("failed to write frame: {error}")))?;
    writer
        .flush()
        .await
        .map_err(|error| BridgeIoError::new(format!("failed to flush frame: {error}")))
}

/// Writes a lifecycle event (used by hosts and tests).
pub async fn write_event<W>(writer: &mut W, event: &BridgeEvent) -> Result<(), BridgeIoError>
where
    W: AsyncWrite + Unpin,
{
    write_line(writer, &event.to_json()).await
}

/// Runs the bridge protocol loop.
///
/// The `ready` event is written first (the reference emits it as soon as the browser
/// is usable), then each line is dispatched until stdin ends or `close` is handled.
pub async fn run_bridge<R, W>(
    mut reader: R,
    mut writer: W,
    page: Arc<dyn BridgePage>,
    plan: &LaunchPlan,
) -> Result<BridgeExit, BridgeIoError>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    write_event(
        &mut writer,
        &BridgeEvent::Ready {
            strategy: plan.strategy(),
        },
    )
    .await?;

    const MAX_COMMAND_BYTES: usize = 1024 * 1024;
    let mut line = Vec::new();
    loop {
        line.clear();
        loop {
            let available = reader
                .fill_buf()
                .await
                .map_err(|error| BridgeIoError::new(format!("failed to read command: {error}")))?;
            if available.is_empty() {
                break;
            }
            let take = available
                .iter()
                .position(|byte| *byte == b'\n')
                .map(|index| index + 1)
                .unwrap_or(available.len());
            if line.len().saturating_add(take) > MAX_COMMAND_BYTES {
                return Err(BridgeIoError::new("command frame exceeds size limit"));
            }
            let ended = available[take - 1] == b'\n';
            line.extend_from_slice(&available[..take]);
            reader.consume(take);
            if ended {
                break;
            }
        }
        if line.is_empty() {
            return Ok(BridgeExit::Eof);
        }
        let text = std::str::from_utf8(&line)
            .map_err(|_| BridgeIoError::new("command frame is not UTF-8"))?;
        // `JSON.parse` tolerates only JSON whitespace (space/tab/CR/LF)
        // around the value; a BOM or NEL at the edges must still reject.
        let trimmed = text.trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'));
        // TS answers blank lines with the Invalid JSON envelope (readline
        // still emits them); only EOF (handled above) ends the loop.
        let request = match parse_request(trimmed) {
            Ok(request) => request,
            Err(error) => {
                write_line(&mut writer, &error_response(Value::Null, error.message())).await?;
                continue;
            }
        };
        let (response, exit) = dispatch(&page, request).await;
        write_line(&mut writer, &response).await?;
        if exit {
            return Ok(BridgeExit::Closed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MockPage {
        calls: Mutex<Vec<String>>,
    }

    impl MockPage {
        fn record(&self, call: impl Into<String>) {
            self.calls.lock().unwrap().push(call.into());
        }

        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl BridgePage for MockPage {
        fn navigate<'a>(&'a self, url: String) -> BridgeFuture<'a> {
            self.record(format!("navigate:{url}"));
            Box::pin(async move { Ok(json!({ "url": url })) })
        }
        fn reload<'a>(&'a self) -> BridgeFuture<'a> {
            self.record("reload");
            Box::pin(async { Ok(json!({ "url": "about:blank" })) })
        }
        fn click<'a>(&'a self, selector: String) -> BridgeFuture<'a> {
            self.record(format!("click:{selector}"));
            if selector == "#missing" {
                return Box::pin(async { Err("element is not visible".to_string()) });
            }
            Box::pin(async { Ok(json!({ "url": "about:blank" })) })
        }
        fn type_text<'a>(&'a self, selector: String, text: String) -> BridgeFuture<'a> {
            self.record(format!("typeText:{selector}:{text}"));
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
        fn scroll<'a>(&'a self, x: f64, y: f64) -> BridgeFuture<'a> {
            self.record(format!("scroll:{x}:{y}"));
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
        fn select<'a>(&'a self, selector: String, value: String) -> BridgeFuture<'a> {
            self.record(format!("select:{selector}:{value}"));
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
        fn wait_for<'a>(&'a self, selector: String, timeout_ms: u64) -> BridgeFuture<'a> {
            self.record(format!("waitFor:{selector}:{timeout_ms}"));
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
        fn screenshot<'a>(&'a self, path: Option<String>, full_page: bool) -> BridgeFuture<'a> {
            self.record(format!("screenshot:{path:?}:{full_page}"));
            Box::pin(async move {
                Ok(json!({ "path": path.unwrap_or_else(|| "/tmp/shot.png".to_string()) }))
            })
        }
        fn snapshot<'a>(&'a self) -> BridgeFuture<'a> {
            self.record("snapshot");
            Box::pin(async { Ok(json!({ "url": "about:blank", "title": "" })) })
        }
        fn metrics<'a>(&'a self) -> BridgeFuture<'a> {
            self.record("metrics");
            Box::pin(async { Ok(json!({ "jsHeapUsedSize": 1 })) })
        }
        fn diagnose<'a>(&'a self, selector: Option<String>) -> BridgeFuture<'a> {
            self.record(format!("diagnose:{selector:?}"));
            Box::pin(async { Ok(json!({ "hasModal": false })) })
        }
        fn dev_tools_target<'a>(&'a self) -> BridgeFuture<'a> {
            self.record("devToolsTarget");
            Box::pin(async { Ok(json!({ "targetId": "page-1" })) })
        }
        fn evaluate<'a>(
            &'a self,
            _expression: String,
            timeout_ms: u64,
            _return_by_value: bool,
        ) -> BridgeFuture<'a> {
            self.record(format!("evaluate:{timeout_ms}"));
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
        fn close<'a>(&'a self) -> BridgeFuture<'a> {
            self.record("close");
            Box::pin(async { Ok(json!({ "ok": true })) })
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    async fn run_session(lines: &str) -> (Vec<Value>, Vec<String>, BridgeExit) {
        let page = Arc::new(MockPage::default());
        let page_trait: Arc<dyn BridgePage> = page.clone();
        let mut output = Vec::new();
        let exit = run_bridge(
            std::io::Cursor::new(lines.as_bytes().to_vec()),
            &mut output,
            page_trait,
            &LaunchPlan::Cdp {
                url: "ws://127.0.0.1:9222/devtools/browser/1".to_string(),
            },
        )
        .await
        .expect("bridge session");
        let text = String::from_utf8(output).expect("utf8");
        let frames = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).expect("json line"))
            .collect();
        (frames, page.calls(), exit)
    }

    #[test]
    fn ready_event_reports_cdp_strategy_when_cdp_url_set() {
        let plan = LaunchPlan::from_env(|key| match key {
            ENV_BROWSER_CDP_URL => Some(" ws://127.0.0.1:9222/devtools/browser/abc ".to_string()),
            _ => None,
        });
        assert_eq!(plan.strategy(), STRATEGY_CDP);
        assert_eq!(
            plan,
            LaunchPlan::Cdp {
                url: "ws://127.0.0.1:9222/devtools/browser/abc".to_string()
            }
        );
        assert_eq!(
            BridgeEvent::Ready {
                strategy: plan.strategy()
            }
            .to_json(),
            json!({ "event": "ready", "strategy": "cdp" })
        );
    }

    #[test]
    fn launch_plan_reads_env_flags() {
        let plan = LaunchPlan::from_env(|key| match key {
            ENV_BROWSER_CHANNEL => Some("chrome".to_string()),
            ENV_BROWSER_FALLBACK_CHANNELS => Some(" chromium , ,msedge ".to_string()),
            ENV_BROWSER_HEADLESS => Some("false".to_string()),
            ENV_BROWSER_LAUNCH_TIMEOUT_MS => Some("12000".to_string()),
            ENV_BROWSER_IGNORE_HTTPS_ERRORS => Some("true".to_string()),
            ENV_BROWSER_COMPACT_VIEW => Some("true".to_string()),
            _ => None,
        });
        assert_eq!(plan.strategy(), STRATEGY_LAUNCH);
        assert_eq!(
            plan.channels(),
            vec![
                "chrome".to_string(),
                "chromium".to_string(),
                "msedge".to_string()
            ]
        );
        match plan {
            LaunchPlan::Launch {
                headless,
                timeout_ms,
                ignore_https_errors,
                compact_view,
                ..
            } => {
                assert!(!headless, "BROWSER_HEADLESS=false must disable headless");
                assert_eq!(timeout_ms, 12_000);
                assert!(ignore_https_errors);
                assert!(compact_view);
            }
            other => panic!("unexpected plan: {other:?}"),
        }
    }

    #[test]
    fn launch_plan_env_trim_uses_js_whitespace() {
        // TS `.trim()` strips a BOM but not NEL; Rust `str::trim` did the
        // reverse for the CDP URL, the channel, and CSV fallback entries.
        let plan = LaunchPlan::from_env(|key| match key {
            ENV_BROWSER_CDP_URL => Some("\u{feff}ws://127.0.0.1:9222/x\u{feff}".to_string()),
            _ => None,
        });
        assert_eq!(
            plan,
            LaunchPlan::Cdp {
                url: "ws://127.0.0.1:9222/x".to_string()
            }
        );
        let plan = LaunchPlan::from_env(|key| match key {
            ENV_BROWSER_CHANNEL => Some("\u{feff}chrome\u{feff}".to_string()),
            ENV_BROWSER_FALLBACK_CHANNELS => Some("\u{feff}chromium\u{feff},msedge".to_string()),
            _ => None,
        });
        assert_eq!(
            plan.channels(),
            vec![
                "chrome".to_string(),
                "chromium".to_string(),
                "msedge".to_string()
            ]
        );
        // A NEL-prefixed channel is not JS whitespace, so it stays verbatim.
        let plan = LaunchPlan::from_env(|key| match key {
            ENV_BROWSER_CHANNEL => Some("\u{85}chrome".to_string()),
            _ => None,
        });
        assert_eq!(plan.channels()[0], "\u{85}chrome");
        // A preferred channel also present in the default fallbacks is
        // attempted once, preferred first (TS dedupes identical options).
        let plan = LaunchPlan::from_env(|key| match key {
            ENV_BROWSER_CHANNEL => Some("chrome".to_string()),
            _ => None,
        });
        assert_eq!(
            plan.channels(),
            vec![
                "chrome".to_string(),
                "chromium".to_string(),
                "msedge".to_string()
            ]
        );
    }

    #[test]
    fn launch_defaults_match_reference() {
        let plan = LaunchPlan::from_env(|_| None);
        assert_eq!(plan.strategy(), STRATEGY_LAUNCH);
        assert_eq!(
            plan.channels(),
            vec![
                "chromium".to_string(),
                "chrome".to_string(),
                "msedge".to_string()
            ]
        );
        match plan {
            LaunchPlan::Launch {
                headless,
                timeout_ms,
                ..
            } => {
                assert!(headless);
                assert_eq!(timeout_ms, DEFAULT_BROWSER_LAUNCH_TIMEOUT_MS);
            }
            other => panic!("unexpected plan: {other:?}"),
        }
    }

    #[test]
    fn positive_integer_env_rejects_zero_and_garbage() {
        assert_eq!(parse_positive_integer_env(None, 7), 7);
        assert_eq!(parse_positive_integer_env(Some(""), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("0"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("-3"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("abc"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some(" 42 "), 7), 42);
        // TS uses Number.parseInt: a digit prefix wins over trailing junk.
        assert_eq!(parse_positive_integer_env(Some("45abc"), 7), 45);
        assert_eq!(parse_positive_integer_env(Some("4.9"), 7), 4);
        assert_eq!(parse_positive_integer_env(Some("  +12s"), 7), 12);
        assert_eq!(parse_positive_integer_env(Some("-3x"), 7), 7);
        assert_eq!(parse_positive_integer_env(Some("0.5"), 7), 7);
        assert_eq!(
            parse_positive_integer_env(Some("99999999999999999999999"), 7),
            u64::MAX
        );
        // JS `parseInt` skips a leading BOM but not NEL (the runtime twin in
        // `playwright_node_bridge.rs` already pins both edges).
        assert_eq!(parse_positive_integer_env(Some("\u{feff}+12s"), 7), 12);
        assert_eq!(parse_positive_integer_env(Some("\u{85}12"), 7), 7);
    }

    #[test]
    fn console_flood_guard_reads_overrides() {
        let guard = console_flood_guard_from_env(|key| match key {
            ENV_CONSOLE_FLOOD_THRESHOLD => Some("2".to_string()),
            ENV_CONSOLE_FLOOD_WINDOW_MS => Some("500".to_string()),
            _ => None,
        });
        let (window_ms, threshold, _) = guard.configuration();
        assert_eq!(window_ms, 500);
        assert_eq!(threshold, 2);
    }

    #[test]
    fn response_events_classify_by_status() {
        assert_eq!(
            RuntimeEventInput::response(200, None, None)
                .level
                .as_deref(),
            Some("info")
        );
        assert_eq!(
            RuntimeEventInput::response(404, None, None)
                .level
                .as_deref(),
            Some("warn")
        );
        assert_eq!(
            RuntimeEventInput::response(503, None, None)
                .level
                .as_deref(),
            Some("error")
        );
        assert_eq!(
            RuntimeEventInput::response(404, Some("http://x/".into()), Some("GET".into()))
                .payload(),
            json!({ "type": "response", "level": "warn", "text": "HTTP 404", "url": "http://x/", "method": "GET", "status": 404 })
        );
    }

    #[test]
    fn event_buffer_caps_and_drops_console_while_paused() {
        use std::sync::atomic::{AtomicU64, Ordering};
        let now = Arc::new(AtomicU64::new(0));
        let clock: FloodClock = {
            let now = now.clone();
            Arc::new(move || now.load(Ordering::SeqCst))
        };
        let guard = ConsoleFloodGuard::with_clock(2_000, 2, 30_000, clock);
        let mut buffer = BridgeEventBuffer::new(guard);
        buffer.push(RuntimeEventInput::console("log", "one"));
        let paused = buffer.push(RuntimeEventInput::console("log", "two"));
        assert!(
            buffer
                .push(RuntimeEventInput::console("log", "three"))
                .is_empty()
        );
        assert_eq!(paused.len(), 1, "pause notice replaces the dropped event");
        assert!(
            paused[0].payload["text"]
                .as_str()
                .unwrap()
                .contains("Console capture paused")
        );
        // Page errors bypass the console guard.
        buffer.push(RuntimeEventInput::page_error("boom"));
        assert_eq!(buffer.events().last().unwrap().payload["type"], "pageerror");
        assert!(buffer.dropped() >= 1);
        assert!(buffer.events().iter().all(|event| event.id >= 1));
        for index in 0..(MAX_BROWSER_RUNTIME_EVENTS + 5) {
            buffer.push(RuntimeEventInput::page_error(format!("err {index}")));
        }
        assert_eq!(buffer.len(), MAX_BROWSER_RUNTIME_EVENTS);
    }

    #[test]
    fn invalid_json_line_returns_null_id_error() {
        let (frames, calls, exit) = block_on(run_session("not json\n"));
        assert_eq!(exit, BridgeExit::Eof);
        assert_eq!(
            frames,
            vec![
                json!({ "event": "ready", "strategy": "cdp" }),
                json!({ "id": null, "ok": false, "error": "Invalid JSON command" }),
            ]
        );
        assert!(calls.is_empty());
    }

    #[test]
    fn blank_and_nonobject_lines_follow_ts_parse_semantics() {
        // Blank line: JSON.parse throws in TS → Invalid JSON envelope, loop continues.
        let (frames, _, _) = block_on(run_session("\n"));
        assert_eq!(
            frames[1],
            json!({ "id": null, "ok": false, "error": "Invalid JSON command" })
        );
        // Non-object payload: method coerces to "" → Unknown method:.
        let (frames, _, _) = block_on(run_session("5\n"));
        assert_eq!(
            frames[1],
            json!({ "id": null, "ok": false, "error": "Unknown method: " })
        );
        // Numeric method stringifies like JS String(method || "").
        let (frames, _, _) = block_on(run_session(r##"{"id":9,"method":123,"params":{}}"##));
        assert_eq!(
            frames[1],
            json!({ "id": 9, "ok": false, "error": "Unknown method: 123" })
        );
        // Missing method: "" → Unknown method: with echoed id.
        let (frames, _, _) = block_on(run_session(r##"{"id":3,"params":{}}"##));
        assert_eq!(
            frames[1],
            json!({ "id": 3, "ok": false, "error": "Unknown method: " })
        );
    }

    #[test]
    fn unknown_method_is_reported_with_echoed_id() {
        let (frames, _, _) = block_on(run_session(r##"{"id":7,"method":"teleport","params":{}}"##));
        assert_eq!(
            frames[1],
            json!({ "id": 7, "ok": false, "error": "Unknown method: teleport" })
        );
        let (frames, calls, _) = block_on(run_session(r#"{"id":8,"method":" multiple  spaces "}"#));
        assert_eq!(
            frames[1],
            json!({ "id": 8, "ok": false, "error": "Unknown method:  multiple  spaces " })
        );
        assert!(calls.is_empty());
    }

    #[test]
    fn command_round_trip_echoes_id_and_dispatches_params() {
        let (frames, calls, _) = block_on(run_session(concat!(
            r##"{"id":"a","method":"navigate","params":{"url":"https://example.test/"}}"##,
            "\n",
            r##"{"id":"b","method":"typeText","params":{"selector":"#q","text":"hello"}}"##,
            "\n",
            r##"{"id":"c","method":"waitFor","params":{"selector":"#q"}}"##,
            "\n",
            r##"{"id":"d","method":"scroll","params":{}}"##,
            "\n",
            r##"{"id":"e","method":"screenshot","params":{"path":null}}"##,
            "\n",
        )));
        assert_eq!(
            frames[1],
            json!({ "id": "a", "ok": true, "result": { "url": "https://example.test/" } })
        );
        assert_eq!(
            frames[2],
            json!({ "id": "b", "ok": true, "result": { "ok": true } })
        );
        assert_eq!(
            frames[3],
            json!({ "id": "c", "ok": true, "result": { "ok": true } })
        );
        assert_eq!(
            frames[4],
            json!({ "id": "d", "ok": true, "result": { "ok": true } })
        );
        assert_eq!(
            frames[5],
            json!({ "id": "e", "ok": true, "result": { "path": "/tmp/shot.png" } })
        );
        assert_eq!(
            calls,
            vec![
                "navigate:https://example.test/",
                "typeText:#q:hello",
                "waitFor:#q:10000",
                "scroll:0:0",
                "screenshot:None:true",
            ]
        );
    }

    #[test]
    fn falsy_guard_dispatches_unguarded_like_ts() {
        // TS branches on `if (guard)`: false/0/"" mean unguarded.
        let (frames, calls, _) = block_on(run_session(concat!(
            r##"{"id":"c1","method":"click","params":{"selector":"#a","guard":false}}"##,
            "\n",
            r##"{"id":"c2","method":"typeText","params":{"selector":"#b","text":"hi","guard":0}}"##,
            "\n",
            r##"{"id":"c3","method":"select","params":{"selector":"#c","value":"v","guard":""}}"##,
            "\n",
        )));
        assert!(
            frames[1]["ok"].as_bool().unwrap_or(false),
            "{:?}",
            frames[1]
        );
        assert!(
            frames[2]["ok"].as_bool().unwrap_or(false),
            "{:?}",
            frames[2]
        );
        assert!(
            frames[3]["ok"].as_bool().unwrap_or(false),
            "{:?}",
            frames[3]
        );
        assert_eq!(calls.len(), 3);
        // A truthy guard still fails closed on the default trait driver.
        let (frames, _, _) = block_on(run_session(
            r##"{"id":"c4","method":"click","params":{"selector":"#a","guard":{}}}"##,
        ));
        assert_eq!(frames[1]["ok"], json!(false));
    }

    #[test]
    fn screenshot_dispatch_mirrors_ts_path_and_viewport_truthiness() {
        // viewportOnly:true → fullPage false; empty path → absent (default).
        let (_, calls, _) = block_on(run_session(concat!(
            r##"{"id":"s1","method":"screenshot","params":{"path":"","viewportOnly":true}}"##,
            "\n",
            r##"{"id":"s2","method":"screenshot","params":{"path":"/tmp/a.png","viewportOnly":0}}"##,
            "\n",
        )));
        assert_eq!(
            calls,
            vec![
                "screenshot:None:false",
                "screenshot:Some(\"/tmp/a.png\"):true",
            ]
        );
    }

    #[test]
    fn dispatch_timeout_coercions_mirror_ts_fallbacks() {
        // waitFor: timeoutMs 0 is falsy in TS → default 10000.
        // evaluate: 0 → 30000; negative → 1000 floor; huge → 300000 cap.
        let (frames, calls, _) = block_on(run_session(concat!(
            r##"{"id":"w","method":"waitFor","params":{"selector":"#q","timeoutMs":0}}"##,
            "\n",
            r##"{"id":"e1","method":"evaluate","params":{"expression":"1","timeoutMs":0}}"##,
            "\n",
            r##"{"id":"e2","method":"evaluate","params":{"expression":"1","timeoutMs":-5}}"##,
            "\n",
            r##"{"id":"e3","method":"evaluate","params":{"expression":"1","timeoutMs":999999}}"##,
            "\n",
        )));
        assert!(frames[1]["ok"].as_bool().unwrap_or(false));
        assert_eq!(
            calls,
            vec![
                "waitFor:#q:10000",
                "evaluate:30000",
                "evaluate:1000",
                "evaluate:300000",
            ]
        );
    }

    #[test]
    fn missing_required_param_is_reported_as_method_error() {
        let (frames, calls, _) =
            block_on(run_session(r##"{"id":1,"method":"navigate","params":{}}"##));
        assert_eq!(
            frames[1],
            json!({ "id": 1, "ok": false, "error": "navigate requires params.url" })
        );
        assert!(calls.is_empty());
    }

    #[test]
    fn handler_failure_propagates_normalised_error_text() {
        let (frames, _, _) = block_on(run_session(
            r##"{"id":2,"method":"click","params":{"selector":"#missing"}}"##,
        ));
        assert_eq!(
            frames[1],
            json!({ "id": 2, "ok": false, "error": "element is not visible" })
        );
    }

    #[test]
    fn close_responds_then_ends_the_session() {
        let (frames, calls, exit) = block_on(run_session(concat!(
            r##"{"id":1,"method":"close","params":{}}"##,
            "\n",
            r##"{"id":2,"method":"reload","params":{}}"##,
            "\n",
        )));
        assert_eq!(exit, BridgeExit::Closed);
        assert_eq!(frames.len(), 2, "no frames are written after close");
        assert_eq!(
            frames[1],
            json!({ "id": 1, "ok": true, "result": { "ok": true } })
        );
        assert_eq!(calls, vec!["close"]);
    }

    #[test]
    fn bridge_events_match_reference_shapes() {
        let payload = RuntimeEventInput::console("log", "hi").payload();
        assert_eq!(
            BridgeEvent::Runtime {
                payload: payload.clone()
            }
            .to_json(),
            json!({ "event": "runtime", "payload": payload })
        );
        assert_eq!(
            BridgeEvent::Disconnected.to_json(),
            json!({ "event": "disconnected" })
        );
        assert_eq!(
            BridgeEvent::Fatal {
                error: "  boom  ".to_string()
            }
            .to_json(),
            json!({ "event": "fatal", "error": "boom" })
        );
    }

    #[test]
    fn launch_failure_message_aggregates_attempts() {
        assert_eq!(
            launch_failure_message(&[
                "chrome: missing binary".to_string(),
                "chromium: timeout".to_string(),
            ]),
            "Playwright launch failed after 2 attempt(s): chrome: missing binary | chromium: timeout"
        );
        // TS normalizeText(errorMessage(err)): collapse + trim, no fallback.
        assert_eq!(normalize_error_message("   "), "");
        assert_eq!(
            normalize_error_message("  boom\n\t happened  "),
            "boom happened"
        );
        // TS `normalizeText` collapses JS `\s` runs: BOM collapses, NEL stays.
        assert_eq!(
            normalize_error_message("\u{feff}boom\u{feff}\u{feff}happened\u{feff}"),
            "boom happened"
        );
        assert_eq!(
            normalize_error_message("boom\u{85}happened"),
            "boom\u{85}happened"
        );
    }
    #[test]
    fn oversized_command_fails_before_dispatch() {
        block_on(async {
            let page = Arc::new(MockPage::default());
            let input = vec![b'x'; 1024 * 1024 + 1];
            let mut output = Vec::new();
            let result = run_bridge(
                std::io::Cursor::new(input),
                &mut output,
                page.clone(),
                &LaunchPlan::Cdp {
                    url: "ws://localhost".into(),
                },
            )
            .await;
            assert_eq!(
                result.unwrap_err().message(),
                "command frame exceeds size limit"
            );
            assert!(page.calls().is_empty());
        });
    }

    #[test]
    fn console_flood_discards_every_event_during_pause() {
        let guard = console_flood_guard_from_env(|key| {
            if key == "BROWSER_CONSOLE_FLOOD_THRESHOLD" {
                Some("1".into())
            } else {
                None
            }
        });
        let mut buffer = BridgeEventBuffer::new(guard);
        buffer.push(RuntimeEventInput::console("log", "first"));
        buffer.push(RuntimeEventInput::console("log", "pause"));
        assert!(
            buffer
                .push(RuntimeEventInput::console("log", "dropped"))
                .is_empty()
        );
    }

    #[test]
    fn dispatch_validates_extended_bridge_operations_and_fails_closed_on_guards() {
        block_on(async {
            let page: Arc<dyn BridgePage> = Arc::new(MockPage::default());

            let bad_history =
                parse_request(r#"{"id":1,"method":"history","params":{"direction":"sideways"}}"#)
                    .unwrap();
            let (resp, exit) = dispatch(&page, bad_history).await;
            assert!(!exit);
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "Invalid history direction");

            let review =
                parse_request(r##"{"id":2,"method":"reviewClick","params":{"selector":"#go"}}"##)
                    .unwrap();
            let (resp, _) = dispatch(&page, review).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "The browser cannot verify this target.");

            let guarded_click = parse_request(
                r##"{"id":3,"method":"click","params":{"selector":"#go","guard":{"tagName":"button"}}}"##,
            )
            .unwrap();
            let (resp, _) = dispatch(&page, guarded_click).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "The browser cannot verify this target.");

            let empty_eval =
                parse_request(r#"{"id":4,"method":"evaluate","params":{"expression":"   "}}"#)
                    .unwrap();
            let (resp, _) = dispatch(&page, empty_eval).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "Expression is required");

            let empty_cdp =
                parse_request(r#"{"id":5,"method":"cdp","params":{"method":" "}}"#).unwrap();
            let (resp, _) = dispatch(&page, empty_cdp).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "CDP method is required");
        });
    }

    #[test]
    fn dispatch_trims_evaluate_and_cdp_with_js_whitespace() {
        block_on(async {
            let page: Arc<dyn BridgePage> = Arc::new(MockPage::default());

            // TS `expression.trim()` / `method.trim()` strip a BOM: a
            // BOM-only value is missing; a NEL-only value is not JS
            // whitespace and reaches the page/driver.
            let bom_eval = parse_request(
                "{\"id\":1,\"method\":\"evaluate\",\"params\":{\"expression\":\"\\ufeff\"}}",
            )
            .unwrap();
            let (resp, _) = dispatch(&page, bom_eval).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "Expression is required");

            let nel_eval = parse_request(
                "{\"id\":2,\"method\":\"evaluate\",\"params\":{\"expression\":\"\\u0085\"}}",
            )
            .unwrap();
            let (resp, _) = dispatch(&page, nel_eval).await;
            assert_eq!(resp["ok"], true);

            let bom_cdp =
                parse_request("{\"id\":3,\"method\":\"cdp\",\"params\":{\"method\":\"\\ufeff\"}}")
                    .unwrap();
            let (resp, _) = dispatch(&page, bom_cdp).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "CDP method is required");

            let nel_cdp =
                parse_request("{\"id\":4,\"method\":\"cdp\",\"params\":{\"method\":\"\\u0085\"}}")
                    .unwrap();
            let (resp, _) = dispatch(&page, nel_cdp).await;
            assert_eq!(resp["ok"], false);
            assert_eq!(resp["error"], "cdp is not supported by this browser driver");
        });
    }

    #[test]
    fn number_param_uses_js_number_semantics_for_strings() {
        // TS `Number(params.x || 0)` / `Number(params.timeoutMs || 10000)`:
        // a string param parses through JS `Number(string)` — JS-whitespace
        // padding, radix literals, and empty-is-zero all count, where the
        // previous Rust `f64` parse rejected every one of them.
        let param = |value: Value| {
            let params = serde_json::Map::from_iter([("k".to_string(), value)]);
            number_param(&params, "k")
        };
        assert_eq!(param(json!(" 12 ")), Some(12.0));
        assert_eq!(param(json!("\u{feff}12\n")), Some(12.0));
        // NEL is not JS whitespace, so the string is not numeric -> NaN -> None.
        assert_eq!(param(json!("\u{85}12")), None);
        assert_eq!(param(json!("0x10")), Some(16.0));
        assert_eq!(param(json!("")), Some(0.0));
        assert_eq!(param(json!("   ")), Some(0.0));
        assert_eq!(param(json!("12abc")), None);
        assert_eq!(param(json!("abc")), None);
        assert_eq!(param(json!(7.5)), Some(7.5));
        assert_eq!(param(Value::Null), None);
    }

    #[test]
    fn string_param_coercions_mirror_ts_string_and_falsy_collapse() {
        // TS `String(params.value || "")` / `String(params.key || "")`:
        // nonzero numbers use ECMAScript formatting (`1e+21`, not the JSON
        // lexeme `1e21`), `true` stringifies, and numeric 0 collapses like
        // "" (required-param error here; TS fails inside the driver).
        let (frames, calls, _) = block_on(run_session(concat!(
            r##"{"id":"a","method":"select","params":{"selector":"#s","value":1e21}}"##,
            "\n",
            r##"{"id":"b","method":"select","params":{"selector":"#s","value":true}}"##,
            "\n",
            r##"{"id":"c","method":"select","params":{"selector":"#s","value":0}}"##,
            "\n",
            r##"{"id":"d","method":"navigate","params":{"url":0}}"##,
            "\n",
        )));
        assert_eq!(
            frames,
            vec![
                json!({ "event": "ready", "strategy": "cdp" }),
                json!({ "id": "a", "ok": true, "result": { "ok": true } }),
                json!({ "id": "b", "ok": true, "result": { "ok": true } }),
                json!({ "id": "c", "ok": false, "error": "select requires params.value" }),
                json!({ "id": "d", "ok": false, "error": "navigate requires params.url" }),
            ]
        );
        assert_eq!(calls, vec!["select:#s:1e+21", "select:#s:true"]);
    }
}
