//! Shared small utilities mirrored from `packages/gateway/src/lib/small-utils.ts`:
//! record guards, error-to-string extraction, regex escaping, positive-integer
//! parsing, and abort-aware sleeps.

use serde_json::{Map, Value};
use std::time::Duration;

/// Resolve after `ms` milliseconds.
pub async fn sleep(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}

/// Resolve after `ms` milliseconds, or immediately when `signal` is aborted.
/// Matches the TS helper: it resolves early and never rejects.
pub async fn sleep_until_aborted(
    ms: u64,
    signal: Option<&crate::execution::process_runner::ProcessCancellation>,
) {
    let Some(signal) = signal else {
        sleep(ms).await;
        return;
    };
    if signal.is_cancelled() {
        return;
    }
    tokio::select! {
        () = sleep(ms) => {}
        () = signal.wait_cancelled() => {}
    }
}

/// True when `value` is a non-null, non-array JSON object.
pub fn is_record(value: &Value) -> bool {
    matches!(value, Value::Object(_))
}

/// Narrow `value` to an object, or `None` when it is not one.
pub fn as_record(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object()
}

/// Narrow `value` to an object, or a null JSON value when it is not one.
pub fn as_record_or_null(value: &Value) -> Value {
    if is_record(value) {
        value.clone()
    } else {
        Value::Null
    }
}

/// Narrow `value` to an object, or an empty object when it is not one.
pub fn as_record_or_empty(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

/// Best-effort message for an error-like JSON value, matching TS
/// `errorMessage`: use the caller-supplied `fallback` when present, otherwise
/// JS `String(value)` semantics for the JSON value.
pub fn error_message(error: &Value, fallback: Option<&str>) -> String {
    // TS `errorMessage` checks `error instanceof Error`; a JSON value can never
    // carry the JS Error prototype, so every value takes the non-Error branch.
    // Callers holding a real Rust error should pass `error.to_string()`.
    match fallback {
        Some(fallback) => fallback.to_owned(),
        None => js_value_to_string(error),
    }
}

/// JS `String(value)` for JSON-compatible values.
fn js_value_to_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number
            .as_i64()
            .map(|value| value.to_string())
            .or_else(|| number.as_u64().map(|value| value.to_string()))
            .or_else(|| {
                number.as_f64().map(|value| {
                    if value == 0.0 {
                        "0".to_owned()
                    } else {
                        value.to_string()
                    }
                })
            })
            .unwrap_or_else(|| number.to_string()),
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                other => js_value_to_string(other),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_owned(),
    }
}

/// Escape a literal string for safe embedding in a regex pattern.
pub fn escape_regex(value: &str) -> String {
    const SPECIAL: &str = r".[]()*+?{}^$|\";
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if SPECIAL.contains(ch) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// Parse a positive integer from a raw string (typically an env var value),
/// falling back when missing, unparseable, non-finite, or <= 0. Preserves JS
/// `Number.parseInt(value ?? "", 10)` prefix and IEEE-754 rounding semantics,
/// e.g. `"12abc" -> 12`, while a value that overflows to Infinity falls back.
pub fn parse_positive_integer(value: Option<&str>, fallback: f64) -> f64 {
    let raw = value.unwrap_or("");
    // JS `parseInt` trims ECMAScript whitespace, which includes a BOM.
    let trimmed = raw.trim_start_matches(|ch: char| ch.is_whitespace() || ch == '\u{feff}');
    let mut chars = trimmed.chars().peekable();
    let negative = match chars.peek() {
        Some('-') => {
            chars.next();
            true
        }
        Some('+') => {
            chars.next();
            false
        }
        _ => false,
    };
    let mut digits = String::new();
    while let Some(ch) = chars.peek() {
        if ch.is_ascii_digit() {
            digits.push(*ch);
            chars.next();
        } else {
            break;
        }
    }
    if digits.is_empty() || negative {
        // Negative values parse successfully but are never > 0.
        return fallback;
    }
    match digits.parse::<f64>() {
        Ok(parsed) if parsed.is_finite() && parsed > 0.0 => parsed,
        _ => fallback,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn record_guards_match_ts_semantics() {
        assert!(is_record(&json!({})));
        assert!(!is_record(&json!([])));
        assert!(!is_record(&json!(null)));
        assert!(!is_record(&json!("x")));
        let record = json!({"a": 1});
        assert_eq!(as_record_or_null(&record), record);
        assert_eq!(Value::Object(as_record_or_empty(&record)), record);
        assert_eq!(as_record(&json!([1])), None);
        assert_eq!(as_record_or_null(&json!({"a": 1})), json!({"a": 1}));
        assert_eq!(as_record_or_null(&json!([1])), Value::Null);
        assert_eq!(Value::Object(as_record_or_empty(&json!([]))), json!({}));
    }

    #[test]
    fn error_message_matches_js_fallback_and_string_semantics() {
        // A plain object is not an Error instance in TS.
        assert_eq!(error_message(&json!({"message": "boom"}), Some("x")), "x");
        assert_eq!(
            error_message(&json!({"message": "boom"}), None),
            "[object Object]"
        );
        assert_eq!(error_message(&json!("bad"), Some("x")), "x");
        assert_eq!(error_message(&json!("bad"), None), "bad");
        assert_eq!(error_message(&json!(42), None), "42");
        assert_eq!(error_message(&json!(true), None), "true");
        assert_eq!(error_message(&json!(null), None), "null");
        assert_eq!(
            error_message(&json!(["a", null, {"x": 1}, 2]), None),
            "a,,[object Object],2"
        );
    }

    #[test]
    fn escape_regex_escapes_js_special_characters() {
        assert_eq!(
            escape_regex("a.b*c+d?e^f$g{h}i(j)k|l[m]n\\o"),
            r"a\.b\*c\+d\?e\^f\$g\{h\}i\(j\)k\|l\[m\]n\\o"
        );
        assert_eq!(escape_regex("/api/items"), "/api/items");
    }

    #[test]
    fn parse_positive_integer_matches_js_prefix_parsing() {
        assert_eq!(parse_positive_integer(Some("12"), 5.0), 12.0);
        assert_eq!(parse_positive_integer(Some(" 12abc"), 5.0), 12.0);
        assert_eq!(parse_positive_integer(Some("\u{feff}+7"), 5.0), 7.0);
        assert_eq!(parse_positive_integer(Some("0"), 7.0), 7.0);
        assert_eq!(parse_positive_integer(Some("-3"), 7.0), 7.0);
        assert_eq!(parse_positive_integer(Some(""), 7.0), 7.0);
        assert_eq!(parse_positive_integer(Some("abc"), 7.0), 7.0);
        assert_eq!(parse_positive_integer(None, 7.0), 7.0);
        // JS Number.parseInt returns finite 1e25 here; IEEE-754 rounding applies.
        assert_eq!(
            parse_positive_integer(Some("9999999999999999999999999"), 7.0),
            1e25
        );
        assert_eq!(
            parse_positive_integer(Some("9007199254740993"), 7.0),
            9_007_199_254_740_992.0
        );
        // Enough digits to overflow JS Number to Infinity falls back.
        let overflow = "9".repeat(400);
        assert_eq!(parse_positive_integer(Some(&overflow), 7.0), 7.0);
    }

    #[tokio::test]
    async fn sleep_until_aborted_resolves_early_when_cancelled() {
        let cancellation = crate::execution::process_runner::ProcessCancellation::default();
        let child = cancellation.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(10)).await;
            child.cancel();
        });
        let started = std::time::Instant::now();
        sleep_until_aborted(5_000, Some(&cancellation)).await;
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
