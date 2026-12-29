//! Native compaction belongs to one reusable ACP session. Keep just the
//! advertised commands, counters, cooldown and failure state across turns.
use super::{
    AcpControlHandle, AcpWriter, SessionUpdateMapper, TransportError, read_acp_session_failure,
};
use crate::providers::{
    context_control::{begin_compaction, complete_compaction},
    provider_retry::is_free_usage_limit_message,
};
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Default)]
pub(super) struct SessionContext {
    identity: Option<(String, String)>,
    state: Value,
}

fn now() -> u64 {
    chrono::Utc::now().timestamp_millis().max(0) as u64
}

impl SessionContext {
    pub(super) fn begin(&mut self, gateway: &str, session: &str) -> Option<String> {
        if !self
            .identity
            .as_ref()
            .is_some_and(|(g, s)| g == gateway && s == session)
        {
            self.identity = Some((gateway.to_owned(), session.to_owned()));
            self.state = json!({});
        }
        begin_compaction(&mut self.state, now())
    }

    pub(super) fn observe(&mut self, mapper: &mut SessionUpdateMapper) {
        if let Some(commands) = mapper.commands.take() {
            self.state["commands"] = json!(
                ["compact", "compress"]
                    .into_iter()
                    .filter(|command| commands.as_array().is_some_and(|names| names
                        .iter()
                        .any(|name| name.as_str() == Some(*command))))
                    .collect::<Vec<_>>()
            );
        }
        for (field, value) in [
            ("usedTokens", mapper.used_tokens.take()),
            ("contextWindow", mapper.context_window.take()),
        ] {
            if let Some(value) = value {
                self.state[field] = if crate::services::context_budget::counter(&value) {
                    value
                } else {
                    Value::Null
                };
            }
        }
    }

    pub(super) fn complete(&mut self, mapper: &mut SessionUpdateMapper, success: bool) {
        self.observe(mapper);
        complete_compaction(&mut self.state, success, now());
    }
}

pub(super) fn quota_denied(message: &str) -> bool {
    is_free_usage_limit_message(message)
        || message.starts_with("Individual quota reached.")
        || message.contains("insufficient_quota")
}

pub(super) fn quota_warning(provider: &str, text: &str) -> Option<String> {
    if provider != "antigravity-acp" {
        return None;
    }
    static WARNING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^⚠\u{fe0f}?\s+(Individual quota reached\. Please upgrade your subscription to increase your limits\.(?: Resets in (?:[0-9]+[dhms]\s*)+\.)?)$").unwrap()
    });
    WARNING
        .captures(crate::text::js_trim(text))
        .map(|m| m[1].to_owned())
}

// The outer owner loop continues draining updates and permission callbacks
// during both waits. Never drop a timed-out request and overlap the next one.
async fn wait_for_reply(
    pending: impl Future<Output = Result<Value, TransportError>>,
    cancel: impl Future<Output = Result<(), TransportError>>,
) -> Result<(Value, bool), String> {
    tokio::pin!(pending);
    let (result, timed_out) =
        match tokio::time::timeout(Duration::from_secs(180), &mut pending).await {
            Ok(result) => (result, false),
            Err(_) => {
                let _ = tokio::time::timeout(Duration::from_secs(2), cancel).await;
                let response = tokio::time::timeout(Duration::from_secs(5), pending)
                    .await
                    .map_err(|_| "Compaction timed out and the provider did not stop".to_owned())?;
                (response, true)
            }
        };
    match result {
        Ok(response) => {
            let failure = read_acp_session_failure(&response["_meta"]);
            if let Some(error) = failure.as_ref().filter(|error| quota_denied(error)) {
                return Err(error.clone());
            }
            let success = !timed_out && failure.is_none() && response["stopReason"] != "cancelled";
            Ok((response, success))
        }
        Err(TransportError::Rpc(error)) if !quota_denied(&error.message) => {
            Ok((Value::Null, false))
        }
        Err(error) => Err(error.to_string()),
    }
}

pub(super) async fn request(
    writer: &AcpWriter,
    control: &AcpControlHandle,
    session: &str,
    command: &str,
) -> Result<(Value, bool), String> {
    let blocks = json!([{"type":"text","text":command}]);
    wait_for_reply(writer.prompt(session, blocks), control.interrupt(session)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn context_is_scoped_to_both_session_ids_and_discards_untrusted_values() {
        let mut ctx = SessionContext::default();
        for (gateway, session) in [("first", "a"), ("other", "a"), ("other", "b")] {
            assert!(ctx.begin(gateway, session).is_none());
            let mut mapper = SessionUpdateMapper::new();
            mapper.commands = Some(json!(["shell", "compress", "compact", "compact"]));
            mapper.used_tokens = Some(json!(90000));
            mapper.context_window = Some(json!(100000));
            ctx.observe(&mut mapper);
            assert_eq!(ctx.state["commands"], json!(["compact", "compress"]));
            let command = ctx.begin(gateway, session).unwrap();
            assert_eq!(command, "/compact");
            ctx.complete(&mut mapper, true);
            assert!(ctx.begin(gateway, session).is_none());
            mapper.used_tokens = Some(json!(9007199254740992u64));
            ctx.observe(&mut mapper);
            assert!(ctx.begin(gateway, session).is_none());
            mapper.used_tokens = Some(json!(90000));
            ctx.observe(&mut mapper);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn compact_timeout_cancels_once_and_waits_for_a_definitive_result() {
        let cancelled = Cell::new(0);
        let cancel = || async {
            cancelled.set(cancelled.get() + 1);
            Ok(())
        };
        let start = tokio::time::Instant::now();
        let err = wait_for_reply(std::future::pending(), cancel())
            .await
            .unwrap_err();
        assert_eq!(err, "Compaction timed out and the provider did not stop");
        assert_eq!(cancelled.get(), 1);
        assert!(start.elapsed() >= Duration::from_secs(185));
        let reply = wait_for_reply(
            async {
                tokio::time::sleep(Duration::from_secs(182)).await;
                Ok(json!({"stopReason":"cancelled"}))
            },
            cancel(),
        )
        .await
        .unwrap();
        assert!(!reply.1);
        assert_eq!(cancelled.get(), 2);
    }

    #[test]
    fn quota_warning_is_limited_to_the_provider_and_the_entire_message() {
        let text = "⚠️ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 1h 2m.";
        assert!(quota_warning("antigravity-acp", text).is_some());
        assert!(quota_warning("codex", text).is_none());
        assert!(quota_warning("antigravity-acp", &format!("Example: {text}")).is_none());
    }
}

#[cfg(all(test, unix))]
mod peer_tests;
