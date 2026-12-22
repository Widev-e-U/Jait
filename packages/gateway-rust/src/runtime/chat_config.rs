//! Explicit model-only migration activation. Tool registries/sandboxes stay separate.
use super::{
    application::ApplicationError,
    chat_turn::{TurnConfig, TurnProvider, TurnRounds, TurnTools},
};
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::openai_stream::{EventSink, OpenAiHttp, ParsedStream, StreamFailure},
    routes::chat::{ChatFactory, ChatNotificationModel, PreparedChat},
    security::{
        consent_executor::{ToolExecutionContext, ToolResult},
        http_auth::AuthUser,
    },
    services::{
        jait_llm::{ResolvedJaitLlmConfig, infer_context_window},
        jait_models::JaitBackend,
        sessions::SessionRecord,
    },
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::sync::Arc;

/// Secrets are never Debug/Serialize or discovered from disk/user request data.
#[derive(Clone)]
pub struct ChatConfiguration {
    base_url: String,
    api_key: String,
    model: String,
    prompt: String,
}
impl ChatConfiguration {
    pub fn from_lookup(
        lookup: impl Fn(&str) -> Option<String>,
    ) -> Result<Option<Self>, ApplicationError> {
        match lookup("JAIT_RUST_CHAT").as_deref() {
            None | Some("") | Some("0") => return Ok(None),
            Some("1") => {}
            _ => return Err("JAIT_RUST_CHAT must be 0 or 1".into()),
        }
        if lookup("JAIT_RUST_APPLICATION").as_deref() != Some("1") {
            return Err("JAIT_RUST_CHAT requires JAIT_RUST_APPLICATION=1".into());
        }
        let base_url = lookup("JAIT_RUST_CHAT_BASE_URL")
            .filter(|value| !value.trim().is_empty())
            .ok_or("JAIT_RUST_CHAT_BASE_URL is required")?;
        let model = lookup("JAIT_RUST_CHAT_MODEL")
            .filter(|value| {
                !value.trim().is_empty()
                    && value.len() <= 256
                    && !value.chars().any(char::is_control)
            })
            .ok_or("JAIT_RUST_CHAT_MODEL is required and must be bounded text")?;
        let api_key = lookup("JAIT_RUST_CHAT_API_KEY").unwrap_or_default();
        if api_key.len() > 8192 || api_key.chars().any(char::is_control) {
            return Err("Invalid JAIT_RUST_CHAT_API_KEY".into());
        }
        // Validate before the application opens any database. No HTTP is sent.
        OpenAiHttp::configured(&base_url, &api_key, "configuration-check")
            .map_err(|_| "Invalid JAIT_RUST_CHAT_BASE_URL or model client configuration")?;
        Ok(Some(Self{base_url,api_key,model,prompt:"You are Jait, a coding and security workbench assistant. This migration runtime currently exposes text chat only. Be concise, distinguish observations from assumptions, and never claim tools ran without evidence.".into()}))
    }
    pub fn factory(self) -> Arc<dyn ChatFactory> {
        Arc::new(self)
    }
}
struct ConfiguredModel {
    http: OpenAiHttp,
    prompt: String,
}
impl TurnProvider for ConfiguredModel {
    fn uses_saved_history_checkpoints(&self) -> bool {
        true
    }

    fn stream<'a>(
        &'a self,
        mut body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(async move {
            let messages = body
                .get_mut("messages")
                .and_then(Value::as_array_mut)
                .ok_or_else(|| StreamFailure::Other("Invalid configured model request".into()))?;
            messages.insert(0, json!({"role":"system","content":self.prompt}));
            self.http.stream(body, cancellation, sink).await
        })
    }
}
/// The system prompt for a turn: the base prompt, then the response style the user chose.
fn turn_prompt(base: &str, response_style: Option<&str>) -> String {
    match crate::prompts::response_style_block(response_style) {
        Some(block) => format!("{base}\n\n{block}"),
        None => base.to_owned(),
    }
}
struct NoTools;
impl TurnTools for NoTools {
    fn execute<'a>(
        &'a self,
        _name: &'a str,
        _input: &'a Value,
        _context: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        Box::pin(async { Ok(ToolResult::message(false, "No execution tools are mounted")) })
    }
}
impl ChatFactory for ChatConfiguration {
    fn prepare(
        &self,
        _user: AuthUser,
        session: SessionRecord,
        selection: crate::routes::chat::TurnSelection,
    ) -> BoxFuture<'_, Result<PreparedChat, crate::routes::chat::PrepareError>> {
        Box::pin(async move {
            // This configuration has one fixed model and no provider registry, so a request can only
            // name that model. Anything else is refused rather than run on the fixed one.
            if selection.provider.as_deref().is_some_and(|id| id != "jait") {
                return Err(crate::routes::chat::PrepareError::refused(
                    400,
                    "PROVIDER_NOT_CONFIGURED",
                ));
            }
            if selection.model.as_deref().is_some_and(|m| m != self.model) {
                return Err(crate::routes::chat::PrepareError::refused(
                    400,
                    "MODEL_NOT_CONFIGURED",
                ));
            }
            if selection.reasoning_effort.is_some() {
                return Err(crate::routes::chat::PrepareError::refused(
                    400,
                    "CHAT_OPTION_UNSUPPORTED_FOR_PROVIDER",
                ));
            }
            let prompt = if selection.ask_mode {
                crate::tools::chat_modes::get_system_prompt_for_mode(&json!("ask"))
            } else {
                &self.prompt
            };
            let provider = ConfiguredModel {
                http: OpenAiHttp::configured(&self.base_url, &self.api_key, &session.id)?,
                prompt: turn_prompt(prompt, selection.response_style.as_deref()),
            };
            Ok(PreparedChat {
                steering: None,
                notification_model: Some(ChatNotificationModel::Jait(ResolvedJaitLlmConfig {
                    backend: JaitBackend::OpenAi,
                    openai_api_key: self.api_key.clone(),
                    openai_base_url: self.base_url.clone(),
                    openai_model: self.model.clone(),
                    context_window: infer_context_window(&self.model),
                    num_ctx: None,
                })),
                config: TurnConfig {
                    spawn_host: None,
                    initial_tool_names: None,
                    model: self.model.clone(),
                    tools: vec![],
                    rounds: TurnRounds::Bounded(4),
                    max_tool_calls: 4,
                    max_history_bytes: 1024 * 1024,
                    max_tool_result_bytes: 16 * 1024,
                    timeout: None,
                },
                provider: Arc::new(provider),
                tools: Arc::new(NoTools),
            })
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    #[test]
    fn activation_is_explicit_and_does_not_discover_other_credentials() {
        let values = HashMap::from([
            ("OPENAI_API_KEY", "not-discovered"),
            ("JAIT_RUST_APPLICATION", "1"),
        ]);
        assert!(
            ChatConfiguration::from_lookup(|key| values.get(key).map(|value| value.to_string()))
                .unwrap()
                .is_none()
        );
        assert!(
            ChatConfiguration::from_lookup(|key| if key == "JAIT_RUST_CHAT" {
                Some("1".into())
            } else {
                None
            })
            .is_err()
        );
    }
    #[test]
    fn explicit_model_configuration_validates_before_activation_and_errors_do_not_echo_secrets() {
        let values = HashMap::from([
            ("JAIT_RUST_CHAT", "1"),
            ("JAIT_RUST_APPLICATION", "1"),
            ("JAIT_RUST_CHAT_BASE_URL", "http://127.0.0.1:1/v1"),
            ("JAIT_RUST_CHAT_MODEL", "fixture"),
        ]);
        assert!(
            ChatConfiguration::from_lookup(|key| values.get(key).map(|value| value.to_string()))
                .unwrap()
                .is_some()
        );
        let error = ChatConfiguration::from_lookup(|key| {
            if key == "JAIT_RUST_CHAT_API_KEY" {
                Some("private\nsecret".into())
            } else {
                values.get(key).map(|value| value.to_string())
            }
        })
        .err()
        .unwrap();
        assert!(!error.to_string().contains("private"));
    }
    #[test]
    fn the_response_style_follows_the_migration_prompt() {
        assert_eq!(turn_prompt("base", None), "base");
        let simple = crate::prompts::response_style("simple").unwrap();
        assert_eq!(
            turn_prompt("base", Some("simple")),
            format!("base\n\n<responseStyle>\n{simple}\n</responseStyle>")
        );
    }
}
