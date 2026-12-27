//! Native sub-agent delegation for `agent` / `agent.spawn` calls.
//!
//! The host runs each specialist on the turn coordinator with the parent
//! turn's provider (rebuilt with the sub-agent system prompt), a tool
//! executor restricted to the requested tools plus `agent.message`, and an
//! in-memory history store. Nested events stream to the parent sink tagged
//! with the spawn call id. The durable transcript is the spawn result
//! payload itself, which the parent session's message persistence extracts
//! into `sub_agent_history` (see `services::sub_agent_history`).
use super::chat_turn::{
    SpawnHost, TurnConfig, TurnCoordinator, TurnEvent, TurnPersistence, TurnProvider,
    TurnRounds, TurnTool, TurnTools,
};
use crate::providers::openai_stream::EventSink;
use crate::{
    security::consent_executor::{ToolExecutionContext, ToolResult},
    tools::{
        agent_tools,
        runtime_tools,
        swarm_mailbox::SwarmMailbox,
    },
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};


/// Builds the child provider for one spawn: sub-agent system prompt plus the
/// sub-agent's own cache-route session id.
pub(crate) type ChildProviderFactory =
    Arc<dyn Fn(String, String) -> Arc<dyn TurnProvider> + Send + Sync>;

pub(crate) struct NativeSpawnHost {
    provider_for: ChildProviderFactory,
    tools: Arc<dyn TurnTools>,
    tool_definitions: Vec<TurnTool>,
    model: String,
    mailbox: Arc<SwarmMailbox>,
    group: String,
    round_started: AtomicBool,
}

impl NativeSpawnHost {
    pub(crate) fn new(
        provider_for: ChildProviderFactory,
        tools: Arc<dyn TurnTools>,
        tool_definitions: Vec<TurnTool>,
        model: String,
    ) -> Self {
        Self {
            provider_for,
            tools,
            tool_definitions,
            model,
            mailbox: Arc::new(SwarmMailbox::default()),
            group: uuid::Uuid::new_v4().to_string(),
            round_started: AtomicBool::new(false),
        }
    }

    fn known_tool(&self, name: &str) -> bool {
        name == "agent.message"
            || self.tool_definitions.iter().any(|tool| tool.name == name)
    }
}

struct MemoryStore {
    events: Mutex<Vec<TurnEvent>>,
}

impl TurnPersistence for MemoryStore {
    fn append<'a>(&'a self, event: TurnEvent) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.events.lock().unwrap().push(event);
            Ok(())
        })
    }
}

struct ChildTools {
    parent: Arc<dyn TurnTools>,
    mailbox: Arc<SwarmMailbox>,
    group: String,
    participant: String,
    allowed: HashSet<String>,
}

impl TurnTools for ChildTools {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        context: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        Box::pin(async move {
            if name == "agent.message" {
                let result = runtime_tools::agent_message(
                    input,
                    Some(self.group.as_str()),
                    Some(self.participant.as_str()),
                    &self.mailbox,
                )?;
                let data = result
                    .data
                    .as_ref()
                    .map(|data| serde_json::to_value(data).unwrap_or(Value::Null));
                return Ok(ToolResult {
                    ok: result.ok,
                    message: result.message,
                    data,
                });
            }
            if !self.allowed.contains(name) {
                return Ok(ToolResult::message(
                    false,
                    format!("Tool '{name}' is not available to this sub-agent"),
                ));
            }
            self.parent.execute(name, input, context).await
        })
    }
}

#[derive(Default)]
struct TapRecord {
    started_at: Option<u64>,
    completed_at: Option<u64>,
}

impl NativeSpawnHost {
    async fn run_child(
        &self,
        request: &agent_tools::SubAgentRequest,
        sub_agent_id: &str,
        parent_call_id: &str,
        context: &ToolExecutionContext,
        sink: &EventSink,
    ) -> Result<agent_tools::SubAgentRun, String> {
        let started = Instant::now();
        let allowed: HashSet<String> = request.allowed_tools.iter().cloned().collect();
        let mut child_tools = Vec::new();
        for tool in &self.tool_definitions {
            if allowed.contains(&tool.name) {
                child_tools.push(tool.clone());
            }
        }
        if let Some(definition) = runtime_tools::metadata()
            .as_array()
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| item["name"] == "agent.message")
            })
        {
            child_tools.push(super::chat_tools::turn_tool(definition, "agent.message"));
        }
        let mut system = request.system_prompt.clone();
        for section in super::chat_instructions::scoped_tools(&child_tools) {
            system.push_str("\n\n");
            system.push_str(section);
        }
        let provider = (self.provider_for)(system, sub_agent_id.to_owned());
        let executor = ChildTools {
            parent: self.tools.clone(),
            mailbox: self.mailbox.clone(),
            group: self.group.clone(),
            participant: request.description.clone(),
            allowed,
        };
        let store = MemoryStore {
            events: Mutex::new(Vec::new()),
        };
        let tap: Arc<Mutex<HashMap<String, TapRecord>>> = Arc::new(Mutex::new(HashMap::new()));
        let parent_sink = sink.clone();
        let call_id = parent_call_id.to_owned();
        let child_sink: EventSink = {
            let tap = tap.clone();
            Arc::new(move |mut event: Value| {
                let tap = tap.clone();
                let parent_sink = parent_sink.clone();
                let call_id = call_id.clone();
                Box::pin(async move {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as u64)
                        .unwrap_or(0);
                    if let Some(id) = event["call_id"].as_str() {
                        let mut records = tap.lock().unwrap();
                        let record = records.entry(id.to_owned()).or_default();
                        match event["type"].as_str() {
                            Some("tool_start") => record.started_at = Some(now),
                            Some("tool_result") => record.completed_at = Some(now),
                            _ => {}
                        }
                    }
                    event["parent_call_id"] = json!(call_id);
                    parent_sink(event).await
                })
            })
        };
        let mut child_context = context.clone();
        child_context.action_id = uuid::Uuid::new_v4().to_string();
        child_context.on_nested_event = None;
        let config = TurnConfig {
            model: self.model.clone(),
            tools: child_tools,
            initial_tool_names: None,
            rounds: TurnRounds::Bounded(request.max_rounds.max(1) as usize),
            max_tool_calls: 128,
            max_history_bytes: 8 * 1024 * 1024,
            max_tool_result_bytes: 16 * 1024,
            timeout: None,
            spawn_host: None,
        };
        let coordinator = TurnCoordinator {
            config,
            provider: provider.as_ref(),
            tools: &executor,
            persistence: &store,
        };
        let outcome = coordinator
            .run(vec![], request.prompt.clone(), &child_context, child_sink)
            .await;
        let cancelled = context.cancellation.is_cancelled();
        let events = store.events.lock().unwrap().clone();
        let mut segments = Vec::new();
        let mut content = String::new();
        let mut args_by_id: HashMap<String, Value> = HashMap::new();
        for event in &events {
            if let TurnEvent::Assistant {
                content: text,
                tool_calls,
                ..
            } = event
            {
                if !text.trim().is_empty() {
                    segments.push(json!({"type": "text", "content": text}));
                    content = text.clone();
                }
                for call in tool_calls {
                    let args = serde_json::from_str(&call.function.arguments)
                        .unwrap_or(Value::Null);
                    args_by_id.insert(call.id.clone(), args);
                }
            }
        }
        let mut tool_calls = Vec::new();
        for event in &events {
            if let TurnEvent::Tool {
                tool_call_id,
                name,
                result,
            } = event
            {
                let record = tap
                    .lock()
                    .unwrap()
                    .get(tool_call_id)
                    .map(|record| TapRecord {
                        started_at: record.started_at,
                        completed_at: record.completed_at,
                    })
                    .unwrap_or_default();
                tool_calls.push(json!({
                    "callId": tool_call_id,
                    "tool": name,
                    "args": args_by_id.get(tool_call_id).cloned().unwrap_or(Value::Null),
                    "ok": result.ok,
                    "message": result.message,
                    "data": result.data,
                    "startedAt": record.started_at,
                    "completedAt": record.completed_at,
                }));
            }
        }
        let duration_ms = started.elapsed().as_millis() as u64;
        match outcome {
            Ok(outcome) => {
                if !outcome.content.trim().is_empty() {
                    content = outcome.content;
                }
                Ok(agent_tools::SubAgentRun {
                    sub_agent_id: Some(sub_agent_id.to_owned()),
                    content,
                    segments,
                    tool_calls,
                    rounds: outcome.rounds as u32,
                    aborted: cancelled,
                    duration_ms,
                })
            }
            Err(error) => {
                if cancelled {
                    Ok(agent_tools::SubAgentRun {
                        sub_agent_id: Some(sub_agent_id.to_owned()),
                        content,
                        segments,
                        tool_calls,
                        rounds: 0,
                        aborted: true,
                        duration_ms,
                    })
                } else {
                    Err(format!("{error:?}"))
                }
            }
        }
    }
}

impl SpawnHost for NativeSpawnHost {
    fn spawn<'a>(
        &'a self,
        call_id: String,
        input: Value,
        context: ToolExecutionContext,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        Box::pin(async move {
            let fail = |message: &str| ToolResult::message(false, message.to_owned());
            let prompt = input["prompt"]
                .as_str()
                .map(str::trim)
                .unwrap_or_default()
                .to_owned();
            if prompt.is_empty() {
                return Ok(fail("prompt is required"));
            }
            let description = input["description"]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| prompt.chars().take(60).collect());
            let details = input["details"]
                .as_str()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned);
            let allowed_tools = match input["allowedTools"].as_str() {
                Some(explicit) => agent_tools::parse_allowed_tools(Some(explicit)),
                // Native search covers both files and content. Do not select
                // legacy aliases, write tools or an unrestricted terminal by default.
                None => [
                    "file.read",
                    "file.list",
                    "file.stat",
                    "search",
                    "web.search",
                    "web.fetch",
                ]
                .into_iter()
                .filter(|name| self.known_tool(name))
                .map(str::to_owned)
                .collect(),
            };
            let unknown: Vec<&str> = allowed_tools
                .iter()
                .map(String::as_str)
                .filter(|name| !self.known_tool(name))
                .collect();
            if !unknown.is_empty() {
                return Ok(fail(&format!(
                    "Sub-agent requested unknown tools: {}",
                    unknown.join(", ")
                )));
            }
            if allowed_tools.is_empty() {
                return Ok(fail("Sub-agent needs at least one allowed tool"));
            }
            if context.cancellation.is_cancelled() {
                return Ok(fail("Cancelled before sub-agent started"));
            }
            let request = agent_tools::SubAgentRequest {
                description: description.clone(),
                prompt,
                details: details.clone(),
                system_prompt: agent_tools::build_subagent_system_prompt(
                    &description,
                    details.as_deref(),
                ),
                allowed_tools,
                max_rounds: agent_tools::SUBAGENT_MAX_ROUNDS,
            };
            if !self.round_started.swap(true, Ordering::AcqRel) {
                self.mailbox.create_round(&self.group, 2);
            }
            let sub_agent_id = uuid::Uuid::new_v4().to_string();
            match self
                .run_child(&request, &sub_agent_id, &call_id, &context, &sink)
                .await
            {
                Ok(run) => {
                    let shaped = agent_tools::shape_spawn_result(
                        &run,
                        context.cancellation.is_cancelled(),
                    );
                    let ok = shaped["ok"].as_bool().unwrap_or(false);
                    let message = shaped["message"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    Ok(ToolResult {
                        ok,
                        message,
                        data: Some(shaped["data"].clone()),
                    })
                }
                Err(message) => Ok(ToolResult::message(
                    false,
                    format!("Sub-agent failed: {message}"),
                )),
            }
        })
    }
}

