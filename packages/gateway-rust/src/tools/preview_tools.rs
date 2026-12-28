//! Port of `packages/gateway/src/tools/preview-tools.ts`.
//!
//! The live-preview service is a TypeScript-side capability (browser session
//! supervision, VNC/noVNC capture, log ring buffers); the native adapter has no
//! counterpart, so every tool is a thin pass-through onto `JaitPort<C>` with the
//! original argument shapes:
//!
//! | host method | arguments |
//! |-------------|-----------|
//! | `preview.service` | `[]` → truthy when the preview service exists, `null`/absent otherwise |
//! | `preview.start` | `[{ sessionId, projectRoot, target?, command?, port?, frameworkHint? }]` → `{ status, url, mode, lastError?, … }` |
//! | `preview.stop` | `[sessionId]` → `true` when a session was stopped |
//! | `preview.restart` | `[sessionId]` → session object, or `null` |
//! | `preview.refreshSessionCapture` | `[sessionId]` → session object, or `null` |
//! | `preview.logs` | `[sessionId, { sinceId }]` → `{ logs, console, errors, metrics, … }` |
//! | `preview.inspect` | `[sessionId, { screenshot }]` → `{ browserId, status, url?, browserEvents, errors?, … }` |
//!
//! `projectRoot` falls back to `context.projectRoot`; the session id comes from
//! `resolvePreviewSessionId(context)` (`context.sessionId`, then
//! `context.session.id`). Cancellation mirrors `context.signal.aborted`: the flag
//! is read from `context["aborted"]` or `context["signal"]["aborted"]`.

use super::core_io::HostError;
use super::core_jait::JaitPort;
use super::validate::{ToolInput, validate_tool_input};
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

static METADATA: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("preview-tools-metadata.json"))
        .expect("preview-tools-metadata.json")
});

pub fn metadata() -> &'static Value {
    &METADATA
}

pub fn definition(name: &str) -> &'static Value {
    METADATA
        .as_array()
        .and_then(|tools| {
            tools
                .iter()
                .find(|tool| tool["name"].as_str() == Some(name))
        })
        .unwrap_or_else(|| panic!("missing tool definition: {name}"))
}

fn success(message: impl Into<String>, data: Value) -> Value {
    json!({ "ok": true, "message": message.into(), "data": data })
}

fn success_without_data(message: impl Into<String>) -> Value {
    json!({ "ok": true, "message": message.into() })
}

fn fail(message: impl Into<String>) -> Value {
    json!({ "ok": false, "message": message.into() })
}

/// `err.message` from the TS module: the host error's message text.
fn error_text(error: &HostError) -> String {
    match error {
        HostError::Error(message) => message.clone(),
        HostError::Thrown(value) => match value {
            Value::String(text) => text.clone(),
            Value::Null => "Host error".into(),
            other => other.to_string(),
        },
    }
}

fn cancelled(context: &Value) -> bool {
    context
        .get("aborted")
        .and_then(Value::as_bool)
        .or_else(|| {
            context
                .get("signal")
                .and_then(|signal| signal.get("aborted"))
                .and_then(Value::as_bool)
        })
        .unwrap_or(false)
}

/// Copy `input[from]` to `request[to]` when present (null/absent keys are dropped).
fn forward(request: &mut Map<String, Value>, input: &Value, from: &str, to: &str) {
    if let Some(value) = input.get(from)
        && !value.is_null()
    {
        request.insert(to.to_string(), value.clone());
    }
}

/// TS `input[X]?.trim() || undefined` forwarding for the string start
/// fields: JS-trimmed, and omitted entirely when nothing but whitespace
/// was supplied (the host port re-trims, but the tool-layer request shape
/// mirrors the TS service call exactly).
fn forward_trimmed(request: &mut Map<String, Value>, input: &Value, key: &str) {
    if let Some(text) = str_field(input, key) {
        let trimmed = crate::text::js_trim(text);
        if !trimmed.is_empty() {
            request.insert(key.to_string(), json!(trimmed));
        }
    }
}

fn validation_failure(name: &str, input: &Value) -> Result<Value, Value> {
    let mut validated = ToolInput::new(input);
    let validation = validate_tool_input(&definition(name)["parameters"], &mut validated)
        .expect("static preview tool schema");
    if validation.valid {
        Ok(validated.value())
    } else {
        Err(fail(format!(
            "Input validation failed: {}",
            validation
                .errors
                .iter()
                .map(|s| String::from_utf16_lossy(&s.0))
                .collect::<Vec<_>>()
                .join("; ")
        )))
    }
}

/// `resolvePreviewSessionId(context)`: explicit session id, then nested
/// session id. TS returns the JS-trimmed id (`context.sessionId?.trim()`),
/// so padded ids resolve trimmed and BOM-only ids resolve to none.
fn resolve_session_id(context: &Value) -> Option<String> {
    let trimmed = |value: &str| {
        let value = crate::text::js_trim(value);
        if value.is_empty() {
            None
        } else {
            Some(value.to_string())
        }
    };
    context
        .get("sessionId")
        .and_then(Value::as_str)
        .and_then(trimmed)
        .or_else(|| {
            context
                .get("session")
                .and_then(|session| session.get("id"))
                .and_then(Value::as_str)
                .and_then(trimmed)
        })
}

/// `PREVIEW_MAX_ITEMS` from `list-preview.ts`. (`ellipsizeText`'s 120-char
/// default is never exercised by this module; every TS call site passes an
/// explicit width, so only the explicit-width form is ported.)
const PREVIEW_MAX_ITEMS: usize = 8;

/// `ellipsizeText(value, maxChars)`: collapse whitespace, trim, ellipsise.
/// Lengths and the slice are UTF-16 code units (TS `clean.length` /
/// `clean.slice(0, maxChars - 1)`); a straddling character is dropped whole.
fn ellipsize_text(value: &str, max_chars: usize) -> String {
    // TS collapses JS `\s` runs (BOM counts, NEL does not) then trims;
    // Rust `split_whitespace` inverts both edges.
    let mut collapsed = String::with_capacity(value.len());
    let mut in_run = false;
    for ch in value.chars() {
        if crate::text::js_whitespace(ch) {
            if !in_run {
                collapsed.push(' ');
                in_run = true;
            }
        } else {
            collapsed.push(ch);
            in_run = false;
        }
    }
    let clean = crate::text::js_trim(&collapsed).to_string();
    if max_chars == 0 {
        return String::new();
    }
    if clean.encode_utf16().count() <= max_chars {
        return clean;
    }
    let mut kept = String::new();
    let mut units = 0usize;
    for ch in clean.chars() {
        let width = ch.len_utf16();
        if units + width > max_chars - 1 {
            break;
        }
        units += width;
        kept.push(ch);
    }
    format!("{}…", kept.trim_end_matches(crate::text::js_whitespace))
}

/// `formatEllipsedList(lines, maxItems)`: join preview lines, appending an
/// `… (+N more)` marker when truncated.
fn format_ellipsed_list(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let mut parts: Vec<String> = lines.iter().take(PREVIEW_MAX_ITEMS).cloned().collect();
    let hidden = lines.len() - parts.len();
    if hidden > 0 {
        parts.push(format!("… (+{hidden} more)"));
    }
    parts.join("\n")
}

/// `shortenUrl(url)`: `pathname + search`, falling back to the host, then to an
/// ellipsised raw URL. Mirrors TS `new URL` semantics via the `url` crate:
/// a bare `http://host` yields pathname `"/"` (not the authority), a query
/// with no path yields `"/?x=1"`, and userinfo/default ports normalize away.
fn shorten_url(url: Option<&str>) -> String {
    let url = match url {
        Some(value) if !value.is_empty() => value,
        _ => return "unknown".to_string(),
    };
    match url::Url::parse(url) {
        Ok(parsed) => {
            let mut target = parsed.path().to_string();
            if let Some(query) = parsed.query() {
                target.push('?');
                target.push_str(query);
            }
            if target.is_empty() {
                return url_host(&parsed);
            }
            target
        }
        Err(_) => ellipsize_text(url, 60),
    }
}

/// TS `parsed.host`: hostname (bracketed IPv6) plus a non-default port,
/// without userinfo.
fn url_host(parsed: &url::Url) -> String {
    let host = parsed.host_str().unwrap_or_default();
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    match parsed.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    }
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// TS template interpolation `${obj.key}`: strings as-is, numbers/booleans
/// stringified, missing/null/undefined rendered literally as `undefined`.
fn interpolate_field(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => "undefined".to_string(),
    }
}

/// TS `${obj.key ?? "unknown"}`: missing/null falls back, other scalars
/// stringify.
fn interpolate_or_unknown(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => "unknown".to_string(),
    }
}

fn array_len(value: &Value, key: &str) -> usize {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0)
}

pub struct PreviewTools<C> {
    pub host: JaitPort<C>,
}

impl<C: Send + Sync> PreviewTools<C> {
    async fn service_available(&self, host: &C) -> Result<bool, Value> {
        match (self.host)("preview.service", vec![], host).await {
            Ok(value) => Ok(match value {
                Some(value) => !value.is_null() && value != Value::Bool(false),
                None => false,
            }),
            Err(error) => Err(fail(error_text(&error))),
        }
    }

    /// Shared body of `preview.start` and its `preview.open` alias.
    async fn start_with(&self, name: &str, input: &Value, context: &Value, host: &C) -> Value {
        let input = match validation_failure(name, input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if cancelled(context) {
            return fail("Cancelled");
        }
        let project_root = str_field(&input, "projectRoot")
            .map(crate::text::js_trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                str_field(context, "projectRoot")
                    .map(str::to_string)
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or_default();

        match self.service_available(host).await {
            Ok(true) => {}
            Ok(false) => return fail("Preview service is not available"),
            Err(error) => return error,
        }

        let session_id = match resolve_session_id(context) {
            Some(session_id) => session_id,
            None => return fail("A valid session is required to start a preview"),
        };

        let mut request = Map::new();
        request.insert("sessionId".to_string(), json!(session_id));
        // TS passes `projectRoot || undefined`: an empty resolved root is
        // omitted from the service call rather than sent as "".
        if !project_root.is_empty() {
            request.insert("projectRoot".to_string(), json!(project_root));
        }
        forward_trimmed(&mut request, &input, "target");
        forward_trimmed(&mut request, &input, "command");
        // TS forwards port only when it is a number (`typeof === "number"`),
        // fractional values included; anything else is omitted.
        if matches!(input.get("port"), Some(Value::Number(_))) {
            forward(&mut request, &input, "port", "port");
        }
        forward_trimmed(&mut request, &input, "frameworkHint");

        match (self.host)("preview.start", vec![Value::Object(request)], host).await {
            Ok(Some(preview)) => {
                let ready = str_field(&preview, "status") == Some("ready");
                let message = if ready {
                    format!(
                        "Preview started at {} ({} mode)",
                        interpolate_field(&preview, "url"),
                        interpolate_field(&preview, "mode")
                    )
                } else {
                    format!(
                        "Preview failed: {}",
                        str_field(&preview, "lastError").unwrap_or("unknown error")
                    )
                };
                json!({ "ok": ready, "message": message, "data": preview })
            }
            Ok(None) => fail("Preview service is not available"),
            Err(error) => fail(error_text(&error)),
        }
    }

    pub async fn start(&self, input: &Value, context: &Value, host: &C) -> Value {
        self.start_with("preview.start", input, context, host).await
    }

    pub async fn open(&self, input: &Value, context: &Value, host: &C) -> Value {
        self.start_with("preview.open", input, context, host).await
    }

    pub async fn stop(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match validation_failure("preview.stop", input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if cancelled(context) {
            return fail("Cancelled");
        }
        match self.service_available(host).await {
            Ok(true) => {}
            Ok(false) => return fail("Preview service is not available"),
            Err(error) => return error,
        }
        let session_id = match resolve_session_id(context) {
            Some(session_id) => session_id,
            None => return fail("No active session"),
        };
        let _ = input;
        match (self.host)("preview.stop", vec![json!(session_id)], host).await {
            Ok(Some(stopped)) if stopped.as_bool() == Some(true) => {
                success_without_data("Preview session stopped")
            }
            Ok(Some(_)) | Ok(None) => fail("No active preview session found"),
            Err(error) => fail(error_text(&error)),
        }
    }

    pub async fn restart(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match validation_failure("preview.restart", input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if cancelled(context) {
            return fail("Cancelled");
        }
        match self.service_available(host).await {
            Ok(true) => {}
            Ok(false) => return fail("Preview service is not available"),
            Err(error) => return error,
        }
        let session_id = match resolve_session_id(context) {
            Some(session_id) => session_id,
            None => return fail("No active session"),
        };
        let _ = input;
        match (self.host)("preview.restart", vec![json!(session_id)], host).await {
            Ok(Some(session)) if !session.is_null() => {
                let ready = str_field(&session, "status") == Some("ready");
                let message = if ready {
                    format!(
                        "Preview restarted at {}",
                        interpolate_field(&session, "url")
                    )
                } else {
                    format!(
                        "Preview restart failed: {}",
                        interpolate_or_unknown(&session, "lastError")
                    )
                };
                json!({ "ok": ready, "message": message, "data": session })
            }
            Ok(Some(_)) | Ok(None) => fail("No active preview session to restart"),
            Err(error) => fail(error_text(&error)),
        }
    }

    pub async fn status(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match validation_failure("preview.status", input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if cancelled(context) {
            return fail("Cancelled");
        }
        match self.service_available(host).await {
            Ok(true) => {}
            Ok(false) => return fail("Preview service is not available"),
            Err(error) => return error,
        }
        let session_id = match resolve_session_id(context) {
            Some(session_id) => session_id,
            None => return fail("No active session"),
        };
        let _ = input;
        match (self.host)(
            "preview.refreshSessionCapture",
            vec![json!(session_id)],
            host,
        )
        .await
        {
            Ok(Some(session)) if !session.is_null() => {
                // TS: status/mode interpolate raw (missing → "undefined"),
                // only url has the `?? "unknown"` fallback.
                let url = interpolate_or_unknown(&session, "url");
                let mode = interpolate_field(&session, "mode");
                let status = interpolate_field(&session, "status");
                let shared = session
                    .get("sharedWithAgent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let event_count = if shared {
                    array_len(&session, "browserEvents")
                } else {
                    0
                };
                let log_count = array_len(&session, "logs");
                let metrics = if shared {
                    session.get("metrics").cloned().unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                success(
                    format!("Preview {status} at {url} ({mode} mode)"),
                    json!({
                        "active": true,
                        "browserId": session.get("browserId").cloned().unwrap_or(Value::Null),
                        "status": session.get("status").cloned().unwrap_or(Value::Null),
                        "mode": session.get("mode").cloned().unwrap_or(Value::Null),
                        "url": session.get("url").cloned().unwrap_or(Value::Null),
                        "port": session.get("port").cloned().unwrap_or(Value::Null),
                        "command": session.get("command").cloned().unwrap_or(Value::Null),
                        "processId": session.get("processId").cloned().unwrap_or(Value::Null),
                        "containerId": session.get("containerId").cloned().unwrap_or(Value::Null),
                        "lastError": session.get("lastError").cloned().unwrap_or(Value::Null),
                        "sharedWithAgent": session
                            .get("sharedWithAgent")
                            .cloned()
                            .unwrap_or(Value::Null),
                        "eventCount": event_count,
                        "logCount": log_count,
                        "metrics": metrics,
                    }),
                )
            }
            Ok(Some(_)) | Ok(None) => {
                success("No active preview session", json!({ "active": false }))
            }
            Err(error) => fail(error_text(&error)),
        }
    }

    pub async fn logs(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match validation_failure("preview.logs", input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if cancelled(context) {
            return fail("Cancelled");
        }
        match self.service_available(host).await {
            Ok(true) => {}
            Ok(false) => return fail("Preview service is not available"),
            Err(error) => return error,
        }
        let session_id = match resolve_session_id(context) {
            Some(session_id) => session_id,
            None => return fail("No active session"),
        };
        // TS passes sinceId through as a number (fractional values filter
        // by `id > sinceId`); as_i64 would drop fractions entirely to 0.
        let since_id = input.get("sinceId").and_then(Value::as_f64).unwrap_or(0.0);
        let stream = str_field(&input, "stream").unwrap_or("all").to_string();
        match (self.host)(
            "preview.logs",
            vec![json!(session_id), json!({ "sinceId": since_id })],
            host,
        )
        .await
        {
            Ok(Some(payload)) if !payload.is_null() => {
                let logs = payload
                    .get("logs")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                // `previewService.getLogs` filtering is client-side in the TS module,
                // so the port keeps the original two-argument call shape.
                // TS `input.stream && input.stream !== "all"`: an empty
                // stream name is falsy and leaves the logs unfiltered.
                let logs: Vec<Value> = if !stream.is_empty() && stream != "all" {
                    logs.into_iter()
                        .filter(|entry| str_field(entry, "stream") == Some(stream.as_str()))
                        .collect()
                } else {
                    logs
                };
                let console = array_len(&payload, "console");
                let errors = array_len(&payload, "errors");
                let log_lines: Vec<String> = logs
                    .iter()
                    .rev()
                    .take(6)
                    .rev()
                    .map(|entry| {
                        format!(
                            "[{}] {}",
                            interpolate_field(entry, "stream"),
                            interpolate_field(entry, "text")
                        )
                    })
                    .collect();
                let last_log_id = logs
                    .last()
                    .and_then(|entry| entry.get("id"))
                    .cloned()
                    .unwrap_or_else(|| json!(0));
                let mut message = format!(
                    "{} log entries, {console} console messages, {errors} browser errors",
                    logs.len()
                );
                if !log_lines.is_empty() {
                    message.push_str(&format!(
                        "\nRecent logs:\n{}",
                        format_ellipsed_list(&log_lines)
                    ));
                }
                success(
                    message,
                    json!({
                        "logs": logs.iter().rev().take(100).rev().collect::<Vec<_>>(),
                        "console": payload
                            .get("console")
                            .and_then(Value::as_array)
                            .map(|entries| entries.iter().rev().take(50).rev().cloned().collect::<Vec<_>>())
                            .unwrap_or_default(),
                        "errors": payload
                            .get("errors")
                            .and_then(Value::as_array)
                            .map(|entries| entries.iter().rev().take(30).rev().cloned().collect::<Vec<_>>())
                            .unwrap_or_default(),
                        "lastLogId": last_log_id,
                        "metrics": payload.get("metrics").cloned().unwrap_or(Value::Null),
                    }),
                )
            }
            Ok(Some(_)) | Ok(None) => fail("No active preview session"),
            Err(error) => fail(error_text(&error)),
        }
    }

    pub async fn inspect(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = match validation_failure("preview.inspect", input) {
            Ok(input) => input,
            Err(error) => return error,
        };
        if cancelled(context) {
            return fail("Cancelled");
        }
        match self.service_available(host).await {
            Ok(true) => {}
            Ok(false) => return fail("Preview service is not available"),
            Err(error) => return error,
        }
        let session_id = match resolve_session_id(context) {
            Some(session_id) => session_id,
            None => return fail("No active session"),
        };
        let screenshot = input
            .get("screenshot")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        match (self.host)("preview.inspect", vec![json!(session_id)], host).await {
            Ok(Some(result)) if !result.is_null() => {
                let events = result
                    .get("browserEvents")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                // Mirrors the TS `errorCount` predicate.
                let error_count = events
                    .iter()
                    .filter(|event| match str_field(event, "type") {
                        Some("pageerror") | Some("requestfailed") => true,
                        Some("response") => {
                            event.get("status").and_then(Value::as_f64).unwrap_or(0.0) >= 400.0
                        }
                        _ => false,
                    })
                    .count();
                // Newest first (`slice(-6).reverse()`).
                let event_lines: Vec<String> = events
                    .iter()
                    .rev()
                    .take(6)
                    .map(|event| {
                        // TS: `${event.type}` raw (missing → "undefined"),
                        // `${event.method ?? "GET"}` for the method.
                        let event_type = str_field(event, "type");
                        let event_type_display = interpolate_field(event, "type");
                        let method = interpolate_or_unknown(event, "method");
                        let status_text = event
                            .get("status")
                            .and_then(Value::as_f64)
                            .map(|status| {
                                if status.fract() == 0.0 && status.abs() < 9.3e18 {
                                    (status as i64).to_string()
                                } else {
                                    status.to_string()
                                }
                            })
                            .unwrap_or_else(|| "0".to_string());
                        let detail = match event_type {
                            Some("response") => format!(
                                "{method} {status_text} {}",
                                shorten_url(str_field(event, "url"))
                            ),
                            Some("requestfailed") => {
                                format!("{method} {}", shorten_url(str_field(event, "url")))
                            }
                            _ => ellipsize_text(str_field(event, "text").unwrap_or(""), 80),
                        };
                        // TS `${event.level ? `/${event.level}` : ""}` — JS truthiness.
                        let level = match event.get("level") {
                            Some(Value::String(text)) if !text.is_empty() => format!("/{text}"),
                            Some(Value::Number(number))
                                if number.as_f64().is_some_and(|n| n != 0.0) =>
                            {
                                format!("/{}", number)
                            }
                            Some(Value::Bool(true)) => "/true".to_string(),
                            _ => String::new(),
                        };
                        format!("• [{event_type_display}{level}] {detail}")
                    })
                    .collect();
                // `data: { browserId, ...result }` — the spread wins on conflicts.
                let mut data = match result.clone() {
                    Value::Object(map) => map,
                    _ => Map::new(),
                };
                if !data.contains_key("browserId") {
                    data.insert("browserId".to_string(), Value::Null);
                }
                if !screenshot {
                    data.insert("screenshot".to_string(), Value::Null);
                }
                // TS `result.metrics ? …` / `result.screenshot ? …` are JS
                // truthiness tests, not just non-null.
                let js_present = |key: &str| {
                    data.get(key).is_some_and(|value| match value {
                        Value::Null | Value::Bool(false) => false,
                        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
                        Value::String(text) => !text.is_empty(),
                        _ => true,
                    })
                };
                let metrics_included = js_present("metrics");
                let screenshot_included = js_present("screenshot");
                let mut message = format!(
                    "Preview {} at {} — {} events, {error_count} errors{}{}",
                    interpolate_field(&result, "status"),
                    interpolate_or_unknown(&result, "url"),
                    events.len(),
                    if metrics_included {
                        ", metrics included"
                    } else {
                        ""
                    },
                    if screenshot_included {
                        ", screenshot included"
                    } else {
                        ""
                    },
                );
                if !event_lines.is_empty() {
                    message.push_str(&format!(
                        "\nRecent events:\n{}",
                        format_ellipsed_list(&event_lines)
                    ));
                }
                success(message, Value::Object(data))
            }
            Ok(Some(_)) | Ok(None) => fail("No active preview session"),
            Err(error) => fail(error_text(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn ellipsize_text_collapses_js_whitespace_like_ts() {
        // JS `\s` collapse: BOM runs become one space; NEL is not
        // whitespace and survives (Rust split_whitespace inverted both).
        assert_eq!(ellipsize_text("a\u{feff}\u{feff}b", 80), "a b");
        assert_eq!(ellipsize_text("a\u{85}\u{85}b", 80), "a\u{85}\u{85}b");
        assert_eq!(ellipsize_text("  a \t\n b  ", 80), "a b");
        assert_eq!(ellipsize_text("\u{feff}lead", 80), "lead");
        // Truncation trimEnd is JS too: a trailing NEL at the slice edge stays.
        let bounded = ellipsize_text(&format!("{}\u{85}xy", "a".repeat(78)), 80);
        assert_eq!(bounded, format!("{}\u{85}…", "a".repeat(78)));
    }

    #[test]
    fn resolve_session_id_uses_js_trim_like_ts() {
        // TS `context.sessionId?.trim() || ""`: BOM-only ids resolve to
        // none (Rust trim kept the BOM), padded ids resolve trimmed, and
        // NEL-only ids stay (NEL is not JS whitespace).
        assert_eq!(resolve_session_id(&json!({"sessionId": "\u{feff}"})), None);
        assert_eq!(
            resolve_session_id(&json!({"sessionId": "  s1  "})).as_deref(),
            Some("s1")
        );
        assert_eq!(
            resolve_session_id(&json!({"sessionId": "\u{85}"})).as_deref(),
            Some("\u{85}")
        );
        assert_eq!(
            resolve_session_id(&json!({"session": {"id": " nested "}})).as_deref(),
            Some("nested")
        );
    }

    #[test]
    fn ellipsize_text_counts_utf16_units_like_ts() {
        // 100 emoji = 200 units; max 120 keeps 119 units = 59 whole emoji
        // plus the ellipsis (the straddling 60th emoji would reach 120).
        let ellipsed = ellipsize_text(&"\u{1F600}".repeat(100), 120);
        assert!(ellipsed.ends_with('…'));
        assert_eq!(ellipsed.chars().filter(|c| *c == '\u{1F600}').count(), 59);
        assert_eq!(ellipsize_text("  hello\n  world  ", 120), "hello world");
        assert_eq!(ellipsize_text("anything", 0), "");
    }

    #[tokio::test]
    async fn logs_stream_filter_matches_ts() {
        // TS `input.stream && input.stream !== "all"`: absent/"all" does
        // not filter; a named stream filters by exact stream equality.
        // (The schema enum rejects "" before the handler in both ports; the
        // empty check in the filter is defense for direct in-process calls.)
        let tools = PreviewTools::<()> {
            host: Arc::new(|method, _, _| {
                Box::pin(async move {
                    Ok(Some(match method {
                        "preview.service" => json!(true),
                        "preview.logs" => json!({
                            "logs": [
                                {"id": 1, "stream": "stdout", "text": "a"},
                                {"id": 2, "stream": "stderr", "text": "b"},
                            ],
                            "console": [],
                            "errors": [],
                            "metrics": Value::Null,
                        }),
                        _ => Value::Null,
                    }))
                })
            }),
        };
        let context = json!({"sessionId": "s1"});
        let all = tools.logs(&json!({}), &context, &()).await;
        assert_eq!(all["ok"], true, "{all}");
        assert!(
            all["message"]
                .as_str()
                .unwrap()
                .starts_with("2 log entries"),
            "{all}"
        );
        assert_eq!(all["data"]["lastLogId"], 2);
        let filtered = tools
            .logs(&json!({"stream": "stdout"}), &context, &())
            .await;
        assert!(
            filtered["message"]
                .as_str()
                .unwrap()
                .starts_with("1 log entries"),
            "{filtered}"
        );
        assert_eq!(filtered["data"]["logs"][0]["text"], "a");
        assert_eq!(filtered["data"]["lastLogId"], 1);
    }

    #[tokio::test]
    async fn inspect_message_uses_js_truthiness_for_included_fragments() {
        let tools = PreviewTools::<()> {
            host: Arc::new(|method, _, _| {
                Box::pin(async move {
                    Ok(Some(match method {
                        "preview.service" => json!(true),
                        "preview.inspect" => json!({
                            "status": "running",
                            "url": "http://127.0.0.1:5173/",
                            "browserEvents": [],
                            "metrics": false,
                            "screenshot": "",
                        }),
                        _ => Value::Null,
                    }))
                })
            }),
        };
        let result = tools
            .inspect(
                &json!({"screenshot": true}),
                &json!({"sessionId": "s1"}),
                &(),
            )
            .await;
        assert_eq!(result["ok"], true, "{result}");
        let message = result["message"].as_str().unwrap();
        assert!(!message.contains("metrics included"), "{message}");
        assert!(!message.contains("screenshot included"), "{message}");

        // Missing status interpolates as "undefined"; missing url falls
        // back to "unknown" (TS `${result.status}` / `${result.url ?? "unknown"}`).
        let tools = PreviewTools::<()> {
            host: Arc::new(|method, _, _| {
                Box::pin(async move {
                    Ok(Some(match method {
                        "preview.service" => json!(true),
                        "preview.inspect" => json!({"browserEvents": []}),
                        _ => Value::Null,
                    }))
                })
            }),
        };
        let result = tools
            .inspect(&json!({}), &json!({"sessionId": "s1"}), &())
            .await;
        let message = result["message"].as_str().unwrap();
        assert!(
            message.starts_with("Preview undefined at unknown"),
            "{message}"
        );

        // Typeless event lines interpolate type as "undefined" like TS.
        let tools = PreviewTools::<()> {
            host: Arc::new(|method, _, _| {
                Box::pin(async move {
                    Ok(Some(match method {
                        "preview.service" => json!(true),
                        "preview.inspect" => json!({
                            "status": "running",
                            "url": "http://127.0.0.1:5173/",
                            "browserEvents": [{"text": "hello"}],
                        }),
                        _ => Value::Null,
                    }))
                })
            }),
        };
        let result = tools
            .inspect(&json!({}), &json!({"sessionId": "s1"}), &())
            .await;
        let message = result["message"].as_str().unwrap();
        assert!(message.contains("[undefined] hello"), "{message}");
    }

    #[tokio::test]
    async fn start_message_interpolates_missing_fields_like_ts() {
        let tools = PreviewTools::<()> {
            host: Arc::new(|method, _, _| {
                Box::pin(async move {
                    Ok(Some(match method {
                        "preview.service" => json!(true),
                        "preview.start" => json!({"status": "ready"}),
                        _ => Value::Null,
                    }))
                })
            }),
        };
        let result = tools
            .start(&json!({}), &json!({"sessionId": "s1"}), &())
            .await;
        assert_eq!(
            result["message"],
            "Preview started at undefined (undefined mode)"
        );
    }

    #[tokio::test]
    async fn start_forwards_trimmed_fields_and_omits_empty_root_like_ts() {
        use std::sync::Mutex as StdMutex;
        let captured = Arc::new(StdMutex::new(Value::Null));
        let capture = captured.clone();
        let tools = PreviewTools::<()> {
            host: Arc::new(move |method, args, _| {
                let capture = capture.clone();
                Box::pin(async move {
                    if method == "preview.start" {
                        *capture.lock().unwrap() = args[0].clone();
                    }
                    Ok(Some(match method {
                        "preview.service" => json!(true),
                        "preview.start" => {
                            json!({"status": "ready", "url": "http://x.test/", "mode": "live"})
                        }
                        _ => Value::Null,
                    }))
                })
            }),
        };
        let result = tools
            .start(
                &json!({"target": "  http://x.test/  ", "command": "  npm run dev ", "port": 3000.5, "frameworkHint": " vite ", "projectRoot": "  /root  "}),
                &json!({"sessionId": "s1", "projectRoot": "/ctx"}),
                &(),
            )
            .await;
        assert_eq!(result["ok"], true);
        let sent = captured.lock().unwrap().clone();
        assert_eq!(sent["target"], "http://x.test/");
        assert_eq!(sent["command"], "npm run dev");
        assert_eq!(sent["frameworkHint"], "vite");
        assert_eq!(sent["projectRoot"], "/root");
        assert_eq!(sent["port"], 3000.5);

        // Whitespace-only fields and an empty root are omitted, as TS
        // `?.trim() || undefined` / `projectRoot || undefined` do.
        let result = tools
            .start(
                &json!({"target": "   ", "command": "\u{feff}\u{feff}"}),
                &json!({"sessionId": "s1"}),
                &(),
            )
            .await;
        assert_eq!(result["ok"], true);
        let sent = captured.lock().unwrap().clone();
        assert!(sent.get("target").is_none(), "{sent}");
        assert!(sent.get("command").is_none(), "{sent}");
        assert!(sent.get("projectRoot").is_none(), "{sent}");
        assert!(sent.get("port").is_none(), "{sent}");
    }

    #[test]
    fn shorten_url_mirrors_ts_url_semantics() {
        assert_eq!(shorten_url(None), "unknown");
        assert_eq!(shorten_url(Some("")), "unknown");
        // Bare special-scheme host: pathname is "/", not the authority.
        assert_eq!(shorten_url(Some("http://example.test")), "/");
        assert_eq!(shorten_url(Some("http://example.test?x=1")), "/?x=1");
        assert_eq!(shorten_url(Some("http://example.test#frag")), "/");
        assert_eq!(
            shorten_url(Some("http://user:pass@example.test/a?b=1#c")),
            "/a?b=1"
        );
        assert_eq!(shorten_url(Some("http://example.test:8080/a")), "/a");
        // Opaque-path scheme with empty pathname falls back to host.
        assert_eq!(shorten_url(Some("foo://example.test")), "example.test");
        assert_eq!(
            shorten_url(Some("foo://example.test:99")),
            "example.test:99"
        );
        // Unparseable input ellipsises the raw string.
        assert_eq!(shorten_url(Some("not a url")), "not a url");
    }
}
