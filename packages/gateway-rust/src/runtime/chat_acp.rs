//! ACP (Agent Client Protocol) chat provider.
//!
//! The agent process runs its own tool loop, so this provider returns the final assistant text
//! and streams the agent's events (tokens, thinking, tool activity) through the turn sink. The
//! agent's permission requests are routed to the shared `ConsentManager` and appear at
//! /api/consent/pending. Provider-owned actions that do not request permission are not controlled
//! by this callback, and the gateway's disabled-tool policy does not govern the provider's tools.
//! The command is chosen by the gateway operator; users can only select it, never supply one.
use super::chat_turn::TurnProvider;
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::{
        acp_provider::{
            AcpEvent, AcpOwnerEvent, AcpProviderConfig, AcpSessionOwner, AcpSteeringMessage,
            AcpSteeringMode, AcpTransport, AcpTurnOptions, TransportError,
            find_reasoning_effort_config, model_config,
        },
        codex_event_mapper::ProviderEvent as MappedEvent,
        contracts::ProviderEvent,
        openai_stream::{EventSink, ParsedStream, StreamFailure},
    },
    security::{
        consent_manager::{ConsentHandle, ConsentManager, ConsentRequestPolicy, RequestConsent},
        contracts::Risk,
        tool_permissions::{ConsentLevel, PolicySource},
    },
};
use agent_client_protocol::v1::schema as acp;
use futures_util::{StreamExt, future::BoxFuture, stream::FuturesUnordered};
use serde_json::{Map, Value, json};
use std::{path::PathBuf, time::Duration};

pub(crate) type Authority = std::sync::Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;
pub(crate) struct WorkflowApproval {
    pub(crate) workspace: super::plan_integration::workspace::Workspace,
    pub(crate) attempt: String,
    pub(crate) task: String,
    pub(crate) authority: Authority,
}

pub struct AcpModel {
    /// Fresh utility turns have no chat grants, steering or consent prompts.
    pub(crate) text_only: Option<Authority>,
    pub(crate) workflow: Option<WorkflowApproval>,
    pub(crate) account: Option<crate::providers::account_process::AccountScope>,
    pub config: AcpProviderConfig,
    pub(crate) env: Vec<(String, String)>,
    pub cwd: PathBuf,
    pub consent: ConsentManager,
    pub session_id: String,
    /// The model the user chose, set on the agent's session before the prompt.
    pub model: Option<String>,
    /// The reasoning effort the user chose, set on the agent's advertised effort option.
    pub reasoning_effort: Option<String>,
    /// The response style the user chose. Its block leads the prompt text, as Node's CLI path does.
    pub response_style: Option<String>,
    pub(crate) persona: Option<String>,
    pub(crate) question_branch: bool,
    pub(crate) steering: std::sync::Mutex<Option<tokio::sync::mpsc::Receiver<AcpSteeringMessage>>>,
    pub(crate) mcp: Option<(
        super::acp_mcp::Grants,
        String,
        crate::services::input_requests::QuestionResume,
    )>,
}

/// Public text for a choice the agent refuses or does not offer. The turn shows it as its error, so
/// it names only the setting and carries no agent output.
const MODEL_REFUSED: &str = "The ACP agent did not accept the selected model.";
const EFFORT_REFUSED: &str = "The ACP agent did not accept the selected reasoning effort.";
const EFFORT_NOT_OFFERED: &str = "The ACP agent does not offer the selected reasoning effort.";

/// One `session/set_config_option` request for a choice the user made.
#[derive(Debug, PartialEq, Eq)]
struct OptionRequest {
    config_id: String,
    value: String,
    /// The public text if the agent refuses this request.
    refused: &'static str,
}

/// The requests for the user's model and effort, in the order Node sends them. The model uses the
/// advertised config id when present, falling back to `model`. An agent that
/// advertises no effort option cannot honor the choice.
fn option_requests(
    model: Option<&str>,
    reasoning_effort: Option<&str>,
    created: &Value,
) -> Result<Vec<OptionRequest>, &'static str> {
    let mut requests = Vec::new();
    if let Some(model) = model {
        requests.push(OptionRequest {
            config_id: model_config(&created["configOptions"])
                .and_then(|option| option["id"].as_str())
                .unwrap_or("model")
                .into(),
            value: model.into(),
            refused: MODEL_REFUSED,
        });
    }
    if let Some(effort) = reasoning_effort {
        let config_id =
            find_reasoning_effort_config(&created["configOptions"]).ok_or(EFFORT_NOT_OFFERED)?;
        requests.push(OptionRequest {
            config_id,
            value: effort.into(),
            refused: EFFORT_REFUSED,
        });
    }
    Ok(requests)
}

/// Why session setup stopped. Only a refused or unoffered choice has text for the user.
enum SetupFailure {
    Transport(TransportError),
    NoSession,
    Refused(&'static str),
}

// Remove an unanswered prompt synchronously when the ACP turn stops waiting.
// Persistence and observers run off the async worker, matching other consent users.
struct PendingAcpConsent {
    manager: ConsentManager,
    id: String,
}
impl Drop for PendingAcpConsent {
    fn drop(&mut self) {
        if let Some(claim) = self.manager.claim_cancelled(&self.id) {
            let manager = self.manager.clone();
            tokio::task::spawn_blocking(move || {
                let _ = manager.finalize_cancelled(claim);
            });
        }
    }
}

fn wait_for_acp_consent(
    manager: ConsentManager,
    mut handle: ConsentHandle,
    request_id: String,
    individual: bool,
) -> impl std::future::Future<Output = (String, bool)> {
    let pending = PendingAcpConsent {
        manager,
        id: handle.id.clone(),
    };
    async move {
        let _pending = pending;
        use crate::security::consent_manager::DecisionVia;
        let approved = handle.wait().await.is_ok_and(|d| {
            d.approved
                && (!individual || matches!(d.decided_via, DecisionVia::Click | DecisionVia::Voice))
        });
        (request_id, approved)
    }
}

fn failure(error: impl ToString) -> StreamFailure {
    StreamFailure::Other(error.to_string())
}

/// Only the current turn carries complete images. Historical text and file
/// labels are replayed from the durable transcript.
fn request_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        return text.to_owned();
    }
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn prompt_blocks(body: &Value, text: String) -> Value {
    let mut blocks = Vec::new();
    if !text.is_empty() {
        blocks.push(json!({"type":"text","text":text}));
    }
    if let Some(parts) = body["messages"]
        .as_array()
        .and_then(|items| items.last())
        .and_then(|m| m["content"].as_array())
    {
        for part in parts.iter().filter(|part| part["type"] == "image_url") {
            let Some((mime, data)) = part["image_url"]["url"]
                .as_str()
                .and_then(|url| url.strip_prefix("data:"))
                .and_then(|encoded| encoded.split_once(";base64,"))
            else {
                continue;
            };
            if mime.starts_with("image/") && !data.is_empty() {
                blocks.push(json!({"type":"image","mimeType":mime,"data":data}));
            }
        }
    }
    Value::Array(blocks)
}

fn transcript(body: &Value, scope: (&str, &str)) -> String {
    let messages = body["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some((request, history)) = messages.split_last() else {
        return String::new();
    };
    let current = request_text(&request["content"]);
    match super::chat_recovery::context::build(history, scope.0, scope.1, false) {
        Some(saved) => format!("{saved}\n\nCurrent request:\n{current}"),
        None => current,
    }
}

const ASK_INSTRUCTIONS: &str = "You are in ASK mode. The user is asking a question and expects an answer — not code changes. Respond with helpful, accurate information. You may read files and search the codebase for context, but do NOT make any file modifications or run any destructive commands.";

fn question_prompt(body: &Value, scope: (&str, &str)) -> String {
    const CONTEXT_LIMIT: usize = 20;
    const MESSAGE_LIMIT: usize = 1200;
    let mut text =
        format!("Jait session instructions:\n<system>\n{ASK_INSTRUCTIONS}\n</system>\n\n");
    let messages = body["messages"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some((request, history)) = messages.split_last() else {
        return text;
    };
    if let Some(saved) = super::chat_recovery::context::build(history, scope.0, scope.1, true) {
        text.push_str(&saved);
        text.push_str("\n\n");
    }
    let recent: Vec<_> = history
        .iter()
        .rev()
        .filter_map(|message| {
            let role = match message["role"].as_str()? {
                "user" => "User",
                "assistant" => "Assistant",
                _ => return None,
            };
            if message["synthetic"] == true {
                return None;
            }
            let content = crate::tools::agent_loop::conversation_text(&message["content"]);
            // Match ECMAScript whitespace, including BOM and excluding NEL.
            let compact = content
                .split(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}')
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if compact.is_empty() {
                return None;
            }
            let mut line = format!("{role}: ");
            if compact.encode_utf16().count() > MESSAGE_LIMIT {
                // Count UTF-16 units like the reference while keeping full Unicode characters.
                let mut remaining = MESSAGE_LIMIT - 3;
                line.extend(compact.chars().take_while(|c| {
                    let units = c.len_utf16();
                    if units > remaining {
                        return false;
                    }
                    remaining -= units;
                    true
                }));
                line.push_str("...");
            } else {
                line.push_str(&compact);
            }
            Some(super::chat_recovery::context::escape(&line))
        })
        .take(CONTEXT_LIMIT)
        .collect();
    if !recent.is_empty() {
        text.push_str(&format!(
            "Recent active chat context (last {CONTEXT_LIMIT} messages before this turn):\n"
        ));
        for line in recent.iter().rev() {
            text.push_str(line);
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str("User request:\n");
    text.push_str(&request_text(&request["content"]));
    text
}

/// The agent receives instructions on every turn because ACP starts a fresh session per turn.
fn prompt_text(
    body: &Value,
    response_style: Option<&str>,
    question_branch: bool,
    scope: (&str, &str),
) -> String {
    let text = if question_branch {
        question_prompt(body, scope)
    } else {
        transcript(body, scope)
    };
    let system_context = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "system")
        .filter_map(|message| message["content"].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let text = if system_context.is_empty() {
        text
    } else {
        format!("{system_context}\n\n{text}")
    };
    match crate::prompts::response_style_block(response_style) {
        Some(block) => format!("{block}\n\n{text}"),
        None => text,
    }
}

impl TurnProvider for AcpModel {
    fn stream<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(async move {
            if let Some(allowed) = &self.text_only
                && (self.mcp.is_some()
                    || self.workflow.is_some()
                    || cancellation.is_cancelled()
                    || !allowed().await)
            {
                return Err(failure("Provider selection changed before startup."));
            }
            if let Some(task) = &self.workflow
                && (self.mcp.is_some() || cancellation.is_cancelled() || !(task.authority)().await)
            {
                return Err(failure("Workflow authority changed before startup."));
            }
            let cwd = if self.account.is_some() {
                crate::providers::account_process::WORKSPACE.to_owned()
            } else {
                self.cwd.to_string_lossy().into_owned()
            };
            let mcp_tool_names: Vec<_> = super::channels_mount::project_mcp_tool_definitions()
                .map_err(failure)?
                .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
                .collect();
            let (mut transport, events, _) = AcpTransport::spawn_configured(
                &self.config,
                &cwd,
                &self.env,
                self.account.as_ref(),
                self.workflow.as_ref().map(|task| &task.workspace),
            )
            .map_err(failure)?;
            transport.set_mcp_tool_name_resolver(std::sync::Arc::new(move |server, name| {
                crate::routes::mcp_server::find_registered_mcp_tool_name(
                    &mcp_tool_names,
                    server,
                    name,
                )
            }));
            let mcp_lease = self.mcp.as_ref().and_then(|(grants, owner, scope)| {
                grants.issue(
                    owner.clone(),
                    self.session_id.clone(),
                    scope.clone(),
                    self.question_branch,
                )
            });
            let mcp_servers = mcp_lease
                .as_ref()
                .map_or_else(Vec::new, |lease| lease.servers());
            let handshake = async {
                let initialized = transport
                    .initialize(&self.config.provider_type)
                    .await
                    .map_err(SetupFailure::Transport)?;
                let servers = mcp_servers
                    .into_iter()
                    .map(serde_json::from_value)
                    .collect::<Result<Vec<acp::McpServer>, _>>()
                    .map_err(|_| {
                        SetupFailure::Transport(TransportError::Io(
                            "Invalid ACP tool server".into(),
                        ))
                    })?;
                let created = transport
                    .request_typed(acp::NewSessionRequest::new(&cwd).mcp_servers(servers))
                    .await
                    .map_err(SetupFailure::Transport)?;
                let Some(acp_session) = created["sessionId"].as_str().map(str::to_owned) else {
                    return Err(SetupFailure::NoSession);
                };
                // Set before the prompt, as Node does. An agent that refuses a choice fails the turn
                // here, so the prompt never runs on a model or effort the user did not pick.
                // Switching models can change the effort option, its id, or
                // whether the agent advertises an effort setting at all.
                let mut settings = created;
                for (model, effort) in [
                    (self.model.as_deref(), None),
                    (None, self.reasoning_effort.as_deref()),
                ] {
                    for request in
                        option_requests(model, effort, &settings).map_err(SetupFailure::Refused)?
                    {
                        let result = transport
                            .request_typed(acp::SetSessionConfigOptionRequest::new(
                                acp_session.clone(),
                                request.config_id,
                                request.value.as_str(),
                            ))
                            .await
                            .map_err(|error| match error {
                                TransportError::Rpc(_) => SetupFailure::Refused(request.refused),
                                other => SetupFailure::Transport(other),
                            })?;
                        if result["configOptions"].is_array() {
                            settings = result;
                        }
                    }
                }
                Ok::<_, SetupFailure>((
                    acp_session,
                    AcpSteeringMode::from_initialize(&initialized, None),
                ))
            };
            let created = tokio::select! {
                _ = cancellation.wait_cancelled() => {
                    transport.shutdown().await;
                    return Ok(ParsedStream { interrupted: true, ..ParsedStream::default() });
                }
                created = tokio::time::timeout(Duration::from_secs(60), handshake) => created,
            };
            let (acp_session, steering_mode) = match created {
                Ok(Ok(session)) => session,
                Ok(Err(SetupFailure::Transport(error))) => {
                    transport.shutdown().await;
                    return Err(failure(format!("{error:?}")));
                }
                Ok(Err(SetupFailure::NoSession)) => {
                    transport.shutdown().await;
                    return Err(failure("ACP agent returned no session"));
                }
                Ok(Err(SetupFailure::Refused(message))) => {
                    transport.shutdown().await;
                    return Err(StreamFailure::SettingRejected(message));
                }
                Err(_) => {
                    transport.shutdown().await;
                    return Err(failure("ACP agent did not start in time"));
                }
            };
            if let Some(task) = &self.workflow
                && (cancellation.is_cancelled() || !(task.authority)().await)
            {
                transport.shutdown().await;
                return Err(failure("Workflow authority changed before the prompt."));
            }
            if let Some(allowed) = &self.text_only
                && (cancellation.is_cancelled() || !allowed().await)
            {
                transport.shutdown().await;
                return Err(failure("Provider selection changed before the prompt."));
            }
            let turn_id = uuid::Uuid::new_v4().to_string();
            let mut body = body;
            if let Some(instructions) = mcp_lease
                .as_ref()
                .and_then(|lease| lease.instructions(&self.config.provider_type))
                && let Some(messages) = body["messages"].as_array_mut()
            {
                messages.insert(0, json!({"role":"system","content":instructions}));
            }
            let mut text = prompt_text(
                &body,
                self.response_style.as_deref(),
                self.question_branch,
                (&cwd, &self.session_id),
            );
            if let Some(instructions) = &self.persona {
                text = format!("{instructions}\n\n{text}");
            }
            let steering = self
                .steering
                .lock()
                .unwrap()
                .take()
                .map(|input| (steering_mode, input));
            let (owner, mut owned) = AcpSessionOwner::start_with_options(
                transport,
                events,
                self.session_id.clone(),
                acp_session,
                turn_id,
                prompt_blocks(&body, text),
                AcpTurnOptions {
                    cancellation: cancellation.clone(),
                    steering,
                },
            )
            .map_err(failure)?;

            let mut content = String::new();
            let mut thinking = String::new();
            let mut waiting = FuturesUnordered::new();
            let mut interrupted = false;
            loop {
                tokio::select! {
                    biased;
                    _ = cancellation.wait_cancelled(), if !interrupted => {
                        interrupted = true;
                        waiting.clear();
                        owner.cancel();
                    }
                    Some((request_id, approved)) = waiting.next() => {
                        let request_id: String = request_id;
                        if let Some(task)=&self.workflow && (cancellation.is_cancelled() || !(task.authority)().await){
                            interrupted=true;
                            waiting.clear();
                            owner.cancel();
                            continue;
                        }
                        if let Ok(true) = owner
                            .resolve_approval(self.session_id.clone(), request_id.clone(), approved)
                            .await
                        {
                            tokio::select! {
                                biased;
                                _ = cancellation.wait_cancelled() => continue,
                                result = sink(json!({
                                    "type": "tool.approval-response",
                                    "sessionId": self.session_id,
                                    "requestId": request_id,
                                    "approved": approved,
                                })) => result.map_err(failure)?,
                            }
                        }
                    }
                    event = owned.recv() => {
                        let Some(event) = event else { break };
                        match event.event {
                            AcpOwnerEvent::Update(update) => {
                                if interrupted {
                                    continue;
                                }
                                match &update {
                                    AcpEvent::Provider(MappedEvent::Token { content: t, .. }) => content.push_str(t),
                                    AcpEvent::Provider(MappedEvent::Message{content:t,role,..}) if self.text_only.is_some() && role=="assistant"=>content.clone_from(t),
                                    AcpEvent::Provider(MappedEvent::ToolStart{..}|MappedEvent::ToolOutput{..}|MappedEvent::ToolResult{..}|MappedEvent::SessionError{..})
                                        if self.text_only.is_some()=>{
                                            interrupted=true;
                                            owner.cancel();
                                            continue;
                                        }
                                    AcpEvent::Thinking { content: t, .. } => thinking.push_str(t),
                                    _ => {}
                                }
                                if (self.workflow.is_some() && (content.len()>64*1024 || thinking.len()>256*1024))
                                    || (self.text_only.is_some() && (content.len()>8192 || thinking.len()>64*1024)) {
                                    interrupted=true;waiting.clear();owner.cancel();continue;
                                }
                                tokio::select! {
                                    biased;
                                    _ = cancellation.wait_cancelled() => {
                                        interrupted = true;
                                        waiting.clear();
                                        owner.cancel();
                                    }
                                    result = sink(update.to_value()) => result.map_err(failure)?,
                                }
                            }
                            AcpOwnerEvent::Steering(receipt) => {
                                tokio::select! {
                                    biased;
                                    _ = cancellation.wait_cancelled() => continue,
                                    result = sink(receipt) => result.map_err(failure)?,
                                }
                            }
                            AcpOwnerEvent::Approval(approval) => {
                                if self.text_only.is_some(){
                                    interrupted=true;
                                    owner.cancel();
                                    continue;
                                }
                                let ProviderEvent::ToolApprovalRequired {
                                    ref tool, ref args, ref request_id, ref session_id,
                                } = approval else {
                                    continue;
                                };
                                if interrupted {
                                    continue;
                                }
                                if session_id != &self.session_id {
                                    return Err(failure("ACP approval does not match the chat session"));
                                }
                                // Commit thread activity before notifying the user through consent.
                                let event = serde_json::to_value(&approval).map_err(failure)?;
                                tokio::select! {
                                    biased;
                                    _ = cancellation.wait_cancelled() => continue,
                                    result = sink(event) => result.map_err(failure)?,
                                }
                                if cancellation.is_cancelled() {
                                    continue;
                                }
                                let mut preview = Map::new();
                                let mut request=RequestConsent {
                                    action_id: request_id.clone(),
                                    tool_name: tool.clone(),
                                    summary: format!("ACP agent requests: {tool}"),
                                    preview:Map::new(),
                                    risk: Risk::High,
                                    policy: ConsentRequestPolicy {
                                        consent_level: ConsentLevel::Once,
                                        description: "Action requested by the ACP agent".into(),
                                        known_tool: false,
                                        source: PolicySource::UnknownTool,
                                    },
                                    session_id: self.session_id.clone(),
                                    timeout_ms: None,
                                };
                                let handle=if let Some(task)=&self.workflow{
                                    if !(task.authority)().await || cancellation.is_cancelled(){
                                        interrupted=true;
                                        waiting.clear();
                                        owner.cancel();
                                        continue;
                                    }
                                    request.action_id=task.attempt.clone();
                                    request.tool_name=format!("acp.{}",self.config.id);
                                    request.summary=format!("{} requests {} for workflow task {}",self.config.id,tool,task.task);
                                    request.policy.consent_level=ConsentLevel::Dangerous;
                                    request.policy.description="One provider action in the isolated task worktree.".into();
                                    preview.insert("tool".into(),json!(tool));
                                    let safe=crate::routes::providers::redact_value(args).to_string();
                                    preview.insert("args".into(),json!(safe.chars().take(2000).collect::<String>()));
                                    request.preview=preview;
                                    self.consent.request_individual_consent(request)
                                }else{
                                    preview.insert("args".into(),args.clone());
                                    request.preview=preview;
                                    self.consent.request_consent(request)
                                };
                                let handle=match handle{
                                    Ok(handle)=>handle,
                                    Err(error)=>{owner.cancel();waiting.clear();let _=owner.settle().await;return Err(failure(error));}
                                };
                                waiting.push(wait_for_acp_consent(self.consent.clone(),handle,request_id.clone(),self.workflow.is_some()));
                            }
                        }
                    }
                }
            }
            waiting.clear();
            let settled = owner.settle().await.map_err(failure)?;
            if interrupted {
                return Ok(ParsedStream {
                    content_text: content,
                    thinking_text: thinking,
                    interrupted: true,
                    ..ParsedStream::default()
                });
            }
            let result = settled.result.map_err(failure)?;
            if self.text_only.is_some() && result["stopReason"] != "end_turn" {
                return Err(failure("Provider did not finish its text-only turn."));
            }
            if self.workflow.is_some() && result["stopReason"] != "end_turn" {
                return Err(failure("Workflow provider did not finish its turn."));
            }
            Ok(ParsedStream {
                content_text: content,
                thinking_text: thinking,
                finish_reason: Some("stop".into()),
                ..ParsedStream::default()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::consent_manager::ConsentManagerOptions;

    fn request(manager: &ConsentManager, action_id: &str) -> ConsentHandle {
        manager
            .request_consent(RequestConsent {
                action_id: action_id.into(),
                tool_name: "provider action".into(),
                summary: "Provider requests action".into(),
                preview: Map::new(),
                risk: Risk::High,
                policy: ConsentRequestPolicy {
                    consent_level: ConsentLevel::Once,
                    description: "Provider action".into(),
                    known_tool: false,
                    source: PolicySource::UnknownTool,
                },
                session_id: "session".into(),
                timeout_ms: None,
            })
            .unwrap()
    }

    #[tokio::test]
    async fn cancelled_acp_wait_removes_only_its_pending_prompt() {
        let manager = ConsentManager::new(ConsentManagerOptions::default());
        let mut cancelled = request(&manager, "cancelled");
        let other = request(&manager, "other");
        let future = wait_for_acp_consent(
            manager.clone(),
            request(&manager, "turn"),
            "turn".into(),
            false,
        );
        assert_eq!(manager.pending_count(), 3);
        drop(future);
        assert_eq!(manager.pending_count(), 2);
        assert!(manager.approve(&other.id, None, None).unwrap());
        assert!(manager.reject(&cancelled.id, None, None).unwrap());
        assert!(!cancelled.wait().await.unwrap().approved);
    }

    #[tokio::test]
    async fn cancellation_unblocks_sink_and_removes_pending_prompt() {
        use std::sync::Arc;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/acp-cancellation-tests")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("prompt-ready");
        let observed = marker.clone();
        let manager = ConsentManager::new(ConsentManagerOptions {
            on_request: Some(Arc::new(move |_| {
                std::fs::write(&observed, b"ready").map_err(|e| e.to_string())
            })),
            ..ConsentManagerOptions::default()
        });
        let script = r#"IFS= read -r init; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{}}'; IFS= read -r new; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"agent"}}'; IFS= read -r prompt; printf '%s\n' '{"jsonrpc":"2.0","id":"cb","method":"session/request_permission","params":{"sessionId":"agent","toolCall":{"title":"Run"},"options":[{"optionId":"yes","kind":"allow_once"}]}}'; while [ ! -f "$1" ]; do sleep 0.01; done; printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agent","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello"}}}}'; IFS= read -r reply; sleep 5"#;
        let model = AcpModel {
            text_only: None,
            workflow: None,
            account: None,
            env: Vec::new(),
            config: AcpProviderConfig {
                id: "test".into(),
                command: "/bin/sh".into(),
                args: vec![
                    "-c".into(),
                    script.into(),
                    "test".into(),
                    marker.to_string_lossy().into_owned(),
                ],
                provider_type: "test".into(),
                execution_node_id: None,
            },
            cwd: dir.clone(),
            consent: manager.clone(),
            session_id: "gateway".into(),
            mcp: None,
            model: None,
            reasoning_effort: None,
            response_style: None,
            persona: None,
            question_branch: false,
            steering: std::sync::Mutex::new(None),
        };
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let signal = entered.clone();
        let sink: EventSink = Arc::new(move |event| {
            if event["type"] == "tool.approval-required" {
                return Box::pin(async { Ok(()) });
            }
            signal.add_permits(1);
            Box::pin(std::future::pending())
        });
        let cancellation = ProcessCancellation::default();
        let test_cancel = cancellation.clone();
        let task = tokio::spawn(async move {
            model
                .stream(
                    json!({"messages":[{"role":"user","content":"hello"}]}),
                    &test_cancel,
                    sink,
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(5), entered.acquire())
            .await
            .unwrap()
            .unwrap()
            .forget();
        assert_eq!(manager.pending_count(), 1);
        cancellation.cancel();
        let result = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(result.interrupted);
        assert_eq!(manager.pending_count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn approved_acp_wait_preserves_the_decision() {
        let manager = ConsentManager::new(ConsentManagerOptions::default());
        let handle = request(&manager, "turn");
        let id = handle.id.clone();
        let future = wait_for_acp_consent(manager.clone(), handle, "turn".into(), false);
        assert!(manager.approve(&id, None, None).unwrap());
        assert_eq!(future.await, ("turn".into(), true));
        assert_eq!(manager.pending_count(), 0);
    }

    fn advertised_options() -> Value {
        json!({"sessionId": "agent", "configOptions": [
            {"type": "select", "id": "model", "category": "model", "currentValue": "a",
             "options": [{"value": "a", "name": "A"}]},
            {"type": "select", "id": "effort", "category": "thought_level", "currentValue": "low",
             "options": [{"value": "low", "name": "Low"}, {"value": "high", "name": "High"}]},
        ]})
    }

    #[test]
    fn model_is_set_before_the_advertised_effort() {
        assert_eq!(
            option_requests(Some("a"), Some("high"), &advertised_options()).unwrap(),
            vec![
                OptionRequest {
                    config_id: "model".into(),
                    value: "a".into(),
                    refused: MODEL_REFUSED,
                },
                OptionRequest {
                    config_id: "effort".into(),
                    value: "high".into(),
                    refused: EFFORT_REFUSED,
                },
            ]
        );
    }

    #[test]
    fn no_choice_sends_no_option_request() {
        assert_eq!(
            option_requests(None, None, &json!({"sessionId": "agent"})).unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn an_effort_the_agent_does_not_offer_is_refused_not_skipped() {
        let created = json!({"sessionId": "agent"});
        assert_eq!(
            option_requests(None, Some("high"), &created),
            Err(EFFORT_NOT_OFFERED)
        );
        // A model alone is still sent: the agent, not the gateway, decides whether it accepts it.
        assert_eq!(option_requests(Some("a"), None, &created).unwrap().len(), 1);
    }

    #[test]
    fn uploads_reach_acp_as_text_and_separate_image_blocks() {
        let body = json!({"messages":[
            {"role":"user","content":"earlier"},
            {"role":"user","content":[
                {"type":"text","text":"read this"},
                {"type":"text","text":"[File: name.txt]\nhello"},
                {"type":"image_url","image_url":{"url":"data:image/png;base64,AQID"}},
                {"type":"image_url","image_url":{"url":"https://example.invalid/ignore"}}
            ]}
        ]});
        for ask in [true, false] {
            let text = prompt_text(&body, None, ask, ("/fixture", "session"));
            assert!(text.contains("read this\n\n[File: name.txt]\nhello"));
            assert!(!text.contains("AQID"));
            let blocks = prompt_blocks(&body, text);
            assert_eq!(blocks.as_array().unwrap().len(), 2);
            assert_eq!(
                blocks[1],
                json!({"type":"image","mimeType":"image/png","data":"AQID"})
            );
        }
    }

    #[test]
    fn the_response_style_leads_the_prompt_and_the_default_adds_nothing() {
        let body = json!({"messages": [
            {"role": "user", "content": "first"},
            {"role": "assistant", "content": "answer"},
            {"role": "user", "content": "second"},
        ]});
        let plain = prompt_text(&body, None, false, ("/fixture", "session"));
        assert!(plain.starts_with("<chat-recovery-context>\n"));
        assert!(plain.contains("Original task: \"first\""));
        assert!(plain.contains("Assistant: \"answer\""));
        assert!(plain.ends_with("</chat-recovery-context>\n\nCurrent request:\nsecond"));
        let simple = prompt_text(&body, Some("simple"), false, ("/fixture", "session"));
        let style = crate::prompts::response_style("simple").unwrap();
        assert_eq!(
            simple,
            format!("<responseStyle>\n{style}\n</responseStyle>\n\n{plain}")
        );
    }

    #[test]
    fn current_turn_system_context_reaches_both_acp_prompt_modes() {
        let body = json!({"messages": [
            {"role": "user", "content": "previous request"},
            {"role": "system", "content": "fixture skill guidance"},
            {"role": "user", "content": "current request"},
        ]});
        for ask in [false, true] {
            let prompt = prompt_text(&body, None, ask, ("/fixture", "session"));
            assert_eq!(prompt.matches("fixture skill guidance").count(), 1);
            assert!(prompt.ends_with("current request"));
        }
    }
}
