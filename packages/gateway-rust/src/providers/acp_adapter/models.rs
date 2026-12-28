//! Discover the choices offered by this agent in a disposable, tool-free ACP session.
//! Nothing here writes a user's selected model or sends an agent a prompt.
use super::{AcpAdapter, AcpTransport, acp, acp_probe_timeout_ms};
use crate::providers::acp_provider::{
    ACP_PROBE_CLOSE_TIMEOUT_MS, TransportError, effort_config, model_config, select_values,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::{
    sync::Mutex,
    time::{Instant, timeout, timeout_at},
};

#[derive(Default)]
pub(super) struct Catalogue {
    generation: AtomicU64,
    // Concurrent picker requests share one discovery process. A reset during a
    // probe invalidates its result even if the child has not yet exited.
    cached: Mutex<(u64, Vec<Value>)>,
}

impl Catalogue {
    pub(super) fn reset(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

impl AcpAdapter {
    pub(super) async fn discover_models(&self) -> Result<Vec<Value>, String> {
        self.provider.ensure_local()?;
        let mut cached = self.models.cached.lock().await;
        if let Some(account) = &self.account {
            account.verify()?;
        }
        let generation = self.models.generation.load(Ordering::Acquire);
        if cached.0 == generation && !cached.1.is_empty() {
            return Ok(cached.1.clone());
        }
        let (mut transport, _events, initialized) = self
            .spawn_initialized()
            .await
            .map_err(|_| "Could not initialize ACP model discovery")?;
        let result = discover(
            &mut transport,
            self.provider_type(),
            &initialized,
            self.account.is_some(),
        )
        .await;
        transport.shutdown().await;
        // The account can be deleted or its directory replaced while the
        // agent is answering. Do not publish or cache results from a stale lease.
        if let Some(account) = &self.account {
            account.verify()?;
        }
        if generation != self.models.generation.load(Ordering::Acquire) {
            return Err("Provider changed during ACP model discovery".into());
        }
        match result {
            Ok(models) if !models.is_empty() => {
                *cached = (generation, models.clone());
                Ok(models)
            }
            // Neither empty results nor built-in fallbacks can pin the picker after login.
            Ok(_) => Ok(fallback(self.provider_type())),
            Err(TransportError::Rpc(error))
                if error.code == -32000
                    || error
                        .message
                        .to_lowercase()
                        .contains("authentication required") =>
            {
                Err("Authentication required for ACP model discovery".into())
            }
            Err(_) => {
                let models = fallback(self.provider_type());
                if models.is_empty() {
                    Err("ACP model discovery failed".into())
                } else {
                    Ok(models)
                }
            }
        }
    }
}

async fn discover(
    transport: &mut AcpTransport,
    kind: &str,
    initialized: &Value,
    private: bool,
) -> Result<Vec<Value>, TransportError> {
    let (session, created) = open_probe_session(transport, private).await?;
    let deadline = Instant::now() + Duration::from_millis(acp_probe_timeout_ms());
    let models = advertised(transport, kind, &session, &created, deadline).await;
    close_probe_session(transport, initialized, session).await;
    Ok(models)
}

/// Providers without a CLI status command can establish sign-in by opening a
/// tool-free session. Only explicit authentication failures establish sign-out.
pub(super) async fn probe_session_auth(
    transport: &mut AcpTransport,
    initialized: &Value,
    private: bool,
) -> Option<bool> {
    match open_probe_session(transport, private).await {
        Ok((session, _)) => {
            close_probe_session(transport, initialized, session).await;
            Some(true)
        }
        Err(TransportError::Rpc(error)) => {
            let message = error.message.trim().to_ascii_lowercase();
            let requires_auth = error.code == -32000
                || matches!(
                    message.as_str(),
                    "authentication required" | "not authenticated"
                )
                || message.contains("not logged in")
                || message.contains("login required")
                || message.contains("credentials are not configured");
            requires_auth.then_some(false)
        }
        Err(_) => None,
    }
}

async fn open_probe_session(
    transport: &mut AcpTransport,
    private: bool,
) -> Result<(String, Value), TransportError> {
    let cwd = if private {
        std::path::PathBuf::from(crate::providers::account_process::WORKSPACE)
    } else {
        std::env::current_dir().map_err(|_| TransportError::Io("No working directory".into()))?
    };
    let created = timeout(
        Duration::from_millis(acp_probe_timeout_ms()),
        transport.request_typed(acp::NewSessionRequest::new(cwd)),
    )
    .await
    .map_err(|_| TransportError::Timeout("ACP model discovery timed out".into()))??;
    let session = created["sessionId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| TransportError::Io("ACP model discovery returned no session".into()))?
        .to_owned();
    Ok((session, created))
}

async fn close_probe_session(transport: &mut AcpTransport, initialized: &Value, session: String) {
    if let Some(close) = initialized["agentCapabilities"]["sessionCapabilities"].get("close")
        && (close.is_object() || close == true)
    {
        let _ = timeout(
            Duration::from_millis(ACP_PROBE_CLOSE_TIMEOUT_MS),
            transport.request_typed(acp::CloseSessionRequest::new(session)),
        )
        .await;
    }
}

fn with_description(mut value: Value, entry: &Value) -> Value {
    if let Some(description) = entry["description"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        value["description"] = json!(description);
    }
    value
}

fn efforts(options: &Value) -> Vec<Value> {
    effort_config(options)
        .into_iter()
        .flat_map(select_values)
        .map(|(id, entry)| with_description(json!({"reasoningEffort": id}), entry))
        .collect()
}

fn model(id: &str, entry: &Value, is_default: bool, efforts: &[Value]) -> Value {
    let name = entry["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    let mut model = with_description(json!({"id":id,"name":name,"isDefault":is_default}), entry);
    if !efforts.is_empty() {
        model["reasoningEffortSupported"] = json!(true);
        model["supportedReasoningEfforts"] = json!(efforts);
    }
    model
}

fn variants(state: &Value) -> HashMap<&str, Vec<Value>> {
    let mut by_model: HashMap<&str, Vec<Value>> = HashMap::new();
    for variant in state["availableModels"].as_array().into_iter().flatten() {
        if let Some((id, effort)) = variant["modelId"]
            .as_str()
            .and_then(|id| id.strip_suffix(']'))
            .and_then(|id| id.split_once('['))
            && !id.is_empty()
            && !effort.is_empty()
            && !effort.contains(']')
        {
            by_model
                .entry(id)
                .or_default()
                .push(with_description(json!({"reasoningEffort":effort}), variant));
        }
    }
    by_model
}

async fn advertised(
    transport: &mut AcpTransport,
    kind: &str,
    session: &str,
    created: &Value,
    deadline: Instant,
) -> Vec<Value> {
    let state = &created["models"];
    let options = &created["configOptions"];
    let current_efforts = efforts(options);
    let Some(config) = model_config(options) else {
        return state["availableModels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                let id = entry["modelId"].as_str()?.trim();
                let current = state["currentModelId"] == id;
                (!id.is_empty()).then(|| {
                    model(
                        id,
                        entry,
                        current,
                        if current { &current_efforts } else { &[] },
                    )
                })
            })
            .collect();
    };
    let codex = if kind == "codex" {
        variants(state)
    } else {
        HashMap::new()
    };
    let mut models = Vec::new();
    for (id, entry) in select_values(config) {
        let current = config["currentValue"].as_str().map(str::trim) == Some(id);
        let mut supported = if current {
            current_efforts.clone()
        } else {
            Vec::new()
        };
        if supported.is_empty()
            && let Some(efforts) = codex.get(id)
        {
            supported.clone_from(efforts);
        }
        // A selected model's efforts do not describe the other models. All
        // extra requests share a single deadline, including unresponsive agents.
        if !current
            && supported.is_empty()
            && Instant::now() < deadline
            && let Some(config_id) = config["id"].as_str()
            && let Ok(Ok(reply)) = timeout_at(
                deadline,
                transport.request_typed(acp::SetSessionConfigOptionRequest::new(
                    session.to_owned(),
                    config_id.to_owned(),
                    id,
                )),
            )
            .await
            && model_config(&reply["configOptions"])
                .is_some_and(|o| o["currentValue"].as_str().map(str::trim) == Some(id))
        {
            supported = efforts(&reply["configOptions"]);
        }
        models.push(model(id, entry, current, &supported));
    }
    models
}

fn fallback(kind: &str) -> Vec<Value> {
    let (entries, levels): (&[(&str, &str, &str)], &[&str]) = match kind {
        "codex" => (
            &[("gpt-5-codex", "GPT-5 Codex", "Codex default coding model")],
            &["minimal", "low", "medium", "high", "xhigh"],
        ),
        "claude-code" => (
            &[
                ("default", "Default", "Claude Code default model selection"),
                (
                    "fable",
                    "Fable",
                    "Claude Fable alias for the top-tier Mythos-class model",
                ),
                (
                    "sonnet",
                    "Sonnet",
                    "Claude Sonnet alias for day-to-day coding",
                ),
                (
                    "opus",
                    "Opus",
                    "Claude Opus alias for the most capable model",
                ),
                (
                    "haiku",
                    "Haiku",
                    "Claude Haiku alias for faster lightweight tasks",
                ),
                ("opusplan", "Opus Plan", "Planning-focused Claude alias"),
            ],
            &["low", "medium", "high", "xhigh", "max"],
        ),
        _ => return Vec::new(),
    };
    let supported: Vec<_> = levels
        .iter()
        .map(|effort| json!({"reasoningEffort":effort}))
        .collect();
    entries
        .iter()
        .enumerate()
        .map(|(index, (id, name, description))| {
            model(
                id,
                &json!({"name":name,"description":description}),
                index == 0,
                &supported,
            )
        })
        .collect()
}

impl AcpAdapter {
    pub(crate) async fn read_vibe_usage(&self) -> Result<Value, String> {
        const FAILED: &str = "Could not read Mistral Vibe usage";
        if self.account.is_none() || self.provider.config.provider_type != "mistral-vibe" {
            return Err(FAILED.into());
        }
        let (mut transport, _events, initialized) =
            self.spawn_initialized().await.map_err(|_| FAILED)?;
        let result = async {
            let (session, _) = open_probe_session(&mut transport, true)
                .await
                .map_err(|_| FAILED)?;
            let response = timeout(
                Duration::from_millis(acp_probe_timeout_ms()),
                transport.request("_account/read", json!({"sessionId":session})),
            )
            .await;
            close_probe_session(&mut transport, &initialized, session).await;
            response.map_err(|_| FAILED)?.map_err(|_| FAILED)
        }
        .await;
        transport.shutdown().await;
        result.map_err(str::to_owned)
    }
}
