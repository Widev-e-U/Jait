//! Production voice-assistant host adapters.
//!
//! These adapters connect the portable `voice_assistant` crate modules to the
//! live authenticated Jait services: the existing consent-aware tool executor,
//! the session store for voice transcripts, and the configured Jait LLM.
use std::sync::Arc;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::execution::process_runner::ProcessCancellation;
use crate::routes::auth::AuthState;
use crate::runtime::chat_acp::AcpProjectSources;
use crate::runtime::chat_tools::{ProjectToolOptions, project_tools, project_tools_with_terminals};
use crate::runtime::chat_turn::TurnProvider;
use crate::security::consent_executor::{
    ExecuteOptions, ExecutionOrigin, RuntimeMode, ToolExecutionContext,
};
use crate::security::consent_manager::ConsentManager;
use crate::services::jait_llm::{
    JaitLlmConfig, ResolveJaitLlmOptions, ResolvedJaitLlmConfig,
    call_jait_llm_completion_with_reasoning, resolve_jait_llm_config,
};
use crate::services::sessions::SessionService;
use crate::voice::VoiceFuture;
use crate::voice_assistant::builtins::{BuiltinHost, HelperDefaults, Lookup};
use crate::voice_assistant::delegation::{
    DelegationHost, HelperEvent, HelperLease, HelperRequest, HelperSession, ProviderSelection,
};
use crate::voice_assistant::tools::{ConsentExecutor, ToolContext, ToolResult};
use crate::voice_assistant::{TranscriptIdentity, TranscriptMessage, TranscriptRole};

fn stream_failure_message(failure: crate::providers::openai_stream::StreamFailure) -> String {
    use crate::providers::openai_stream::StreamFailure;
    match failure {
        StreamFailure::Cancelled => "Model request was cancelled.".to_string(),
        StreamFailure::Http { status, message }
        | StreamFailure::ContextRejected {
            status, message, ..
        }
        | StreamFailure::RetryableHttp {
            status, message, ..
        } => {
            format!("Request failed ({status}): {message}")
        }
        StreamFailure::RetryableStream(classification) => classification.detail,
        StreamFailure::RequestTooLarge => {
            crate::tools::request_context::CONTEXT_ADMISSION_ERROR.to_string()
        }
        StreamFailure::ContextTooLarge { .. } => {
            "The request exceeds the provider context window.".to_string()
        }
        StreamFailure::SettingRejected(message) => message.to_string(),
        StreamFailure::Other(message) => message,
    }
}

/// Per-connection host. It owns authenticated identity and API keys for one
/// voice connection only; nothing crosses users or sessions.
pub struct LiveVoiceHost {
    auth: AuthState,
    consent: ConsentManager,
    llm: Result<Arc<ResolvedJaitLlmConfig>, String>,
    user_id: String,
    tool_context: ToolContext,
    registered: Vec<String>,
    working_directory: String,
    models_config: crate::services::jait_models::JaitModelsConfig,
    llm_config: JaitLlmConfig,
    model_fetchers: Option<Arc<dyn crate::services::jait_models::ModelFetchers>>,
    system_one: Option<Arc<crate::services::system_one::SystemOne>>,
    providers: crate::providers::registry::ProviderRegistry,
}

impl LiveVoiceHost {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        auth: AuthState,
        consent: ConsentManager,
        user_id: String,
        session_id: String,
        working_directory: String,
        api_keys: std::collections::BTreeMap<String, String>,
        registered: Vec<String>,
        models_config: crate::services::jait_models::JaitModelsConfig,
        model_fetchers: Option<Arc<dyn crate::services::jait_models::ModelFetchers>>,
        system_one: Option<Arc<crate::services::system_one::SystemOne>>,
        providers: crate::providers::registry::ProviderRegistry,
    ) -> Self {
        let key_map = api_keys
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect::<std::collections::HashMap<_, _>>();
        let llm_config = JaitLlmConfig {
            openai_api_key: models_config.openai_api_key.clone(),
            openai_base_url: models_config.openai_base_url.clone(),
            ollama_url: models_config.ollama_url.clone(),
            omniroute_base_url: models_config.omniroute_base_url.clone(),
            omniroute_api_key: models_config.omniroute_api_key.clone(),
            ..Default::default()
        };
        let config = llm_config.clone();
        let llm = resolve_jait_llm_config(ResolveJaitLlmOptions {
            config: &config,
            api_keys: &key_map,
            requested_model: None,
            jait_backend: None,
            strict_model: false,
        })
        .map(Arc::new);
        let tool_context = ToolContext {
            session_id,
            action_id: uuid::Uuid::new_v4().to_string(),
            project_root: working_directory.clone(),
            requested_by: user_id.clone(),
            user_id: user_id.clone(),
            api_keys,
        };
        Self {
            auth,
            consent,
            llm,
            user_id,
            tool_context,
            registered,
            working_directory,
            models_config,
            llm_config,
            model_fetchers,
            system_one,
            providers,
        }
    }

    pub fn tool_context(&self) -> &ToolContext {
        &self.tool_context
    }

    pub fn tool_schemas(&self) -> Vec<crate::voice_assistant::tools::ToolSchema> {
        let context = &self.tool_context;
        match project_tools(&context.user_id, &context.session_id, self.consent.clone()) {
            Ok((tools, _)) => tools
                .into_iter()
                .filter(|tool| !tool.compatibility_only)
                .map(|tool| crate::voice_assistant::tools::ToolSchema {
                    kind: "function".into(),
                    name: tool.name,
                    description: tool.description,
                    parameters: tool.parameters.into_owned(),
                })
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

struct LlmHelperLease {
    llm: Arc<ResolvedJaitLlmConfig>,
    events: mpsc::Sender<HelperEvent>,
    auth: AuthState,
    user_id: String,
    voice_session_id: String,
    session_id: String,
    provider_id: String,
    agent: String,
    reasoning_effort: Option<String>,
}

async fn append_voice_record(
    auth: &AuthState,
    voice_session_id: &str,
    owner: &str,
    content: String,
    handoff_provider: Option<String>,
) -> Result<(), String> {
    let message = TranscriptMessage {
        role: TranscriptRole::Assistant,
        content,
        identity: TranscriptIdentity {
            id: format!("voice-transcript-{}", uuid::Uuid::new_v4()),
            created_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        },
        handoff_provider,
    };
    let owner = owner.to_owned();
    let session_id = voice_session_id.to_owned();
    auth.with_database(move |db| {
        SessionService::new(db).append_voice_transcript(Some(&session_id), &owner, message)?;
        Ok(())
    })
    .await
    .map_err(|error| error.to_string())?;
    Ok(())
}

impl HelperLease for LlmHelperLease {
    fn send<'a>(&'a mut self, question: &'a str) -> VoiceFuture<'a, ()> {
        Box::pin(async move {
            let messages = vec![json!({"role": "user", "content": question})];
            let cancel = ProcessCancellation::default();
            match call_jait_llm_completion_with_reasoning(
                &self.llm,
                messages,
                Some(512),
                Some(0.3),
                &self.session_id,
                self.reasoning_effort.as_deref(),
                &cancel,
            )
            .await
            {
                Ok(answer) => {
                    let _ = self.events.send(HelperEvent::Assistant(answer)).await;
                    let _ = self.events.send(HelperEvent::Completed).await;
                    Ok(())
                }
                Err(error) => {
                    let _ = self.events.send(HelperEvent::Error(error.clone())).await;
                    Err(error)
                }
            }
        })
    }

    fn record_answer<'a>(&'a mut self, answer: &'a str) -> VoiceFuture<'a, ()> {
        Box::pin(async move {
            append_voice_record(
                &self.auth,
                &self.voice_session_id,
                &self.user_id,
                format!("**{} replied**\n\n{answer}", self.agent),
                Some(self.provider_id.clone()),
            )
            .await
        })
    }

    fn record_error<'a>(&'a mut self, error: &'a str) -> VoiceFuture<'a, ()> {
        Box::pin(async move {
            let content = if error == "Voice helper cancelled" {
                format!("**{} handoff cancelled**", self.agent)
            } else {
                format!("**{} handoff failed**\n\n{error}", self.agent)
            };
            append_voice_record(
                &self.auth,
                &self.voice_session_id,
                &self.user_id,
                content,
                None,
            )
            .await
        })
    }

    fn stop_and_delete(&mut self) -> VoiceFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
}

struct ProviderHelperLease {
    runner: crate::runtime::chat_acp::AcpModel,
    cancel: ProcessCancellation,
    events: mpsc::Sender<HelperEvent>,
    auth: AuthState,
    user_id: String,
    voice_session_id: String,
    provider_id: String,
    agent: String,
}

impl HelperLease for ProviderHelperLease {
    fn send<'a>(&'a mut self, question: &'a str) -> VoiceFuture<'a, ()> {
        Box::pin(async move {
            let body = json!({"messages": [{"role": "user", "content": question}]});
            let run =
                self.runner
                    .stream(body, &self.cancel, Arc::new(|_| Box::pin(async { Ok(()) })));
            tokio::pin!(run);
            let result = tokio::select! {
                _ = self.cancel.wait_cancelled() => None,
                result = &mut run => Some(result),
            };
            let outcome = match result {
                None => Err("Voice helper cancelled".to_string()),
                Some(Ok(_)) if self.cancel.is_cancelled() => {
                    Err("Voice helper cancelled".to_string())
                }
                Some(Ok(response)) => {
                    let answer = response.content_text.trim().to_string();
                    if answer.is_empty() {
                        Err("The agent completed without returning a usable answer.".to_string())
                    } else {
                        Ok(answer)
                    }
                }
                Some(Err(_)) if self.cancel.is_cancelled() => {
                    Err("Voice helper cancelled".to_string())
                }
                Some(Err(error)) => Err(stream_failure_message(error)),
            };
            match outcome {
                Ok(answer) => {
                    let _ = self.events.send(HelperEvent::Assistant(answer)).await;
                    let _ = self.events.send(HelperEvent::Completed).await;
                    Ok(())
                }
                Err(error) => {
                    let _ = self.events.send(HelperEvent::Error(error.clone())).await;
                    Err(error)
                }
            }
        })
    }

    fn record_answer<'a>(&'a mut self, answer: &'a str) -> VoiceFuture<'a, ()> {
        Box::pin(async move {
            append_voice_record(
                &self.auth,
                &self.voice_session_id,
                &self.user_id,
                format!("**{} replied**\n\n{answer}", self.agent),
                Some(self.provider_id.clone()),
            )
            .await
        })
    }

    fn record_error<'a>(&'a mut self, error: &'a str) -> VoiceFuture<'a, ()> {
        Box::pin(async move {
            let content = if error == "Voice helper cancelled" {
                format!("**{} handoff cancelled**", self.agent)
            } else {
                format!("**{} handoff failed**\n\n{error}", self.agent)
            };
            append_voice_record(
                &self.auth,
                &self.voice_session_id,
                &self.user_id,
                content,
                None,
            )
            .await
        })
    }

    fn stop_and_delete(&mut self) -> VoiceFuture<'_, ()> {
        Box::pin(async move {
            self.cancel.cancel();
            Ok(())
        })
    }
}

impl DelegationHost for LiveVoiceHost {
    fn create_helper(&self, request: HelperRequest) -> VoiceFuture<'_, HelperSession> {
        Box::pin(async move {
            if !self
                .registered
                .iter()
                .any(|p| p == &request.selection.provider)
            {
                return Err(format!(
                    "Provider '{}' is not registered on this gateway.",
                    request.selection.provider
                ));
            }
            let working_directory = request.working_directory;
            if working_directory.len() > 8192 || working_directory.contains('\0') {
                return Err("Invalid helper working directory".into());
            }
            if request.selection.provider != "jait" {
                let provider_id = request.selection.provider.clone();
                let model = request
                    .selection
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|model| !model.is_empty())
                    .map(str::to_owned);
                let agent = match model.as_deref() {
                    Some(model) => format!("{provider_id} / {model}"),
                    None => provider_id.clone(),
                };
                let thread_id = uuid::Uuid::new_v4().to_string();
                let helper_session_id = uuid::Uuid::new_v4().to_string();
                append_voice_record(
                    &self.auth,
                    &self.tool_context.session_id,
                    &self.user_id,
                    format!(
                        "**GPT Live handed this request to {agent}**\n\n{}",
                        request.question
                    ),
                    None,
                )
                .await?;
                let Some(source) = crate::providers::registry::supervised_launch(
                    &self.providers,
                    &self.user_id,
                    &provider_id,
                ) else {
                    return Err(format!(
                        "Provider '{provider_id}' cannot run a supervised session on this gateway."
                    ));
                };
                let project_sources =
                    AcpProjectSources::for_owner(self.auth.worker(), &self.user_id);
                project_sources
                    .check()
                    .await
                    .map_err(|error| error.to_string())?;
                if let Err(reason) = source.adapter.check_availability().await {
                    return Err(format!("Provider '{provider_id}' is unavailable: {reason}"));
                }
                let launch = source.launch;
                let runtime_mode = match request.selection.runtime_mode.as_str() {
                    "full-access" | "full_access" => {
                        crate::providers::contracts::RuntimeMode::FullAccess
                    }
                    _ => crate::providers::contracts::RuntimeMode::Supervised,
                };
                let runner = crate::runtime::chat_acp::AcpModel {
                    thread_execution: false,
                    allow_session_approve_all: false,
                    text_only: None,
                    config: launch.config,
                    env: launch.env,
                    account: launch.account,
                    pool: None,
                    project_sources,
                    cwd: std::path::PathBuf::from(&working_directory),
                    consent: self.consent.clone(),
                    session_id: helper_session_id.clone(),
                    model,
                    persona: None,
                    instructions: None,
                    reasoning_effort: request.reasoning_effort,
                    response_style: None,
                    runtime_mode: Some(runtime_mode),
                    question_branch: false,
                    steering: std::sync::Mutex::new(None),
                    mcp: None,
                    workflow: None,
                };
                let (tx, rx) = mpsc::channel(16);
                let lease = ProviderHelperLease {
                    runner,
                    cancel: ProcessCancellation::default(),
                    events: tx,
                    auth: self.auth.clone(),
                    user_id: self.user_id.clone(),
                    voice_session_id: self.tool_context.session_id.clone(),
                    provider_id: provider_id.clone(),
                    agent,
                };
                return Ok(HelperSession {
                    thread_id,
                    session_id: helper_session_id,
                    provider_id,
                    lease: Box::new(lease),
                    events: rx,
                });
            }
            let key_map = self
                .tool_context
                .api_keys
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<std::collections::HashMap<_, _>>();
            let requested_model = request.selection.model.clone();
            let llm = match resolve_jait_llm_config(ResolveJaitLlmOptions {
                config: &self.llm_config,
                api_keys: &key_map,
                requested_model: requested_model.as_deref(),
                jait_backend: None,
                strict_model: requested_model.is_some(),
            }) {
                Ok(resolved) => Arc::new(resolved),
                Err(error) if requested_model.is_some() => return Err(error),
                Err(_) => match &self.llm {
                    Ok(llm) => llm.clone(),
                    Err(error) => return Err(error.clone()),
                },
            };
            let provider_id = request.selection.provider.clone();
            let model = request
                .selection
                .model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty());
            let agent = match model {
                Some(model) => format!("{provider_id} / {model}"),
                None => provider_id.clone(),
            };
            append_voice_record(
                &self.auth,
                &self.tool_context.session_id,
                &self.user_id,
                format!(
                    "**GPT Live handed this request to {agent}**\n\n{}",
                    request.question
                ),
                None,
            )
            .await?;
            let thread_id = uuid::Uuid::new_v4().to_string();
            let helper_session_id = uuid::Uuid::new_v4().to_string();
            let (tx, rx) = mpsc::channel(16);
            let lease = LlmHelperLease {
                llm,
                events: tx,
                auth: self.auth.clone(),
                user_id: self.user_id.clone(),
                voice_session_id: self.tool_context.session_id.clone(),
                session_id: helper_session_id.clone(),
                provider_id: provider_id.clone(),
                agent,
                reasoning_effort: request.reasoning_effort,
            };
            Ok(HelperSession {
                thread_id,
                session_id: helper_session_id,
                provider_id,
                lease: Box::new(lease),
                events: rx,
            })
        })
    }
}

impl BuiltinHost for LiveVoiceHost {
    fn delegation(&self) -> Option<&dyn DelegationHost> {
        Some(self)
    }

    fn helper_defaults(&self, _user: &str) -> Option<HelperDefaults> {
        Some(HelperDefaults {
            registered: self.registered.clone(),
            selection: self
                .registered
                .contains(&"jait".to_string())
                .then(|| ProviderSelection {
                    provider: "jait".into(),
                    model: None,
                    runtime_mode: "full-access".into(),
                }),
            working_directory: self.working_directory.clone(),
        })
    }

    fn route_voice<'a>(
        &'a self,
        question: &'a str,
        explicit_tier: Option<crate::voice_assistant::router::VoiceExplicitTier>,
    ) -> VoiceFuture<'a, Option<crate::voice_assistant::router::VoiceRoutePlan>> {
        Box::pin(async move {
            use crate::voice_assistant::router::{VoiceRouteInput, plan_voice_escalation};
            use crate::voice_assistant::tier_catalog::{
                BuildVoiceCatalogueOptions, build_voice_catalogue,
            };
            let api_keys = self
                .tool_context
                .api_keys
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect::<std::collections::HashMap<_, _>>();
            let catalogue = build_voice_catalogue(&BuildVoiceCatalogueOptions {
                config: &self.models_config,
                api_keys: Some(&api_keys),
                fallback_models: &[],
                list_models: None,
                fetchers: self.model_fetchers.as_deref(),
                now: None,
                ttl_ms: None,
            })
            .await;
            let input = VoiceRouteInput {
                question: question.to_owned(),
                context: None,
                api_keys: Some(api_keys),
                timeout_ms: None,
                signal: None,
                explicit_tier,
                catalogue: Some(catalogue),
                system_one: self.system_one.clone(),
            };
            Ok(Some(plan_voice_escalation(&input).await))
        })
    }

    fn approve_thread_launch<'a>(
        &'a self,
        provider_id: String,
        model: Option<String>,
        question: String,
        working_directory: String,
    ) -> VoiceFuture<'a, bool> {
        Box::pin(async move {
            let mut preview = serde_json::Map::new();
            preview.insert("providerId".into(), json!(provider_id));
            if let Some(model) = &model {
                preview.insert("model".into(), json!(model));
            }
            preview.insert("question".into(), json!(question));
            preview.insert("workingDirectory".into(), json!(working_directory));
            let summary = match &model {
                Some(model) => format!("Start an agent thread using {provider_id} ({model})"),
                None => format!("Start an agent thread using {provider_id}"),
            };
            let request = crate::security::consent_manager::RequestConsent {
                action_id: uuid::Uuid::new_v4().to_string(),
                tool_name: "ask_agent_about_request".into(),
                summary,
                preview,
                risk: crate::security::contracts::Risk::High,
                policy: crate::security::consent_manager::ConsentRequestPolicy {
                    consent_level: crate::security::tool_permissions::ConsentLevel::Dangerous,
                    description: "Start an agent thread from voice".into(),
                    known_tool: true,
                    source: crate::security::tool_permissions::PolicySource::Profile,
                },
                session_id: self.tool_context.session_id.clone(),
                timeout_ms: Some(120_000.0),
            };
            let mut handle = self.consent.request_individual_consent(request)?;
            let decision = handle.wait().await?;
            Ok(decision.approved)
        })
    }

    fn lookup(&self, query: Lookup, user: &str) -> VoiceFuture<'_, Value> {
        let authorized = user == self.user_id;
        Box::pin(async move {
            if !authorized {
                return Err("Lookup user does not match the voice connection owner".into());
            }
            match query {
                Lookup::TimeAndDate => {
                    let now = chrono::Local::now();
                    Ok(json!({"localTime": now.to_rfc3339(), "timezone": "local"}))
                }
                Lookup::SystemInfo => Ok(json!({
                    "platform": std::env::consts::OS,
                    "architecture": std::env::consts::ARCH,
                })),
                Lookup::Status => {
                    let llm_ok = self.llm.is_ok();
                    Ok(json!({"ok": llm_ok, "providers": self.registered}))
                }
                Lookup::Sessions { .. }
                | Lookup::Projects
                | Lookup::Threads { .. }
                | Lookup::Memory { .. } => {
                    Err("This lookup is unavailable in voice. No records were searched.".into())
                }
                Lookup::Location => Ok(json!({})),
                Lookup::Weather { .. } => Err("Weather lookup is not configured".into()),
                Lookup::Project { id } => Ok(json!({"id": id})),
            }
        })
    }
}

impl ConsentExecutor for LiveVoiceHost {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        arguments: Value,
        context: ToolContext,
    ) -> VoiceFuture<'a, ToolResult> {
        Box::pin(async move {
            if context.user_id != self.user_id {
                return Ok(ToolResult {
                    ok: false,
                    message: "Tool context does not belong to this connection".into(),
                    data: None,
                });
            }
            let (_tools, executor) = project_tools_with_terminals(
                &context.user_id,
                &context.session_id,
                self.consent.clone(),
                ProjectToolOptions {
                    account_tool_db: Some(self.auth.worker()),
                    ..Default::default()
                },
            )?;
            let execution_context = ToolExecutionContext {
                user_id: context.user_id.clone(),
                session_id: context.session_id.clone(),
                action_id: context.action_id.clone(),
                project_root: std::path::PathBuf::from(&context.project_root),
                origin: ExecutionOrigin::Agent,
                runtime_mode: RuntimeMode::Guarded,
                cancellation: ProcessCancellation::default(),
                on_output: None,
                on_nested_event: None,
            };
            let result = executor
                .execute(
                    name,
                    &arguments,
                    &execution_context,
                    ExecuteOptions {
                        dry_run: false,
                        consent_timeout_ms: None,
                        scheduler_approved: false,
                    },
                )
                .await?;
            Ok(ToolResult {
                ok: result.ok,
                message: result.message,
                data: result.data,
            })
        })
    }
}
