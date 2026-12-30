//! Host ACP provider sessions on behalf of a paired gateway.
//!
//! The gateway drives these sessions with the existing paired-node protocol:
//! inbound `provider.op-request`, outbound `provider.op-response`, and streamed
//! `provider.event` frames. Session operations run in their own tasks so a long
//! turn never blocks terminal or filesystem traffic on the same link.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};
use tokio::sync::{Mutex, mpsc, oneshot};

use crate::providers::acp_adapter::{default_definitions, definitions_from_env};
use crate::providers::acp_provider::{
    AcpProviderConfig, AcpRpcError, AcpTransport, CancelToken, ThreadScope,
};
use crate::services::primary_link::{provider_event, provider_op_response};

type Outbound = mpsc::UnboundedSender<Value>;

struct HostedSession {
    transport: Arc<Mutex<AcpTransport>>,
    local_id: String,
    acp_session_id: String,
    provider_id: String,
}

pub struct PairedProviderHost {
    sessions: Mutex<HashMap<String, Arc<HostedSession>>>,
}

impl Default for PairedProviderHost {
    fn default() -> Self {
        Self::new()
    }
}

impl PairedProviderHost {
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Dispatch one provider operation without holding the link receive loop.
    pub fn dispatch(
        self: &Arc<Self>,
        request_id: Option<Value>,
        op: String,
        params: Map<String, Value>,
        outbound: Outbound,
    ) {
        let host = Arc::clone(self);
        tokio::spawn(async move {
            let result = host.run_op(&op, &params, &outbound).await;
            let _ = outbound.send(provider_op_response(request_id, result));
        });
    }

    async fn run_op(
        &self,
        op: &str,
        params: &Map<String, Value>,
        outbound: &Outbound,
    ) -> Result<Value, String> {
        match op {
            "start-session" => self.start_session(params, outbound).await,
            "send-turn" => self.send_turn(params, outbound).await,
            "stop-session" => self.stop_session(params).await,
            "list-models" => self.list_models(params).await,
            other => Err(format!("Unsupported provider operation: {other}")),
        }
    }

    async fn start_session(
        &self,
        params: &Map<String, Value>,
        outbound: &Outbound,
    ) -> Result<Value, String> {
        let session_id = string_param(params, "sessionId")
            .ok_or_else(|| "start-session requires sessionId".to_string())?;
        let provider_type =
            string_param(params, "providerType").unwrap_or_else(|| "codex".to_string());
        let provider_id =
            string_param(params, "providerId").unwrap_or_else(|| provider_type.clone());
        let cwd = string_param(params, "workingDirectory")
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                std::env::current_dir()
                    .map(|path| path.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| ".".to_string())
            });

        let config = provider_config(&provider_type, &provider_id)?;
        let env = env_params(params);
        let mode = string_param(params, "mode");
        let full_access = mode.as_deref() == Some("full-access");
        let (mut transport, mut events, cancel) = AcpTransport::spawn_configured(
            &config,
            &cwd,
            &env,
            None,
            None,
            full_access,
            params
                .get("mcpServers")
                .and_then(Value::as_array)
                .is_some_and(|servers| !servers.is_empty()),
        )
        .map_err(|error| format!("Failed to start {provider_type}: {error}"))?;
        let thread_binding = if params.get("threadExecution").and_then(Value::as_bool) == Some(true)
        {
            Some(start_thread_permissions(
                &mut transport,
                full_access,
                cancel,
            )?)
        } else {
            None
        };
        transport
            .initialize(&provider_type)
            .await
            .map_err(|error| format!("Failed to initialize {provider_type}: {error}"))?;

        let mcp_servers = params
            .get("mcpServers")
            .filter(|value| value.is_array())
            .cloned()
            .unwrap_or_else(|| json!([]));
        let mut new_session = Map::new();
        new_session.insert("cwd".into(), json!(cwd));
        new_session.insert("mcpServers".into(), mcp_servers);
        let started = transport
            .request("session/new", Value::Object(new_session))
            .await
            .map_err(|error| format!("Failed to create provider session: {error}"))?;
        let acp_session_id = started
            .get("sessionId")
            .and_then(Value::as_str)
            .or_else(|| started.get("session_id").and_then(Value::as_str))
            .ok_or_else(|| "Provider did not return a session id".to_string())?
            .to_string();

        if let Some(binding) = thread_binding {
            if acp_session_id.is_empty() || session_id.is_empty() {
                return Err("Session identities must be nonempty".into());
            }
            binding
                .send(acp_session_id.clone())
                .map_err(|_| "ACP thread permission receiver closed")?;
        }

        if let Some(mode) = mode {
            let _ = transport
                .request(
                    "session/set_mode",
                    json!({"sessionId": acp_session_id, "modeId": mode}),
                )
                .await;
        }
        if let Some(model) = string_param(params, "model") {
            let config_id =
                config_option_id(&started, &["model"]).unwrap_or_else(|| "model".to_string());
            let _ = transport
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": acp_session_id,
                        "configId": config_id,
                        "value": model,
                    }),
                )
                .await;
        }
        if let Some(effort) = string_param(params, "reasoningEffort")
            && let Some(config_id) = config_option_id(
                &started,
                &["reasoningEffort", "reasoning_effort", "thought_level"],
            )
        {
            let _ = transport
                .request(
                    "session/set_config_option",
                    json!({
                        "sessionId": acp_session_id,
                        "configId": config_id,
                        "value": effort,
                    }),
                )
                .await;
        }

        let transport = Arc::new(Mutex::new(transport));
        let session = Arc::new(HostedSession {
            transport,
            local_id: session_id.clone(),
            acp_session_id: acp_session_id.clone(),
            provider_id: provider_id.clone(),
        });
        {
            let mut sessions = self.sessions.lock().await;
            if let Some(previous) = sessions.insert(session_id.clone(), Arc::clone(&session)) {
                let mut transport = previous.transport.lock().await;
                transport
                    .shutdown_session(Some(&previous.acp_session_id))
                    .await;
            }
        }

        let event_session_id = session_id.clone();
        let event_acp_session_id = acp_session_id.clone();
        let event_provider_id = provider_id.clone();
        let event_outbound = outbound.clone();
        tokio::spawn(async move {
            while let Some(event) = events.recv().await {
                let mut value = event.to_value();
                if let Value::Object(record) = &mut value {
                    record
                        .entry("sessionId".to_string())
                        .or_insert_with(|| json!(event_session_id));
                    record.insert("providerSessionId".into(), json!(event_acp_session_id));
                    record.insert("providerId".into(), json!(event_provider_id));
                }
                let payload = Map::from_iter([
                    ("sessionId".to_string(), json!(event_session_id)),
                    ("providerId".to_string(), json!(event_provider_id)),
                ]);
                if event_outbound.send(provider_event(value, payload)).is_err() {
                    break;
                }
            }
        });

        Ok(json!({
            "providerThreadId": acp_session_id,
            "providerSessionId": acp_session_id,
            "sessionId": session_id,
        }))
    }

    async fn send_turn(
        &self,
        params: &Map<String, Value>,
        outbound: &Outbound,
    ) -> Result<Value, String> {
        let session_id = string_param(params, "sessionId")
            .or_else(|| string_param(params, "providerSessionId"))
            .or_else(|| string_param(params, "providerThreadId"))
            .ok_or_else(|| "send-turn requires sessionId".to_string())?;
        let message = string_param(params, "message")
            .or_else(|| string_param(params, "prompt"))
            .ok_or_else(|| "send-turn requires a message".to_string())?;

        // The gateway uses its own local session id for start/send routing and
        // maps the provider session id returned by start-session.
        let session = self
            .find_session(&session_id)
            .await
            .ok_or_else(|| format!("Provider session not found: {session_id}"))?;

        let mut blocks = vec![json!({"type": "text", "text": message})];
        if let Some(attachments) = params.get("attachments").and_then(Value::as_array) {
            for attachment in attachments {
                if let Some(text) = attachment
                    .get("text")
                    .or_else(|| attachment.get("content"))
                    .and_then(Value::as_str)
                {
                    let name = attachment
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("attachment");
                    blocks.push(json!({
                        "type": "text",
                        "text": format!("[{name}]\n{text}"),
                    }));
                }
            }
        }

        let event_session_id = session.local_id.clone();
        let provider_id = session.provider_id.clone();
        let started = provider_event(
            json!({
                "type": "turn.started",
                "sessionId": event_session_id,
                "providerId": provider_id,
            }),
            Map::new(),
        );
        let _ = outbound.send(started);

        let transport = Arc::clone(&session.transport);
        let acp_session_id = session.acp_session_id.clone();
        let result = transport
            .lock()
            .await
            .request(
                "session/prompt",
                json!({
                    "sessionId": acp_session_id,
                    "prompt": blocks,
                }),
            )
            .await;

        match result {
            Ok(response) => {
                let stop_reason = response
                    .get("stopReason")
                    .or_else(|| response.get("stop_reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("end_turn")
                    .to_string();
                let _ = outbound.send(provider_event(
                    json!({
                        "type": "turn.completed",
                        "sessionId": event_session_id,
                        "providerId": provider_id,
                        "stopReason": stop_reason,
                    }),
                    Map::new(),
                ));
                Ok(json!({"completed": true, "stopReason": stop_reason}))
            }
            Err(error) => {
                let text = error.to_string();
                let _ = outbound.send(provider_event(
                    json!({
                        "type": "session.error",
                        "sessionId": event_session_id,
                        "providerId": provider_id,
                        "error": text,
                    }),
                    Map::new(),
                ));
                Err(text)
            }
        }
    }

    async fn stop_session(&self, params: &Map<String, Value>) -> Result<Value, String> {
        let session_id = string_param(params, "sessionId")
            .or_else(|| string_param(params, "providerSessionId"))
            .or_else(|| string_param(params, "providerThreadId"))
            .ok_or_else(|| "stop-session requires sessionId".to_string())?;
        let session = self.sessions.lock().await.remove(&session_id);
        let session = match session {
            Some(session) => session,
            None => {
                let Some(resolved) = self.find_session(&session_id).await else {
                    return Ok(json!({"stopped": false}));
                };
                self.sessions
                    .lock()
                    .await
                    .retain(|_, candidate| !Arc::ptr_eq(candidate, &resolved));
                resolved
            }
        };
        let mut transport = session.transport.lock().await;
        transport
            .shutdown_session(Some(&session.acp_session_id))
            .await;
        Ok(json!({"stopped": true}))
    }

    async fn list_models(&self, params: &Map<String, Value>) -> Result<Value, String> {
        let provider_type = string_param(params, "providerType").unwrap_or_default();
        Ok(Value::Array(model_catalogue(&provider_type)))
    }

    async fn find_session(&self, session_id: &str) -> Option<Arc<HostedSession>> {
        {
            let sessions = self.sessions.lock().await;
            if let Some(session) = sessions.get(session_id) {
                return Some(Arc::clone(session));
            }
        }
        // Gateway-side routing may pass the provider session id rather than the
        // local start-session id; resolve either identifier.
        let sessions = self.sessions.lock().await;
        sessions
            .values()
            .find(|session| session.acp_session_id == session_id)
            .cloned()
    }
}

fn start_thread_permissions(
    transport: &mut AcpTransport,
    full_access: bool,
    cancel: CancelToken,
) -> Result<oneshot::Sender<String>, &'static str> {
    let mut callbacks = transport
        .take_callbacks()
        .ok_or("ACP callback receiver already taken")?;
    let (bind_session, mut binding) = oneshot::channel::<String>();
    // Paired devices retain their existing sandbox. They have no local
    // scheduler grant and never allocate a Chat approval owner.
    let scope = if full_access {
        ThreadScope::FullAccess
    } else {
        ThreadScope::Restricted(None)
    };
    tokio::spawn(async move {
        let mut session = None;
        while let Some(callback) = callbacks.recv().await {
            if session.is_none() {
                session = binding.try_recv().ok();
            }
            let result = if let Some(id) = session.as_deref() {
                scope.respond(callback, id, None).await
            } else {
                callback
                    .respond(Err(AcpRpcError {
                        code: -32602,
                        message: "ACP thread session is not ready".into(),
                        data: None,
                    }))
                    .await
            };
            if result.is_err() {
                cancel.cancel();
                break;
            }
        }
    });
    Ok(bind_session)
}

fn string_param(params: &Map<String, Value>, key: &str) -> Option<String> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn env_params(params: &Map<String, Value>) -> Vec<(String, String)> {
    params
        .get("env")
        .and_then(Value::as_object)
        .map(|env| {
            env.iter()
                .filter_map(|(key, value)| {
                    value.as_str().map(|value| (key.clone(), value.to_string()))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn config_option_id(started: &Value, needles: &[&str]) -> Option<String> {
    started
        .get("configOptions")
        .and_then(Value::as_array)?
        .iter()
        .find_map(|option| {
            let id = option
                .get("id")
                .or_else(|| option.get("configId"))
                .and_then(Value::as_str)?;
            let category = option
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let matches = needles.iter().any(|needle| {
                id.eq_ignore_ascii_case(needle) || category.eq_ignore_ascii_case(needle)
            });
            matches.then(|| id.to_string())
        })
}

fn provider_config(provider_type: &str, provider_id: &str) -> Result<AcpProviderConfig, String> {
    let mut definitions = default_definitions();
    if let Ok(raw) = std::env::var("JAIT_ACP_PROVIDERS") {
        let parsed = definitions_from_env(Some(&raw));
        for definition in parsed {
            if let Some(existing) = definitions
                .iter_mut()
                .find(|item| item.config.provider_type == definition.config.provider_type)
            {
                *existing = definition;
            } else {
                definitions.push(definition);
            }
        }
    }
    definitions
        .into_iter()
        .find(|definition| definition.config.provider_type == provider_type)
        .map(|mut definition| {
            definition.config.id = provider_id.to_string();
            definition.config.execution_node_id = None;
            definition.config
        })
        .ok_or_else(|| format!("Unknown provider type: {provider_type}"))
}

fn model_catalogue(provider_type: &str) -> Vec<Value> {
    match provider_type {
        "codex" => vec![
            json!({"id": "gpt-5-codex", "name": "GPT-5 Codex", "isDefault": true}),
            json!({"id": "gpt-5", "name": "GPT-5"}),
        ],
        "claude-code" => vec![
            json!({"id": "claude-sonnet-4-5", "name": "Claude Sonnet 4.5", "isDefault": true}),
            json!({"id": "claude-opus-4-1", "name": "Claude Opus 4.1"}),
        ],
        "gemini" => vec![json!({
            "id": "gemini-2.5-pro",
            "name": "Gemini 2.5 Pro",
            "isDefault": true
        })],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_catalogue_returns_defaults_for_known_providers() {
        let models = model_catalogue("codex");
        assert!(!models.is_empty());
        assert_eq!(models[0]["isDefault"], json!(true));
        assert!(model_catalogue("unknown").is_empty());
    }

    #[test]
    fn provider_config_resolves_builtin_config() {
        let config = provider_config("codex", "paired-codex").expect("codex config");
        assert_eq!(config.provider_type, "codex");
        assert_eq!(config.command, "npx");
        assert!(config.args.iter().any(|arg| arg.contains("codex-acp")));
    }

    #[test]
    fn env_and_config_options_are_parsed_for_session_setup() {
        let params = Map::from_iter([(
            "env".to_string(),
            json!({"JAIT_TOKEN": "abc", "IGNORED": 3}),
        )]);
        let env = env_params(&params);
        assert_eq!(
            env.iter()
                .find(|(key, _)| key == "JAIT_TOKEN")
                .map(|(_, value)| value.as_str()),
            Some("abc")
        );
        assert!(env.iter().all(|(key, _)| key != "IGNORED"));

        let started = json!({
            "configOptions": [
                {"id": "model", "category": "model"},
                {"id": "reasoning_effort", "category": "thought_level"},
            ],
        });
        assert_eq!(
            config_option_id(&started, &["model"]).as_deref(),
            Some("model")
        );
        assert_eq!(
            config_option_id(&started, &["reasoning_effort"]).as_deref(),
            Some("reasoning_effort")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn paired_thread_permissions_resolve_without_chat() {
        let config = AcpProviderConfig {
            id: "test".into(),
            command: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                r#"IFS= read -r request
printf '%s\n' '{"jsonrpc":"2.0","id":"wrong","method":"session/request_permission","params":{"sessionId":"other","toolCall":{},"options":[{"optionId":"yes","kind":"allow_once"}]}}'
IFS= read -r mismatch
printf '%s\n' '{"jsonrpc":"2.0","id":"valid","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{},"options":[{"optionId":"yes","kind":"allow_once"},{"optionId":"no","kind":"reject_once"}]}}'
IFS= read -r decision
printf '%s\n' '{"jsonrpc":"2.0","id":"persistent","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{},"options":[{"optionId":"always","kind":"allow_always"}]}}'
IFS= read -r persistent
printf '{"jsonrpc":"2.0","id":1,"result":[%s,%s,%s]}\n' "$mismatch" "$decision" "$persistent"
IFS= read -r keep_open"#.into(),
            ],
            provider_type: "test".into(),
            execution_node_id: None,
        };

        for (full_access, expected_option) in [(false, "no"), (true, "yes")] {
            let (mut transport, _events, cancel) =
                AcpTransport::spawn(&config, ".", &Default::default()).unwrap();
            let bind_session =
                start_thread_permissions(&mut transport, full_access, cancel).unwrap();
            bind_session.send("agent".into()).unwrap();

            let reply = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                transport.request("session/prompt", json!({})),
            )
            .await
            .expect("no interactive decision required")
            .unwrap();
            assert_eq!(reply[0]["error"]["code"], -32602);
            assert_eq!(reply[1]["result"]["outcome"]["optionId"], expected_option);
            assert_eq!(reply[2]["result"]["outcome"]["outcome"], "cancelled");
            transport.shutdown().await;
        }
    }

    #[tokio::test]
    async fn list_models_returns_bare_catalogue_array() {
        let host = PairedProviderHost::new();
        let params = Map::from_iter([("providerType".to_string(), json!("codex"))]);
        let result = host.list_models(&params).await.expect("models");
        assert!(result.is_array());
        assert_eq!(result[0]["id"], json!("gpt-5-codex"));
    }

    #[tokio::test]
    async fn unknown_operation_is_rejected() {
        let host = PairedProviderHost::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        let error = host
            .run_op("not-a-real-op", &Map::new(), &tx)
            .await
            .expect_err("unknown op");
        assert!(error.contains("Unsupported provider operation"));
    }

    #[tokio::test]
    async fn stop_unknown_session_is_idempotent() {
        let host = PairedProviderHost::new();
        let params = Map::from_iter([("sessionId".to_string(), json!("missing"))]);
        let result = host.stop_session(&params).await.expect("stop");
        assert_eq!(result["stopped"], json!(false));
    }

    #[tokio::test]
    async fn dispatch_correlates_provider_op_results_and_errors() {
        let host = Arc::new(PairedProviderHost::new());
        let (tx, mut rx) = mpsc::unbounded_channel();
        host.dispatch(
            Some(json!("list-1")),
            "list-models".to_string(),
            Map::from_iter([("providerType".to_string(), json!("codex"))]),
            tx.clone(),
        );
        let response = rx.recv().await.expect("provider op response");
        assert_eq!(response["type"], json!("provider.op-response"));
        assert_eq!(response["payload"]["requestId"], json!("list-1"));
        assert!(response["payload"]["result"].is_array());
        assert!(response["payload"].get("error").is_none());

        host.dispatch(Some(json!(42)), "not-a-real-op".to_string(), Map::new(), tx);
        let response = rx.recv().await.expect("provider op error response");
        assert_eq!(response["type"], json!("provider.op-response"));
        assert_eq!(response["payload"]["requestId"], json!(42));
        assert!(response["payload"].get("result").is_none());
        assert!(
            response["payload"]["error"]
                .as_str()
                .expect("error text")
                .contains("Unsupported provider operation")
        );
    }

    #[tokio::test]
    async fn session_operations_validate_fields_before_spawning() {
        let host = PairedProviderHost::new();
        let (tx, _rx) = mpsc::unbounded_channel();
        let empty = Map::new();
        assert_eq!(
            host.start_session(&empty, &tx)
                .await
                .expect_err("session id"),
            "start-session requires sessionId"
        );
        assert_eq!(
            host.send_turn(&empty, &tx)
                .await
                .expect_err("send session id"),
            "send-turn requires sessionId"
        );
        let missing_session = Map::from_iter([("sessionId".to_string(), json!("missing"))]);
        assert_eq!(
            host.send_turn(&missing_session, &tx)
                .await
                .expect_err("message"),
            "send-turn requires a message"
        );
        let with_message = Map::from_iter([
            ("sessionId".to_string(), json!("missing")),
            ("message".to_string(), json!("hello")),
        ]);
        assert_eq!(
            host.send_turn(&with_message, &tx)
                .await
                .expect_err("unknown session"),
            "Provider session not found: missing"
        );
        assert_eq!(
            host.stop_session(&empty)
                .await
                .expect_err("stop session id"),
            "stop-session requires sessionId"
        );
    }
}
