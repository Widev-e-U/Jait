//! Bounded native chat/tool composition. Deliberately not mounted on HTTP.
//! Server code supplies configuration, authenticated context and persistence;
//! model arguments can only be input to an advertised tool.
mod request_context;
mod work_ledger;
use super::chat_events::SkillCard;
use crate::{
    execution::process_runner::ProcessCancellation,
    providers::openai_stream::{
        ACTIVE_BATCH_SINK, BatchEventSink, EventSink, MAX_TOOL_ARGUMENT_BYTES, OpenAiHttp,
        OpenAiToolCall, ParsedStream, ScopedBatchSink, StreamFailure,
    },
    providers::provider_retry::{
        MAX_PROVIDER_RETRY_ATTEMPTS, ProviderRetryNotice, provider_retry_delay_ms,
    },
    security::consent_executor::{
        ConsentAwareExecutor, ExecuteOptions, ToolExecutionContext, ToolResult,
    },
    security::project_tool_batch,
    tools::{
        browser_tools::password_preview,
        request_context::{ToolExcerptReferences, ToolExcerptSource, ToolExcerptSources},
        tool_schema_depth,
    },
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{sync::mpsc, time::Instant};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TurnEvent {
    /// A validated, owner-bound history checkpoint. It can never enter the
    /// persisted event log through a request or a serialized turn event.
    #[serde(skip)]
    HistoryCheckpoint {
        content: String,
        first_retained_id: Option<String>,
    },
    User {
        content: String,
    },
    /// Ephemeral model input. The durable user entry stores a label and the
    /// original data lives in the associated user display segments.
    #[serde(skip)]
    UploadedUser {
        content: String,
        parts: Value,
    },
    /// `chat.ts:4558-4562`: an internal continuation enters provider history as a user message,
    /// while the chat shows only the optional one-line notice. The notification text never becomes
    /// a visible user bubble, and a turn without a notice persists no chat row at all.
    SyntheticUser {
        // The text is sent to the provider for this turn only.
        #[serde(skip)]
        content: String,
        notice: Option<String>,
    },
    Steering {
        content: Value,
        receipt: Value,
    },
    Assistant {
        content: String,
        thinking: String,
        tool_calls: Vec<OpenAiToolCall>,
    },
    Tool {
        tool_call_id: String,
        name: String,
        result: ToolResult,
    },
}
impl TurnEvent {
    /// Matches agent-loop.ts: tool messages use tool_call_id, never name;
    /// assistant thinking is replayed as reasoning_content.
    pub fn to_message(&self) -> Value {
        match self {
            Self::HistoryCheckpoint { content, .. } => json!({"role":"system","content":content}),
            Self::User { content } => json!({"role":"user","content":content}),
            Self::UploadedUser { parts, .. } => json!({"role":"user","content":parts}),
            Self::SyntheticUser { content, .. } => json!({"role":"user","content":content}),
            Self::Steering { content, .. } => json!({"role":"user","content":content}),
            Self::Assistant {
                content,
                thinking,
                tool_calls,
            } => {
                let mut message =
                    json!({"role":"assistant","content":content,"reasoning_content":thinking});
                if !tool_calls.is_empty() {
                    message["tool_calls"] = json!(tool_calls);
                }
                message
            }
            Self::Tool {
                tool_call_id,
                result,
                ..
            } => {
                json!({"role":"tool","tool_call_id":tool_call_id,"content":serde_json::to_string(result).expect("serializable tool result")})
            }
        }
    }
}

/// Implementations bind owner/session outside model-visible data. A successful
/// append means durable acceptance; failures stop the turn before further effects.
pub trait TurnPersistence: Send + Sync {
    /// Durable bounded backends must override this preflight. The session lease
    /// must exclude all other writers until all admitted records are appended.
    /// The default is suitable only for unbounded in-memory test adapters.
    fn check_capacity(
        &self,
        _events: usize,
        _bytes: usize,
        _max_event_bytes: usize,
    ) -> BoxFuture<'_, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
    /// Revalidate authority immediately before starting a new external effect.
    /// This is a point-in-time check, not an atomic fence against revocation.
    fn check_authority(&self) -> BoxFuture<'_, Result<(), String>> {
        self.check_capacity(0, 0, 0)
    }
    fn append(&self, event: TurnEvent) -> BoxFuture<'_, Result<(), String>>;

    fn active_trace_message(&self) -> BoxFuture<'_, Option<Arc<str>>> {
        Box::pin(async { None })
    }

    /// Checkpoints are disposable model context. Failure to cache a live
    /// summary cannot fail a turn or permit a write to the message journal.
    fn save_history_checkpoint(
        &self,
        _checkpoint: GeneratedCheckpoint,
        _cancellation: ProcessCancellation,
    ) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}
/// Source-backed boundaries in a native request, separate from the model payload.
#[derive(Clone, Copy)]
pub struct RequestPromptPositions {
    pub current: usize,
    pub prior: Option<usize>,
}

/// Provenance carried separately from the native provider request.
#[derive(Clone, Copy, Default)]
pub struct RequestSources<'a> {
    pub(super) presentation: super::chat_instructions::Presentation,
    pub(super) excerpts: Option<ToolExcerptReferences<'a>>,
    pub(super) checkpoint: Option<RequestCheckpoint<'a>>,
    pub(super) prior_instruction: Option<RequestPriorInstruction<'a>>,
}

#[derive(Clone, Copy)]
pub(super) struct RequestPriorInstruction<'a> {
    pub(super) chat_id: &'a str,
    pub(super) message_id: &'a str,
}

#[derive(Clone, Copy)]
pub(super) struct RequestCheckpoint<'a> {
    pub(super) chat_id: &'a str,
    pub(super) source: &'a HistoryCheckpointSource,
    pub(super) system_index: usize,
}

pub trait TurnProvider: Send + Sync {
    /// Some providers receive ordinary project tools on a separate transport.
    fn has_external_project_grant(&self) -> bool {
        false
    }

    fn periodic_reminder(&self) -> Option<&str> {
        None
    }

    /// Remaining estimated input tokens after provider-specific instructions.
    /// No advertised limit still leaves history, tool and time bounds in force.
    fn input_token_budget(&self) -> usize {
        usize::MAX
    }
    fn uses_saved_history_checkpoints(&self) -> bool {
        false
    }

    fn compact_history<'a>(
        &'a self,
        _input: CompactionInput<'a>,
        _cancellation: &'a ProcessCancellation,
    ) -> Option<BoxFuture<'a, Option<GeneratedCheckpoint>>> {
        None
    }

    fn stream<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>>;

    /// Native model routes can project each request to their context window.
    /// CLI and paired providers own their context and receive the usual body.
    fn stream_for_turn<'a>(
        &'a self,
        body: Value,
        _current_prompt: usize,
        _input_budget: f64,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        self.stream(body, cancellation, sink)
    }

    fn stream_with_prompt_positions<'a>(
        &'a self,
        body: Value,
        prompts: RequestPromptPositions,
        input_budget: f64,
        _sources: RequestSources<'a>,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        self.stream_for_turn(body, prompts.current, input_budget, cancellation, sink)
    }
}
impl TurnProvider for OpenAiHttp {
    fn uses_saved_history_checkpoints(&self) -> bool {
        true
    }

    fn stream<'a>(
        &'a self,
        body: Value,
        cancellation: &'a ProcessCancellation,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
        Box::pin(OpenAiHttp::stream(self, body, cancellation, sink))
    }
}
pub trait TurnTools: Send + Sync {
    fn execution_snapshots(
        &self,
        _context: &ToolExecutionContext,
    ) -> Vec<crate::services::background_command_monitor::ExecutionSnapshot> {
        Vec::new()
    }
    fn execute<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        context: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>>;
}
impl TurnTools for ConsentAwareExecutor {
    fn execute<'a>(
        &'a self,
        name: &'a str,
        input: &'a Value,
        context: &'a ToolExecutionContext,
    ) -> BoxFuture<'a, Result<ToolResult, String>> {
        Box::pin(ConsentAwareExecutor::execute(
            self,
            name,
            input,
            context,
            ExecuteOptions::default(),
        ))
    }
}

#[derive(Clone, Debug)]
pub struct TurnTool {
    pub name: String,
    pub description: String,
    pub parameters: std::borrow::Cow<'static, Value>,
    /// Existing clients can invoke the alias, while model discovery uses the public name.
    pub compatibility_only: bool,
}
pub(super) const MAX_CHECKPOINT_INTERVAL: usize = 200;
pub(super) const MAX_TOOL_CALLS_PER_ROUND: usize = 128;
pub(super) const MAX_ADVERTISED_TOOLS: usize = 128;

const AUTONOMOUS_CHECKPOINT: &str = "[AUTONOMOUS CHECKPOINT] Reassess the original request and the work completed so far. \
Do not repeat completed investigation or identical tool calls. Continue with the smallest \
remaining actions, verify the outcome, and give the user a final answer as soon as the task \
 is complete. If external input is genuinely required, explain that blocker normally.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRounds {
    Bounded(usize),
    Continuous { checkpoint_every: usize },
}

impl TurnRounds {
    fn reminder_due(self, request: usize) -> bool {
        matches!(self, Self::Continuous { .. }) && request > 1 && (request - 1).is_multiple_of(4)
    }
}

/// Runs `agent`/`agent.spawn` delegation for one turn. Implemented by the
/// chat runtime with the turn's provider, tool executor and swarm mailbox.
pub trait SpawnHost: Send + Sync {
    fn spawn<'a>(
        &'a self,
        call_id: String,
        input: Value,
        context: ToolExecutionContext,
        sink: EventSink,
    ) -> BoxFuture<'a, Result<ToolResult, String>>;
}

#[derive(Clone)]
pub struct TurnConfig {
    pub model: String,
    pub tools: Vec<TurnTool>,
    /// A native chat can expose a small initial menu and activate additional
    /// authorized tools after discovery. None exposes the full menu.
    pub initial_tool_names: Option<HashSet<String>>,
    pub rounds: TurnRounds,
    /// Total for a bounded turn, or the maximum batch size for a continuous turn.
    pub max_tool_calls: usize,
    pub max_history_bytes: usize,
    pub max_tool_result_bytes: usize,
    /// Optional whole-turn budget, renewed per round for continuous turns.
    pub timeout: Option<Duration>,
    /// Delegation host for `agent`/`agent.spawn` calls in this turn.
    pub spawn_host: Option<Arc<dyn SpawnHost>>,
}

impl std::fmt::Debug for TurnConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TurnConfig")
            .field("model", &self.model)
            .field("tools", &self.tools)
            .field("initial_tool_names", &self.initial_tool_names)
            .field("rounds", &self.rounds)
            .field("max_tool_calls", &self.max_tool_calls)
            .field("max_history_bytes", &self.max_history_bytes)
            .field("max_tool_result_bytes", &self.max_tool_result_bytes)
            .field("timeout", &self.timeout)
            .field("spawn_host", &self.spawn_host.is_some())
            .finish()
    }
}
impl TurnConfig {
    pub(crate) fn validate(&self) -> Result<(), TurnError> {
        self.tools().map(|_| ())
    }
    fn initially_advertises(&self, tool: &TurnTool) -> bool {
        !tool.compatibility_only
            && self
                .initial_tool_names
                .as_ref()
                .is_none_or(|names| names.contains(&tool.name))
    }

    fn tools(&self) -> Result<HashMap<String, &TurnTool>, TurnError> {
        let valid_rounds = match self.rounds {
            TurnRounds::Bounded(rounds) => (1..=64).contains(&rounds),
            TurnRounds::Continuous { checkpoint_every } => {
                (1..=MAX_CHECKPOINT_INTERVAL).contains(&checkpoint_every)
            }
        };
        let advertised_tools = self
            .tools
            .iter()
            .filter(|tool| self.initially_advertises(tool))
            .count();
        if self.model.trim().is_empty()
            || !valid_rounds
            || !(1..=MAX_TOOL_CALLS_PER_ROUND).contains(&self.max_tool_calls)
            || !(1024..=8 * 1024 * 1024).contains(&self.max_history_bytes)
            || !(256..=1024 * 1024).contains(&self.max_tool_result_bytes)
            || self
                .timeout
                .is_some_and(|timeout| timeout.is_zero() || timeout > Duration::from_secs(3600))
            || advertised_tools > MAX_ADVERTISED_TOOLS
        {
            return Err(TurnError::InvalidConfiguration);
        }
        let mut tools = HashMap::new();
        for tool in &self.tools {
            let wire_name = tool.name.replace('.', "_");
            if wire_name.is_empty()
                || wire_name.len() > 64
                || !wire_name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                || !tool.parameters.is_object()
                || tools.insert(wire_name, tool).is_some()
            {
                // Never guess an inverse when names collide after dot conversion.
                return Err(TurnError::InvalidConfiguration);
            }
        }
        Ok(tools)
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum TurnError {
    InvalidConfiguration,
    Cancelled,
    TimedOut,
    RoundLimit,
    ToolCallLimit,
    HistoryLimit,
    InvalidHistory,
    InvalidToolCalls,
    EventConsumer,
    Provider(String),
    ProviderHttp {
        status: u16,
        message: String,
    },
    ProviderStreamRetryExhausted,
    ProviderContextLimit,
    /// The provider refused a setting the user chose. The text is fixed and safe to show.
    SettingRejected(&'static str),
    Persistence(String),
}
#[derive(Debug, PartialEq, Eq)]
pub struct TurnOutcome {
    pub usage_summary: Option<Value>,
    pub rounds: usize,
    pub tool_calls: usize,
    pub content: String,
}

pub(crate) struct NativeSteeringMessage {
    pub(crate) ticket: Arc<crate::providers::steering_dispatcher::SteeringTicket>,
    pub content: Value,
    pub receipt: Value,
}

#[derive(Default)]
pub(super) struct TurnInputs<'a> {
    pub presentation: super::chat_instructions::Presentation,
    pub initial_deadline: Option<Instant>,
    pub skill_card: Option<SkillCard>,
    pub steering: Option<mpsc::Receiver<NativeSteeringMessage>>,
    pub todos: &'a [Value],
}

// Only lightweight replay metadata survives outside the model's working window.
#[derive(Default)]
pub(crate) struct ReplayPrefix {
    pub(crate) tool_ids: HashSet<String>,
    pub(crate) todos: Vec<Value>,
}

pub struct TurnHistory<T> {
    pub(crate) prefix: ReplayPrefix,
    pub(crate) messages: Vec<T>,
    pub(crate) prompts: Vec<(usize, String)>,
    pub(crate) tool_sources: ToolExcerptSources,
    pub(crate) checkpoint: Option<ReplayCheckpoint>,
    pub(crate) imported_checkpoint: Option<HistoryCheckpointSource>,
    pub(crate) summarized_imported_prompts: u64,
}

impl<T> TurnHistory<T> {
    pub(crate) fn new(messages: Vec<T>) -> Self {
        Self {
            prefix: ReplayPrefix::default(),
            messages,
            prompts: Vec::new(),
            tool_sources: ToolExcerptSources::new(),
            checkpoint: None,
            imported_checkpoint: None,
            summarized_imported_prompts: 0,
        }
    }
}

pub(crate) struct HistoryCheckpointSource {
    pub(super) system_index: usize,
    pub(super) first_retained_id: String,
    pub(super) original_units: usize,
}

pub(crate) struct ReplayCheckpoint {
    pub(crate) first_retained: usize,
    pub(crate) first_retained_id: String,
    pub(crate) summary: String,
    pub(crate) summarized_prompts: u64,
}

pub struct CompactionInput<'a> {
    pub(crate) messages: &'a [Value],
    pub(crate) tools: &'a [Value],
    pub(crate) prompts: &'a [(usize, String)],
    pub(crate) current_prompt: usize,
    pub(crate) summarized_prompts: u64,
    pub(crate) model: &'a str,
}

#[derive(Clone)]
pub struct GeneratedCheckpoint {
    pub(crate) first_retained: usize,
    /// A missing ID means the current durably admitted user prompt is retained.
    pub(crate) first_retained_id: Option<String>,
    pub(crate) summary: String,
    pub(crate) summarized_prompts: u64,
}

/// Callers must lease the authenticated session for the full turn. Independent
/// coordinators must never concurrently append/execute against the same session.
pub struct TurnCoordinator<'a> {
    pub config: TurnConfig,
    pub provider: &'a dyn TurnProvider,
    pub tools: &'a dyn TurnTools,
    pub persistence: &'a dyn TurnPersistence,
}

struct CodeModeInvoke<'a, 'turn> {
    turn: &'a TurnCoordinator<'turn>,
    nested_budget: &'a mut usize,
    total_calls: &'a mut usize,
    schedule: bool,
    ledger: &'a mut work_ledger::WorkLedger,
    execution_context: &'a ToolExecutionContext,
    sink: &'a EventSink,
    call_id: &'a str,
    round: usize,
}

impl crate::tools::code_mode::Invoke for CodeModeInvoke<'_, '_> {
    fn invoke(&mut self, name: String, args: Value) -> crate::tools::code_mode::InvokeFuture<'_> {
        let turn = self.turn;
        let nested_budget = &mut *self.nested_budget;
        let total_calls = &mut *self.total_calls;
        let schedule = self.schedule;
        let ledger = &mut *self.ledger;
        let execution_context = self.execution_context;
        let sink = self.sink;
        let call_id = self.call_id;
        let round = self.round;
        Box::pin(async move {
            if *nested_budget == 0 {
                return Err("Turn tool call limit reached".to_owned());
            }
            *nested_budget -= 1;
            *total_calls += 1;
            turn.persistence
                .check_authority()
                .await
                .map_err(|_| "Session is no longer available")?;
            if schedule && let Some(skipped) = ledger.redundant(&name, &args) {
                return Ok(skipped);
            }
            let mut child = execution_context.clone();
            child.action_id = uuid::Uuid::new_v4().to_string();
            let id = child.action_id.clone();
            sink(json!({
                "type":"tool_start", "call_id":id, "tool":name,
                "args":password_preview(&name, &args).as_ref().unwrap_or(&args), "parent_call_id":call_id,
            }))
            .await
            .map_err(|_| "Event delivery stopped")?;
            let result = turn
                .tools
                .execute(&name, &args, &child)
                .await
                .unwrap_or_else(|_| ToolResult::message(false, "Tool execution failed"));
            if schedule {
                ledger.record(&name, &args, &result, round);
            }
            sink(json!({
                "type":"tool_result", "call_id":id, "tool":name,
                "ok":result.ok, "message":result.message, "parent_call_id":call_id,
            }))
            .await
            .map_err(|_| "Event delivery stopped")?;
            Ok(result)
        })
    }
}
struct ByteCounter(usize);
impl std::io::Write for ByteCounter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0 = self.0.saturating_add(buf.len());
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) fn json_encoded_len<T: serde::Serialize + ?Sized>(
    value: &T,
) -> Result<usize, serde_json::Error> {
    let mut counter = ByteCounter(0);
    serde_json::to_writer(&mut counter, value)?;
    Ok(counter.0)
}

fn bounded_tool_result(name: &str, mut result: ToolResult, budget: usize) -> ToolResult {
    let fits = |result: &ToolResult| json_encoded_len(result).is_ok_and(|bytes| bytes <= budget);
    if fits(&result) {
        return result;
    }
    // A native turn advertises trusted schemas separately. Keep every ranked
    // name for activation instead of losing the whole batch to duplicate schemas.
    if name == "tools.search"
        && result.ok
        && let Some(data) = result.data.as_mut()
        && data["results"].is_array()
        && let Some(matches) = data.get_mut("matches").and_then(Value::as_array_mut)
    {
        for entry in matches.iter_mut().filter_map(Value::as_object_mut) {
            entry.remove("parameters");
        }
        result.message =
            "Parameter schemas omitted to fit the result. Use the advertised tools.".into();
        if fits(&result) {
            return result;
        }
        return ToolResult::message(
            false,
            "Search results exceed the size limit. Reduce limitPerQuery or split the batch.",
        );
    }
    ToolResult::message(false, "Tool result exceeds size limit; output omitted")
}

fn wire_tool_schema(tool: &TurnTool) -> Value {
    let parameters = match &tool.parameters {
        std::borrow::Cow::Borrowed(static_params) => {
            static PRUNED_STATIC: std::sync::LazyLock<std::sync::Mutex<HashMap<usize, Value>>> =
                std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));
            let key = (*static_params as *const Value) as usize;
            if let Ok(cache) = PRUNED_STATIC.lock()
                && let Some(cached) = cache.get(&key)
            {
                cached.clone()
            } else {
                let pruned = tool_schema_depth::prune(static_params);
                if let Ok(mut cache) = PRUNED_STATIC.lock() {
                    cache.insert(key, pruned.clone());
                }
                pruned
            }
        }
        std::borrow::Cow::Owned(params) => tool_schema_depth::prune(params),
    };
    let function = serde_json::Map::from_iter([
        (
            "name".to_owned(),
            Value::String(tool.name.replace('.', "_")),
        ),
        (
            "description".to_owned(),
            Value::String(tool.description.clone()),
        ),
        ("parameters".to_owned(), parameters),
    ]);
    Value::Object(serde_json::Map::from_iter([
        ("type".to_owned(), Value::String("function".into())),
        ("function".to_owned(), Value::Object(function)),
    ]))
}

fn activate_discovered_tools(
    schemas: &mut Vec<Value>,
    available: &HashMap<String, &TurnTool>,
    source: &str,
    result: &ToolResult,
) {
    if !result.ok {
        return;
    }
    match source {
        // Loop tools are mounted separately from the project search registry.
        // Discovering an existing goal or creating one should be sufficient.
        "loop.goal" | "loop.status" => {
            activate_tools(schemas, available, crate::tools::loop_tools::MANAGEMENT);
        }
        "tools.search" | "jait.catalog" => {
            if let Some(matches) = result.data.as_ref().and_then(|d| d["matches"].as_array()) {
                activate_tools(
                    schemas,
                    available,
                    matches.iter().filter_map(|item| item["name"].as_str()),
                );
            }
        }
        _ => {}
    }
}

fn activate_tools<'a>(
    schemas: &mut Vec<Value>,
    available: &HashMap<String, &TurnTool>,
    names: impl IntoIterator<Item = &'a str>,
) {
    for name in names {
        if schemas.len() == MAX_ADVERTISED_TOOLS {
            break;
        }
        let wire_name = name.replace('.', "_");
        if let Some(tool) = available.get(&wire_name)
            && tool.name == name
            && !tool.compatibility_only
            && !wire_tool_names(schemas).any(|known| known == wire_name)
        {
            // Use the authorized definition, never parameters from a tool result.
            schemas.push(wire_tool_schema(tool));
        }
    }
}

fn wire_tool_names(schemas: &[Value]) -> impl Iterator<Item = &str> {
    schemas
        .iter()
        .filter_map(|schema| schema["function"]["name"].as_str())
}

impl TurnCoordinator<'_> {
    pub async fn run(
        &self,
        history: Vec<Value>,
        user_content: String,
        context: &ToolExecutionContext,
        sink: EventSink,
    ) -> Result<TurnOutcome, TurnError> {
        self.run_with_skill_card(
            TurnHistory::new(history),
            TurnEvent::User {
                content: user_content,
            },
            context,
            sink,
            TurnInputs::default(),
        )
        .await
    }

    /// `event` is the turn's user-role entry; internal continuations pass a `SyntheticUser` so the
    /// model sees the notification while the chat only shows the notice line.
    pub(super) async fn run_with_skill_card(
        &self,
        history: TurnHistory<Value>,
        user: TurnEvent,
        context: &ToolExecutionContext,
        sink: EventSink,
        inputs: TurnInputs<'_>,
    ) -> Result<TurnOutcome, TurnError> {
        let TurnInputs {
            presentation,
            initial_deadline,
            mut skill_card,
            mut steering,
            todos,
        } = inputs;
        let tools = self.config.tools()?;
        let schedule =
            tools.contains_key("terminal_execution") && tools.contains_key("terminal_run");
        let mut ledger = work_ledger::WorkLedger::default();
        if tools.contains_key("todo") {
            ledger.set_todos(todos);
        }
        let mut deadline = initial_deadline
            .or_else(|| self.config.timeout.map(|timeout| Instant::now() + timeout));
        check_cancelled(&context.cancellation)?;
        let TurnHistory {
            prefix,
            messages: mut history,
            mut prompts,
            mut tool_sources,
            checkpoint,
            imported_checkpoint,
            summarized_imported_prompts,
        } = history;
        let can_trace_tools = self.provider.uses_saved_history_checkpoints()
            && tools
                .get("chat_traces")
                .is_some_and(|tool| tool.name == "chat.traces" && !tool.compatibility_only);
        let mut active_trace = None;
        let mut checkpoint_source = imported_checkpoint;
        let mut summarized_prompts = summarized_imported_prompts;
        let (mut ids, mut history_bytes) =
            validate_turn_history_with_bytes(&history, self.config.max_history_bytes)?;
        // The SQLite reader validated evicted exchanges. Their IDs must still
        // reject replay, even when a checkpoint further shortens this request.
        if !ids.is_disjoint(&prefix.tool_ids) {
            return Err(TurnError::InvalidHistory);
        }
        ids.extend(prefix.tool_ids);
        if self.provider.uses_saved_history_checkpoints()
            && let Some(ReplayCheckpoint {
                first_retained,
                first_retained_id,
                summary,
                summarized_prompts: saved_count,
            }) = checkpoint
            && first_retained < history.len()
        {
            let original_units = summary.encode_utf16().count();
            let mut replay = vec![json!({"role":"system", "content":summary})];
            replay.extend_from_slice(&history[first_retained..]);
            replay.push(user.to_message());
            if validate_turn_history(&replay, self.config.max_history_bytes).is_ok() {
                replay.pop();
                history = replay;
                history_bytes = json_encoded_len(&history).map_err(|_| TurnError::HistoryLimit)?;
                prompts.retain_mut(|(index, _)| {
                    if *index < first_retained {
                        return false;
                    }
                    *index = *index - first_retained + 1;
                    true
                });
                summarized_prompts = saved_count;
                checkpoint_source = Some(HistoryCheckpointSource {
                    system_index: 0,
                    first_retained_id,
                    original_units,
                });
            }
        }
        let mut current_prompt = history.len();
        let prior_instruction = if self.provider.uses_saved_history_checkpoints() {
            prompts.last()
        } else {
            None
        };
        let mut prior_prompt = prior_instruction.map(|(index, _)| *index);
        let mut can_compact = !prompts.is_empty()
            && matches!(
                user,
                TurnEvent::User { .. } | TurnEvent::UploadedUser { .. }
            );
        let synthetic = matches!(&user, TurnEvent::SyntheticUser { .. });
        let mut learned_budget = usize::MAX;
        // Preparing immutable schemas can overlap the durable user-message
        // write. Both finish before the first provider request is constructed.
        let (stored, mut schemas) = tokio::join!(
            self.persist_tracked(&mut history, &mut history_bytes, user, deadline),
            async {
                self.config
                    .tools
                    .iter()
                    .filter(|tool| self.config.initially_advertises(tool))
                    .map(wire_tool_schema)
                    .collect::<Vec<_>>()
            }
        );
        stored?;
        let mut schemas_bytes = json_encoded_len(&schemas).map_err(|_| TurnError::HistoryLimit)?;
        let mut unreported_input_budget = f64::INFINITY;
        let mut usage = crate::providers::openai_stream::ReportedTokens::default();
        let mut total_calls = 0;
        let mut steering_head = None;
        let mut committed_content_length = 0;
        let mut committed_thinking_length = 0;
        let mut committed_segments = 0;
        let mut round = 0;
        loop {
            round += 1;
            check_cancelled(&context.cancellation)?;
            // The previous round finished its provider request and durable tool results.
            // Give the next round its own deadline while keeping stalled rounds bounded.
            if round > 1 && matches!(self.config.rounds, TurnRounds::Continuous { .. }) {
                deadline = self.config.timeout.map(|timeout| Instant::now() + timeout);
            }
            let final_round = self.config.rounds == TurnRounds::Bounded(round);
            if let TurnRounds::Continuous { checkpoint_every } = self.config.rounds
                && round > 1
                && (round - 1).is_multiple_of(checkpoint_every)
            {
                // Only TurnEvents are persisted. This system message guides the
                // model during this turn and never appears in the transcript.
                history.retain(|message| {
                    message["role"] != "system" || message["content"] != AUTONOMOUS_CHECKPOINT
                });
                history.push(json!({"role":"system", "content":AUTONOMOUS_CHECKPOINT}));
                history_bytes = json_encoded_len(&history).map_err(|_| TurnError::HistoryLimit)?;
            }
            if let Some(input) = &mut steering {
                let mut batch = Vec::new();
                batch.extend(steering_head.take());
                if final_round {
                    // Reserve the final request for guidance already admitted. Later sends
                    // receive a conflict and can use the ordinary chat queue.
                    input.close();
                    while let Some(message) =
                        bounded(input.recv(), &context.cancellation, deadline).await?
                    {
                        batch.push(message);
                    }
                } else {
                    batch.extend((0..input.len()).filter_map(|_| input.try_recv().ok()));
                }
                for message in batch {
                    check_cancelled(&context.cancellation)?;
                    if !message.ticket.begin_delivery() {
                        continue;
                    }
                    self.persist_tracked(
                        &mut history,
                        &mut history_bytes,
                        TurnEvent::Steering {
                            content: message.content,
                            receipt: message.receipt.clone(),
                        },
                        deadline,
                    )
                    .await?;
                    if !message.receipt.is_null() {
                        emit_tool_event(&sink, message.receipt, &context.cancellation, deadline)
                            .await?;
                    }
                }
            }
            let mut compacted_bytes = 0;
            let checkpoint = if can_compact {
                let compaction = self.provider.compact_history(
                    CompactionInput {
                        messages: &history,
                        tools: &schemas,
                        prompts: &prompts,
                        current_prompt,
                        summarized_prompts,
                        model: &self.config.model,
                    },
                    &context.cancellation,
                );
                if let Some(compaction) = compaction {
                    can_compact = false;
                    bounded(
                        self.persistence.check_authority(),
                        &context.cancellation,
                        deadline,
                    )
                    .await?
                    .map_err(TurnError::Persistence)?;
                    bounded(compaction, &context.cancellation, deadline).await?
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(checkpoint) = checkpoint {
                let mut replay = vec![json!({"role":"system", "content":checkpoint.summary})];
                replay.extend_from_slice(&history[checkpoint.first_retained..]);
                if validate_turn_history(&replay, self.config.max_history_bytes).is_ok() {
                    current_prompt = current_prompt - checkpoint.first_retained + 1;
                    prior_prompt = prior_prompt
                        .and_then(|index| index.checked_sub(checkpoint.first_retained))
                        .map(|index| index + 1);
                    checkpoint_source =
                        checkpoint
                            .first_retained_id
                            .as_ref()
                            .map(|id| HistoryCheckpointSource {
                                system_index: 0,
                                first_retained_id: id.clone(),
                                original_units: checkpoint.summary.encode_utf16().count(),
                            });
                    bounded(
                        self.persistence
                            .save_history_checkpoint(checkpoint, context.cancellation.clone()),
                        &context.cancellation,
                        deadline,
                    )
                    .await?;
                    history = replay;
                    let previous_bytes = history_bytes;
                    history_bytes =
                        json_encoded_len(&history).map_err(|_| TurnError::HistoryLimit)?;
                    compacted_bytes = previous_bytes.saturating_sub(history_bytes);
                }
            }
            let live_view = if schedule {
                ledger.refresh(self.tools.execution_snapshots(context), round);
                ledger.render(round)
            } else {
                None
            };
            // The reference refreshes one model-only reminder every four
            // completed rounds. Keep it out of history and compaction.
            let reminder = if self.config.rounds.reminder_due(round) {
                self.provider.periodic_reminder()
            } else {
                None
            };
            let prepended = usize::from(live_view.is_some()) + usize::from(reminder.is_some());
            let prompt_positions = RequestPromptPositions {
                current: current_prompt + prepended,
                prior: prior_prompt.map(|index| index + prepended),
            };
            // Rebuild only for retry. The provider owns and can adjust its copy
            // of the request without cloning it on the successful path.
            let build_body = || {
                let mut body = json!({
                    "model": self.config.model,
                    "messages": null,
                    "stream": true,
                    "stream_options": {"include_usage": true},
                });
                let mut messages = history.clone();
                if let Some(text) = &live_view {
                    messages.insert(0, json!({"role":"system","content":text}));
                }
                if let Some(text) = reminder {
                    messages.insert(0, json!({"role":"system","content":text}));
                }
                body["messages"] = Value::Array(messages);
                if !schemas.is_empty() {
                    body["tools"] = Value::Array(schemas.clone());
                }
                body
            };
            let excerpts = can_trace_tools.then_some(ToolExcerptReferences {
                chat: &context.session_id,
                sources: &tool_sources,
            });
            let sources = RequestSources {
                presentation,
                excerpts,
                checkpoint: checkpoint_source.as_ref().map(|source| RequestCheckpoint {
                    chat_id: &context.session_id,
                    source,
                    system_index: source.system_index + prepended,
                }),
                prior_instruction: prior_instruction
                    .filter(|(_, message_id)| prior_prompt.is_some() && !message_id.is_empty())
                    .map(|(_, message_id)| RequestPriorInstruction {
                        chat_id: &context.session_id,
                        message_id,
                    }),
            };
            let fit_body = |mut body, budget| {
                let prompt =
                    request_context::fit(&mut body, budget, prompt_positions, synthetic, excerpts)
                        .ok_or(TurnError::SettingRejected(request_context::TOO_LARGE))?;
                Ok::<_, TurnError>((body, prompt))
            };
            let retry_body = |fit_budget| {
                let body = build_body();
                match fit_budget {
                    Some(budget) => fit_body(body, budget),
                    None => Ok((body, prompt_positions)),
                }
            };
            let mut request_budget = self.provider.input_token_budget().min(learned_budget);
            let mut reductions = 0;
            let mut fit_budget = None;
            let mut body = build_body();
            let mut projected_prompts = prompt_positions;
            if request_budget != usize::MAX && request_context::estimate(&body) > request_budget {
                fit_budget = Some(request_budget);
                (body, projected_prompts) = fit_body(body, request_budget)?;
            }
            // Fast upper-bound avoids walking the entire request body on normal turns.
            let fast_upper = history_bytes
                .saturating_add(schemas_bytes)
                .saturating_add(reminder.map_or(0, |v| v.len().saturating_mul(6) + 64))
                .saturating_add(self.config.model.len())
                .saturating_add(
                    live_view
                        .as_ref()
                        .map_or(0, |v| v.len().saturating_mul(6) + 64),
                )
                .saturating_add(256);
            if fast_upper > self.config.max_history_bytes
                && json_encoded_len(&body).map_err(|_| TurnError::HistoryLimit)?
                    > self.config.max_history_bytes
            {
                return Err(TurnError::HistoryLimit);
            }
            if let Some(frames) = skill_card
                .take()
                .and_then(|card| card.frames(&context.session_id))
            {
                // The user/request and each stream frame are owner-checked and committed
                // before delivery. Recheck authority before entering the provider.
                for frame in frames {
                    emit_tool_event(&sink, frame, &context.cancellation, deadline).await?;
                }
            }
            let mut attempt = 0;
            let mut context_attempt = 0;
            let mut input_budget = unreported_input_budget;
            let (result, partial, attempt_id, reduced_tools) = loop {
                // The original schema list already records the tools when the
                // request fit unchanged. Retain the reduced names only when fit
                // removed schemas from the request.
                let reduced_tools = fit_budget.map(|_| {
                    wire_tool_names(
                        body["tools"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or_default(),
                    )
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
                });
                let attempt_id = uuid::Uuid::new_v4().to_string();
                let (round_sink, partial) = partial_sink(
                    sink.clone(),
                    attempt_id.clone(),
                    std::mem::take(&mut compacted_bytes),
                );
                bounded(
                    self.persistence.check_authority(),
                    &context.cancellation,
                    deadline,
                )
                .await?
                .map_err(TurnError::Persistence)?;
                let outer_batch = ACTIVE_BATCH_SINK
                    .try_with(|scoped| {
                        (scoped.sink_ptr == Arc::as_ptr(&sink) as *const () as usize)
                            .then(|| scoped.batch.clone())
                    })
                    .ok()
                    .flatten();
                let result = if let Some(outer_batch) = outer_batch {
                    let round_sink_ptr = Arc::as_ptr(&round_sink) as *const () as usize;
                    let round_batch =
                        partial_batch_sink(outer_batch, partial.clone(), attempt_id.clone());
                    bounded(
                        ACTIVE_BATCH_SINK.scope(
                            ScopedBatchSink {
                                sink_ptr: round_sink_ptr,
                                batch: round_batch,
                            },
                            self.provider.stream_with_prompt_positions(
                                body,
                                projected_prompts,
                                input_budget,
                                sources,
                                &context.cancellation,
                                round_sink,
                            ),
                        ),
                        &context.cancellation,
                        deadline,
                    )
                    .await
                } else {
                    bounded(
                        self.provider.stream_with_prompt_positions(
                            body,
                            projected_prompts,
                            input_budget,
                            sources,
                            &context.cancellation,
                            round_sink,
                        ),
                        &context.cancellation,
                        deadline,
                    )
                    .await
                };
                if let Ok(Err(StreamFailure::ContextRejected {
                    input_budget: smaller,
                    reported_window,
                    ..
                })) = &result
                    && context_attempt < 3
                {
                    // A rejected HTTP request emitted no model deltas and consumed
                    // no tool round. The next attempt rechecks session authority.
                    input_budget = input_budget.min(*smaller);
                    if !reported_window {
                        unreported_input_budget = input_budget;
                    }
                    context_attempt += 1;
                    if context_attempt == 1 {
                        let notice = json!({
                            "type":"steering", "sessionId":context.session_id, "hidden":true,
                            "message":"The model rejected the context size. Retrying with a smaller request…"
                        });
                        emit_tool_event(&sink, notice, &context.cancellation, deadline).await?;
                    }
                    (body, projected_prompts) = retry_body(fit_budget)?;
                    continue;
                }
                let classification = match &result {
                    Ok(Err(StreamFailure::ContextTooLarge { window, .. })) if reductions < 3 => {
                        // Refit from the original history. No tool has been
                        // dispatched, and a retry is always strictly smaller.
                        let reported_window = window.is_some();
                        reductions += 1;
                        let used = request_context::estimate(&retry_body(fit_budget)?.0);
                        let tighter = used.saturating_mul(if reported_window { 9 } else { 8 }) / 10;
                        let retry = if reductions == 1 {
                            request_budget
                        } else {
                            request_budget / 5 * 4
                        };
                        request_budget = tighter.min(retry).min(self.provider.input_token_budget());
                        if !reported_window {
                            learned_budget = learned_budget.min(request_budget);
                        }
                        if used == 0 {
                            return Err(TurnError::SettingRejected(request_context::TOO_LARGE));
                        }
                        fit_budget = Some(request_budget);
                        (body, projected_prompts) = retry_body(fit_budget)?;
                        if json_encoded_len(&body)
                            .map_or(true, |len| len > self.config.max_history_bytes)
                        {
                            return Err(TurnError::HistoryLimit);
                        }
                        if reductions == 1 {
                            let notice = json!({"type":"steering","hidden":true,"message":"The model rejected the context size. Retrying with a smaller request."});
                            emit_tool_event(&sink, notice, &context.cancellation, deadline).await?;
                        }
                        continue;
                    }
                    Ok(Err(StreamFailure::RetryableHttp { classification, .. })) => classification,
                    Ok(Err(StreamFailure::RetryableStream(classification))) => {
                        let rollback = {
                            let partial = partial.lock().unwrap();
                            json!({
                                "type":"content_rollback",
                                "sessionId":context.session_id,
                                "contentLength":committed_content_length,
                                "segments":committed_segments,
                                "thinkingLength":committed_thinking_length,
                                "discardedToolCallIds":partial.tool_call_ids,
                                "providerAttemptId":attempt_id,
                            })
                        };
                        // Retire the abandoned attempt before notifying the caller or
                        // entering a cancellable delay. A reconnect uses this same receipt.
                        emit_tool_event(&sink, rollback, &context.cancellation, deadline).await?;
                        *partial.lock().unwrap() = PartialResponse::default();
                        classification
                    }
                    _ => break (result, partial, attempt_id, reduced_tools),
                };
                if attempt == MAX_PROVIDER_RETRY_ATTEMPTS {
                    break (result, partial, attempt_id, reduced_tools);
                }
                attempt += 1;
                let delay = provider_retry_delay_ms(attempt, classification.retry_after_ms);
                let notice = ProviderRetryNotice::new(
                    &context.session_id,
                    attempt,
                    MAX_PROVIDER_RETRY_ATTEMPTS,
                    delay,
                    classification,
                );
                emit_tool_event(&sink, notice.to_value(), &context.cancellation, deadline).await?;
                bounded(
                    tokio::time::sleep(Duration::from_millis(delay)),
                    &context.cancellation,
                    deadline,
                )
                .await?;
                (body, projected_prompts) = retry_body(fit_budget)?;
            };
            let parsed = match result {
                Ok(Ok(parsed)) => parsed,
                failed => {
                    let event = partial.lock().unwrap().take_acknowledged_reply();
                    if let Some(event) = event {
                        self.persist(event, Some(Instant::now() + Duration::from_secs(5)))
                            .await?;
                    }
                    return Err(match failed {
                        Err(error) => error,
                        Ok(Err(StreamFailure::ContextTooLarge { .. })) => {
                            TurnError::SettingRejected(request_context::TOO_LARGE)
                        }
                        Ok(Err(StreamFailure::Cancelled)) => TurnError::Cancelled,
                        Ok(Err(
                            StreamFailure::Http { status, message }
                            | StreamFailure::ContextRejected {
                                status, message, ..
                            },
                        )) => TurnError::ProviderHttp { status, message },
                        Ok(Err(StreamFailure::RetryableHttp {
                            status, message, ..
                        })) => TurnError::Provider(format!(
                            "HTTP {status}: {message}\nStopped retrying after {attempt} attempts."
                        )),
                        Ok(Err(StreamFailure::RetryableStream(_))) => {
                            TurnError::ProviderStreamRetryExhausted
                        }
                        Ok(Err(StreamFailure::RequestTooLarge)) => TurnError::ProviderContextLimit,
                        Ok(Err(StreamFailure::Other(message))) => TurnError::Provider(message),
                        Ok(Err(StreamFailure::SettingRejected(message))) => {
                            TurnError::SettingRejected(message)
                        }
                        Ok(Ok(_)) => unreachable!(),
                    });
                }
            };
            // The provider now owns the complete reply. Release the recovery copy
            // before encoding history, even on cancellation or a deferred round.
            let round_segments = partial.lock().unwrap().display_segments;
            drop(partial);
            if parsed.interrupted || context.cancellation.is_cancelled() {
                self.persist(
                    TurnEvent::Assistant {
                        content: parsed.content_text,
                        thinking: parsed.thinking_text,
                        tool_calls: vec![],
                    },
                    Some(Instant::now() + Duration::from_secs(5)),
                )
                .await?;
                return Err(TurnError::Cancelled);
            }
            let advertised: HashSet<_> = match reduced_tools {
                Some(names) => names.into_iter().collect(),
                None => wire_tool_names(&schemas).map(str::to_owned).collect(),
            };
            // Prior rounds consume a bounded turn's allowance. Continuous chats
            // keep their cumulative usage for reporting and renew the round allowance.
            let call_budget = match self.config.rounds {
                TurnRounds::Bounded(_) => self
                    .config
                    .max_tool_calls
                    .checked_sub(total_calls)
                    .ok_or(TurnError::ToolCallLimit)?,
                TurnRounds::Continuous { .. } => self.config.max_tool_calls,
            };
            if schedule
                && !advertised.is_empty()
                && parsed.tool_calls.is_empty()
                && !parsed.content_text.is_empty()
                && !final_round
                && call_budget > 0
            {
                ledger.refresh(self.tools.execution_snapshots(context), round);
                if ledger.defer() {
                    let rollback = json!({"type":"content_rollback","sessionId":context.session_id,
                        "contentLength":committed_content_length,"thinkingLength":committed_thinking_length,
                        "segments":committed_segments,"discardedToolCallIds":[],"providerAttemptId":attempt_id});
                    emit_tool_event(&sink, rollback, &context.cancellation, deadline).await?;
                    continue;
                }
            }
            if let Some(counts) = &parsed.usage {
                usage.add_stream(counts);
            }
            committed_content_length += parsed.content_text.encode_utf16().count();
            committed_thinking_length += parsed.thinking_text.encode_utf16().count();
            committed_segments += round_segments;
            if parsed.tool_calls.is_empty() {
                let content = parsed.content_text.clone();
                let assistant = TurnEvent::Assistant {
                    content: parsed.content_text,
                    thinking: parsed.thinking_text,
                    tool_calls: vec![],
                };
                if steering.is_some() && !final_round {
                    remember_assistant(
                        &mut history,
                        &mut history_bytes,
                        &assistant,
                        self.config.max_history_bytes,
                        schemas_bytes,
                    )?;
                }
                self.persist(assistant, deadline).await?;
                if let Some(input) = steering.as_mut().filter(|_| !final_round) {
                    if !input.is_empty() {
                        continue;
                    }
                    input.close();
                    // A sender racing with close either receives a conflict or contributes
                    // a message we must still send to the provider.
                    steering_head = bounded(input.recv(), &context.cancellation, deadline).await?;
                    if steering_head.is_some() {
                        continue;
                    }
                }
                return Ok(TurnOutcome {
                    usage_summary: usage.summary(),
                    rounds: round,
                    tool_calls: total_calls,
                    content,
                });
            }
            // Incomplete calls or conflicting correlation IDs must never execute.
            if parsed.finish_reason.as_deref() != Some("tool_calls")
                || parsed.tool_calls.iter().any(|call| {
                    call.kind != "function"
                        || call.id.is_empty()
                        || call.id.starts_with("pending-")
                        || call
                            .id
                            .starts_with(super::chat_recovery::PROVIDER_HISTORY_ID_PREFIX)
                        || call.id.len() > 256
                        || !ids.insert(call.id.clone())
                })
            {
                return Err(TurnError::InvalidToolCalls);
            }
            // Reserve every declared batch step before dispatching anything in this round.
            let calls = parsed
                .tool_calls
                .into_iter()
                .map(|mut call| {
                    // Even a configured tool is unavailable when its schema
                    // was omitted from this request for lack of context.
                    let tool = tools
                        .get(&call.function.name)
                        .copied()
                        .filter(|_| advertised.contains(call.function.name.as_str()));
                    let input = (call.function.arguments.len() <= MAX_TOOL_ARGUMENT_BYTES)
                        .then(|| serde_json::from_str::<Value>(&call.function.arguments).ok())
                        .flatten()
                        .filter(Value::is_object);
                    // Execution uses the parsed input. The assistant record is
                    // also replayed to the model, so mask before persisting it.
                    if let Some(preview) = password_preview(
                        &call.function.name,
                        input.as_ref().unwrap_or(&Value::Null),
                    ) {
                        call.function.arguments = preview.to_string();
                    }
                    let steps = tool
                        .filter(|tool| tool.name == project_tool_batch::NAME)
                        .and(input.as_ref())
                        .and_then(|input| project_tool_batch::Batch::parse(input).ok())
                        .map_or(1, |batch| batch.steps.len());
                    (call, tool, input, steps)
                })
                .collect::<Vec<_>>();
            let mut nested_budget = calls
                .iter()
                .try_fold(call_budget, |remaining, (_, _, _, steps)| {
                    remaining.checked_sub(*steps)
                })
                .ok_or(TurnError::ToolCallLimit)?;
            let assistant = TurnEvent::Assistant {
                content: parsed.content_text,
                thinking: parsed.thinking_text,
                tool_calls: calls.iter().map(|(call, _, _, _)| call.clone()).collect(),
            };
            // Reserve exactly the records the journal will write, including
            // any text fragments preceding the record with the tool calls.
            let (records, mut bytes, mut max_event_bytes) = {
                let payloads = super::chat_store::encode_turn_records(&assistant)
                    .map_err(TurnError::Persistence)?;
                (
                    payloads.len(),
                    payloads.iter().map(String::len).sum::<usize>(),
                    payloads.iter().map(String::len).max().unwrap_or_default(),
                )
            };
            let mut result_messages_bytes = 0;
            let empty_result = ToolResult::message(false, "");
            let empty_result_json =
                serde_json::to_string(&empty_result).map_err(|_| TurnError::HistoryLimit)?;
            let empty_encoded_string_bytes = serde_json::to_string(&empty_result_json)
                .map_err(|_| TurnError::HistoryLimit)?
                .len();
            for (call, tool, _, _) in &calls {
                let empty_event = TurnEvent::Tool {
                    tool_call_id: call.id.clone(),
                    name: tool
                        .map(|tool| tool.name.clone())
                        .unwrap_or_else(|| call.function.name.clone()),
                    result: empty_result.clone(),
                };
                let envelope_bytes = serde_json::to_vec(&json!({"version":1,"event":&empty_event}))
                    .map_err(|_| TurnError::HistoryLimit)?
                    .len()
                    - empty_result_json.len()
                    + self.config.max_tool_result_bytes;
                bytes += envelope_bytes;
                max_event_bytes = max_event_bytes.max(envelope_bytes);
                result_messages_bytes += serde_json::to_vec(&empty_event.to_message())
                    .map_err(|_| TurnError::HistoryLimit)?
                    .len()
                    - empty_encoded_string_bytes
                    + 2 * self.config.max_tool_result_bytes
                    + 2;
            }
            remember_assistant(
                &mut history,
                &mut history_bytes,
                &assistant,
                self.config
                    .max_history_bytes
                    .saturating_sub(result_messages_bytes + calls.len()),
                schemas_bytes,
            )?;
            bounded(
                self.persistence
                    .check_capacity(records + calls.len(), bytes, max_event_bytes),
                &context.cancellation,
                deadline,
            )
            .await?
            .map_err(TurnError::Persistence)?;
            if can_trace_tools && total_calls == 0 {
                active_trace = bounded(
                    self.persistence.active_trace_message(),
                    &context.cancellation,
                    deadline,
                )
                .await?;
            }
            self.persist(assistant, deadline).await?;
            let mut stop = None;
            let mut cleanup_deadline = None;
            // Agent delegations in one round run concurrently (TS agent-loop
            // semantics): specialists rendezvous with each other, so a
            // sequential dispatch would deadlock them. Spawn them all before
            // the dispatch loop and await each at its own slot, keeping
            // persistence and result order unchanged.
            let mut spawn_handles: std::collections::HashMap<
                usize,
                tokio::task::JoinHandle<Result<ToolResult, String>>,
            > = std::collections::HashMap::new();
            if let Some(host) = &self.config.spawn_host {
                for (index, (call, tool, input, _)) in calls.iter().enumerate() {
                    let eligible = tool
                        .is_some_and(|tool| matches!(tool.name.as_str(), "agent" | "agent.spawn"))
                        && input.is_some();
                    if eligible {
                        let mut spawn_context = context.clone();
                        spawn_context.action_id = uuid::Uuid::new_v4().to_string();
                        let host = host.clone();
                        let call_id = call.id.clone();
                        let input = input.clone().unwrap_or(Value::Null);
                        let spawn_sink = sink.clone();
                        spawn_handles.insert(
                            index,
                            tokio::spawn(async move {
                                host.spawn(call_id, input, spawn_context, spawn_sink).await
                            }),
                        );
                    }
                }
            }
            for (call_index, (call, tool, input, steps)) in calls.into_iter().enumerate() {
                // Authenticated context is copied intact; only the action id is new.
                let mut execution_context = context.clone();
                execution_context.action_id = uuid::Uuid::new_v4().to_string();
                let mut nested_events = None;
                if context.on_nested_event.is_none() {
                    let (nested_tx, nested_rx) =
                        tokio::sync::mpsc::unbounded_channel::<serde_json::Value>();
                    execution_context.on_nested_event = Some(std::sync::Arc::new(move |event| {
                        let _ = nested_tx.send(event);
                    }));
                    nested_events = Some(nested_rx);
                }
                let result = if stop.is_some() || context.cancellation.is_cancelled() {
                    if stop.is_none() {
                        cleanup_deadline = Some(Instant::now() + Duration::from_secs(5));
                        stop = Some(TurnError::Cancelled);
                    }
                    ToolResult::message(false, "Cancelled before execution")
                } else if let (Some(tool), Some(input)) = (tool, input.as_ref()) {
                    total_calls += steps;
                    let visible = password_preview(&tool.name, input);
                    let start = json!({"type":"tool_start","call_id":call.id,"tool":tool.name,
                        "args":visible.as_ref().unwrap_or(input)});
                    if let Err(error) =
                        emit_tool_event(&sink, start, &context.cancellation, deadline).await
                    {
                        cleanup_deadline = Some(Instant::now() + Duration::from_secs(5));
                        stop = Some(error);
                        ToolResult::message(
                            false,
                            "Tool was not executed because event delivery stopped",
                        )
                    } else if let Err(error) = bounded(
                        self.persistence.check_authority(),
                        &context.cancellation,
                        deadline,
                    )
                    .await
                    .and_then(|result| result.map_err(TurnError::Persistence))
                    {
                        cleanup_deadline = Some(Instant::now() + Duration::from_secs(5));
                        stop = Some(error);
                        ToolResult::message(
                            false,
                            "Tool was not executed because session authority could not be verified",
                        )
                    } else if let Some(skipped) = schedule
                        .then(|| ledger.redundant(&tool.name, input))
                        .flatten()
                    {
                        skipped
                    } else {
                        let spawn_handle = spawn_handles.remove(&call_index);
                        let dispatch = async {
                            if let Some(handle) = spawn_handle {
                                return match handle.await {
                                    Ok(inner) => inner,
                                    Err(_) => Err("Sub-agent task failed".to_owned()),
                                };
                            }
                            if tool.name != crate::tools::code_mode::NAME {
                                return self
                                    .tools
                                    .execute(&tool.name, input, &execution_context)
                                    .await;
                            }
                            let catalog = self
                                .config
                                .tools
                                .iter()
                                .filter(|tool| {
                                    // Code mode can still discover the same authorized
                                    // registry when the provider menu is intentionally small.
                                    (self.config.initial_tool_names.is_some()
                                        && fit_budget.is_none()
                                        && !tool.compatibility_only)
                                        || advertised.contains(tool.name.replace('.', "_").as_str())
                                })
                                .map(|t| {
                                    json!({
                                        "name": t.name,
                                        "description": t.description,
                                        "parameters": t.parameters,
                                    })
                                })
                                .collect();
                            let invoke = CodeModeInvoke {
                                turn: self,
                                nested_budget: &mut nested_budget,
                                total_calls: &mut total_calls,
                                schedule,
                                ledger: &mut ledger,
                                execution_context: &execution_context,
                                sink: &sink,
                                call_id: &call.id,
                                round,
                            };
                            Ok(crate::tools::code_mode::run(input, catalog, invoke).await)
                        };
                        match bounded(Box::pin(dispatch), &context.cancellation, deadline).await {
                            Ok(Ok(result)) => result,
                            Ok(Err(_)) => ToolResult::message(false, "Tool execution failed"),
                            Err(error) => {
                                cleanup_deadline = Some(Instant::now() + Duration::from_secs(5));
                                stop = Some(error);
                                ToolResult::message(
                                    false,
                                    "Execution interrupted; completion has not been verified",
                                )
                            }
                        }
                    }
                } else {
                    total_calls += 1;
                    ToolResult::message(
                        false,
                        "Tool is not advertised or arguments are not a bounded JSON object",
                    )
                };
                if let Some(mut nested_rx) = nested_events {
                    // Tool consumers can retain a clone of the event sender.
                    // Drain queued events without waiting for those clones to drop.
                    nested_rx.close();
                    while let Some(event) = nested_rx.recv().await {
                        if let Err(error) =
                            emit_tool_event(&sink, event, &context.cancellation, deadline).await
                        {
                            cleanup_deadline = Some(Instant::now() + Duration::from_secs(5));
                            if stop.is_none() {
                                stop = Some(error);
                            }
                            break;
                        }
                    }
                }
                let name = tool
                    .map(|tool| tool.name.clone())
                    .unwrap_or(call.function.name);
                let result = bounded_tool_result(&name, result, self.config.max_tool_result_bytes);
                if schedule
                    && let Some(input) = input.as_ref()
                    && tool.is_some()
                {
                    ledger.record(&name, input, &result, round);
                }
                if self.config.initial_tool_names.is_some() {
                    let before_len = schemas.len();
                    activate_discovered_tools(&mut schemas, &tools, &name, &result);
                    if schemas.len() != before_len {
                        schemas_bytes =
                            json_encoded_len(&schemas).map_err(|_| TurnError::HistoryLimit)?;
                    }
                }
                let todo_frame = (name == "todo" && result.ok)
                    .then(|| result.data.as_ref()?.get("items")?.as_array())
                    .flatten()
                    .map(|items| json!({"type":"todo_list","items":items}));
                let file_frame =
                    if result.ok && matches!(name.as_str(), "file.write" | "file.patch" | "edit") {
                        input
                            .as_ref()
                            .and_then(|input| input["path"].as_str())
                            .filter(|path| !path.is_empty())
                            .map(|path| {
                                json!({
                                    "type": "file_changed",
                                    "path": path,
                                    "name": path.rsplit('/').next().unwrap_or(path),
                                })
                            })
                    } else {
                        None
                    };
                let mut result_event = json!({"type":"tool_result","call_id":call.id,"tool":name,"ok":result.ok,"message":result.message});
                if let Some(data) = &result.data {
                    result_event["data"] = data.clone();
                }
                self.persist_tracked(
                    &mut history,
                    &mut history_bytes,
                    TurnEvent::Tool {
                        tool_call_id: call.id.clone(),
                        name,
                        result,
                    },
                    cleanup_deadline.or(deadline),
                )
                .await?;
                if let Some(source) = active_trace.as_ref().and_then(|message_id| {
                    ToolExcerptSource::from_message(Arc::clone(message_id), history.last()?)
                }) {
                    tool_sources.insert(call.id, source);
                }
                // The outcome is already durable. A failed consumer must never
                // change that outcome or leave later tool ids unanswered.
                for frame in std::iter::once(result_event)
                    .chain(todo_frame)
                    .chain(file_frame)
                {
                    if stop.is_none()
                        && let Err(error) =
                            emit_tool_event(&sink, frame, &context.cancellation, deadline).await
                    {
                        cleanup_deadline = Some(Instant::now() + Duration::from_secs(5));
                        stop = Some(error);
                    }
                }
            }
            if let Some(error) = stop {
                return Err(error);
            }
            if final_round {
                return Err(TurnError::RoundLimit);
            }
        }
    }
    async fn persist_tracked(
        &self,
        history: &mut Vec<Value>,
        history_bytes: &mut usize,
        event: TurnEvent,
        deadline: Option<Instant>,
    ) -> Result<(), TurnError> {
        let message = event.to_message();
        let msg_bytes = json_encoded_len(&message).map_err(|_| TurnError::HistoryLimit)?;
        let added = msg_bytes.saturating_add(usize::from(!history.is_empty()));
        let next_bytes = history_bytes.saturating_add(added);
        history.push(message);
        *history_bytes = next_bytes;
        if next_bytes > self.config.max_history_bytes {
            return Err(TurnError::HistoryLimit);
        }
        self.persist(event, deadline).await
    }

    // Output and interrupted replies are journal writes. The model's input
    // budget only applies if we need to construct another request.
    async fn persist(&self, event: TurnEvent, deadline: Option<Instant>) -> Result<(), TurnError> {
        let event = match event {
            TurnEvent::UploadedUser { content, .. } => TurnEvent::User { content },
            other => other,
        };
        // A timed-out write may still commit; the session manager must retain its lease.
        let write = self.persistence.append(event);
        let result = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, write)
                .await
                .map_err(|_| TurnError::TimedOut)?,
            None => write.await,
        };
        result.map_err(TurnError::Persistence)
    }
}
// Only the next model request needs a working copy. Prefer the visible
// answer over reasoning, keep the end of long answers, and never crop a call.
fn remember_assistant(
    history: &mut Vec<Value>,
    history_bytes: &mut usize,
    assistant: &TurnEvent,
    limit: usize,
    schemas_bytes: usize,
) -> Result<(), TurnError> {
    let TurnEvent::Assistant {
        content,
        thinking,
        tool_calls,
    } = assistant
    else {
        unreachable!("only assistant messages enter the reply window")
    };
    let mut message = json!({"role":"assistant","content":"","reasoning_content":""});
    if !tool_calls.is_empty() {
        message["tool_calls"] = json!(tool_calls);
    }
    let overhead = json_encoded_len(&message).map_err(|_| TurnError::HistoryLimit)?
        + usize::from(!history.is_empty());
    let base = history_bytes.saturating_add(overhead);
    if base > limit {
        // A final answer can be saved even if no working copy fits.
        return if tool_calls.is_empty() {
            Ok(())
        } else {
            Err(TurnError::HistoryLimit)
        };
    }
    // Leave room for schemas, request framing and subsequent steering.
    let available = (limit - base).saturating_sub(schemas_bytes + 256);
    let encoded = |s: &str| {
        json_encoded_len(s)
            .map(|len| len - 2)
            .map_err(|_| TurnError::HistoryLimit)
    };
    let fits = |text: &str, room: usize| -> Result<Option<usize>, TurnError> {
        if text.len() > room {
            return Ok(None);
        }
        let len = encoded(text)?;
        Ok((len <= room).then_some(len))
    };
    let mut used = 0;
    if let Some(len) = fits(content, available)? {
        used = len;
        message["content"] = json!(content);
        if let Some(len) = fits(thinking, available - used)? {
            used += len;
            message["reasoning_content"] = json!(thinking);
        }
    } else {
        const MARKER: &str = "[Earlier reply text omitted from model context] ";
        // Escaping a control character can require six JSON bytes.
        if available >= MARKER.len() {
            let tail = (available - MARKER.len()) / 6;
            let start = content.ceil_char_boundary(content.len().saturating_sub(tail));
            let excerpt = format!("{MARKER}{}", &content[start..]);
            used = encoded(&excerpt)?;
            message["content"] = json!(excerpt);
        }
    }
    *history_bytes = base + used;
    history.push(message);
    Ok(())
}

fn check_cancelled(cancellation: &ProcessCancellation) -> Result<(), TurnError> {
    if cancellation.is_cancelled() {
        Err(TurnError::Cancelled)
    } else {
        Ok(())
    }
}
pub(crate) async fn bounded<T>(
    future: impl Future<Output = T>,
    cancellation: &ProcessCancellation,
    deadline: Option<Instant>,
) -> Result<T, TurnError> {
    tokio::select! { biased;
        _ = cancellation.wait_cancelled() => Err(TurnError::Cancelled),
        _ = async {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending().await,
            }
        } => Err(TurnError::TimedOut),
        value = future => Ok(value),
    }
}

async fn emit_tool_event(
    sink: &EventSink,
    event: Value,
    cancellation: &ProcessCancellation,
    deadline: Option<Instant>,
) -> Result<(), TurnError> {
    bounded(sink(event), cancellation, deadline)
        .await?
        .map_err(|_| TurnError::EventConsumer)
}

#[derive(Default)]
struct PartialResponse {
    content: String,
    thinking: String,
    display_segments: usize,
    tool_call_ids: std::collections::BTreeSet<String>,
    acknowledged_content: usize,
    acknowledged_thinking: usize,
}

impl PartialResponse {
    // Both ordered sinks tag the same events for rollback. Tool deltas
    // contribute identifiers only, never executable recovered calls.
    fn observe(&mut self, event: &mut Value, attempt_id: &str) {
        match event["type"].as_str() {
            Some(kind @ ("token" | "thinking")) => {
                if let Some(text) = event["content"].as_str() {
                    self.display_segments += 1;
                    if kind == "token" {
                        self.content.push_str(text);
                    } else {
                        self.thinking.push_str(text);
                    }
                }
            }
            Some("tool_call_delta") => {
                if let Some(id) = event["call_id"].as_str() {
                    if self.tool_call_ids.is_empty() {
                        self.display_segments += 1;
                    }
                    self.tool_call_ids.insert(id.to_owned());
                }
            }
            _ => return,
        }
        event["providerAttemptId"] = json!(attempt_id);
    }

    // A failed or dropped write leaves the previous UTF-8 boundaries intact.
    fn acknowledge(&mut self) {
        self.acknowledged_content = self.content.len();
        self.acknowledged_thinking = self.thinking.len();
    }

    fn take_acknowledged_reply(&mut self) -> Option<TurnEvent> {
        (self.acknowledged_content != 0 || self.acknowledged_thinking != 0).then(|| {
            self.content.truncate(self.acknowledged_content);
            self.thinking.truncate(self.acknowledged_thinking);
            TurnEvent::Assistant {
                content: std::mem::take(&mut self.content),
                thinking: std::mem::take(&mut self.thinking),
                tool_calls: vec![],
            }
        })
    }
}

fn partial_sink(
    sink: EventSink,
    attempt_id: String,
    compacted_bytes: usize,
) -> (EventSink, Arc<Mutex<PartialResponse>>) {
    let partial = Arc::new(Mutex::new(PartialResponse::default()));
    let capture = partial.clone();
    let forwarding: EventSink = Arc::new(move |mut event| {
        let capture = capture.clone();
        let sink = sink.clone();
        let attempt_id = attempt_id.clone();
        Box::pin(async move {
            capture.lock().unwrap().observe(&mut event, &attempt_id);
            if event["type"] == "context_usage" && event["composition"].is_object() {
                event["compactedBytes"] = json!(compacted_bytes);
            }
            sink(event).await?;
            capture.lock().unwrap().acknowledge();
            Ok(())
        })
    });
    (forwarding, partial)
}

fn partial_batch_sink(
    batch_sink: BatchEventSink,
    capture: Arc<Mutex<PartialResponse>>,
    attempt_id: String,
) -> BatchEventSink {
    Arc::new(move |mut events| {
        let capture = capture.clone();
        let batch_sink = batch_sink.clone();
        let attempt_id = attempt_id.clone();
        Box::pin(async move {
            {
                let mut partial = capture.lock().unwrap();
                for event in &mut events {
                    partial.observe(event, &attempt_id);
                }
            }
            batch_sink(events).await?;
            capture.lock().unwrap().acknowledge();
            Ok(())
        })
    })
}

/// A partial earlier tool batch is not safe to replay. Recovery is explicit;
/// never infer a tool outcome or re-execute an old id after a restart.
pub(crate) fn validate_turn_history(
    history: &[Value],
    max_history_bytes: usize,
) -> Result<HashSet<String>, TurnError> {
    validate_turn_history_with_bytes(history, max_history_bytes).map(|(ids, _)| ids)
}

pub(super) fn validate_turn_history_with_bytes(
    history: &[Value],
    max_history_bytes: usize,
) -> Result<(HashSet<String>, usize), TurnError> {
    let bytes = json_encoded_len(history).map_err(|_| TurnError::HistoryLimit)?;
    if bytes > max_history_bytes {
        return Err(TurnError::HistoryLimit);
    }
    Ok((validate_history(history)?, bytes))
}

/// The same ordering checks apply to messages read from SQLite in sequence
/// and to the final request. A cut is safe only after every tool has replied.
#[derive(Default)]
pub(super) struct HistoryValidator {
    ids: HashSet<String>,
    pending: HashSet<String>,
}

impl HistoryValidator {
    pub(super) fn complete(&self) -> bool {
        self.pending.is_empty()
    }

    pub(super) fn observe(&mut self, message: &Value) -> Result<(), TurnError> {
        match message.get("role").and_then(Value::as_str) {
            Some("tool") => {
                let id = message
                    .get("tool_call_id")
                    .and_then(Value::as_str)
                    .ok_or(TurnError::InvalidHistory)?;
                if !self.pending.remove(id) {
                    return Err(TurnError::InvalidHistory);
                }
            }
            Some("system" | "developer" | "user" | "assistant") if self.pending.is_empty() => {
                if let Some(calls) = message.get("tool_calls") {
                    if message["role"] != "assistant" {
                        return Err(TurnError::InvalidHistory);
                    }
                    for call in calls.as_array().ok_or(TurnError::InvalidHistory)? {
                        let id = call
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|id| !id.is_empty())
                            .ok_or(TurnError::InvalidHistory)?;
                        if !self.ids.insert(id.to_owned()) {
                            return Err(TurnError::InvalidHistory);
                        }
                        self.pending.insert(id.to_owned());
                    }
                }
            }
            _ => return Err(TurnError::InvalidHistory),
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<HashSet<String>, TurnError> {
        if !self.complete() {
            return Err(TurnError::InvalidHistory);
        }
        Ok(self.ids)
    }
}

fn validate_history(history: &[Value]) -> Result<HashSet<String>, TurnError> {
    let mut validator = HistoryValidator::default();
    for message in history {
        validator.observe(message)?;
    }
    validator.finish()
}

#[cfg(test)]
mod tests {
    mod context;
    mod discovery;
    mod scheduler;
    use super::*;
    use crate::{
        providers::openai_stream::OpenAiFunction,
        security::consent_executor::{ExecutionOrigin, RuntimeMode},
    };
    use std::{
        collections::VecDeque,
        path::PathBuf,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, Ordering},
        },
    };

    #[tokio::test]
    async fn long_reply_forwards_all_single_and_batch_frames() {
        for batched in [false, true] {
            let forwarded = Arc::new(Mutex::new(Vec::new()));
            let saved = forwarded.clone();
            let write: BatchEventSink = Arc::new(move |events| {
                let saved = saved.clone();
                Box::pin(async move {
                    saved.lock().unwrap().extend(events);
                    Ok(())
                })
            });
            let one = write.clone();
            let (single, captured) =
                partial_sink(Arc::new(move |event| one(vec![event])), "attempt".into(), 0);
            let reason = "🦀".repeat(34_000);
            let frames = vec![
                json!({"type":"token","content":"before "}),
                json!({"type":"thinking","content":reason}),
                json!({"type":"tool_call_delta","call_id":"provisional"}),
                json!({"type":"token","content":"after"}),
            ];
            if batched {
                partial_batch_sink(write, captured.clone(), "attempt".into())(frames)
                    .await
                    .unwrap();
            } else {
                for frame in frames {
                    single(frame).await.unwrap();
                }
            }
            let saved = forwarded.lock().unwrap();
            assert_eq!(saved.len(), 4);
            assert!(
                saved
                    .iter()
                    .all(|frame| frame["providerAttemptId"] == "attempt")
            );
            assert_eq!(saved[3]["content"], "after");
            let mut partial = captured.lock().unwrap();
            assert_eq!(partial.display_segments, 4);
            assert!(partial.tool_call_ids.contains("provisional"));
            assert!(matches!(
                partial.take_acknowledged_reply(),
                Some(TurnEvent::Assistant {content, thinking, tool_calls})
                    if content == "before after" && thinking == reason && tool_calls.is_empty()
            ));
        }
    }

    #[tokio::test]
    async fn long_reply_keeps_tool_exchange_and_final_answer_outside_request_budget() {
        let mut first = reply(vec![call("id", "file_read", "{}")]);
        first.thinking_text = "🦀".repeat(300_000);
        first.content_text = format!("{}checking", "\0".repeat(200_000));
        let mut last = reply(vec![]);
        last.content_text = "answer".repeat(200_000);
        let answer = last.content_text.clone();
        let provider = Provider::new(vec![first, last]);
        let tools = Tools::new(ToolResult::message(true, "contents"));
        let store = Store::default();
        let outcome = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), sink())
        .await
        .unwrap();
        assert_eq!(outcome.tool_calls, 1);
        assert!(outcome.content == answer);
        let requests = provider.requests.lock().unwrap();
        assert!(json_encoded_len(&requests[1]).unwrap() <= config().max_history_bytes);
        let messages = &requests[1]["messages"];
        assert!(
            messages[1]["content"]
                .as_str()
                .unwrap()
                .ends_with("checking")
        );
        assert_eq!(messages[1]["tool_calls"][0]["id"], "id");
        assert_eq!(messages[2]["tool_call_id"], "id");
        let events = store.events.lock().unwrap();
        assert!(
            matches!(&events[1], TurnEvent::Assistant {content,thinking,..}
            if content.len() == 200_008 && thinking.len() == 1_200_000)
        );
        assert!(matches!(&events[3], TurnEvent::Assistant {content,..} if content == &answer));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn long_reply_acp_thread_finishes_after_large_thinking_stream() {
        use crate::runtime::chat_acp::backpressure_tests::burst_model;

        let mut model = burst_model(80);
        model.thread_execution = true;
        let script = &model.config.args[1];
        let token = script
            .lines()
            .find(|line| line.contains("agent_message_chunk"))
            .unwrap();
        let thought = token
            .replace("agent_message_chunk", "agent_thought_chunk")
            .replace("%s", &format!("{}%s", "r".repeat(2048)));
        model.config.args[1] = script.replace(token, &format!("{thought}\n{token}"));
        let store = Store::default();
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let result = TurnCoordinator {
            config: config(),
            provider: &model,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "check".into(), &context(), sink())
        .await
        .unwrap();
        let expected = (0..80).map(|i| i.to_string()).collect::<String>();
        assert_eq!(result.content, expected);
        assert!(matches!(store.events.lock().unwrap().as_slice(),
            [TurnEvent::User {..}, TurnEvent::Assistant {content, thinking, tool_calls}]
                if content == &expected && thinking.len() > 128 * 1024 && tool_calls.is_empty()));
    }

    #[tokio::test]
    async fn partial_history_excludes_failed_or_dropped_writes() {
        for batch in [false, true] {
            for dropped in [false, true] {
                let write: BatchEventSink = Arc::new(move |events| {
                    Box::pin(async move {
                        if events[0]["content"] == "saved 🦀" {
                            Ok(())
                        } else if dropped {
                            std::future::pending().await
                        } else {
                            Err("write failed".into())
                        }
                    })
                });
                let one = write.clone();
                let (single, captured) =
                    partial_sink(Arc::new(move |event| one(vec![event])), "attempt".into(), 0);
                single(json!({"type":"token","content":"saved 🦀"}))
                    .await
                    .unwrap();
                let next = json!({"type":"thinking","content":"unwritten"});
                let pending = if batch {
                    let send = partial_batch_sink(write, captured.clone(), "attempt".into());
                    send(vec![
                        next,
                        json!({"type":"token","content":"also unwritten"}),
                    ])
                } else {
                    single(next)
                };
                if dropped {
                    use futures_util::FutureExt;
                    assert!(pending.now_or_never().is_none());
                } else {
                    assert_eq!(pending.await.unwrap_err(), "write failed");
                }
                assert!(matches!(
                    captured.lock().unwrap().take_acknowledged_reply(),
                    Some(TurnEvent::Assistant {content, thinking, ..})
                        if content == "saved 🦀" && thinking.is_empty()
                ));
            }
        }
    }

    #[derive(Default)]
    struct Store {
        events: Mutex<Vec<TurnEvent>>,
        fail: AtomicBool,
        reject_capacity: AtomicBool,
        revoked: AtomicBool,
    }
    impl TurnPersistence for Store {
        fn check_capacity(
            &self,
            _: usize,
            _: usize,
            _: usize,
        ) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async {
                if self.reject_capacity.load(Ordering::SeqCst) {
                    Err("quota".into())
                } else {
                    Ok(())
                }
            })
        }
        fn check_authority(&self) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async {
                if self.revoked.load(Ordering::SeqCst) {
                    Err("revoked".into())
                } else {
                    Ok(())
                }
            })
        }
        fn append(&self, event: TurnEvent) -> BoxFuture<'_, Result<(), String>> {
            Box::pin(async move {
                if self.fail.load(Ordering::SeqCst) {
                    return Err("unavailable".into());
                }
                self.events.lock().unwrap().push(event);
                Ok(())
            })
        }
    }
    #[derive(Default)]
    struct Provider {
        replies: Mutex<VecDeque<ParsedStream>>,
        requests: Mutex<Vec<Value>>,
        delay: Duration,
    }
    impl Provider {
        fn new(replies: Vec<ParsedStream>) -> Self {
            Self {
                replies: Mutex::new(replies.into()),
                ..Self::default()
            }
        }
    }
    impl TurnProvider for Provider {
        fn uses_saved_history_checkpoints(&self) -> bool {
            true
        }

        fn stream<'a>(
            &'a self,
            body: Value,
            _: &'a ProcessCancellation,
            _: EventSink,
        ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
            self.requests.lock().unwrap().push(body);
            let reply = self.replies.lock().unwrap().pop_front();
            Box::pin(async move {
                match reply {
                    Some(reply) => {
                        if !self.delay.is_zero() {
                            tokio::time::sleep(self.delay).await;
                        }
                        Ok(reply)
                    }
                    None => std::future::pending().await,
                }
            })
        }
    }
    struct Tools {
        result: ToolResult,
        calls: Mutex<Vec<(String, Value, ToolExecutionContext)>>,
        pending: bool,
        started: tokio::sync::Notify,
    }
    impl Tools {
        fn new(result: ToolResult) -> Self {
            Self {
                result,
                calls: Mutex::new(vec![]),
                pending: false,
                started: tokio::sync::Notify::new(),
            }
        }
    }
    impl TurnTools for Tools {
        fn execute<'a>(
            &'a self,
            name: &'a str,
            input: &'a Value,
            context: &'a ToolExecutionContext,
        ) -> BoxFuture<'a, Result<ToolResult, String>> {
            self.calls
                .lock()
                .unwrap()
                .push((name.into(), input.clone(), context.clone()));
            self.started.notify_one();
            Box::pin(async move {
                if self.pending {
                    std::future::pending().await
                } else {
                    Ok(self.result.clone())
                }
            })
        }
    }
    fn config() -> TurnConfig {
        TurnConfig {
            spawn_host: None,
            initial_tool_names: None,
            model: "configured-model".into(),
            tools: vec![TurnTool {
                name: "file.read".into(),
                description: "Read authorized file".into(),
                compatibility_only: false,
                parameters: std::borrow::Cow::Owned(json!({"type":"object"})),
            }],
            rounds: TurnRounds::Bounded(4),
            max_tool_calls: 8,
            max_history_bytes: 16 * 1024,
            max_tool_result_bytes: 256,
            timeout: Some(Duration::from_secs(20)),
        }
    }
    fn context() -> ToolExecutionContext {
        ToolExecutionContext {
            user_id: "owner".into(),
            session_id: "session".into(),
            action_id: "previous".into(),
            project_root: PathBuf::from("/authorized"),
            origin: ExecutionOrigin::Agent,
            runtime_mode: RuntimeMode::Guarded,
            cancellation: ProcessCancellation::default(),
            on_output: None,
            on_nested_event: None,
        }
    }
    fn sink() -> EventSink {
        Arc::new(|_| Box::pin(async { Ok(()) }))
    }
    fn call(id: &str, name: &str, arguments: &str) -> OpenAiToolCall {
        OpenAiToolCall {
            id: id.into(),
            kind: "function".into(),
            function: OpenAiFunction {
                name: name.into(),
                arguments: arguments.into(),
            },
        }
    }
    fn reply(calls: Vec<OpenAiToolCall>) -> ParsedStream {
        ParsedStream {
            content_text: if calls.is_empty() {
                "Done".into()
            } else {
                "Checking".into()
            },
            thinking_text: "Reason".into(),
            finish_reason: Some(
                if calls.is_empty() {
                    "stop"
                } else {
                    "tool_calls"
                }
                .into(),
            ),
            tool_calls: calls,
            ..ParsedStream::default()
        }
    }
    #[tokio::test]
    async fn revocation_at_tool_start_prevents_execution() {
        let provider = Provider::new(vec![reply(vec![call("c", "file_read", "{}")])]);
        let tools = Tools::new(ToolResult::message(true, "unexpected"));
        let store = Arc::new(Store::default());
        let revoking_store = store.clone();
        let sink: EventSink = Arc::new(move |event| {
            if event["type"] == "tool_start" {
                revoking_store.revoked.store(true, Ordering::SeqCst);
            }
            Box::pin(async { Ok(()) })
        });
        let result = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &*store,
        }
        .run(vec![], "hello".into(), &context(), sink)
        .await;
        assert_eq!(
            result.unwrap_err(),
            TurnError::Persistence("revoked".into())
        );
        assert!(tools.calls.lock().unwrap().is_empty());
    }
    fn nested_call_config() -> TurnConfig {
        let mut settings = config();
        let definition = crate::tools::code_mode::definition();
        settings.tools.push(TurnTool {
            compatibility_only: false,
            name: "tools.execute".into(),
            description: "Code Mode".into(),
            parameters: std::borrow::Cow::Owned(definition["parameters"].clone()),
        });
        settings.max_tool_calls = 2;
        // Code Mode validates nested arguments against the advertised
        // schema, unlike direct dispatch, so the stub tool needs its
        // `path` property declared rather than a bare object schema.
        settings.tools[0].parameters = std::borrow::Cow::Owned(json!({
            "type": "object",
            "properties": {"path": {"type": "string"}},
            "required": ["path"],
        }));
        settings
    }

    #[tokio::test]
    async fn continuous_call_budget_renews_without_losing_nested_or_total_limits() {
        let mut settings = nested_call_config();
        settings.rounds = TurnRounds::Continuous {
            checkpoint_every: 1,
        };
        let args = json!({"code":r#"call("file.read", #{path: "a"}); return call("file.read", #{path: "b"});"#});
        let first = || {
            reply(vec![
                call("one", "file_read", r#"{"path":"one"}"#),
                call("two", "file_read", r#"{"path":"two"}"#),
            ])
        };
        let provider = Provider::new(vec![
            first(),
            reply(vec![call("outer", "tools_execute", &args.to_string())]),
            reply(vec![]),
        ]);
        let tools = Tools::new(ToolResult::message(true, "contents"));
        let store = Store::default();
        let coordinator = TurnCoordinator {
            config: settings.clone(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        let outcome = coordinator
            .run(vec![], "read".into(), &context(), sink())
            .await
            .unwrap();
        assert_eq!((outcome.rounds, outcome.tool_calls), (3, 4));
        {
            let calls = tools.calls.lock().unwrap();
            assert_eq!(calls.len(), 3);
            assert_eq!(calls[2].1, json!({"path":"a"}));
            assert_eq!(calls[2].2.user_id, "owner");
        }
        assert!(store.events.lock().unwrap().iter().any(|e|matches!(e,TurnEvent::Tool{result,..} if !result.ok && result.message.contains("Turn tool call limit"))));

        // No partial dispatch for an excessive continuous round, or a further
        // call after a bounded turn has spent its cumulative allowance.
        for (rounds, extra) in [(settings.rounds, 3), (TurnRounds::Bounded(4), 1)] {
            let provider = Provider::new(vec![
                first(),
                reply(
                    (0..extra)
                        .map(|i| call(&format!("more-{i}"), "file_read", "{}"))
                        .collect(),
                ),
            ]);
            let tools = Tools::new(ToolResult::message(true, "contents"));
            let store = Store::default();
            let coordinator = TurnCoordinator {
                config: TurnConfig {
                    rounds,
                    ..settings.clone()
                },
                provider: &provider,
                tools: &tools,
                persistence: &store,
            };
            assert_eq!(
                coordinator
                    .run(vec![], "read".into(), &context(), sink())
                    .await
                    .unwrap_err(),
                TurnError::ToolCallLimit
            );
            assert_eq!(tools.calls.lock().unwrap().len(), 2);
        }
    }

    #[tokio::test]
    async fn code_mode_nested_calls_keep_owner_and_turn_limits() {
        let settings = nested_call_config();
        let args = json!({"code":r#"call("file.read", #{path: "a"}); return call("file.read", #{path: "b"});"#});
        let provider = Provider::new(vec![
            reply(vec![call("nested", "tools_execute", &args.to_string())]),
            reply(vec![]),
        ]);
        let tools = Tools::new(ToolResult::message(true, "contents"));
        let store = Store::default();
        let context = context();
        let coordinator = TurnCoordinator {
            config: settings,
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        let events = Arc::new(Mutex::new(Vec::new()));
        let recorded = events.clone();
        let sink: EventSink = Arc::new(move |event| {
            recorded.lock().unwrap().push(event);
            Box::pin(async { Ok(()) })
        });
        let outcome = coordinator
            .run(vec![], "Read".into(), &context, sink)
            .await
            .unwrap();
        assert_eq!(outcome.tool_calls, 2);
        let calls = tools.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "file.read");
        assert_eq!(calls[0].1, json!({"path":"a"}));
        assert_eq!(calls[0].2.session_id, context.session_id);
        assert_eq!(calls[0].2.user_id, context.user_id);
        assert_ne!(calls[0].2.action_id, context.action_id);
        let emitted = events.lock().unwrap();
        assert!(emitted.iter().any(|e| e["type"] == "tool_start"
            && e["tool"] == "file.read"
            && e["parent_call_id"] == "nested"));
        assert!(emitted.iter().any(|e| e["type"] == "tool_result"
            && e["tool"] == "file.read"
            && e["parent_call_id"] == "nested"));
        assert!(store.events.lock().unwrap().iter().any(|e|matches!(e,TurnEvent::Tool{result,..} if !result.ok && result.message.contains("Turn tool call limit"))));
    }

    #[tokio::test]
    async fn password_entry_reaches_execution_but_not_tool_history_or_events() {
        let args = json!({"selector":"#login","password":"fixture-secret"});
        let provider = Provider::new(vec![
            reply(vec![
                call("fill", "browser_type", &args.to_string()),
                call(
                    "incomplete",
                    "browser_type",
                    r#"{"password":"fixture-secret"#,
                ),
            ]),
            reply(vec![]),
        ]);
        let mut config = config();
        config.tools[0].name = "browser.type".into();
        let tools = Tools::new(ToolResult::message(true, "Filled"));
        let store = Store::default();
        let sink: EventSink = Arc::new(|event| {
            assert!(!event.to_string().contains("fixture-secret"));
            if event["type"] == "tool_start" {
                assert_eq!(event["args"]["password"], "[redacted]");
            }
            Box::pin(async { Ok(()) })
        });
        TurnCoordinator {
            config,
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "Sign in".into(), &context(), sink)
        .await
        .unwrap();
        assert_eq!(tools.calls.lock().unwrap().len(), 1);
        assert_eq!(tools.calls.lock().unwrap()[0].1, args);
        for event in store.events.lock().unwrap().iter() {
            assert!(!event.to_message().to_string().contains("fixture-secret"));
        }
        let requests = provider.requests.lock().unwrap();
        assert!(!requests[1].to_string().contains("fixture-secret"));
        let visible = &requests[1]["messages"][1]["tool_calls"][0]["function"]["arguments"];
        let visible: Value = serde_json::from_str(visible.as_str().unwrap()).unwrap();
        assert_eq!(
            visible,
            json!({"selector":"#login","password":"[redacted]"})
        );
    }

    #[tokio::test]
    async fn continues_tool_round_with_durable_events_and_server_context() {
        let provider = Provider::new(vec![
            reply(vec![call(
                "call-1",
                "file_read",
                r#"{"path":"a","user_id":"intruder","runtime_mode":"FullAccess","session_id":"other"}"#,
            )]),
            reply(vec![]),
        ]);
        let tools = Tools::new(ToolResult::message(true, "contents"));
        let store = Store::default();
        let context = context();
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        assert_eq!(
            coordinator
                .run(vec![], "Read a".into(), &context, sink())
                .await
                .unwrap(),
            TurnOutcome {
                usage_summary: None,
                rounds: 2,
                tool_calls: 1,
                content: "Done".into()
            }
        );
        let events = store.events.lock().unwrap();
        assert!(
            matches!(&events[..], [TurnEvent::User{..},TurnEvent::Assistant{..},TurnEvent::Tool{result,..},TurnEvent::Assistant{..}] if result.ok)
        );
        let calls = tools.calls.lock().unwrap();
        assert_eq!(calls[0].0, "file.read");
        assert_eq!(calls[0].2.user_id, "owner");
        assert_eq!(calls[0].2.session_id, "session");
        assert_eq!(calls[0].2.project_root, PathBuf::from("/authorized"));
        assert_eq!(calls[0].2.runtime_mode, RuntimeMode::Guarded);
        assert_eq!(calls[0].2.origin, ExecutionOrigin::Agent);
        assert_ne!(calls[0].2.action_id, "previous");
        let requests = provider.requests.lock().unwrap();
        assert_eq!(requests[0]["tools"][0]["function"]["name"], "file_read");
        assert_eq!(requests[1]["model"], "configured-model");
        assert_eq!(requests[1]["messages"][1]["reasoning_content"], "Reason");
        assert_eq!(requests[1]["messages"][2]["tool_call_id"], "call-1");
        assert!(requests[1]["messages"][2].get("name").is_none());
    }
    #[tokio::test]
    async fn denied_tool_result_continues_without_claiming_success() {
        let provider = Provider::new(vec![
            reply(vec![call("c", "file_read", "{}")]),
            reply(vec![]),
        ]);
        let tools = Tools::new(ToolResult {
            ok: false,
            message: "User rejected".into(),
            data: Some(json!({"consentRejected":true})),
        });
        let store = Store::default();
        let result = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), sink())
        .await
        .unwrap();
        assert_eq!(result.rounds, 2);
        assert!(
            matches!(&store.events.lock().unwrap()[2],TurnEvent::Tool{result,..} if !result.ok && result.data.as_ref().unwrap()["consentRejected"]==true)
        );
    }
    #[tokio::test]
    async fn invalid_arguments_and_unadvertised_tools_never_execute() {
        let provider = Provider::new(vec![
            reply(vec![
                call("a", "file_read", "[]"),
                call("b", "terminal_run", "{}"),
            ]),
            reply(vec![]),
        ]);
        let tools = Tools::new(ToolResult::message(true, "must not execute"));
        let store = Store::default();
        TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), sink())
        .await
        .unwrap();
        assert!(tools.calls.lock().unwrap().is_empty());
        assert_eq!(
            store
                .events
                .lock()
                .unwrap()
                .iter()
                .filter(|e| matches!(e,TurnEvent::Tool{result,..} if !result.ok))
                .count(),
            2
        );
    }
    #[tokio::test]
    async fn cancellation_during_tool_closes_the_batch_without_running_siblings() {
        let provider = Provider::new(vec![reply(vec![
            call("a", "file_read", "{}"),
            call("b", "file_read", "{}"),
        ])]);
        let mut tools = Tools::new(ToolResult::message(true, "unused"));
        tools.pending = true;
        let store = Store::default();
        let context = context();
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        let (result, ()) = tokio::join!(
            coordinator.run(vec![], "read".into(), &context, sink()),
            async {
                tools.started.notified().await;
                context.cancellation.cancel();
            }
        );
        assert_eq!(result.unwrap_err(), TurnError::Cancelled);
        assert_eq!(tools.calls.lock().unwrap().len(), 1);
        assert_eq!(store.events.lock().unwrap().len(), 4);
        let history = store
            .events
            .lock()
            .unwrap()
            .iter()
            .map(TurnEvent::to_message)
            .collect::<Vec<_>>();
        assert!(validate_history(&history).is_ok());
    }
    #[tokio::test(start_paused = true)]
    async fn continuous_turns_renew_the_deadline_after_each_completed_round() {
        let continuous = TurnRounds::Continuous {
            checkpoint_every: 4,
        };
        let bounded = TurnRounds::Bounded(4);
        for (rounds, expected) in [(continuous, Ok(2)), (bounded, Err(TurnError::TimedOut))] {
            let provider = Provider {
                delay: Duration::from_secs(120),
                ..Provider::new(vec![
                    reply(vec![call("read", "file_read", "{}")]),
                    reply(vec![]),
                ])
            };
            let tools = Tools::new(ToolResult::message(true, "read complete"));
            let store = Store::default();
            let result = TurnCoordinator {
                config: TurnConfig {
                    spawn_host: None,
                    rounds,
                    timeout: Some(Duration::from_secs(180)),
                    ..config()
                },
                provider: &provider,
                tools: &tools,
                persistence: &store,
            }
            .run(vec![], "read".into(), &context(), sink())
            .await;
            assert_eq!(result.map(|outcome| outcome.rounds), expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn provider_without_deadline_can_finish_or_be_cancelled_after_ten_minutes() {
        let delay = Duration::from_secs(601);
        let provider = Provider {
            delay,
            ..Provider::new(vec![reply(vec![])])
        };
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        let coordinator = TurnCoordinator {
            config: TurnConfig {
                spawn_host: None,
                timeout: None,
                ..config()
            },
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };

        assert!(
            coordinator
                .run(vec![], "read".into(), &context(), sink())
                .await
                .is_ok()
        );

        let context = context();
        let (result, ()) = tokio::join!(
            coordinator.run(vec![], "read again".into(), &context, sink()),
            async {
                tokio::time::sleep(delay).await;
                context.cancellation.cancel();
            }
        );
        assert_eq!(result.unwrap_err(), TurnError::Cancelled);
        assert_eq!(provider.requests.lock().unwrap().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn hung_provider_is_bounded_and_precancelled_turn_has_no_writes() {
        let provider = Provider::default();
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        assert_eq!(
            coordinator
                .run(vec![], "read".into(), &context(), sink())
                .await
                .unwrap_err(),
            TurnError::TimedOut
        );
        assert_eq!(provider.requests.lock().unwrap().len(), 1);
        let context = context();
        context.cancellation.cancel();
        assert_eq!(
            coordinator
                .run(vec![], "read".into(), &context, sink())
                .await
                .unwrap_err(),
            TurnError::Cancelled
        );
        assert_eq!(store.events.lock().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn rounds_calls_history_and_result_sizes_are_bounded() {
        let provider = Provider::new(vec![reply(vec![call("a", "file_read", "{}")])]);
        let tools = Tools::new(ToolResult::message(true, "x".repeat(1024)));
        let store = Store::default();
        let mut settings = config();
        settings.rounds = TurnRounds::Bounded(1);
        let coordinator = TurnCoordinator {
            config: settings,
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        assert_eq!(
            coordinator
                .run(vec![], "read".into(), &context(), sink())
                .await
                .unwrap_err(),
            TurnError::RoundLimit
        );
        assert!(
            matches!(&store.events.lock().unwrap()[2],TurnEvent::Tool{result,..} if !result.ok && result.message.contains("size limit"))
        );
        let provider = Provider::new(vec![reply(vec![
            call("b", "file_read", "{}"),
            call("c", "file_read", "{}"),
        ])]);
        let mut settings = config();
        settings.max_tool_calls = 1;
        let coordinator = TurnCoordinator {
            config: settings,
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        assert_eq!(
            coordinator
                .run(vec![], "read".into(), &context(), sink())
                .await
                .unwrap_err(),
            TurnError::ToolCallLimit
        );
        assert_eq!(tools.calls.lock().unwrap().len(), 1);
        assert_eq!(
            coordinator
                .run(vec![], "x".repeat(20 * 1024), &context(), sink())
                .await
                .unwrap_err(),
            TurnError::HistoryLimit
        );
    }
    #[tokio::test]
    async fn storage_failure_prevents_provider_and_tools() {
        let provider = Provider::new(vec![reply(vec![])]);
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        store.fail.store(true, Ordering::SeqCst);
        let error = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), sink())
        .await
        .unwrap_err();
        assert_eq!(error, TurnError::Persistence("unavailable".into()));
        assert!(provider.requests.lock().unwrap().is_empty());
        assert!(tools.calls.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn incomplete_duplicate_or_replayed_calls_fail_before_execution() {
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        for parsed in [
            reply(vec![
                call("a", "file_read", "{}"),
                call("a", "file_read", "{}"),
            ]),
            reply(vec![call("pending-0", "file_read", "{}")]),
            reply(vec![call("jait-provider-history-7", "file_read", "{}")]),
            {
                let mut p = reply(vec![call("a", "file_read", "{}")]);
                p.finish_reason = Some("length".into());
                p
            },
        ] {
            let provider = Provider::new(vec![parsed]);
            assert_eq!(
                TurnCoordinator {
                    config: config(),
                    provider: &provider,
                    tools: &tools,
                    persistence: &store
                }
                .run(vec![], "read".into(), &context(), sink())
                .await
                .unwrap_err(),
                TurnError::InvalidToolCalls
            );
        }
        let provider = Provider::new(vec![reply(vec![call("old", "file_read", "{}")])]);
        let history = vec![reply(vec![call("old", "file_read", "{}")])]
            .into_iter()
            .map(|p| {
                TurnEvent::Assistant {
                    content: p.content_text,
                    thinking: p.thinking_text,
                    tool_calls: p.tool_calls,
                }
                .to_message()
            })
            .collect::<Vec<_>>();
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        assert_eq!(
            coordinator
                .run(history.clone(), "read".into(), &context(), sink())
                .await
                .unwrap_err(),
            TurnError::InvalidHistory
        );
        let mut history = history;
        history.push(
            TurnEvent::Tool {
                tool_call_id: "old".into(),
                name: "file.read".into(),
                result: ToolResult::message(true, "done"),
            }
            .to_message(),
        );
        assert_eq!(
            coordinator
                .run(history, "read".into(), &context(), sink())
                .await
                .unwrap_err(),
            TurnError::InvalidToolCalls
        );
        assert!(tools.calls.lock().unwrap().is_empty());
    }
    #[tokio::test]
    async fn omitted_history_keeps_older_tool_ids_reserved() {
        let provider = Provider::new(vec![reply(vec![call("old", "file_read", "{}")])]);
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        let mut history = TurnHistory::new(Vec::new());
        history.prefix.tool_ids.insert("old".into());
        let result = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run_with_skill_card(
            history,
            TurnEvent::User {
                content: "Try again".into(),
            },
            &context(),
            sink(),
            TurnInputs::default(),
        )
        .await;
        assert_eq!(result.unwrap_err(), TurnError::InvalidToolCalls);
        assert!(tools.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn saved_summary_keeps_older_tool_ids_reserved() {
        let provider = Provider::new(vec![reply(vec![call("old", "file_read", "{}")])]);
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        let summary = "[conversation-summary]\nPreserved task context.\n[/conversation-summary]";
        let messages = vec![
            TurnEvent::User {
                content: "Earlier question".into(),
            }
            .to_message(),
            TurnEvent::Assistant {
                content: String::new(),
                thinking: String::new(),
                tool_calls: vec![call("old", "file_read", "{}")],
            }
            .to_message(),
            TurnEvent::Tool {
                tool_call_id: "old".into(),
                name: "file.read".into(),
                result: ToolResult::message(true, "Earlier answer"),
            }
            .to_message(),
            TurnEvent::User {
                content: "Keep this question".into(),
            }
            .to_message(),
        ];
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        let result = coordinator
            .run_with_skill_card(
                TurnHistory {
                    messages,
                    checkpoint: Some(ReplayCheckpoint {
                        first_retained: 3,
                        first_retained_id: "retained".into(),
                        summary: summary.into(),
                        summarized_prompts: 1,
                    }),
                    ..TurnHistory::new(Vec::new())
                },
                TurnEvent::User {
                    content: "Read again".into(),
                },
                &context(),
                sink(),
                TurnInputs::default(),
            )
            .await;
        assert_eq!(result.unwrap_err(), TurnError::InvalidToolCalls);
        assert!(tools.calls.lock().unwrap().is_empty());
        let request = &provider.requests.lock().unwrap()[0];
        assert_eq!(
            request["messages"],
            json!([
                {"role":"system", "content":summary},
                {"role":"user", "content":"Keep this question"},
                {"role":"user", "content":"Read again"},
            ])
        );
    }

    #[test]
    fn reminder_follows_four_completed_rounds_only_in_continuous_turns() {
        let continuous = TurnRounds::Continuous {
            checkpoint_every: 2,
        };
        assert_eq!(
            (1..=20)
                .filter(|&n| continuous.reminder_due(n))
                .collect::<Vec<_>>(),
            [5, 9, 13, 17]
        );
        assert!(!(1..=20).any(|n| TurnRounds::Bounded(20).reminder_due(n)));
    }

    #[test]
    fn goal_activation_respects_the_mounted_menu_and_skips_failed_results() {
        let mut settings = config();
        let mut check = settings.tools[0].clone();
        check.name = "loop.check".into();
        settings.tools.push(check.clone());
        check.name = "loop.resume".into();
        check.compatibility_only = true;
        settings.tools.push(check);
        let available = settings.tools().unwrap();
        let mut schemas = vec![];
        let failure = ToolResult::message(false, "not allowed");
        let success = ToolResult::message(true, "ok");
        activate_discovered_tools(&mut schemas, &available, "loop.goal", &failure);
        activate_discovered_tools(&mut schemas, &available, "file.read", &success);
        assert!(schemas.is_empty());
        for source in ["loop.status", "loop.goal"] {
            activate_discovered_tools(&mut schemas, &available, source, &success);
            assert_eq!(
                wire_tool_names(&schemas).collect::<Vec<_>>(),
                ["loop_check"]
            );
        }
    }

    #[test]
    fn ambiguous_tool_mapping_is_rejected() {
        let mut settings = config();
        settings.tools.push(TurnTool {
            name: "file_read".into(),
            description: "collision".into(),
            compatibility_only: false,
            parameters: std::borrow::Cow::Owned(json!({})),
        });
        assert_eq!(
            settings.tools().unwrap_err(),
            TurnError::InvalidConfiguration
        );
    }

    #[test]
    fn compatibility_only_tools_do_not_count_toward_model_tool_limit() {
        let mut settings = config();
        settings.tools = (0..128)
            .map(|index| TurnTool {
                name: format!("test.tool_{index}"),
                description: "advertised".into(),
                compatibility_only: false,
                parameters: std::borrow::Cow::Owned(json!({"type": "object"})),
            })
            .chain((0..8).map(|index| TurnTool {
                name: format!("legacy.alias_{index}"),
                description: "compatibility alias".into(),
                compatibility_only: true,
                parameters: std::borrow::Cow::Owned(json!({"type": "object"})),
            }))
            .collect();
        assert!(settings.tools().is_ok());

        settings.tools.push(TurnTool {
            name: "test.overflow".into(),
            description: "over budget".into(),
            compatibility_only: false,
            parameters: std::borrow::Cow::Owned(json!({"type": "object"})),
        });
        assert_eq!(
            settings.tools().unwrap_err(),
            TurnError::InvalidConfiguration
        );
    }

    #[tokio::test]
    async fn quota_rejection_precedes_assistant_append_and_tool_effects() {
        let provider = Provider::new(vec![reply(vec![call("a", "file_read", "{}")])]);
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        store.reject_capacity.store(true, Ordering::SeqCst);
        let result = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), sink())
        .await;
        assert_eq!(result.unwrap_err(), TurnError::Persistence("quota".into()));
        assert!(tools.calls.lock().unwrap().is_empty());
        assert_eq!(store.events.lock().unwrap().len(), 1);
    }
    struct PartialProvider {
        started: tokio::sync::Notify,
    }
    impl TurnProvider for PartialProvider {
        fn stream<'a>(
            &'a self,
            _: Value,
            _: &'a ProcessCancellation,
            sink: EventSink,
        ) -> BoxFuture<'a, Result<ParsedStream, StreamFailure>> {
            Box::pin(async move {
                sink(json!({"type":"thinking","content":"reason 🦀"}))
                    .await
                    .map_err(StreamFailure::Other)?;
                sink(json!({"type":"token","content":"partial answer"}))
                    .await
                    .map_err(StreamFailure::Other)?;
                sink(json!({"type":"tool_call_delta","call_id":"untrusted","name":"file_read"}))
                    .await
                    .map_err(StreamFailure::Other)?;
                self.started.notify_one();
                std::future::pending().await
            })
        }
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn acp_storage_exhaustion_keeps_only_saved_text_and_never_resends() {
        use crate::providers::acp_provider::ACP_DELIVERY_FULL;
        use crate::runtime::chat_acp::backpressure_tests::burst_model;

        // Fill all 32 spill pages and the pending 256-event page. Pace the
        // fixture so this tests the storage limit, not the transport limit.
        let mut model = burst_model(8_500);
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.jait/artifacts/disposable")
            .join(format!("acp-full-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let audit = dir.join("attempts");
        model.config.args.push(audit.to_string_lossy().into_owned());
        model.config.args[1] = model.config.args[1]
            .replace(
                "IFS= read -r prompt",
                r#"IFS= read -r prompt; echo prompt >> "$2""#,
            )
            .replace(
                "i=$((i + 1))",
                "i=$((i + 1))\nif [ $((i % 64)) -eq 0 ]; then sleep 0.02; fi",
            );
        let store = Store::default();
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &model,
            tools: &tools,
            persistence: &store,
        };
        let single: EventSink = Arc::new(|event| {
            Box::pin(async move {
                if event["type"] == "token" && event["content"] != "0" {
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
        });
        let scoped = ScopedBatchSink {
            sink_ptr: Arc::as_ptr(&single) as *const () as usize,
            batch: Arc::new(|_| Box::pin(std::future::pending())),
        };
        let result = ACTIVE_BATCH_SINK
            .scope(
                scoped,
                coordinator.run(vec![], "read".into(), &context(), single),
            )
            .await;
        let attempts = std::fs::read_to_string(audit).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert_eq!(
            result.unwrap_err(),
            TurnError::Provider(ACP_DELIVERY_FULL.into())
        );
        assert_eq!(attempts, "prompt\n");
        assert!(tools.calls.lock().unwrap().is_empty());
        assert!(matches!(
            store.events.lock().unwrap().as_slice(),
            [TurnEvent::User {..}, TurnEvent::Assistant {content, thinking, tool_calls}]
                if content == "0" && thinking.is_empty() && tool_calls.is_empty()
        ));
    }

    #[tokio::test]
    async fn cancelled_stream_persists_displayed_partial_tokens_without_tool_calls() {
        let provider = PartialProvider {
            started: tokio::sync::Notify::new(),
        };
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        let context = context();
        let coordinator = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        };
        let (result, ()) = tokio::join!(
            coordinator.run(vec![], "read".into(), &context, sink()),
            async {
                provider.started.notified().await;
                context.cancellation.cancel();
            }
        );
        assert_eq!(result.unwrap_err(), TurnError::Cancelled);
        assert!(
            matches!(&store.events.lock().unwrap()[1],TurnEvent::Assistant{content,thinking,tool_calls} if content=="partial answer" && thinking=="reason 🦀" && tool_calls.is_empty())
        );
        assert!(tools.calls.lock().unwrap().is_empty());
    }
    #[tokio::test(start_paused = true)]
    async fn timedout_stream_persists_partial_snapshot() {
        let provider = PartialProvider {
            started: tokio::sync::Notify::new(),
        };
        let tools = Tools::new(ToolResult::message(true, "unused"));
        let store = Store::default();
        let error = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), sink())
        .await
        .unwrap_err();
        assert_eq!(error, TurnError::TimedOut);
        assert!(
            matches!(&store.events.lock().unwrap()[1],TurnEvent::Assistant{content,tool_calls,..} if content=="partial answer" && tool_calls.is_empty())
        );
    }
    #[tokio::test]
    async fn tool_events_use_canonical_names_and_follow_durable_record_order() {
        let provider = Provider::new(vec![
            reply(vec![call("a", "file_read", r#"{"path":"a"}"#)]),
            reply(vec![]),
        ]);
        let tools = Arc::new(Tools::new(ToolResult {
            ok: true,
            message: "read".into(),
            data: Some(json!({"path":"a"})),
        }));
        let store = Arc::new(Store::default());
        let events = Arc::new(Mutex::new(vec![]));
        let capture: EventSink = {
            let events = events.clone();
            let store = store.clone();
            let tools = tools.clone();
            Arc::new(move |event| {
                let events = events.clone();
                let store = store.clone();
                let tools = tools.clone();
                Box::pin(async move {
                    match event["type"].as_str() {
                        Some("tool_start") => {
                            assert!(matches!(
                                store.events.lock().unwrap().last(),
                                Some(TurnEvent::Assistant { .. })
                            ));
                            assert!(tools.calls.lock().unwrap().is_empty());
                        }
                        Some("tool_result") => {
                            assert!(
                                matches!(store.events.lock().unwrap().last(),Some(TurnEvent::Tool{result,..})if result.ok)
                            );
                            assert_eq!(tools.calls.lock().unwrap().len(), 1);
                        }
                        other => panic!("unexpected event {other:?}"),
                    }
                    events.lock().unwrap().push(event);
                    Ok(())
                })
            })
        };
        TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &*tools,
            persistence: &*store,
        }
        .run(vec![], "read".into(), &context(), capture)
        .await
        .unwrap();
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0],
            json!({"type":"tool_start","call_id":"a","tool":"file.read","args":{"path":"a"}})
        );
        assert_eq!(
            events[1],
            json!({"type":"tool_result","call_id":"a","tool":"file.read","ok":true,"message":"read","data":{"path":"a"}})
        );
    }
    #[tokio::test]
    async fn tool_start_consumer_failure_closes_batch_before_any_effect() {
        let provider = Provider::new(vec![reply(vec![
            call("a", "file_read", "{}"),
            call("b", "file_read", "{}"),
        ])]);
        let tools = Tools::new(ToolResult::message(true, "must not execute"));
        let store = Store::default();
        let seen = Arc::new(Mutex::new(vec![]));
        let capture: EventSink = {
            let seen = seen.clone();
            Arc::new(move |event| {
                seen.lock().unwrap().push(event);
                Box::pin(async { Err("consumer disappeared".into()) })
            })
        };
        let error = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), capture)
        .await
        .unwrap_err();
        assert_eq!(error, TurnError::EventConsumer);
        assert!(tools.calls.lock().unwrap().is_empty());
        let stored = store.events.lock().unwrap();
        assert_eq!(stored.len(), 4);
        assert!(
            stored[2..]
                .iter()
                .all(|event| matches!(event,TurnEvent::Tool{result,..}if !result.ok))
        );
        assert!(
            validate_history(&stored.iter().map(TurnEvent::to_message).collect::<Vec<_>>()).is_ok()
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(provider.requests.lock().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn tool_result_consumer_failure_preserves_success_and_cancels_remaining_effects() {
        let provider = Provider::new(vec![reply(vec![
            call("a", "file_read", "{}"),
            call("b", "file_read", "{}"),
        ])]);
        let tools = Tools::new(ToolResult::message(true, "completed"));
        let store = Arc::new(Store::default());
        let seen = Arc::new(Mutex::new(vec![]));
        let capture: EventSink = {
            let seen = seen.clone();
            let store = store.clone();
            Arc::new(move |event| {
                let seen = seen.clone();
                let store = store.clone();
                Box::pin(async move {
                    let result = event["type"] == "tool_result";
                    if result {
                        assert!(
                            matches!(store.events.lock().unwrap().last(),Some(TurnEvent::Tool{result,..})if result.ok)
                        );
                    }
                    seen.lock().unwrap().push(event);
                    if result {
                        Err("consumer disappeared".into())
                    } else {
                        Ok(())
                    }
                })
            })
        };
        let error = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &*store,
        }
        .run(vec![], "read".into(), &context(), capture)
        .await
        .unwrap_err();
        assert_eq!(error, TurnError::EventConsumer);
        assert_eq!(tools.calls.lock().unwrap().len(), 1);
        let stored = store.events.lock().unwrap();
        assert_eq!(stored.len(), 4);
        assert!(
            matches!(&stored[2],TurnEvent::Tool{tool_call_id,result,..}if tool_call_id=="a"&&result.ok&&result.message=="completed")
        );
        assert!(
            matches!(&stored[3],TurnEvent::Tool{tool_call_id,result,..}if tool_call_id=="b"&&!result.ok)
        );
        assert!(
            validate_history(&stored.iter().map(TurnEvent::to_message).collect::<Vec<_>>()).is_ok()
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0]["type"], "tool_start");
        assert_eq!(seen[1]["type"], "tool_result");
    }
    #[tokio::test(start_paused = true)]
    async fn stalled_tool_event_consumer_is_bounded_and_all_calls_get_records() {
        let provider = Provider::new(vec![reply(vec![
            call("a", "file_read", "{}"),
            call("b", "file_read", "{}"),
        ])]);
        let tools = Tools::new(ToolResult::message(true, "must not execute"));
        let store = Store::default();
        let capture: EventSink = Arc::new(|_| Box::pin(std::future::pending()));
        let error = TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), capture)
        .await
        .unwrap_err();
        assert_eq!(error, TurnError::TimedOut);
        assert!(tools.calls.lock().unwrap().is_empty());
        let stored = store.events.lock().unwrap();
        assert_eq!(stored.len(), 4);
        assert!(
            validate_history(&stored.iter().map(TurnEvent::to_message).collect::<Vec<_>>()).is_ok()
        );
    }
    #[tokio::test]
    async fn tool_result_events_emit_only_bounded_result_data() {
        let provider = Provider::new(vec![
            reply(vec![call("a", "file_read", "{}")]),
            reply(vec![]),
        ]);
        let tools = Tools::new(ToolResult {
            ok: true,
            message: "read".into(),
            data: Some(json!({"payload":"x".repeat(1024)})),
        });
        let store = Store::default();
        let events = Arc::new(Mutex::new(vec![]));
        let capture: EventSink = {
            let events = events.clone();
            Arc::new(move |event| {
                events.lock().unwrap().push(event);
                Box::pin(async { Ok(()) })
            })
        };
        TurnCoordinator {
            config: config(),
            provider: &provider,
            tools: &tools,
            persistence: &store,
        }
        .run(vec![], "read".into(), &context(), capture)
        .await
        .unwrap();
        let events = events.lock().unwrap();
        let result = &events[1];
        assert_eq!(result["type"], "tool_result");
        assert_eq!(result["ok"], false);
        assert!(result.get("data").is_none());
        assert!(result["message"].as_str().unwrap().contains("size limit"));
    }
}
