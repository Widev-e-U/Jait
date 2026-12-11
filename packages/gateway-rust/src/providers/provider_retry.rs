//! Shared provider-retry policy: which provider failures are worth waiting
//! out, how long to wait, and how to describe the wait to the user.
//!
//! Rust port of `packages/gateway/src/providers/provider-retry.ts`. Used by the
//! native agent loop (HTTP responses and streamed errors) and by ACP providers
//! (`session/prompt` failures), so a rate limit behaves the same whichever
//! backend served the turn.
//!
//! Retryable means "come back shortly": a plain rate limit, a model at
//! capacity, an overloaded or gateway-blipped upstream. Exhausted quota,
//! billing blocks and auth failures are deliberately excluded — waiting a few
//! seconds changes nothing, and stalling behind five backoffs before showing
//! the same error is strictly worse than showing it now.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Retries per failed round/prompt before the turn surfaces the error.
pub const MAX_PROVIDER_RETRY_ATTEMPTS: u32 = 5;
/// First backoff; doubles per attempt (2s, 4s, 8s, 16s, 30s).
pub const PROVIDER_RETRY_BASE_DELAY_MS: u64 = 2_000;
/// Ceiling for a single backoff, including a provider-stated wait.
pub const PROVIDER_RETRY_MAX_DELAY_MS: u64 = 30_000;
/// A stated wait longer than this is a quota window, not a blip — retrying at
/// the 30s cap would just burn attempts against a wall that resets in hours.
pub const MAX_RETRYABLE_STATED_WAIT_MS: u64 = 90_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderRetryReason {
    RateLimit,
    Overloaded,
    ServerError,
    Transport,
}

impl ProviderRetryReason {
    /// The stable wire value used in `provider.retry` events.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RateLimit => "rate_limit",
            Self::Overloaded => "overloaded",
            Self::ServerError => "server_error",
            Self::Transport => "transport",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::RateLimit => "Rate limited by the provider",
            Self::Overloaded => "The provider is overloaded",
            Self::ServerError => "The provider hit a temporary error",
            Self::Transport => "Model connection dropped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRetryClassification {
    pub reason: ProviderRetryReason,
    /// Provider-stated wait in ms (text `try again in …`), or `None`.
    pub retry_after_ms: Option<u64>,
    /// Short provider detail for the user-facing notice.
    pub detail: String,
}

impl ProviderRetryClassification {
    pub fn transport(message: &str) -> Self {
        Self {
            reason: ProviderRetryReason::Transport,
            retry_after_ms: parse_retry_after_text_ms(Some(message)),
            detail: short_detail(message),
        }
    }

    /// The user-facing one-liner, e.g.
    /// `Rate limited — retrying in 4s (attempt 3 of 5)…`.
    pub fn message(&self, attempt: u32, max_attempts: u32, delay_ms: u64) -> String {
        format_provider_retry_message(
            self.reason,
            attempt,
            max_attempts,
            delay_ms,
            Some(&self.detail),
        )
    }
}

const NON_RETRYABLE_PATTERNS: [&str; 13] = [
    "insufficient_quota",
    "billing_hard_limit_reached",
    "billing",
    "out of credit",
    "invalid api key",
    "authentication required",
    "authentication failed",
    "not authenticated",
    "individual quota reached",
    "quota reached",
    "quota exhausted",
    "quota exceeded",
    "usage limit reached",
];

const OVERLOADED_PATTERNS: [&str; 5] = [
    "overloaded",
    "at capacity",
    "service unavailable",
    "temporarily unavailable",
    "529",
];

const DURATION_UNITS: [&str; 14] = [
    "seconds",
    "second",
    "secs",
    "sec",
    "milliseconds",
    "millisecond",
    "minutes",
    "minute",
    "mins",
    "min",
    "hours",
    "hour",
    "ms",
    "h",
];

const LEAD_INS: [&str; 7] = [
    "try again in",
    "retry after",
    "retry in",
    "resets in",
    "reset in",
    "wait",
    "in",
];

fn unit_ms(unit: &str) -> u64 {
    if unit == "ms" || unit.starts_with("millisecond") {
        1
    } else if unit == "s" || unit.starts_with("sec") {
        1_000
    } else if unit == "m" || unit.starts_with("min") {
        60_000
    } else {
        3_600_000
    }
}

/// Parse one `"<number> <unit>"` duration starting at `input[start..]`,
/// returning the milliseconds and the index just past it.
fn parse_one_duration(input: &[u8], start: usize) -> Option<(u64, usize)> {
    let mut index = start;
    while index < input.len() && input[index].is_ascii_whitespace() {
        index += 1;
    }
    let number_start = index;
    while index < input.len() && (input[index].is_ascii_digit() || input[index] == b'.') {
        index += 1;
    }
    if index == number_start {
        return None;
    }
    let number: f64 = std::str::from_utf8(&input[number_start..index])
        .ok()?
        .parse()
        .ok()?;
    while index < input.len() && input[index].is_ascii_whitespace() {
        index += 1;
    }
    let unit_start = index;
    while index < input.len() && input[index].is_ascii_alphabetic() {
        index += 1;
    }
    let unit = std::str::from_utf8(&input[unit_start..index])
        .ok()?
        .to_ascii_lowercase();
    let word = unit.as_str();
    let unit = if word == "s" || word == "m" || DURATION_UNITS.contains(&word) {
        word
    } else {
        return None;
    };
    // The provider text must end the unit at a word boundary; "5 msec" is not
    // a duration the policy understands.
    if index < input.len() && input[index].is_ascii_alphanumeric() {
        return None;
    }
    Some(((number * unit_ms(unit) as f64).round() as u64, index))
}

/// A wait stated in prose — `"try again in 20s"`, `"resets in 2h22m25s"` — in
/// milliseconds, or `None` when the provider gave no duration. Compound
/// durations sum.
pub fn parse_retry_after_text_ms(message: Option<&str>) -> Option<u64> {
    let message = message?;
    let lower = message.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let starts: Vec<usize> = lower.char_indices().map(|(index, _)| index).collect();
    for search in starts {
        let Some((lead_len, _)) = LEAD_INS
            .iter()
            .filter(|lead| lower[search..].starts_with(**lead))
            .map(|lead| (lead.len(), lead))
            .max_by_key(|(len, _)| *len)
        else {
            continue;
        };
        let mut index = search + lead_len;
        let mut total = 0u64;
        let mut found = false;
        // Separators between compound parts are whitespace or a comma.
        while let Some((ms, next)) = parse_one_duration(bytes, index) {
            total = total.saturating_add(ms);
            found = true;
            index = next;
            while index < bytes.len()
                && (bytes[index].is_ascii_whitespace() || bytes[index] == b',')
            {
                index += 1;
            }
        }
        if found {
            return Some(total);
        }
    }
    None
}

fn trim_number(value: f64) -> Option<u64> {
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    Some(value.round() as u64)
}

/// `Retry-After` in milliseconds when the provider sent one. The header is
/// either delay-seconds or an HTTP date; anything unparseable is ignored so
/// the caller falls back to its own exponential backoff.
pub fn parse_retry_after_ms(header: Option<&str>) -> Option<u64> {
    let header = header?.trim();
    if header.is_empty() {
        return None;
    }
    if let Ok(seconds) = header.parse::<f64>() {
        return trim_number((seconds * 1000.0).max(0.0));
    }
    for format in ["%a, %d %b %Y %H:%M:%S GMT", "%A, %d-%b-%y %H:%M:%S GMT"] {
        if let Ok(date) = chrono::NaiveDateTime::parse_from_str(header, format) {
            let target = date.and_utc().timestamp_millis();
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_millis() as i64)
                .unwrap_or(0);
            return trim_number((target - now).max(0) as f64);
        }
    }
    chrono::DateTime::parse_from_rfc3339(header)
        .ok()
        .map(|date| {
            (date.timestamp_millis()
                - SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_millis() as i64)
                    .unwrap_or(0))
            .max(0) as u64
        })
}

fn short_detail(message: &str) -> String {
    let cleaned = message.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() > 180 {
        let mut short = cleaned.chars().take(177).collect::<String>();
        short.push('…');
        short
    } else {
        cleaned
    }
}

/// True when `message` contains `needle` at a word boundary.
fn contains_word(haystack: &str, needle: &str) -> bool {
    let mut search = 0;
    while let Some(found) = haystack[search..].find(needle) {
        let start = search + found;
        let end = start + needle.len();
        let before_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_alphanumeric());
        let after_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        search = start + needle.len();
    }
    false
}

fn is_rate_limit_text(lower: &str) -> bool {
    lower.contains("rate_limit")
        || lower.contains("rate limit")
        || lower.contains("too many requests")
        || contains_word(lower, "429")
}

fn is_overloaded_text(lower: &str) -> bool {
    OVERLOADED_PATTERNS
        .iter()
        .any(|pattern| contains_word(lower, pattern))
}

fn is_server_error_text(lower: &str) -> bool {
    lower.contains("temporarily unavailable") || lower.contains("service unavailable")
}

/// Classify a provider failure as worth retrying, or `None` when the turn
/// should surface it immediately.
pub fn classify(status: Option<u16>, message: Option<&str>) -> Option<ProviderRetryClassification> {
    let message = message.unwrap_or("");
    let lower = message.to_ascii_lowercase();
    let stated_wait_ms = parse_retry_after_text_ms(Some(message));

    // A long stated reset ("resets in 2h22m") is a quota window, not a blip,
    // even when the wording also mentions a limit. Short stated waits stay
    // retryable and drive the backoff via `provider_retry_delay_ms`.
    if stated_wait_ms.is_some_and(|wait| wait > MAX_RETRYABLE_STATED_WAIT_MS) {
        return None;
    }
    if lower.contains("exceeded your") && lower.contains("quota") {
        return None;
    }
    if NON_RETRYABLE_PATTERNS
        .iter()
        .any(|pattern| lower.contains(pattern))
    {
        return None;
    }

    let detail_or = |fallback: &str| {
        let detail = short_detail(message);
        if detail.is_empty() {
            fallback.to_string()
        } else {
            detail
        }
    };
    match status {
        Some(429) => {
            return Some(ProviderRetryClassification {
                reason: ProviderRetryReason::RateLimit,
                retry_after_ms: stated_wait_ms,
                detail: detail_or("Rate limited by the provider."),
            });
        }
        Some(503) | Some(529) => {
            return Some(ProviderRetryClassification {
                reason: ProviderRetryReason::Overloaded,
                retry_after_ms: stated_wait_ms,
                detail: detail_or("The provider is overloaded."),
            });
        }
        Some(502) | Some(504) => {
            return Some(ProviderRetryClassification {
                reason: ProviderRetryReason::ServerError,
                retry_after_ms: stated_wait_ms,
                detail: detail_or("The provider hit a temporary error."),
            });
        }
        _ => {}
    }
    if is_rate_limit_text(&lower) {
        return Some(ProviderRetryClassification {
            reason: ProviderRetryReason::RateLimit,
            retry_after_ms: stated_wait_ms,
            detail: short_detail(message),
        });
    }
    if is_overloaded_text(&lower) {
        return Some(ProviderRetryClassification {
            reason: ProviderRetryReason::Overloaded,
            retry_after_ms: stated_wait_ms,
            detail: short_detail(message),
        });
    }
    if (status.is_none() || status == Some(500)) && is_server_error_text(&lower) {
        return Some(ProviderRetryClassification {
            reason: ProviderRetryReason::ServerError,
            retry_after_ms: stated_wait_ms,
            detail: short_detail(message),
        });
    }
    None
}

/// Backoff before a retry: the provider's stated wait when given, else
/// exponential, always capped.
/// Epoch milliseconds, the unit the client uses for `retryAt`.
fn epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or(0)
}

/// The `provider_retry` notice the chat stream renders, matching the
/// TypeScript emitter field for field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRetryNotice {
    pub session_id: String,
    pub attempt: u32,
    pub max_attempts: u32,
    pub delay_ms: u64,
    /// Absolute epoch milliseconds at which the retry fires.
    pub retry_at_ms: i64,
    pub reason: ProviderRetryReason,
    pub message: String,
    pub detail: Option<String>,
}

impl ProviderRetryNotice {
    /// Build the notice for a classified provider failure.
    pub fn new(
        session_id: &str,
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        classification: &ProviderRetryClassification,
    ) -> Self {
        Self {
            session_id: session_id.to_string(),
            attempt,
            max_attempts,
            delay_ms,
            retry_at_ms: epoch_ms() + delay_ms as i64,
            reason: classification.reason,
            message: classification.message(attempt, max_attempts, delay_ms),
            detail: if classification.detail.is_empty() {
                None
            } else {
                Some(classification.detail.clone())
            },
        }
    }

    /// Serialize to the wire shape the web client expects.
    pub fn to_value(&self) -> serde_json::Value {
        let mut value = serde_json::json!({
            "type": "provider_retry",
            "sessionId": self.session_id,
            "attempt": self.attempt,
            "maxAttempts": self.max_attempts,
            "delayMs": self.delay_ms,
            "retryAt": self.retry_at_ms,
            "reason": self.reason.as_str(),
            "message": self.message,
        });
        if let (Some(detail), Some(object)) = (&self.detail, value.as_object_mut()) {
            object.insert(
                "detail".to_string(),
                serde_json::Value::String(detail.clone()),
            );
        }
        value
    }
}

pub fn provider_retry_delay_ms(attempt: u32, retry_after_ms: Option<u64>) -> u64 {
    let backoff = retry_after_ms.unwrap_or_else(|| {
        PROVIDER_RETRY_BASE_DELAY_MS.saturating_mul(2u64.saturating_pow(attempt.saturating_sub(1)))
    });
    backoff.min(PROVIDER_RETRY_MAX_DELAY_MS)
}

/// User-facing one-liner for a retry notice, e.g.
/// `Rate limited — retrying in 4s (attempt 3 of 5)…`.
pub fn format_provider_retry_message(
    reason: ProviderRetryReason,
    attempt: u32,
    max_attempts: u32,
    delay_ms: u64,
    detail: Option<&str>,
) -> String {
    let seconds = (delay_ms as f64 / 1000.0).round().max(0.0) as u64;
    let lead = match reason {
        ProviderRetryReason::RateLimit => "Rate limited",
        ProviderRetryReason::Transport => "Model connection dropped",
        other => other.label(),
    };
    let wait = if seconds == 0 {
        "retrying now".to_string()
    } else {
        format!("retrying in {seconds}s")
    };
    let base = format!("{lead} — {wait} (attempt {attempt} of {max_attempts})…");
    match detail.map(str::trim).filter(|detail| !detail.is_empty()) {
        Some(detail) => {
            let head: String = detail
                .chars()
                .take(40)
                .collect::<String>()
                .to_ascii_lowercase();
            if base.to_ascii_lowercase().contains(&head) {
                base
            } else {
                format!("{base} {detail}")
            }
        }
        None => base,
    }
}

/// Interruptible wait between attempts. Returns `false` when `is_aborted`
/// flips during the wait (user pressed Stop, session interrupted) instead of
/// sleeping through the full backoff.
pub async fn wait_for_provider_retry(delay_ms: u64, is_aborted: impl Fn() -> bool) -> bool {
    let mut remaining = Duration::from_millis(delay_ms);
    loop {
        if is_aborted() {
            return false;
        }
        if remaining.is_zero() {
            return true;
        }
        let slice = remaining.min(Duration::from_millis(100));
        tokio::time::sleep(slice).await;
        remaining = remaining.saturating_sub(slice);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_stated_waits_in_prose() {
        assert_eq!(
            parse_retry_after_text_ms(Some("Rate limited, try again in 20s")),
            Some(20_000)
        );
        assert_eq!(
            parse_retry_after_text_ms(Some("quota resets in 2h22m")),
            Some(8_520_000)
        );
        assert_eq!(
            parse_retry_after_text_ms(Some("quota resets in 2h22m25s")),
            Some(8_545_000)
        );
        assert_eq!(
            parse_retry_after_text_ms(Some("Please retry after 1.5 seconds")),
            Some(1_500)
        );
        assert_eq!(parse_retry_after_text_ms(Some("wait 500 ms")), Some(500));
        assert_eq!(parse_retry_after_text_ms(Some("Rate limited")), None);
        assert_eq!(parse_retry_after_text_ms(None), None);
    }

    #[test]
    fn ignores_word_prefixes_that_only_look_like_units() {
        // "msec" is not a unit the policy understands.
        assert_eq!(parse_retry_after_text_ms(Some("try again in 5 msec")), None);
        // "invalid" contains "in" but no duration follows.
        assert_eq!(parse_retry_after_text_ms(Some("invalid api key")), None);
    }

    #[test]
    fn parses_retry_after_headers() {
        assert_eq!(parse_retry_after_ms(Some("12")), Some(12_000));
        assert_eq!(parse_retry_after_ms(Some("0.5")), Some(500));
        assert_eq!(parse_retry_after_ms(Some("")), None);
        assert_eq!(parse_retry_after_ms(None), None);
        // A date in the past clamps to zero rather than going negative.
        assert_eq!(
            parse_retry_after_ms(Some("Wed, 21 Oct 2015 07:28:00 GMT")),
            Some(0)
        );
    }

    #[test]
    fn rate_limits_and_overloads_are_retryable() {
        let rate = classify(Some(429), Some("Too Many Requests")).unwrap();
        assert_eq!(rate.reason, ProviderRetryReason::RateLimit);
        assert_eq!(rate.detail, "Too Many Requests");

        let overloaded = classify(Some(503), None).unwrap();
        assert_eq!(overloaded.reason, ProviderRetryReason::Overloaded);
        assert_eq!(overloaded.detail, "The provider is overloaded.");

        let overloaded_529 = classify(Some(529), Some("model is at capacity")).unwrap();
        assert_eq!(overloaded_529.reason, ProviderRetryReason::Overloaded);

        let rate_limit_error = classify(None, Some("provider returned rate_limit_error")).unwrap();
        assert_eq!(rate_limit_error.reason, ProviderRetryReason::RateLimit);

        let blip = classify(Some(502), None).unwrap();
        assert_eq!(blip.reason, ProviderRetryReason::ServerError);

        let text_only = classify(None, Some("upstream is at capacity")).unwrap();
        assert_eq!(text_only.reason, ProviderRetryReason::Overloaded);

        let bare_status = classify(None, Some("HTTP 429 from gateway")).unwrap();
        assert_eq!(bare_status.reason, ProviderRetryReason::RateLimit);
    }

    #[test]
    fn quota_and_auth_failures_are_not_retryable() {
        assert!(classify(Some(429), Some("insufficient_quota: out of credits")).is_none());
        assert!(classify(Some(400), Some("Invalid API key")).is_none());
        assert!(classify(Some(401), Some("not authenticated")).is_none());
        assert!(classify(None, Some("usage limit reached for this month")).is_none());
        // A long stated reset is a quota window, not a blip.
        assert!(classify(Some(429), Some("rate limit resets in 2h22m")).is_none());
        // A short one stays retryable and drives the delay.
        let short = classify(Some(429), Some("rate limit, try again in 4s")).unwrap();
        assert_eq!(short.retry_after_ms, Some(4_000));
    }

    #[test]
    fn backoff_doubles_and_stays_capped() {
        let delays: Vec<u64> = (1..=6)
            .map(|attempt| provider_retry_delay_ms(attempt, None))
            .collect();
        assert_eq!(delays, vec![2_000, 4_000, 8_000, 16_000, 30_000, 30_000]);
        assert_eq!(provider_retry_delay_ms(3, Some(60_000)), 30_000);
        assert_eq!(provider_retry_delay_ms(3, Some(1_500)), 1_500);
    }

    #[test]
    fn formats_a_notice_without_repeating_the_detail() {
        let notice = format_provider_retry_message(
            ProviderRetryReason::RateLimit,
            3,
            5,
            4_000,
            Some("Rate limited by the provider"),
        );
        assert_eq!(notice, "Rate limited — retrying in 4s (attempt 3 of 5)…");

        let with_detail = format_provider_retry_message(
            ProviderRetryReason::Transport,
            1,
            5,
            0,
            Some("connection reset by peer"),
        );
        assert_eq!(
            with_detail,
            "Model connection dropped — retrying now (attempt 1 of 5)… connection reset by peer"
        );
    }

    #[tokio::test]
    async fn an_aborted_turn_stops_waiting_immediately() {
        let started = std::time::Instant::now();
        assert!(!wait_for_provider_retry(10_000, || true).await);
        assert!(started.elapsed() < Duration::from_millis(500));
        assert!(wait_for_provider_retry(0, || false).await);
        assert!(wait_for_provider_retry(120, || false).await);
    }

    #[test]
    fn retry_notice_uses_the_web_client_wire_shape() {
        let classification = classify(Some(429), Some("rate limited, try again in 7s")).unwrap();
        let notice = ProviderRetryNotice::new(
            "sess-1",
            2,
            MAX_PROVIDER_RETRY_ATTEMPTS,
            7_000,
            &classification,
        );
        let value = notice.to_value();
        assert_eq!(value["type"], serde_json::json!("provider_retry"));
        assert_eq!(value["sessionId"], serde_json::json!("sess-1"));
        assert_eq!(value["attempt"], serde_json::json!(2));
        assert_eq!(value["maxAttempts"], serde_json::json!(5));
        assert_eq!(value["delayMs"], serde_json::json!(7_000));
        assert_eq!(value["reason"], serde_json::json!("rate_limit"));
        assert_eq!(
            value["detail"],
            serde_json::json!("rate limited, try again in 7s")
        );
        assert!(value["retryAt"].as_i64().unwrap() > 0);
        assert!(
            value["message"]
                .as_str()
                .unwrap()
                .contains("attempt 2 of 5")
        );

        // Without a provider detail the key is omitted instead of sent as null.
        let bare = ProviderRetryNotice::new(
            "sess-2",
            1,
            MAX_PROVIDER_RETRY_ATTEMPTS,
            2_000,
            &classify(Some(503), None).unwrap(),
        );
        let bare_value = bare.to_value();
        assert!(bare_value.get("detail").is_none());
        assert_eq!(bare_value["reason"], serde_json::json!("overloaded"));
    }
}
