//! Native port of `packages/gateway/src/tools/thread-tools.ts`.
//!
//! `thread.control` is the single control surface for agent threads: list/get/
//! create/create_many/update/delete, running them (start/send/stop/interrupt/
//! approve), activity history, and pull-request publication.
//!
//! The TS tool is a thin adapter over the gateway's thread service, provider
//! registry, run engine, git service and GitHub App service. Every one of those
//! is a host port here: the adapter owns only argument validation, permission
//! checks, the call sequence and the operator-facing wording.
use super::{
    core_io::HostError,
    core_jait::JaitPort,
    validate::{ToolInput, validate_tool_input},
};
use crate::services::calendar::js_text;
use crate::services::thread_defaults::{
    SessionTurnSelection, StoredTurnSelection, effective_model, effective_provider_id,
    effective_reasoning_effort, normalize_reasoning_effort, session_turn_selection_differs,
    turn_provider_changed,
};
use serde_json::{Map, Value, json};
use std::sync::{Arc, LazyLock};

pub(crate) const NAME: &str = "thread.control";

pub fn metadata() -> &'static Value {
    static DATA: LazyLock<Value> =
        LazyLock::new(|| serde_json::from_str(include_str!("thread-tools-metadata.json")).unwrap());
    &DATA
}

fn read_metadata() -> &'static Value {
    static DATA: LazyLock<Value> = LazyLock::new(|| {
        let mut definition = metadata().clone();
        let properties = &metadata()["parameters"]["properties"];
        definition["description"] =
            json!("List your threads or read a thread and its recent activity.");
        definition["parameters"]["properties"] = json!({
            "action": {
                "type": "string",
                "description": "Action: list, get, activities.",
                "enum": ["list", "get", "activities"],
            },
            "sessionId": {"type": "string", "description": "Optional session filter for list."},
            "threadId": properties["threadId"],
            "limit": properties["limit"],
        });
        definition
    });
    &DATA
}

pub(crate) fn native_metadata(control_available: bool) -> &'static Value {
    static WITH_CONTROL: LazyLock<Value> = LazyLock::new(|| {
        let mut definition = metadata().clone();
        definition["description"] = json!(
            "List, create, start or drive your threads; stop or interrupt running turns; publish completed work as a pull request."
        );
        definition
    });
    if control_available {
        &WITH_CONTROL
    } else {
        read_metadata()
    }
}

/// `PREVIEW_MAX_ITEMS` from `list-preview.ts`.
const PREVIEW_MAX_ITEMS: usize = 8;

fn fail(message: impl Into<String>) -> Value {
    json!({"ok":false,"message":message.into()})
}

fn fail_with_data(message: impl Into<String>, data: Value) -> Value {
    json!({"ok":false,"message":message.into(),"data":data})
}

fn success_with_data(message: impl Into<String>, data: Value) -> Value {
    json!({"ok":true,"message":message.into(),"data":data})
}

fn str_of(value: &Value) -> String {
    js_text(value).trim().to_string()
}

/// `normalizePrompt(message, prompt)` prefers a non-empty prompt.
fn normalize_prompt(message: &Value, prompt: &Value) -> Option<String> {
    let value = prompt
        .as_str()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| message.as_str())?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn prompt_of(input: &Value) -> Option<String> {
    normalize_prompt(&input["message"], &input["prompt"])
}

/// `ellipsizeText`: collapse whitespace, clamp to `max_chars` with an ellipsis.
fn ellipsize_text(value: &str, max_chars: usize) -> String {
    let clean = value.split_whitespace().collect::<Vec<_>>().join(" ");
    if max_chars == 0 {
        return String::new();
    }
    if clean.chars().count() <= max_chars {
        return clean;
    }
    let kept: String = clean.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

/// `formatEllipsedList`: cap the lines and note how many were dropped.
fn format_ellipsed_list(lines: &[String], max_items: usize) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let shown = lines.len().min(max_items);
    let hidden = lines.len() - shown;
    let mut parts: Vec<String> = lines[..shown].to_vec();
    if hidden > 0 {
        parts.push(format!("… (+{hidden} more)"));
    }
    parts.join("\n")
}

/// `getAccessibleThread`: missing threads and other users' threads read as
/// absent, so the caller cannot tell the two apart.
async fn accessible_thread<C: Send + Sync>(
    port: &JaitPort<C>,
    thread_id: &str,
    user_id: &str,
    host: &C,
) -> Option<Value> {
    let thread = (*port)("getById", vec![json!(thread_id)], host)
        .await
        .ok()
        .flatten()?;
    if thread.is_null() {
        return None;
    }
    let owner = &thread["userId"];
    if owner.is_null() || owner == &json!(user_id) {
        Some(thread)
    } else {
        None
    }
}

/// 'normalizeThreadProviderId': trim, lowercase, and map the two provider
/// aliases the tool has always accepted.
fn normalize_thread_provider_id(value: &Value) -> Option<String> {
    // TS: non-string values normalize to null (absent), never to "null".
    let value = value.as_str()?;
    match value.trim().to_lowercase().as_str() {
        "" => None,
        "openai" => Some("codex".into()),
        "anthropic" => Some("claude-code".into()),
        other => Some(other.into()),
    }
}

/// The stored selection of a thread as the tool's host port reports it.
fn stored_selection(thread: &Value) -> StoredTurnSelection<'_> {
    StoredTurnSelection {
        provider_id: thread["providerId"].as_str(),
        model: thread["model"].as_str(),
        reasoning_effort: thread["reasoningEffort"].as_str(),
    }
}

// -- Per-turn selection (session-turn fields, same as chat/thread HTTP) --
// Chat and thread are both sessions: a start/send turn may carry
// providerId/model/reasoningEffort. Absent fields keep the
// thread's stored selection; a different selection continues the SAME
// thread on a fresh provider session (saved history replayed by the run
// engine's start path), preserving its persona agent link, working
// directory, branch and activities -- exactly like picking a new provider
// for the next message in a chat after the old one ran out of quota.
#[allow(clippy::field_reassign_with_default)]
fn turn_selection_from_input(input: &Value) -> SessionTurnSelection {
    let mut selection = SessionTurnSelection::default();
    selection.provider_id = normalize_thread_provider_id(&input["providerId"]);
    if let Some(model) = input["model"].as_str() {
        let model = model.trim();
        selection.model = Some(if model.is_empty() {
            None
        } else {
            Some(model.into())
        });
    }
    // Presence is keyed, not valued: an explicit 'null' is the provider
    // default marker, while an absent key keeps the stored effort.
    if input
        .as_object()
        .is_some_and(|object| object.contains_key("reasoningEffort"))
    {
        selection.reasoning_effort = Some(normalize_reasoning_effort(&input["reasoningEffort"]));
    }
    selection
}

/// Outcome of applying a turn's requested selection to a thread.
enum TurnSwitch {
    Unchanged(Value),
    Changed(Value),
    Refused(String),
}

/// Add registry-backed scheduled preflight to an existing provider resolver.
/// The identity callback must read authenticated host state, not tool input.
type AuthenticatedUser<C> = Arc<dyn Fn(&C) -> Option<String> + Send + Sync>;

pub fn with_scheduled_provider_preflight<C: Send + Sync + 'static>(
    resolver: JaitPort<C>,
    registry: crate::providers::registry::ProviderRegistry,
    authenticated_user: AuthenticatedUser<C>,
) -> JaitPort<C> {
    Arc::new(move |method, args, host| {
        let resolver = resolver.clone();
        let registry = registry.clone();
        let authenticated_user = authenticated_user.clone();
        Box::pin(async move {
            if method != "preflightScheduled" {
                return resolver(method, args, host).await;
            }
            let Some(user) = authenticated_user(host).filter(|id| !id.trim().is_empty()) else {
                return Ok(Some(fail(
                    "Scheduled provider preflight requires an authenticated user.",
                )));
            };
            let Some(id) = args
                .first()
                .and_then(|arg| arg["providerId"].as_str())
                .filter(|id| !id.is_empty())
            else {
                return Ok(Some(fail(
                    "Scheduled provider preflight requires a provider.",
                )));
            };
            Ok(Some(registry.scheduled_preflight(id, &user).await))
        })
    })
}

/// Add Auto routing to an existing provider resolver (TS `autoThread` in
/// `thread-tools.ts`, delegating to `routeAuto`). The recorded-Auto gate
/// stays in `auto_thread_provider`; this bridge owns only the call into
/// `auto_provider::route` with the thread context: the authenticated user,
/// their settings API keys and Jait backend (TS reads
/// `userService.getSettings(userId)`, falling back to the tool context),
/// `nativeOnly` for non-gateway execution nodes, and the thread backend
/// (default OpenAI). Paired dispatch stays with the chat route, matching
/// TS, whose thread path passes no remote adapter. Routing failures fail
/// closed as `{error}` values; the adapter turns them into the
/// operator-facing Auto message.
pub fn with_auto_thread_provider<C: Send + Sync + 'static>(
    resolver: JaitPort<C>,
    runtime: Arc<crate::providers::registry_runtime::RegistryRuntime>,
    usage: Option<crate::services::provider_usage::ProviderUsageService>,
    settings_db: Option<crate::db::worker::DatabaseWorker>,
) -> JaitPort<C> {
    use crate::services::jait_models::JaitBackend;
    use std::collections::HashMap;
    Arc::new(move |method, args, host| {
        let resolver = resolver.clone();
        let runtime = runtime.clone();
        let usage = usage.clone();
        let settings_db = settings_db.clone();
        Box::pin(async move {
            if method != "autoThread" {
                return resolver(method, args, host).await;
            }
            let arg = args.into_iter().next().unwrap_or(Value::Null);
            let context = &arg["context"];
            let owner = context["userId"]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let Some(owner) = owner else {
                return Ok(Some(
                    json!({"error": "Auto provider routing is unavailable on this gateway."}),
                ));
            };
            let task = arg["task"].as_str().unwrap_or_default().to_string();
            // TS `autoThread`: settings come from the user service
            // (`getSettings(userId)`), with the tool context only as the
            // fallback when no settings store is wired or the load fails.
            let stored = match &settings_db {
                Some(db) => {
                    let owner_id = owner.clone();
                    db.run(move |connection| {
                        let settings = crate::services::users::UserService::new(connection)
                            .get_settings(&owner_id)?;
                        Ok((
                            settings
                                .api_keys
                                .into_iter()
                                .collect::<HashMap<String, String>>(),
                            settings.jait_backend,
                        ))
                    })
                    .await
                    .ok()
                }
                None => None,
            };
            let (keys, thread_backend) = match stored {
                Some((keys, backend)) => (
                    keys,
                    Some(JaitBackend::parse(&backend).unwrap_or(JaitBackend::OpenAi)),
                ),
                None => {
                    let keys: HashMap<String, String> = context["apiKeys"]
                        .as_object()
                        .map(|object| {
                            object
                                .iter()
                                .filter_map(|(key, value)| {
                                    value.as_str().map(|text| (key.clone(), text.to_string()))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let backend = Some(
                        context["jaitBackend"]
                            .as_str()
                            .and_then(JaitBackend::parse)
                            .unwrap_or(JaitBackend::OpenAi),
                    );
                    (keys, backend)
                }
            };
            let native_only = context["executionNodeId"]
                .as_str()
                .is_some_and(|node| !node.is_empty() && node != "gateway");
            let request = crate::runtime::auto_provider::Request {
                owner: &owner,
                keys: &keys,
                task: &task,
                native_only,
                thread_backend,
                paired: None,
                conversation: None,
                signal: None,
                usage: usage.clone(),
            };
            let routed = tokio::time::timeout(
                std::time::Duration::from_secs(90),
                crate::runtime::auto_provider::route(&runtime, request),
            )
            .await;
            match routed {
                Ok(Ok(choice)) => {
                    let mut selected = json!({"providerId": choice.provider, "model": choice.model, "providerLabel": choice.provider_label});
                    if let Some(backend) = choice.backend {
                        selected["jaitBackend"] = json!(backend);
                    }
                    Ok(Some(selected))
                }
                Ok(Err(message)) => Ok(Some(json!({"error": message}))),
                Err(_) => Ok(Some(
                    json!({"error": "Auto selection timed out. Retry or select a provider manually."}),
                )),
            }
        })
    })
}

pub struct ThreadTools<C> {
    /// `deps.threadService`
    pub threads: JaitPort<C>,
    /// `deps.providerRegistry`
    pub providers: Option<JaitPort<C>>,
    /// `deps.agentControl` — halt state for autonomous agents.
    pub agent_control: Option<JaitPort<C>>,
    /// The run engine behind `startThread` / waiting for completion.
    pub runner: Option<JaitPort<C>>,
    /// `gitService`
    pub git: Option<JaitPort<C>>,
    /// `deps.agentGithubAppService`
    pub agent_github: Option<JaitPort<C>>,
}

impl<C: Send + Sync> ThreadTools<C> {
    pub async fn execute(&self, input: &Value, context: &Value, host: &C) -> Value {
        let input = {
            let mut validated = ToolInput::new(input);
            let validation = validate_tool_input(&metadata()["parameters"], &mut validated)
                .expect("static thread.control schema");
            if !validation.valid {
                return fail(format!(
                    "Input validation failed: {}",
                    validation
                        .errors
                        .iter()
                        .map(|s| String::from_utf16_lossy(&s.0))
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            }
            validated.value()
        };
        match self.dispatch(&input, context, host).await {
            Ok(value) => value,
            Err(HostError::Error(message)) => fail(format!("thread.control failed: {message}")),
            Err(HostError::Thrown(_)) => fail("thread.control failed"),
        }
    }

    async fn dispatch(&self, input: &Value, context: &Value, host: &C) -> Result<Value, HostError> {
        let user_id = context["userId"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .unwrap_or("system")
            .to_string();
        let action = str_of(&input["action"]);

        // Creating or driving threads is refused while agents are halted.
        if matches!(action.as_str(), "create" | "create_many" | "start" | "send")
            && self.is_halted(&user_id, host).await?
        {
            let state = self
                .optional_call(&self.agent_control, "getState", vec![json!(user_id)], host)
                .await?
                .unwrap_or(Value::Null);
            let message = match state["error"].as_str() {
                Some(error) if !error.is_empty() => error.to_string(),
                _ => "Autonomous agents are halted. Resume agents to continue.".to_string(),
            };
            let mut body = Map::new();
            body.insert("error".into(), json!(message));
            body.insert("halted".into(), json!(true));
            body.insert("action".into(), json!(action));
            return Ok(fail_with_data(message, Value::Object(body)));
        }

        // Saved-team agents may not open relay/helper threads of their own.
        if matches!(action.as_str(), "create" | "create_many") {
            let caller_id = context["threadId"]
                .as_str()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .or_else(|| {
                    context["sessionId"]
                        .as_str()
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                })
                .unwrap_or_default();
            if !caller_id.is_empty() {
                let caller = (*self.threads)("getById", vec![json!(caller_id)], host)
                    .await?
                    .unwrap_or(Value::Null);
                if !caller["personaAgentId"].is_null() && caller["userId"] == json!(user_id) {
                    return Ok(fail(
                        "Saved-team agents coordinate new work through addressed team.chat assignments. Post results directly; do not create relay/helper threads.",
                    ));
                }
            }
        }

        match action.as_str() {
            "list" => self.list(input, &user_id, host).await,
            "get" => self.get(input, &user_id, host).await,
            "create" => self.create(input, context, &user_id, host).await,
            "create_many" => self.create_many(input, context, &user_id, host).await,
            "update" => self.update(input, &user_id, host).await,
            "delete" => self.delete(input, &user_id, host).await,
            "start" => self.start(input, context, &user_id, host).await,
            "send" => self.send(input, context, &user_id, host).await,
            "stop" => self.stop(input, &user_id, host).await,
            "interrupt" => self.interrupt(input, &user_id, host).await,
            "approve" => self.approve(input, &user_id, host).await,
            "activities" => self.activities(input, &user_id, host).await,
            "create_pr" => self.create_pr(input, context, &user_id, host).await,
            _ => Ok(fail(format!("Unsupported action: {action}"))),
        }
    }

    async fn is_halted(&self, user_id: &str, host: &C) -> Result<bool, HostError> {
        let halted = self
            .optional_call(&self.agent_control, "isHalted", vec![json!(user_id)], host)
            .await?;
        Ok(matches!(halted, Some(Value::Bool(true))))
    }

    async fn list(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let threads = (*self.threads)(
            "list",
            vec![json!({"userId": user_id, "sessionId": input["sessionId"]})],
            host,
        )
        .await?
        .unwrap_or(json!([]));
        let threads: Vec<Value> = threads
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter(|t| t["userId"].is_null() || t["userId"] == json!(user_id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let lines: Vec<String> = threads
            .iter()
            .map(|t| {
                let id: String = str_of(&t["id"]).chars().take(8).collect();
                let model = match str_of(&t["model"]) {
                    model if model.is_empty() => String::new(),
                    model => format!(" · {model}"),
                };
                let created = match str_of(&t["createdAt"]) {
                    created if created.is_empty() => String::new(),
                    created => format!(" · {created}"),
                };
                format!(
                    "• [{id} · {}] {}{model}{created}",
                    str_of(&t["kind"]),
                    str_of(&t["status"])
                )
            })
            .collect();
        let message = if lines.is_empty() {
            format!("{} thread(s).", threads.len())
        } else {
            format!(
                "{} thread(s):\n{}",
                threads.len(),
                format_ellipsed_list(&lines, PREVIEW_MAX_ITEMS)
            )
        };
        Ok(success_with_data(message, json!({ "threads": threads })))
    }

    async fn get(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("get requires `threadId`."));
        }
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        Ok(success_with_data(
            "Thread loaded",
            json!({ "thread": thread }),
        ))
    }

    /// Shared front half of `create` / `create_many`: resolve the provider that
    /// the thread will run on, exactly one thread spec at a time.
    async fn resolve_provider(
        &self,
        context: &Value,
        provider_id: &Value,
        session_id: &Value,
        host: &C,
    ) -> Result<Result<String, Value>, HostError> {
        let mut selection_context = context.clone();
        if let Some(session) = session_id.as_str().map(str::trim).filter(|s| !s.is_empty())
            && let Some(object) = selection_context.as_object_mut()
        {
            object.insert("sessionId".to_string(), json!(session));
        }
        let resolved = self
            .optional_call(
                &self.providers,
                "resolve",
                vec![json!({"providerId": provider_id, "context": selection_context})],
                host,
            )
            .await?
            .unwrap_or(Value::Null);
        let resolved_id = resolved["providerId"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        if resolved_id.is_empty() {
            let message = match resolved["error"].as_str() {
                Some(error) if !error.is_empty() => error.to_string(),
                _ => "Unable to resolve a provider for this thread.".to_string(),
            };
            return Ok(Err(fail(message)));
        }
        Ok(Ok(resolved_id))
    }

    /// Mirrors `autoThread`: route only when the recorded selection is Auto,
    /// the caller did not pin a provider/model or another session, and the host
    /// has an authenticated user. The host owns Auto's account/device checks.
    async fn auto_thread_provider(
        &self,
        context: &Value,
        prompt: &str,
        provider_id: &Value,
        model: &Value,
        session_id: &Value,
        host: &C,
    ) -> Result<Result<Option<Value>, Value>, HostError> {
        let requested = normalize_thread_provider_id(provider_id);
        if requested.as_deref().is_some_and(|id| id != "auto") {
            return Ok(Ok(None));
        }
        if model.as_str().is_some_and(|value| !value.trim().is_empty()) {
            return Ok(Ok(None));
        }
        if context["userId"]
            .as_str()
            .is_none_or(|value| value.trim().is_empty())
        {
            return Ok(Ok(None));
        }
        let target_session = session_id.as_str().map(str::trim).unwrap_or_default();
        if !target_session.is_empty()
            && context["sessionId"].as_str().map(str::trim) != Some(target_session)
        {
            return Ok(Ok(None));
        }
        let mut selection_context = context.clone();
        if !target_session.is_empty()
            && let Some(object) = selection_context.as_object_mut()
        {
            object.insert("sessionId".to_string(), json!(target_session));
        }
        let recorded = self
            .call(
                &self.threads,
                "defaults",
                vec![json!(&selection_context)],
                host,
            )
            .await?
            .unwrap_or(Value::Null);
        if normalize_thread_provider_id(&recorded["providerId"]).as_deref() != Some("auto") {
            return Ok(Ok(None));
        }
        let routed = self
            .optional_call(
                &self.providers,
                "autoThread",
                vec![json!({
                    "task": prompt,
                    "providerId": provider_id,
                    "model": model,
                    "sessionId": session_id,
                    "context": selection_context,
                })],
                host,
            )
            .await?
            .unwrap_or(Value::Null);
        let selected_id = routed["providerId"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        if selected_id.is_none() {
            let message = match routed["error"].as_str() {
                Some(error) if !error.trim().is_empty() => error.trim().to_string(),
                _ => "Auto provider routing is unavailable on this gateway.".to_string(),
            };
            return Ok(Err(fail(message)));
        }
        let mut selected = routed;
        selected["providerId"] = json!(selected_id.unwrap_or_default());
        Ok(Ok(Some(selected)))
    }

    // The provider host must check registration, availability and, when supported,
    // model listing. Missing or malformed host responses fail closed.
    async fn preflight_scheduled_providers(
        &self,
        context: &Value,
        provider_ids: &[String],
        host: &C,
    ) -> Result<Option<Value>, HostError> {
        if context["requestedBy"] != "scheduler" {
            return Ok(None);
        }
        let mut checked = std::collections::HashSet::new();
        for provider_id in provider_ids {
            if !checked.insert(provider_id) {
                continue;
            }
            let result = self
                .optional_call(
                    &self.providers,
                    "preflightScheduled",
                    vec![json!({"providerId": provider_id, "context": context})],
                    host,
                )
                .await?;
            match result {
                Some(result) if result["ok"] == true => {}
                Some(result) if result["ok"] == false && result["message"].is_string() => {
                    return Ok(Some(result));
                }
                _ => {
                    return Ok(Some(fail(format!(
                        "Provider '{}' scheduled job preflight is unavailable.",
                        provider_id
                    ))));
                }
            }
        }
        Ok(None)
    }

    /// Fields shared by `create` and every `create_many` spec.
    async fn create_one(
        &self,
        context: &Value,
        user_id: &str,
        spec: &Value,
        prompt: &str,
        provider_id: &str,
        automatic_model: Option<&str>,
        host: &C,
    ) -> Result<Value, HostError> {
        let defaults = self
            .call(&self.threads, "defaults", vec![json!(context)], host)
            .await?
            .unwrap_or(Value::Null);
        let title = match spec["title"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string()
        {
            title if !title.is_empty() => title,
            _ => {
                let generated = self
                    .call(
                        &self.threads,
                        "generateTitle",
                        vec![json!(prompt), json!("New Thread")],
                        host,
                    )
                    .await?
                    .unwrap_or(Value::Null);
                match generated.as_str().unwrap_or_default().trim().to_string() {
                    generated if !generated.is_empty() => generated,
                    _ => "New Thread".to_string(),
                }
            }
        };
        let model = if spec["model"].is_null() {
            automatic_model
                .filter(|model| !model.trim().is_empty())
                .map(|model| json!(model))
                .unwrap_or_else(|| defaults["model"].clone())
        } else {
            spec["model"].clone()
        };
        let thread = (*self.threads)(
            "create",
            vec![json!({
                "userId": user_id,
                "personaAgentId": spec["personaAgentId"],
                "sessionId": spec["sessionId"],
                "title": title,
                "providerId": provider_id,
                "model": model,
                "reasoningEffort": defaults["reasoningEffort"],
                // Anything other than an explicit delivery thread is a
                // delegation thread.
                "kind": if str_of(&spec["kind"]) == "delivery" { "delivery" } else { "delegation" },
                "workingDirectory": spec["workingDirectory"],
                "skillIds": spec["skillIds"],
                "branch": spec["branch"],
            })],
            host,
        )
        .await?
        .unwrap_or(Value::Null);
        Ok(thread)
    }

    async fn create(
        &self,
        input: &Value,
        context: &Value,
        user_id: &str,
        host: &C,
    ) -> Result<Value, HostError> {
        let Some(prompt) = prompt_of(input) else {
            return Ok(fail("create requires non-empty `prompt`."));
        };
        let automatic = match self
            .auto_thread_provider(
                context,
                &prompt,
                &input["providerId"],
                &input["model"],
                &input["sessionId"],
                host,
            )
            .await?
        {
            Ok(automatic) => automatic,
            Err(error) => return Ok(error),
        };
        let requested_provider = automatic
            .as_ref()
            .and_then(|selected| selected["providerId"].as_str())
            .map(|id| json!(id))
            .unwrap_or_else(|| input["providerId"].clone());
        let automatic_model = automatic
            .as_ref()
            .and_then(|selected| selected["model"].as_str())
            .map(str::to_owned);
        let provider_id = match self
            .resolve_provider(context, &requested_provider, &input["sessionId"], host)
            .await?
        {
            Ok(provider_id) => provider_id,
            Err(error) => return Ok(error),
        };
        let persona_agent_id = input["personaAgentId"].as_str().unwrap_or_default();
        if !persona_agent_id.is_empty() {
            let agent = self
                .call(
                    &self.threads,
                    "getPersonaAgent",
                    vec![json!(persona_agent_id), json!(user_id)],
                    host,
                )
                .await?;
            if agent.is_none_or(|agent| agent.is_null()) {
                return Ok(fail("Agent profile not found."));
            }
        }
        if let Some(error) = self
            .preflight_scheduled_providers(context, std::slice::from_ref(&provider_id), host)
            .await?
        {
            return Ok(error);
        }
        let thread = self
            .create_one(
                context,
                user_id,
                input,
                &prompt,
                &provider_id,
                automatic_model.as_deref(),
                host,
            )
            .await?;

        if !self.truthy_field(input, "start") {
            self.call(
                &self.threads,
                "addActivity",
                vec![
                    thread["id"].clone(),
                    json!("message"),
                    json!(prompt.chars().take(500).collect::<String>()),
                    json!({"role": "user", "content": prompt}),
                ],
                host,
            )
            .await?;
            return Ok(success_with_data(
                "Thread created",
                json!({ "thread": thread }),
            ));
        }

        let started = self
            .start_thread(context, &thread, input, &prompt, host)
            .await?;
        if matches!(started["ok"], Value::Bool(true)) {
            let thread = if started["thread"].is_null() {
                thread
            } else {
                started["thread"].clone()
            };
            return Ok(success_with_data(
                "Thread created and started",
                json!({ "thread": thread }),
            ));
        }
        let message = str_of(&started["message"]);
        Ok(fail_with_data(
            format!("Thread created but failed to start: {message}"),
            json!({ "thread": thread }),
        ))
    }

    async fn create_many(
        &self,
        input: &Value,
        context: &Value,
        user_id: &str,
        host: &C,
    ) -> Result<Value, HostError> {
        let specs: Vec<Value> = input["threads"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|spec| spec.is_object())
            .collect();
        if specs.is_empty() {
            return Ok(fail("create_many requires non-empty `threads`."));
        }

        // Check all prompts before asking Auto to route any thread.
        let mut prompted = Vec::with_capacity(specs.len());
        for spec in specs {
            let prompt = normalize_prompt(&spec["message"], &spec["prompt"])
                .or_else(|| normalize_prompt(&input["message"], &input["prompt"]));
            let Some(prompt) = prompt else {
                return Ok(fail(format!(
                    "create_many requires non-empty prompt for thread '{}'.",
                    str_of(&spec["title"])
                )));
            };
            prompted.push((spec, prompt));
        }

        let mut validated = Vec::with_capacity(prompted.len());
        for (mut spec, prompt) in prompted {
            let requested_provider = if spec["providerId"].is_null() {
                &input["providerId"]
            } else {
                &spec["providerId"]
            };
            let requested_model = if spec["model"].is_null() {
                &input["model"]
            } else {
                &spec["model"]
            };
            let requested_session = if spec["sessionId"].is_null() {
                &input["sessionId"]
            } else {
                &spec["sessionId"]
            };
            let automatic = match self
                .auto_thread_provider(
                    context,
                    &prompt,
                    requested_provider,
                    requested_model,
                    requested_session,
                    host,
                )
                .await?
            {
                Ok(automatic) => automatic,
                Err(error) => return Ok(error),
            };
            if let Some(selected) = automatic {
                if let Some(id) = selected["providerId"].as_str() {
                    spec["providerId"] = json!(id);
                }
                if let Some(model) = selected["model"]
                    .as_str()
                    .filter(|model| !model.trim().is_empty())
                {
                    spec["model"] = json!(model);
                }
            }
            // Batch-level fields provide defaults for each thread.
            for field in [
                "model",
                "providerId",
                "sessionId",
                "kind",
                "workingDirectory",
                "branch",
            ] {
                if spec[field].is_null() && !input[field].is_null() {
                    spec[field] = input[field].clone();
                }
            }
            if spec["workingDirectory"].is_null() && context["projectRoot"].is_string() {
                spec["workingDirectory"] = context["projectRoot"].clone();
            }
            validated.push((spec, prompt));
        }
        if let Some((spec, _)) = validated.iter().find(|(spec, _)| {
            spec["model"]
                .as_str()
                .is_none_or(|model| model.trim().is_empty())
        }) {
            return Ok(fail(format!(
                "create_many requires an explicit model for thread '{}'. Autonomous work never picks a provider or model: ask the user which provider and model to use, then pass both explicitly.",
                str_of(&spec["title"])
            )));
        }

        let mut resolved = Vec::with_capacity(validated.len());
        for (spec, prompt) in validated {
            let provider_id = match self
                .resolve_provider(context, &spec["providerId"], &spec["sessionId"], host)
                .await?
            {
                Ok(provider_id) => provider_id,
                Err(error) => return Ok(error),
            };
            resolved.push((spec, prompt, provider_id));
        }
        let provider_ids: Vec<String> = resolved.iter().map(|(_, _, id)| id.clone()).collect();
        if let Some(error) = self
            .preflight_scheduled_providers(context, &provider_ids, host)
            .await?
        {
            return Ok(error);
        }
        let mut created: Vec<Value> = Vec::new();
        let failures: Vec<Value> = Vec::new();
        for (spec, prompt, provider_id) in resolved {
            let thread = self
                .create_one(context, user_id, &spec, &prompt, &provider_id, None, host)
                .await?;
            created.push(json!({"thread": thread, "spec": spec, "prompt": prompt}));
        }

        // `start` is the batch default; `detach` threads run unsupervised.
        let should_start = self.truthy_field(input, "start");
        let wait = self.truthy_field(input, "wait");
        let mut failed_starts = 0usize;
        let mut terminal_failures = 0usize;
        if should_start {
            for entry in &mut created {
                let thread = entry["thread"].clone();
                let prompt = str_of(&entry["prompt"]);
                let started = self
                    .start_thread(context, &thread, input, &prompt, host)
                    .await?;
                if !matches!(started["ok"], Value::Bool(true)) {
                    failed_starts += 1;
                    continue;
                }
                if wait {
                    let finished = self
                        .optional_call(
                            &self.runner,
                            "waitForTerminal",
                            vec![json!({
                                "threadId": thread["id"],
                                "timeoutMinutes": input["timeoutMinutes"],
                            })],
                            host,
                        )
                        .await?
                        .unwrap_or(Value::Null);
                    if completed_ok(&finished) {
                        entry["thread"] = finished["thread"].clone();
                    } else {
                        terminal_failures += 1;
                    }
                } else if !started["thread"].is_null() {
                    entry["thread"] = started["thread"].clone();
                }
            }
        }

        let created_lines: Vec<String> = created
            .iter()
            .map(|entry| {
                format!(
                    "• {} [{}]",
                    ellipsize_text(&thread_title(&entry["thread"]), 60),
                    str_of(&entry["thread"]["kind"])
                )
            })
            .collect();
        let mut message = if failed_starts > 0 {
            format!(
                "Created {} thread(s), {failed_starts} failed to start.",
                created.len()
            )
        } else if terminal_failures > 0 {
            format!(
                "Created {} thread(s), {terminal_failures} did not complete successfully.",
                created.len()
            )
        } else if wait {
            format!(
                "Created {} thread(s) and waited for {} to finish.",
                created.len(),
                created.len()
            )
        } else {
            format!("Created {} thread(s).", created.len())
        };
        if !created_lines.is_empty() {
            message.push_str(&format!(
                "\nThreads:\n{}",
                format_ellipsed_list(&created_lines, PREVIEW_MAX_ITEMS)
            ));
        }
        Ok(success_with_data(
            message,
            json!({"threads": created, "failures": failures}),
        ))
    }

    async fn update(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("update requires `threadId`."));
        }
        if accessible_thread(&self.threads, &thread_id, user_id, host)
            .await
            .is_none()
        {
            return Ok(fail("Thread not found."));
        }
        let thread = (*self.threads)(
            "update",
            vec![
                json!(thread_id),
                json!({
                    "title": input["title"],
                    "model": input["model"],
                    "kind": match str_of(&input["kind"]).as_str() {
                        "delegation" => json!("delegation"),
                        "delivery" => json!("delivery"),
                        _ => Value::Null,
                    },
                    "workingDirectory": input["workingDirectory"],
                    "branch": input["branch"],
                    "prUrl": patchable_string(&input["prUrl"]),
                    "prNumber": patchable_number(&input["prNumber"]),
                    "prTitle": patchable_string(&input["prTitle"]),
                    "prBaseBranch": patchable_string(&input["prBaseBranch"]),
                    "prState": match str_of(&input["prState"]).as_str() {
                        "creating" => json!("creating"),
                        "open" => json!("open"),
                        "closed" => json!("closed"),
                        "merged" => json!("merged"),
                        _ => Value::Null,
                    },
                }),
            ],
            host,
        )
        .await?
        .unwrap_or(Value::Null);
        if thread.is_null() {
            return Ok(fail("Thread not found after update."));
        }
        Ok(success_with_data(
            "Thread updated",
            json!({ "thread": thread }),
        ))
    }

    async fn delete(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("delete requires `threadId`."));
        }
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        // Live provider sessions are stopped before the row disappears.
        let session_id = str_of(&thread["providerSessionId"]);
        if !session_id.is_empty() {
            self.optional_call(
                &self.providers,
                "stopSession",
                vec![json!(session_id), thread["providerId"].clone()],
                host,
            )
            .await?;
        }
        self.call(&self.threads, "delete", vec![thread["id"].clone()], host)
            .await?;
        Ok(success_with_data(
            "Thread deleted",
            json!({ "threadId": thread["id"] }),
        ))
    }

    /// Apply a start/send turn's requested selection to this same thread.
    /// The new provider is validated (registered, then available when the
    /// host reports availability) before anything changes: a refusal leaves
    /// the thread on its previous provider. On a switch the old provider
    /// session is retired best-effort and only the selection fields change;
    /// the persona agent link and saved activities carry over.
    async fn apply_thread_turn_selection(
        &self,
        thread: &Value,
        input: &Value,
        host: &C,
    ) -> Result<TurnSwitch, HostError> {
        let stored = stored_selection(thread);
        let selection = turn_selection_from_input(input);
        if !session_turn_selection_differs(&stored, &selection) {
            return Ok(TurnSwitch::Unchanged(thread.clone()));
        }
        let stored_provider = str_of(&thread["providerId"]);
        let provider_id = effective_provider_id(stored.provider_id, &selection)
            .unwrap_or_else(|| stored_provider.clone());
        let registered = self
            .optional_call(&self.providers, "get", vec![json!(provider_id)], host)
            .await?
            .is_some_and(|provider| !provider.is_null());
        if !registered {
            return Ok(TurnSwitch::Refused(format!(
                "Provider '{provider_id}' not found. The thread keeps its previous provider ({stored_provider})."
            )));
        }
        if let Some(availability) = self
            .optional_call(
                &self.providers,
                "checkAvailability",
                vec![json!(provider_id)],
                host,
            )
            .await?
        {
            let refused_reason = match &availability {
                Value::Bool(false) => Some("unknown reason".to_string()),
                Value::Bool(true) => None,
                Value::Object(_)
                    if availability["ok"] == false || availability["available"] == false =>
                {
                    Some(
                        availability["message"]
                            .as_str()
                            .or_else(|| availability["unavailableReason"].as_str())
                            .or_else(|| availability["reason"].as_str())
                            .unwrap_or("unknown reason")
                            .to_string(),
                    )
                }
                _ => None,
            };
            if let Some(reason) = refused_reason {
                return Ok(TurnSwitch::Refused(format!(
                    "Provider '{provider_id}' is not available: {reason}. The thread keeps its previous provider ({stored_provider})."
                )));
            }
        }
        let provider_changed = turn_provider_changed(stored.provider_id, &selection);
        let model = effective_model(stored.model, provider_changed, &selection);
        let reasoning_effort =
            effective_reasoning_effort(stored.reasoning_effort, provider_changed, &selection);
        // Retire the old provider session best-effort: after a quota failure
        // it is usually already gone.
        let old_session = str_of(&thread["providerSessionId"]);
        if !old_session.is_empty() {
            let _ = self
                .optional_call(
                    &self.providers,
                    "stopSession",
                    vec![json!(old_session), thread["providerId"].clone()],
                    host,
                )
                .await;
        }
        let patch = json!({
            "providerId": provider_id,
            "model": model,
            "reasoningEffort": reasoning_effort,
            "providerSessionId": null,
        });
        let updated = self
            .call(
                &self.threads,
                "update",
                vec![thread["id"].clone(), patch.clone()],
                host,
            )
            .await?;
        let effective = match updated {
            Some(updated) if !updated.is_null() => updated,
            _ => {
                let mut merged = thread.clone();
                if let (Some(patch), Some(merged)) = (patch.as_object(), merged.as_object_mut()) {
                    for (key, value) in patch {
                        merged.insert(key.clone(), value.clone());
                    }
                }
                merged
            }
        };
        Ok(TurnSwitch::Changed(effective))
    }

    /// Start a thread's first turn. The run engine owns the streaming, the
    /// history replay and the auto-stop/timeout policy.
    async fn start_thread(
        &self,
        context: &Value,
        thread: &Value,
        input: &Value,
        prompt: &str,
        host: &C,
    ) -> Result<Value, HostError> {
        let started = self
            .optional_call(
                &self.runner,
                "startThread",
                vec![json!({
                    "thread": thread,
                    "context": context,
                    "message": prompt,
                    "attachments": input["attachments"],
                    "detach": input["detach"],
                    "autoStopAfterTurn": input["autoStopAfterTurn"],
                    "timeoutMinutes": input["timeoutMinutes"],
                })],
                host,
            )
            .await?;
        Ok(started.unwrap_or(Value::Null))
    }

    async fn start(
        &self,
        input: &Value,
        context: &Value,
        user_id: &str,
        host: &C,
    ) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("start requires `threadId`."));
        }
        let Some(prompt) = prompt_of(input) else {
            return Ok(fail("start requires non-empty `prompt`."));
        };
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        // A start may carry a new provider/model/effort pick (e.g. the
        // previous provider ran out of quota): apply it to this same thread
        // first, persona link preserved, then start on it.
        let thread = match self
            .apply_thread_turn_selection(&thread, input, host)
            .await?
        {
            TurnSwitch::Refused(error) => {
                return Ok(fail_with_data(error, json!({ "threadId": thread["id"] })));
            }
            TurnSwitch::Unchanged(thread) | TurnSwitch::Changed(thread) => thread,
        };
        let started = self
            .start_thread(context, &thread, input, &prompt, host)
            .await?;
        if matches!(started["ok"], Value::Bool(true)) {
            let thread = if started["thread"].is_null() {
                thread
            } else {
                started["thread"].clone()
            };
            return Ok(success_with_data(
                str_of(&started["message"]),
                json!({ "thread": thread }),
            ));
        }
        Ok(fail(str_of(&started["message"])))
    }

    async fn send(
        &self,
        input: &Value,
        context: &Value,
        user_id: &str,
        host: &C,
    ) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("send requires `threadId`."));
        }
        let Some(prompt) = prompt_of(input) else {
            return Ok(fail("send requires non-empty `prompt`."));
        };
        let Some(current_thread) =
            accessible_thread(&self.threads, &thread_id, user_id, host).await
        else {
            return Ok(fail("Thread not found."));
        };
        // Like a chat follow-up, a send may pick a new provider/model/effort/
        // runtime (e.g. after the old provider ran out of quota): continue
        // this same thread -- persona agent link preserved -- on a fresh
        // session with saved-history replay. A live running session cannot
        // switch mid-turn, so refuse without mutating.
        let selection = turn_selection_from_input(input);
        if session_turn_selection_differs(&stored_selection(&current_thread), &selection)
            && str_of(&current_thread["status"]) == "running"
            && !str_of(&current_thread["providerSessionId"]).is_empty()
        {
            return Ok(fail_with_data(
                format!(
                    "Thread is running on provider '{}'; a provider/model switch cannot reuse its live session. Stop the thread or wait for it to finish, then send again with the new selection.",
                    str_of(&current_thread["providerId"])
                ),
                json!({ "threadId": current_thread["id"] }),
            ));
        }
        let (thread, switched) = match self
            .apply_thread_turn_selection(&current_thread, input, host)
            .await?
        {
            TurnSwitch::Refused(error) => {
                return Ok(fail_with_data(
                    error,
                    json!({ "threadId": current_thread["id"] }),
                ));
            }
            TurnSwitch::Unchanged(thread) => (thread, false),
            TurnSwitch::Changed(thread) => (thread, true),
        };
        let session_id = str_of(&thread["providerSessionId"]);
        if switched || session_id.is_empty() {
            // No live session to reuse (stopped/failed thread, or a selection
            // switch retired it): restart through the normal start path,
            // which replays the saved history.
            let mut restart_input = input.clone();
            if let Some(object) = restart_input.as_object_mut() {
                object.insert("detach".into(), json!(true));
            }
            let restarted = self
                .start_thread(context, &thread, &restart_input, &prompt, host)
                .await?;
            return Ok(if matches!(restarted["ok"], Value::Bool(true)) {
                success_with_data("Turn sent", json!({ "threadId": thread["id"] }))
            } else {
                fail_with_data(
                    str_of(&restarted["message"]),
                    json!({ "threadId": thread["id"] }),
                )
            });
        }
        let provider_ok = self
            .optional_call(
                &self.providers,
                "get",
                vec![thread["providerId"].clone()],
                host,
            )
            .await?
            .is_some_and(|provider| !provider.is_null());
        if !provider_ok {
            return Ok(fail(format!(
                "Provider '{}' not found",
                str_of(&thread["providerId"])
            )));
        }
        self.call(
            &self.threads,
            "update",
            vec![
                thread["id"].clone(),
                json!({"status": "running", "error": null, "completedAt": null}),
            ],
            host,
        )
        .await?;
        self.optional_call(
            &self.providers,
            "sendTurn",
            vec![
                json!(session_id),
                json!(prompt),
                input["attachments"].clone(),
                json!({"context": context, "threadId": thread["id"]}),
            ],
            host,
        )
        .await?;
        self.call(
            &self.threads,
            "addActivity",
            vec![
                thread["id"].clone(),
                json!("message"),
                json!(prompt.chars().take(50).collect::<String>()),
                json!({"role": "user", "content": prompt}),
            ],
            host,
        )
        .await?;
        Ok(success_with_data(
            "Turn sent",
            json!({ "threadId": thread["id"] }),
        ))
    }

    async fn stop(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("stop requires `threadId`."));
        }
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        let session_id = str_of(&thread["providerSessionId"]);
        if !session_id.is_empty() {
            self.optional_call(
                &self.providers,
                "stopSession",
                vec![json!(session_id), thread["providerId"].clone()],
                host,
            )
            .await?;
        }
        self.call(
            &self.threads,
            "markInterrupted",
            vec![thread["id"].clone()],
            host,
        )
        .await?;
        let updated = self
            .call(&self.threads, "getById", vec![thread["id"].clone()], host)
            .await?
            .filter(|updated| !updated.is_null())
            .unwrap_or(thread);
        Ok(success_with_data(
            "Thread stopped",
            json!({ "thread": updated }),
        ))
    }

    async fn interrupt(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("interrupt requires `threadId`."));
        }
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        let session_id = str_of(&thread["providerSessionId"]);
        if session_id.is_empty() {
            return Ok(fail("Thread has no active session."));
        }
        let provider_ok = self
            .optional_call(
                &self.providers,
                "get",
                vec![thread["providerId"].clone()],
                host,
            )
            .await?
            .is_some_and(|provider| !provider.is_null());
        if !provider_ok {
            return Ok(fail(format!(
                "Provider '{}' not found",
                str_of(&thread["providerId"])
            )));
        }
        self.optional_call(
            &self.providers,
            "interruptTurn",
            vec![json!(session_id), thread["providerId"].clone()],
            host,
        )
        .await?;
        Ok(success_with_data(
            "Thread turn interrupted",
            json!({ "threadId": thread["id"] }),
        ))
    }

    async fn approve(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("approve requires `threadId`."));
        }
        let request_id = str_of(&input["requestId"]);
        if request_id.is_empty() {
            return Ok(fail("approve requires `requestId`."));
        }
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        let session_id = str_of(&thread["providerSessionId"]);
        if session_id.is_empty() {
            return Ok(fail("Thread has no active session."));
        }
        let provider_ok = self
            .optional_call(
                &self.providers,
                "get",
                vec![thread["providerId"].clone()],
                host,
            )
            .await?
            .is_some_and(|provider| !provider.is_null());
        if !provider_ok {
            return Ok(fail(format!(
                "Provider '{}' not found",
                str_of(&thread["providerId"])
            )));
        }
        self.optional_call(
            &self.providers,
            "respondToApproval",
            vec![
                json!(session_id),
                json!(request_id),
                input["approve"].clone(),
                thread["providerId"].clone(),
            ],
            host,
        )
        .await?;
        Ok(success_with_data(
            "Approval response sent",
            json!({ "threadId": thread["id"] }),
        ))
    }

    async fn activities(&self, input: &Value, user_id: &str, host: &C) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        if thread_id.is_empty() {
            return Ok(fail("activities requires `threadId`."));
        }
        let Some(thread) = accessible_thread(&self.threads, &thread_id, user_id, host).await else {
            return Ok(fail("Thread not found."));
        };
        let limit = match input["limit"].as_f64() {
            Some(limit) if limit < 1.0 => json!(1),
            Some(limit) if limit > 500.0 => json!(500),
            Some(_) => input["limit"].clone(),
            None => json!(100),
        };
        let Some(activities) =
            (*self.threads)("getActivities", vec![thread["id"].clone(), limit], host).await?
        else {
            return Ok(fail("Thread not found."));
        };
        let activities = activities.as_array().cloned().unwrap_or_default();
        let lines: Vec<String> = activities
            .iter()
            .map(|activity| {
                format!(
                    "• [{}] {}",
                    str_of(&activity["kind"]),
                    ellipsize_text(&str_of(&activity["summary"]), 100)
                )
            })
            .collect();
        let message = if lines.is_empty() {
            "0 activities.".into()
        } else {
            format!(
                "{} activit{}:\n{}",
                activities.len(),
                if activities.len() == 1 { "y" } else { "ies" },
                format_ellipsed_list(&lines, PREVIEW_MAX_ITEMS)
            )
        };
        Ok(success_with_data(
            message,
            json!({ "activities": activities, "threadId": thread["id"] }),
        ))
    }

    async fn create_pr(
        &self,
        input: &Value,
        context: &Value,
        user_id: &str,
        host: &C,
    ) -> Result<Value, HostError> {
        let thread_id = str_of(&input["threadId"]);
        let mut thread = Value::Null;
        if !thread_id.is_empty() {
            match accessible_thread(&self.threads, &thread_id, user_id, host).await {
                Some(found) => thread = found,
                None => return Ok(fail("Thread not found.")),
            }
            if str_of(&thread["status"]) != "completed" {
                return Ok(fail(
                    "Thread must be completed before creating a pull request.",
                ));
            }
            if str_of(&thread["kind"]) == "delegation" {
                return Ok(fail("Delegation threads do not support PR creation."));
            }
        }
        let cwd = {
            // Absent/null cwd falls back to the thread's working directory
            // (JS text conversion would read it as the string "null").
            let explicit = input["cwd"]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty());
            match explicit {
                Some(value) => value.to_owned(),
                None => thread["workingDirectory"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            }
        };
        if cwd.is_empty() {
            return Ok(fail(
                "create_pr requires `cwd` or a thread with `workingDirectory`.",
            ));
        }
        let action = match str_of(&input["gitAction"]).as_str() {
            "commit" => "commit".to_string(),
            "commit_push" => "commit_push".to_string(),
            _ => "commit_push_pr".to_string(),
        };

        // Agents publish under their own GitHub App identity, never a personal
        // credential, and only from their assigned worktree.
        let mut github_token = Value::Null;
        if thread.is_object() {
            let caller = {
                let caller_id = {
                    let context_thread = str_of(&context["threadId"]);
                    if context_thread.is_empty() {
                        str_of(&context["sessionId"])
                    } else {
                        context_thread
                    }
                };
                if caller_id.is_empty() {
                    Value::Null
                } else {
                    (*self.threads)("getById", vec![json!(caller_id)], host)
                        .await?
                        .unwrap_or(Value::Null)
                }
            };
            // Only saved-agent threads publish under a GitHub App identity
            // (TS parity); owner threads run the git action directly.
            if thread["personaAgentId"]
                .as_str()
                .is_some_and(|id| !id.trim().is_empty())
            {
                if input["cwd"]
                    .as_str()
                    .is_some_and(|value| !value.trim().is_empty())
                    && input["cwd"].as_str() != thread["workingDirectory"].as_str()
                {
                    return Ok(fail(
                        "Agent publishing must use its assigned thread working directory.",
                    ));
                }
                let caller_agent = caller["personaAgentId"].as_str().unwrap_or_default();
                if !caller_agent.is_empty() && caller_agent != str_of(&thread["personaAgentId"]) {
                    return Ok(fail(
                        "Agents must publish through their own GitHub App identity.",
                    ));
                }
                if self.agent_github.is_none() {
                    return Ok(fail(
                        "Agent GitHub App service unavailable; personal credentials cannot substitute.",
                    ));
                }
                github_token = self
                    .optional_call(
                        &self.agent_github,
                        "mintInstallationToken",
                        vec![
                            json!(user_id),
                            thread["personaAgentId"].clone(),
                            thread["id"].clone(),
                        ],
                        host,
                    )
                    .await?
                    .unwrap_or(Value::Null);
                if github_token.is_null() || str_of(&github_token).is_empty() {
                    return Ok(fail(
                        "Agent GitHub App token unavailable; personal credentials cannot substitute.",
                    ));
                }
            }
        }
        if self.git.is_none() {
            return Ok(fail("Git service unavailable on this gateway."));
        }

        let result = self
            .optional_call(
                &self.git,
                "runStackedAction",
                vec![json!({
                    "cwd": cwd,
                    "action": action,
                    "commitMessage": match str_of(&input["commitMessage"]) {
                        message if message.is_empty() => Value::Null,
                        message => json!(message),
                    },
                    "featureBranch": input["featureBranch"] == json!(true),
                    "baseBranch": input["baseBranch"],
                    "githubToken": github_token,
                })],
                host,
            )
            .await?
            .unwrap_or(Value::Null);
        let pr_url = {
            let url = result["pr"]["url"].as_str().unwrap_or_default();
            if url.is_empty() {
                result["push"]["createPrUrl"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            } else {
                url.to_owned()
            }
        };

        let pr_base_branch = {
            let base = null_if_absent(&result["pr"]["baseBranch"]);
            if base.is_null() {
                input["baseBranch"].clone()
            } else {
                base
            }
        };

        let mut updated_thread = Value::Null;
        if thread.is_object() {
            updated_thread = self
                .call(
                    &self.threads,
                    "update",
                    vec![
                        thread["id"].clone(),
                        json!({
                            "branch": null_if_absent(&result["push"]["branch"]),
                            "prUrl": null_if_absent(&result["pr"]["url"]),
                            "prNumber": null_if_absent(&result["pr"]["number"]),
                            "prTitle": null_if_absent(&result["pr"]["title"]),
                            "prBaseBranch": pr_base_branch,
                            "prState": match str_of(&result["pr"]["status"]).as_str() {
                                "created" | "opened_existing" => json!("open"),
                                _ => Value::Null,
                            },
                        }),
                    ],
                    host,
                )
                .await?
                .unwrap_or(Value::Null);
            if !pr_url.is_empty() {
                let summary = if result["pr"]["url"].as_str().unwrap_or_default().is_empty() {
                    format!("Open pull request: {pr_url}")
                } else {
                    format!("Pull request created: {pr_url}")
                };
                self.call(
                    &self.threads,
                    "addActivity",
                    vec![
                        thread["id"].clone(),
                        json!("activity"),
                        json!(summary),
                        json!({"action": action, "prUrl": pr_url, "result": result}),
                    ],
                    host,
                )
                .await?;
            }
        }

        let message = if !result["pr"]["url"].as_str().unwrap_or_default().is_empty() {
            format!(
                "Pull request ready: {}",
                result["pr"]["url"].as_str().unwrap_or_default()
            )
        } else if !pr_url.is_empty() {
            format!("Create pull request here: {pr_url}")
        } else {
            "Git action completed, but no pull request link is available.".to_string()
        };
        Ok(success_with_data(
            message,
            json!({
                "action": action,
                "prUrl": if pr_url.is_empty() { Value::Null } else { json!(pr_url) },
                "result": result,
                "thread": updated_thread,
            }),
        ))
    }

    fn truthy_field(&self, input: &Value, field: &str) -> bool {
        crate::services::calendar::truthy(&input[field])
    }

    /// Required port (e.g. `deps.threadService`): the TS code calls it directly.
    async fn call(
        &self,
        port: &JaitPort<C>,
        method: &str,
        args: Vec<Value>,
        host: &C,
    ) -> Result<Option<Value>, HostError> {
        (*port)(method, args, host).await
    }

    async fn optional_call(
        &self,
        port: &Option<JaitPort<C>>,
        method: &str,
        args: Vec<Value>,
        host: &C,
    ) -> Result<Option<Value>, HostError> {
        match port {
            Some(port) => (*port)(method, args, host).await,
            None => Ok(None),
        }
    }
}

fn thread_title(thread: &Value) -> String {
    match str_of(&thread["title"]) {
        title if title.is_empty() => "Untitled".to_string(),
        title => title,
    }
}

/// `undefined` (absent) and `null` are distinct in the TS update patch, so an
/// absent key is left out and an explicit `null` clears the column.
fn patchable_string(value: &Value) -> Value {
    match value {
        Value::String(_) => value.clone(),
        Value::Null => Value::Null,
        _ => Value::Null,
    }
}

fn patchable_number(value: &Value) -> Value {
    match value {
        Value::Number(_) => value.clone(),
        Value::Null => Value::Null,
        _ => Value::Null,
    }
}

fn null_if_absent(value: &Value) -> Value {
    if value.is_null() {
        Value::Null
    } else {
        value.clone()
    }
}

fn completed_ok(finished: &Value) -> bool {
    matches!(
        str_of(&finished["status"]).as_str(),
        "completed" | "complete"
    )
}

#[cfg(test)]
mod batch_validation_tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Host {
        calls: Mutex<Vec<String>>,
    }

    fn tools() -> ThreadTools<Host> {
        let threads: JaitPort<Host> = Arc::new(|method, _, host| {
            Box::pin(async move {
                host.calls.lock().unwrap().push(format!("threads.{method}"));
                Ok(Some(json!({"id":"created"})))
            })
        });
        let providers: JaitPort<Host> = Arc::new(|method, args, host| {
            Box::pin(async move {
                host.calls
                    .lock()
                    .unwrap()
                    .push(format!("providers.{method}"));
                let id = &args[0]["providerId"];
                Ok(Some(if id == "bad" {
                    json!({"error":"provider unavailable"})
                } else {
                    json!({"providerId": id})
                }))
            })
        });
        ThreadTools {
            threads,
            providers: Some(providers),
            agent_control: None,
            runner: None,
            git: None,
            agent_github: None,
        }
    }

    #[tokio::test]
    async fn activity_reads_use_the_reference_limits_and_return_the_thread_id() {
        let mut tools = tools();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = requests.clone();
        tools.threads = Arc::new(move |method, args, _| {
            let seen = seen.clone();
            Box::pin(async move {
                match method {
                    "getById" => Ok(Some(json!({"id":"thread","userId":"alice"}))),
                    "getActivities" => {
                        seen.lock().unwrap().push(args);
                        Ok(Some(json!([])))
                    }
                    _ => panic!("unexpected thread method {method}"),
                }
            })
        });
        let host = Host::default();
        let context = json!({"userId":"alice"});
        for limit in [Value::Null, json!(0), json!(501), json!(37)] {
            let mut input = json!({"action":"activities","threadId":"thread"});
            if !limit.is_null() {
                input["limit"] = limit;
            }
            let result = tools.execute(&input, &context, &host).await;
            assert_eq!(result["ok"], true);
            assert_eq!(result["message"], "0 activities.");
            assert_eq!(result["data"], json!({"activities":[],"threadId":"thread"}));
        }
        let foreign = tools
            .execute(
                &json!({"action":"activities","threadId":"thread"}),
                &json!({"userId":"other"}),
                &host,
            )
            .await;
        assert_eq!(foreign["message"], "Thread not found.");
        let expected = [100, 1, 500, 37].map(|limit| vec![json!("thread"), json!(limit)]);
        assert_eq!(requests.lock().unwrap().as_slice(), expected.as_slice());
    }

    #[tokio::test]
    async fn registry_preflight_bridge_uses_host_identity() {
        use crate::providers::registry::{ProviderAdapter, ProviderRegistry};
        use futures_util::future::BoxFuture;
        struct Provider;
        impl ProviderAdapter for Provider {
            fn id(&self) -> &str {
                "p"
            }
            fn owner_user_id(&self) -> Option<&str> {
                Some("alice")
            }
            fn info(&self) -> Value {
                json!({})
            }
            fn check_availability(&self) -> BoxFuture<'static, Result<(), String>> {
                Box::pin(async { Ok(()) })
            }
        }
        let registry = ProviderRegistry::default();
        registry.register(Arc::new(Provider));
        let host = Host::default();
        let resolver: JaitPort<Host> =
            Arc::new(|_, _, _| Box::pin(async { Ok(Some(json!({"providerId":"p"}))) }));
        let port = with_scheduled_provider_preflight(
            resolver.clone(),
            registry.clone(),
            Arc::new(|_| Some("bob".into())),
        );
        let result = port(
            "preflightScheduled",
            vec![json!({"providerId":"p", "context":{"userId":"alice"}})],
            &host,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result["ok"], false);
        let port = with_scheduled_provider_preflight(
            resolver,
            registry,
            Arc::new(|_| Some("alice".into())),
        );
        assert_eq!(
            port("preflightScheduled", vec![json!({"providerId":"p"})], &host)
                .await
                .unwrap()
                .unwrap()["ok"],
            true
        );
        assert_eq!(
            port("resolve", vec![], &host).await.unwrap().unwrap()["providerId"],
            "p"
        );
    }

    #[tokio::test]
    async fn auto_thread_bridge_fails_closed_without_user_or_system_one() {
        use crate::providers::model_fetchers::{ModelFetchers, SystemCatalogueHttp};
        use crate::providers::registry::ProviderRegistry;
        use crate::providers::registry_runtime::{RegistryRuntime, gateway_snapshot};
        use crate::routes::providers::SettingsStore;
        use crate::services::jait_models::JaitModelsConfig;

        struct StubSettings;
        impl SettingsStore for StubSettings {}

        let registry = ProviderRegistry::default();
        let runtime = Arc::new(RegistryRuntime {
            snapshot: gateway_snapshot(registry.clone()),
            registry,
            settings: Arc::new(StubSettings),
            fetchers: ModelFetchers::new(
                Arc::new(SystemCatalogueHttp::with_client(reqwest::Client::new())),
                None,
            ),
            config: JaitModelsConfig::default(),
        });
        let host = Host::default();
        let resolver: JaitPort<Host> =
            Arc::new(|_, _, _| Box::pin(async { Ok(Some(json!({"providerId":"fallback"}))) }));
        let port = with_auto_thread_provider(resolver, runtime, None, None);

        // Non-Auto methods still delegate to the wrapped resolver.
        assert_eq!(
            port("resolve", vec![], &host).await.unwrap().unwrap()["providerId"],
            "fallback"
        );
        // No authenticated user in the thread context: fail closed here
        // instead of routing for an empty owner.
        let anonymous = port(
            "autoThread",
            vec![json!({"task":"work","context":{}})],
            &host,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(anonymous["providerId"], Value::Null);
        assert!(anonymous["error"].as_str().unwrap().contains("unavailable"));
        // Authenticated but unconfigured: routing refuses before any
        // catalog or decision call, and the bridge surfaces its message.
        let unconfigured = port(
            "autoThread",
            vec![json!({"task":"work","context":{"userId":"alice","apiKeys":{}}})],
            &host,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(unconfigured["providerId"], Value::Null);
        let message = unconfigured["error"].as_str().unwrap();
        assert!(
            message.contains("Auto requires a System One model")
                || message.contains("Auto found no available models")
                || message.contains("System One could not choose"),
            "unexpected Auto failure: {message}"
        );
    }

    #[tokio::test]
    async fn scheduled_batch_preflights_distinct_providers_before_creation() {
        let host = Host::default();
        let mut tools = tools();
        tools.providers = Some(Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                let id = args[0]["providerId"].as_str().unwrap();
                host.calls.lock().unwrap().push(format!("{method}:{id}"));
                Ok(Some(if method == "resolve" {
                    json!({"providerId":id})
                } else if id == "bad" {
                    json!({"ok":false,"message":"preflight failed"})
                } else {
                    json!({"ok":true})
                }))
            })
        }));
        let input = json!({"threads":[
            {"prompt":"a","model":"m","providerId":"p"},
            {"prompt":"b","model":"m","providerId":"p"},
            {"prompt":"c","model":"m","providerId":"bad"}
        ]});
        let result = tools
            .create_many(&input, &json!({"requestedBy":"scheduler"}), "u", &host)
            .await
            .unwrap();
        assert_eq!(result["message"], "preflight failed");
        let calls = host.calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .filter(|c| *c == "preflightScheduled:p")
                .count(),
            1
        );
        assert!(!calls.iter().any(|c| c.starts_with("threads.")));
    }

    #[tokio::test]
    async fn scheduled_create_fails_closed_on_missing_preflight_response() {
        let host = Host::default();
        let result = tools()
            .create(
                &json!({"prompt":"work","providerId":"p"}),
                &json!({"requestedBy":"scheduler"}),
                "u",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], false);
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("preflight is unavailable")
        );
        assert!(
            !host
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|c| c.starts_with("threads."))
        );
    }

    #[tokio::test]
    async fn saved_team_caller_uses_session_id_when_thread_id_is_absent() {
        let host = Host::default();
        let mut tools = tools();
        tools.threads = Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                host.calls
                    .lock()
                    .unwrap()
                    .push(format!("{method}:{}", args.first().unwrap_or(&Value::Null)));
                if method == "getById" && args.first().and_then(Value::as_str) == Some("session") {
                    Ok(Some(json!({"userId":"alice", "personaAgentId":"agent"})))
                } else {
                    Ok(Some(json!({})))
                }
            })
        });
        let result = tools
            .dispatch(
                &json!({"action":"create", "prompt":"work", "providerId":"p"}),
                &json!({"userId":"alice", "sessionId":"session"}),
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], false);
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("Saved-team agents")
        );
        assert!(
            !host
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call.starts_with("create:"))
        );
    }

    #[tokio::test]
    async fn missing_user_id_defaults_to_system() {
        let host = Host::default();
        let mut tools = tools();
        tools.threads = Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                if method == "create" {
                    host.calls
                        .lock()
                        .unwrap()
                        .push(args[0]["userId"].as_str().unwrap().to_string());
                }
                Ok(Some(json!({"id":"created"})))
            })
        });
        tools
            .dispatch(
                &json!({"action":"create", "prompt":"work", "providerId":"p"}),
                &json!({}),
                &host,
            )
            .await
            .unwrap();
        assert!(
            host.calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call == "system")
        );
    }

    #[tokio::test]
    async fn absent_title_and_runtime_use_creation_defaults() {
        let host = Host::default();
        let mut tools = tools();
        tools.threads = Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                match method {
                    "defaults" => Ok(Some(json!({}))),
                    "generateTitle" => Ok(Some(json!("Generated"))),
                    "create" => {
                        host.calls.lock().unwrap().push(args[0].to_string());
                        Ok(Some(json!({"id":"created"})))
                    }
                    _ => Ok(Some(json!({}))),
                }
            })
        });
        tools
            .create(
                &json!({"prompt":"work", "providerId":"p"}),
                &json!({}),
                "u",
                &host,
            )
            .await
            .unwrap();
        let calls = host.calls.lock().unwrap();
        let created: Value =
            serde_json::from_str(calls.iter().find(|s| s.starts_with('{')).unwrap()).unwrap();
        assert_eq!(created["title"], "Generated");
        assert!(created.get("runtimeMode").is_none());
    }

    #[tokio::test]
    async fn create_without_persona_does_not_query_persona() {
        let host = Host::default();
        let input = json!({"prompt":"work", "providerId":"p"});
        let result = tools()
            .create(&input, &json!({}), "u", &host)
            .await
            .unwrap();
        assert_eq!(result["ok"], true);
        assert!(
            !host
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call == "threads.getPersonaAgent")
        );
    }

    #[tokio::test]
    async fn provider_resolution_uses_selected_session_override() {
        let host = Host::default();
        let mut tools = tools();
        tools.providers = Some(Arc::new(|_, args, host: &Host| {
            Box::pin(async move {
                host.calls.lock().unwrap().push(
                    args[0]["context"]["sessionId"]
                        .as_str()
                        .unwrap()
                        .to_string(),
                );
                Ok(Some(json!({"providerId":"p"})))
            })
        }));
        let result = tools
            .resolve_provider(
                &json!({"sessionId":"original"}),
                &Value::Null,
                &json!(" chosen "),
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result.unwrap(), "p");
        assert_eq!(*host.calls.lock().unwrap(), vec!["chosen"]);
    }

    #[tokio::test]
    async fn batch_delegation_inherits_project_unless_directory_is_supplied() {
        let host = Host::default();
        let mut tools = tools();
        tools.threads = Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                if method == "create" {
                    assert_eq!(args[0]["kind"], "delegation");
                    host.calls
                        .lock()
                        .unwrap()
                        .push(str_of(&args[0]["workingDirectory"]));
                    return Ok(Some(json!({"id":args[0]["title"]})));
                }
                Ok(Some(json!({})))
            })
        });
        let mut input = json!({"model":"m", "providerId":"p", "prompt":"shared", "threads":[
            {"title":"first"},
            {"title":"second", "workingDirectory":"/project/worker"}
        ]});
        for expected in ["/project", "/project/batch"] {
            let result = tools
                .create_many(&input, &json!({"projectRoot":"/project"}), "u", &host)
                .await
                .unwrap();
            assert_eq!(result["ok"], true, "{result}");
            let mut calls = host.calls.lock().unwrap();
            assert_eq!(&calls[calls.len() - 2..], &[expected, "/project/worker"]);
            calls.clear();
            input["workingDirectory"] = json!("/project/batch");
        }
    }

    #[tokio::test]
    async fn missing_later_prompt_does_not_create_or_resolve() {
        let host = Host::default();
        let input = json!({"threads":[
            {"title":"first", "prompt":"one", "model":"m"},
            {"title":"second", "model":"m"}
        ]});
        let result = tools()
            .create_many(&input, &json!({}), "u", &host)
            .await
            .unwrap();
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("non-empty prompt for thread 'second'")
        );
        assert!(host.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn prompt_normalization_prefers_prompt_and_rejects_non_strings() {
        assert_eq!(
            normalize_prompt(&json!("message"), &json!(" prompt ")),
            Some("prompt".to_string())
        );
        assert_eq!(normalize_prompt(&Value::Null, &json!(42)), None);
    }

    #[tokio::test]
    async fn invalid_later_model_does_not_create_or_resolve() {
        let host = Host::default();
        let input = json!({"threads":[
            {"title":"first", "prompt":"one", "model":"m", "providerId":"p"},
            {"title":"second", "prompt":"two", "model":"  ", "providerId":"p"}
        ]});
        let result = tools()
            .create_many(&input, &json!({}), "u", &host)
            .await
            .unwrap();
        assert_eq!(result["ok"], false);
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("explicit model for thread 'second'")
        );
        assert!(host.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn later_provider_failure_does_not_create_threads() {
        let host = Host::default();
        let input = json!({"model":"m", "prompt":"shared", "threads":[
            {"title":"first", "providerId":"p"},
            {"title":"second", "providerId":"bad"}
        ]});
        let result = tools()
            .create_many(&input, &json!({}), "u", &host)
            .await
            .unwrap();
        assert_eq!(result["message"], "provider unavailable");
        assert_eq!(
            *host.calls.lock().unwrap(),
            vec!["providers.resolve", "providers.resolve"]
        );
    }

    #[allow(clippy::type_complexity)]
    fn switch_fixture(
        thread: Value,
        provider_found: bool,
    ) -> (
        ThreadTools<Host>,
        Arc<Mutex<Value>>,
        Arc<Mutex<Vec<String>>>,
        Arc<Mutex<Value>>,
    ) {
        let thread_state = Arc::new(Mutex::new(thread));
        let stopped = Arc::new(Mutex::new(Vec::<String>::new()));
        let started_thread = Arc::new(Mutex::new(Value::Null));
        let mut tools = tools();
        let state = thread_state.clone();
        tools.threads = Arc::new(move |method, args, host: &Host| {
            let state = state.clone();
            Box::pin(async move {
                host.calls.lock().unwrap().push(format!("threads.{method}"));
                match method {
                    "getById" => Ok(Some(state.lock().unwrap().clone())),
                    "update" => {
                        let mut thread = state.lock().unwrap();
                        for (key, value) in args[1].as_object().cloned().unwrap_or_default() {
                            thread[key] = value;
                        }
                        Ok(Some(thread.clone()))
                    }
                    _ => Ok(Some(json!({}))),
                }
            })
        });
        let stopped_sessions = stopped.clone();
        tools.providers = Some(Arc::new(move |method, args, host: &Host| {
            let stopped_sessions = stopped_sessions.clone();
            Box::pin(async move {
                host.calls
                    .lock()
                    .unwrap()
                    .push(format!("providers.{method}"));
                match method {
                    "get" if provider_found => Ok(Some(json!({ "id": args[0] }))),
                    "get" => Ok(Some(Value::Null)),
                    "checkAvailability" => Ok(Some(json!(true))),
                    "stopSession" => {
                        stopped_sessions
                            .lock()
                            .unwrap()
                            .push(args[0].as_str().unwrap_or_default().to_string());
                        Ok(Some(json!(true)))
                    }
                    _ => Ok(Some(json!(true))),
                }
            })
        }));
        let started = started_thread.clone();
        tools.runner = Some(Arc::new(move |method, args, host: &Host| {
            let started = started.clone();
            Box::pin(async move {
                host.calls.lock().unwrap().push(format!("runner.{method}"));
                if method == "startThread" {
                    *started.lock().unwrap() = args[0]["thread"].clone();
                    Ok(Some(json!({
                        "ok": true,
                        "message": "started",
                        "thread": args[0]["thread"],
                    })))
                } else {
                    Ok(Some(json!(true)))
                }
            })
        }));
        (tools, thread_state, stopped, started_thread)
    }

    fn switch_thread(status: &str) -> Value {
        json!({
            "id": "t1",
            "userId": "alice",
            "title": "Fix parser",
            "kind": "delivery",
            "providerId": "codex",
            "model": "old-model",
            "reasoningEffort": "high",
            "runtimeMode": "supervised",
            "personaAgentId": "agent-1",
            "status": status,
            "providerSessionId": "dead-codex-session",
            "workingDirectory": "/tmp"
        })
    }

    #[tokio::test]
    async fn send_with_new_provider_continues_the_same_persona_thread() {
        let host = Host::default();
        let (tools, thread_state, stopped, started_thread) =
            switch_fixture(switch_thread("error"), true);
        let result = tools
            .send(
                &json!({
                    "action": "send",
                    "threadId": "t1",
                    "message": "Continue please",
                    "providerId": "claude-code",
                    "model": "new-model"
                }),
                &json!({ "userId": "alice" }),
                "alice",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["message"], "Turn sent");
        assert_eq!(
            *stopped.lock().unwrap(),
            vec!["dead-codex-session".to_string()]
        );
        let started = started_thread.lock().unwrap().clone();
        assert_eq!(started["providerId"], "claude-code");
        assert_eq!(started["model"], "new-model");
        // A provider change with no effort pick clears the old provider's pin.
        assert_eq!(started["reasoningEffort"], Value::Null);
        assert_eq!(started["personaAgentId"], "agent-1");
        assert_eq!(started["providerSessionId"], Value::Null);
        let thread = thread_state.lock().unwrap().clone();
        assert_eq!(thread["providerId"], "claude-code");
        assert_eq!(thread["model"], "new-model");
    }

    #[tokio::test]
    async fn send_with_new_provider_refuses_while_running_without_mutating() {
        let host = Host::default();
        let (tools, thread_state, stopped, started_thread) =
            switch_fixture(switch_thread("running"), true);
        let result = tools
            .send(
                &json!({
                    "action": "send",
                    "threadId": "t1",
                    "message": "Continue please",
                    "providerId": "claude-code",
                    "model": "new-model"
                }),
                &json!({ "userId": "alice" }),
                "alice",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], false);
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("Stop the thread")
        );
        assert!(stopped.lock().unwrap().is_empty());
        assert_eq!(*started_thread.lock().unwrap(), Value::Null);
        assert_eq!(thread_state.lock().unwrap()["providerId"], "codex");
        assert!(
            !host
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call == "threads.update")
        );
    }

    #[tokio::test]
    async fn send_with_unknown_provider_keeps_the_previous_provider() {
        let host = Host::default();
        let (tools, thread_state, stopped, started_thread) =
            switch_fixture(switch_thread("error"), false);
        let result = tools
            .send(
                &json!({
                    "action": "send",
                    "threadId": "t1",
                    "message": "Continue please",
                    "providerId": "claude-code"
                }),
                &json!({ "userId": "alice" }),
                "alice",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], false);
        assert!(
            result["message"]
                .as_str()
                .unwrap()
                .contains("keeps its previous provider (codex)")
        );
        assert!(stopped.lock().unwrap().is_empty());
        assert_eq!(*started_thread.lock().unwrap(), Value::Null);
        assert_eq!(thread_state.lock().unwrap()["providerId"], "codex");
    }

    #[tokio::test]
    async fn create_routes_auto_for_recorded_auto_threads_and_keeps_explicit_models_direct() {
        let host = Host::default();
        let mut tools = tools();
        let created = Arc::new(Mutex::new(Vec::new()));
        let created_clone = created.clone();
        tools.threads = Arc::new(move |method, args, host: &Host| {
            let created_clone = created_clone.clone();
            Box::pin(async move {
                host.calls.lock().unwrap().push(format!("threads.{method}"));
                if method == "defaults" {
                    return Ok(Some(json!({"providerId":"auto", "model":"recorded"})));
                }
                if method == "create" {
                    created_clone.lock().unwrap().push(args[0].clone());
                    return Ok(Some(json!({"id":"created"})));
                }
                Ok(Some(json!({})))
            })
        });
        tools.providers = Some(Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                if method == "autoThread" {
                    host.calls.lock().unwrap().push("autoThread".to_string());
                    return Ok(Some(json!({"providerId":"routed", "model":"auto-model"})));
                }
                let id = args[0]["providerId"].clone();
                host.calls
                    .lock()
                    .unwrap()
                    .push(format!("resolve:{}", str_of(&id)));
                Ok(Some(json!({"providerId": id})))
            })
        }));
        let result = tools
            .create(
                &json!({"title":"Auto thread", "prompt":"work", "providerId":"auto"}),
                &json!({"userId":"u"}),
                "u",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(created.lock().unwrap()[0]["providerId"], "routed");
        assert_eq!(created.lock().unwrap()[0]["model"], "auto-model");
        assert_eq!(
            *host.calls.lock().unwrap(),
            vec![
                "threads.defaults",
                "autoThread",
                "resolve:routed",
                "threads.defaults",
                "threads.create",
                "threads.addActivity"
            ]
        );

        host.calls.lock().unwrap().clear();
        let result = tools
            .create(
                &json!({
                    "title":"Pinned model",
                    "prompt":"work",
                    "providerId":"auto",
                    "model":"explicit-model"
                }),
                &json!({"userId":"u"}),
                "u",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        assert!(
            !host
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|call| call == "autoThread")
        );
    }

    #[tokio::test]
    async fn create_many_routes_auto_and_validates_all_prompts_before_routing() {
        let host = Host::default();
        let mut tools = tools();
        let created = Arc::new(Mutex::new(Vec::new()));
        let created_clone = created.clone();
        tools.threads = Arc::new(move |method, args, host: &Host| {
            let created_clone = created_clone.clone();
            Box::pin(async move {
                host.calls.lock().unwrap().push(format!("threads.{method}"));
                if method == "defaults" {
                    return Ok(Some(json!({"providerId":"auto"})));
                }
                if method == "create" {
                    created_clone.lock().unwrap().push(args[0].clone());
                    return Ok(Some(
                        json!({"id": format!("t-{}", created_clone.lock().unwrap().len())}),
                    ));
                }
                Ok(Some(json!({})))
            })
        });
        tools.providers = Some(Arc::new(|method, args, host: &Host| {
            Box::pin(async move {
                if method == "autoThread" {
                    host.calls.lock().unwrap().push("autoThread".to_string());
                    return Ok(Some(json!({"providerId":"routed", "model":"auto-model"})));
                }
                let id = args[0]["providerId"].clone();
                host.calls
                    .lock()
                    .unwrap()
                    .push(format!("resolve:{}", str_of(&id)));
                Ok(Some(json!({"providerId": id})))
            })
        }));

        // A missing later prompt must fail before Auto routes any earlier spec.
        let invalid = tools
            .create_many(
                &json!({"threads":[
                    {"title":"first", "prompt":"ok", "providerId":"auto"},
                    {"title":"second", "prompt":"   ", "providerId":"auto"}
                ]}),
                &json!({"userId":"u"}),
                "u",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(invalid["ok"], false);
        assert!(host.calls.lock().unwrap().is_empty());

        let result = tools
            .create_many(
                &json!({"start":false, "threads":[
                    {"title":"first", "prompt":"one", "providerId":"auto"},
                    {"title":"second", "prompt":"two", "providerId":"explicit", "model":"m2"}
                ]}),
                &json!({"userId":"u"}),
                "u",
                &host,
            )
            .await
            .unwrap();
        assert_eq!(result["ok"], true, "{result}");
        let records = created.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0]["providerId"], "routed");
        assert_eq!(records[0]["model"], "auto-model");
        assert_eq!(records[1]["providerId"], "explicit");
        assert_eq!(records[1]["model"], "m2");
        assert_eq!(
            host.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.as_str() == "autoThread")
                .count(),
            1
        );
    }
}
