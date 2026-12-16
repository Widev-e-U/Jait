//! Durable orchestration state and owner-scoped run history.
use super::plan_dag::{topological_order, valid_saved_agent_id, valid_task_id};
use super::{
    agent_control::{AgentControlService, DEFAULT_HALTED_MESSAGE},
    jait_models::JaitBackend,
    plans::PlanService,
    repositories::RepositoryService,
};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(crate) enum IntegrationRepository {
    Local(std::path::PathBuf),
    Unavailable,
}

const RUN_COLUMNS: &str = "id, plan_id, title, status, paused, max_workers, error, created_at, updated_at, finished_at, definition";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    order: Vec<String>,
    tasks: Vec<TaskDefinition>,
    origin_session_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDefinition {
    id: String,
    title: String,
    depends_on: Vec<String>,
    claims: Claims,
    max_attempts: u32,
    worker: Option<StoredWorker>,
    tools: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
enum StoredWorker {
    Jait {
        model: Option<String>,
    },
    Acp {
        provider_id: String,
    },
    Agent {
        agent_id: String,
        name: Option<String>,
        base: Option<Box<StoredWorker>>,
    },
    #[serde(other)]
    None,
}

impl StoredWorker {
    fn label(&self) -> String {
        match self {
            Self::Jait { model: Some(model) } if !model.is_empty() => format!("jait:{model}"),
            Self::Jait { .. } => "jait".into(),
            Self::Acp { provider_id } => format!("acp:{provider_id}"),
            Self::Agent { agent_id, name, .. } => {
                format!("agent:{}", name.as_deref().unwrap_or(agent_id))
            }
            Self::None => "none".into(),
        }
    }
}

impl TaskDefinition {
    fn projected_tools(&self) -> Vec<&str> {
        if let Some(tools) = &self.tools {
            return tools.iter().map(String::as_str).collect();
        }
        // Older Node runs stored neither the worker nor its default file tools.
        let worker = match &self.worker {
            Some(StoredWorker::Agent {
                base: Some(base), ..
            }) => Some(base.as_ref()),
            worker => worker.as_ref(),
        };
        if !matches!(worker, None | Some(StoredWorker::Jait { .. })) {
            return vec![];
        }
        if self
            .claims
            .writes
            .iter()
            .any(|key| !key.starts_with("name:"))
        {
            return vec!["file.read", "file.list", "file.write", "file.patch"];
        }
        if self
            .claims
            .reads
            .iter()
            .any(|key| !key.starts_with("name:"))
        {
            return vec!["file.read", "file.list"];
        }
        vec![]
    }
}

#[derive(Deserialize)]
struct Claims {
    reads: Vec<String>,
    writes: Vec<String>,
    #[serde(default)]
    protects: Option<Vec<String>>,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TaskClaims {
    #[serde(default)]
    pub reads: Vec<String>,
    #[serde(default)]
    pub writes: Vec<String>,
    #[serde(default)]
    pub protects: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct VerificationGate {
    pub label: String,
    #[serde(flatten)]
    pub check: VerificationCheck,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default = "required_gate")]
    pub required: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub(super) enum VerificationCheck {
    Command {
        command: String,
        #[serde(default = "default_gate_timeout")]
        timeout_seconds: u64,
    },
    Artifact {
        artifact_path: String,
    },
    Json {
        json_path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<Value>,
    },
}

fn required_gate() -> bool {
    true
}

fn default_gate_timeout() -> u64 {
    60
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(super) enum TextWorker {
    Jait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backend: Option<JaitBackend>,
    },
    Agent {
        agent_id: String,
        // Admission replaces the requested ID with an owner-validated snapshot.
        #[serde(flatten)]
        snapshot: Option<SavedTextAgent>,
    },
    #[serde(rename = "none")]
    CheckOnly,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedTextAgent {
    pub name: String,
    pub role: String,
    pub persona: String,
    allowed_tools: Vec<String>,
    pub base: SavedTextAgentBase,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub(super) enum SavedTextAgentBase {
    Jait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
}

impl Default for TextWorker {
    fn default() -> Self {
        Self::Jait {
            model: None,
            backend: None,
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextTask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_task_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_task_attempts")]
    pub max_attempts: u32,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub claims: TaskClaims,
    #[serde(default)]
    pub verification: Vec<VerificationGate>,
    #[serde(default)]
    pub worker: TextWorker,
}

fn default_task_timeout() -> u64 {
    1800
}

fn default_task_attempts() -> u32 {
    2
}

pub enum CreateRun {
    Created(Value),
    Missing,
    Halted,
    Full,
    Invalid(Vec<Value>),
    Unsupported,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectionDecision {
    task_id: String,
    decision: InspectionAction,
    note: String,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum InspectionAction {
    Retry,
    Fail,
}

impl InspectionDecision {
    pub(crate) fn valid_tool_input(&self) -> bool {
        self.valid() && self.task_id.encode_utf16().take(201).count() <= 200
    }

    pub fn valid(&self) -> bool {
        !self.task_id.is_empty() && (1..=500).contains(&self.note.encode_utf16().count())
    }
}

pub enum ResumeRun {
    Resumed(Value),
    Missing,
    Halted,
    Unsupported,
    Full,
    Conflict(String),
}

pub(super) struct CompletedDependency {
    pub task_id: String,
    pub summary: String,
}

pub(super) struct TextAttempt {
    pub run: String,
    pub plan_id: Option<String>,
    pub owner: String,
    pub id: String,
    pub task: TextTask,
    pub number: u32,
    pub repo_id: Option<String>,
    pub repo_path: Option<std::path::PathBuf>,
    pub completed_dependencies: Vec<CompletedDependency>,
}

pub(super) enum TextOutcome {
    Passed {
        report: Value,
        verification: Vec<Value>,
    },
    Failed {
        error: String,
        report: Option<Value>,
        verification: Option<Vec<Value>>,
        retryable: bool,
    },
    Interrupted(&'static str),
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

// An explicit marker distinguishes this worker's durable queue from Node runs.
const TEXT_QUEUE: &str = "text-only-v1";
const MANUAL_RETRY_BUDGET: u32 = 1;

fn issue(code: &str, id: Option<&str>, message: impl Into<String>) -> Value {
    json!({"code":code,"taskId":id,"message":message.into()})
}

fn integer(value: Option<&Value>, default: u64, maximum: u64) -> Option<u64> {
    let number = match value {
        None => default,
        Some(value) => value.as_u64()?,
    };
    (1..=maximum).contains(&number).then_some(number)
}

fn parse_claim_list(
    raw: Option<&Value>,
    task_id: &str,
    field: &str,
) -> Result<Vec<String>, CreateRun> {
    let invalid = |message: String| {
        CreateRun::Invalid(vec![issue("invalid_resources", Some(task_id), message)])
    };
    let Some(value) = raw else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(invalid(format!(
            "resources.{field} must be an array of strings"
        )));
    };
    if items.len() > 64 {
        return Err(invalid(format!(
            "resources.{field} may list at most 64 entries"
        )));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = item.as_str().map(crate::text::js_trim) else {
            return Err(invalid(format!(
                "resources.{field} entries must be strings"
            )));
        };
        if text.is_empty()
            || text.len() > 512
            || text.contains('\0')
            || text.split('/').any(|seg| seg == "..")
        {
            return Err(invalid(format!(
                "invalid resource claim in resources.{field}"
            )));
        }
        out.push(text.to_owned());
    }
    Ok(out)
}

fn parse_verification(
    raw: Option<&Value>,
    task_id: &str,
) -> Result<Vec<VerificationGate>, CreateRun> {
    let invalid = |message: String| {
        CreateRun::Invalid(vec![issue("invalid_verification", Some(task_id), message)])
    };
    let Some(value) = raw else {
        return Ok(Vec::new());
    };
    let Some(items) = value.as_array() else {
        return Err(invalid("verification must be an array".into()));
    };
    let uses_nested_checks = items.iter().any(|item| item.get("check").is_some());
    if uses_nested_checks && items.len() > 20 {
        return Err(invalid(
            "verification must be an array of at most 20 gates".into(),
        ));
    }
    if !uses_nested_checks && items.len() > 16 {
        return Err(invalid("verification may contain at most 16 gates".into()));
    }
    let mut ids = HashSet::new();
    let mut gates = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return Err(invalid(format!(
                "verification gate #{} must be an object",
                idx + 1
            )));
        };
        if let Some(check) = obj.get("check") {
            let gate = parse_nested_gate(obj, check).map_err(invalid)?;
            if let Some(id) = &gate.id
                && !ids.insert(id.clone())
            {
                return Err(invalid(format!(
                    "gate id \"{id}\" is invalid or duplicated"
                )));
            }
            gates.push(gate);
            continue;
        }
        let command = obj
            .get("command")
            .and_then(Value::as_str)
            .map(crate::text::js_trim)
            .unwrap_or_default();
        if command.is_empty() || command.len() > 1024 || command.contains('\0') {
            return Err(invalid(format!(
                "verification gate #{} requires a command (1-1024 chars)",
                idx + 1
            )));
        }
        let label = obj
            .get("label")
            .and_then(Value::as_str)
            .map(crate::text::js_trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(command)
            .chars()
            .take(120)
            .collect();
        let Some(timeout_seconds) = integer(obj.get("timeoutSeconds"), 60, 600) else {
            return Err(invalid(format!(
                "verification gate #{} timeoutSeconds must be 1-600",
                idx + 1
            )));
        };
        gates.push(VerificationGate {
            label,
            check: VerificationCheck::Command {
                command: command.to_owned(),
                timeout_seconds,
            },
            id: None,
            required: true,
        });
    }
    Ok(gates)
}

fn parse_nested_gate(
    gate: &serde_json::Map<String, Value>,
    check: &Value,
) -> Result<VerificationGate, String> {
    let id = gate.get("id").and_then(Value::as_str).unwrap_or_default();
    if !valid_task_id(id) {
        return Err(format!("gate id {id:?} is invalid or duplicated"));
    }
    let label = gate
        .get("label")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .unwrap_or_default();
    if label.is_empty() || label.encode_utf16().count() > 200 {
        return Err(format!("gate {id:?} needs a label of 1-200 characters"));
    }
    let required = match gate.get("required") {
        None => true,
        Some(required) => required
            .as_bool()
            .ok_or_else(|| format!("gate {id:?} required must be a boolean"))?,
    };
    let check = check
        .as_object()
        .ok_or_else(|| format!("gate {id:?}: check must be an object"))?;
    let check = match check.get("kind").and_then(Value::as_str) {
        Some("command") => parse_command_check(check, id)?,
        Some("artifact") => VerificationCheck::Artifact {
            artifact_path: check
                .get("path")
                .and_then(Value::as_str)
                .and_then(normalize_gate_path)
                .ok_or_else(|| {
                    format!("gate {id:?}: artifact path must be a project-relative file")
                })?,
        },
        Some("json") => {
            let json_path = check
                .get("path")
                .and_then(Value::as_str)
                .and_then(normalize_gate_path)
                .filter(|path| !path.contains(['*', '?']))
                .ok_or_else(|| format!("gate {id:?}: json path must be a project-relative file"))?;
            let schema = check.get("schema").cloned();
            if let Some(schema) = &schema {
                super::plan_json::validate_schema(schema)
                    .map_err(|error| format!("gate {id:?}: {error}"))?;
            }
            VerificationCheck::Json { json_path, schema }
        }
        _ => {
            return Err(format!(
                "gate {id:?}: only command, artifact and json checks are supported"
            ));
        }
    };
    Ok(VerificationGate {
        label: label.to_owned(),
        check,
        id: Some(id.to_owned()),
        required,
    })
}

pub(super) fn normalize_gate_path(raw: &str) -> Option<String> {
    let path = crate::text::js_trim(raw);
    if path.encode_utf16().count() > 240
        || path.starts_with('/')
        || path.contains(['\\', ':'])
        || path.bytes().any(|byte| byte < 32)
        || path.split('/').any(|segment| segment == "..")
    {
        return None;
    }
    let normalized = path
        .split('/')
        .filter(|segment| !matches!(*segment, "" | "."))
        .collect::<Vec<_>>()
        .join("/");
    (!normalized.is_empty()).then_some(normalized)
}

fn parse_command_check(
    check: &serde_json::Map<String, Value>,
    id: &str,
) -> Result<VerificationCheck, String> {
    let command = check
        .get("command")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .unwrap_or_default();
    if command.is_empty() || command.encode_utf16().count() > 2000 || command.contains('\0') {
        return Err(format!("gate {id:?}: command must be 1-2000 characters"));
    }
    let timeout_seconds = match check.get("timeoutSeconds") {
        None => 600,
        Some(value) => value
            .as_f64()
            .filter(|number| number.fract() == 0.0 && (1.0..=3600.0).contains(number))
            .map(|number| number as u64)
            .ok_or_else(|| {
                format!("gate {id:?} timeoutSeconds must be an integer from 1 to 3600")
            })?,
    };
    Ok(VerificationCheck::Command {
        command: command.to_owned(),
        timeout_seconds,
    })
}

fn parse_task(raw: &Value, index: usize) -> Result<(TextTask, i64), CreateRun> {
    let invalid = |code, id, message| CreateRun::Invalid(vec![issue(code, id, message)]);
    let label = format!("task #{}", index + 1);
    let Some(task) = raw.as_object() else {
        return Err(invalid(
            "invalid_shape",
            None,
            format!("{label} must be an object"),
        ));
    };
    let id = task.get("id").and_then(Value::as_str).unwrap_or_default();
    if !valid_task_id(id) {
        return Err(invalid(
            "invalid_task_id",
            None,
            format!("{label} needs an id of letters, digits, \".\", \"_\" or \"-\" (max 64)"),
        ));
    }
    let title = task
        .get("title")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .unwrap_or_default();
    if title.is_empty() || title.encode_utf16().count() > 200 {
        return Err(invalid(
            "invalid_title",
            Some(id),
            "title must be 1-200 characters".into(),
        ));
    }
    let description = match task.get("description") {
        None => "",
        Some(Value::String(value)) => crate::text::js_trim(value),
        _ => {
            return Err(invalid(
                "invalid_shape",
                Some(id),
                "description must be a string".into(),
            ));
        }
    };
    if description.encode_utf16().count() > 4000 {
        return Err(invalid(
            "invalid_description",
            Some(id),
            "description must be at most 4000 characters".into(),
        ));
    }
    let Some(max_attempts) = integer(task.get("maxAttempts"), 2, 5) else {
        return Err(invalid(
            "invalid_attempts",
            Some(id),
            "maxAttempts must be an integer from 1 to 5".into(),
        ));
    };
    let Some(timeout_seconds) = integer(task.get("timeoutSeconds"), 1800, 86_400) else {
        return Err(invalid(
            "invalid_timeout",
            Some(id),
            "timeoutSeconds must be an integer from 1 to 86400".into(),
        ));
    };
    let worker = match task.get("worker") {
        None => TextWorker::default(),
        Some(worker) if worker["kind"] == "jait" => {
            if let Some(message) =
                super::plan_draft::model_error(worker.get("model"), worker.get("backend"), false)
            {
                return Err(invalid(
                    "invalid_worker",
                    Some(id),
                    format!("worker {message}"),
                ));
            }
            serde_json::from_value(worker.clone())
                .map_err(|_| invalid("invalid_worker", Some(id), "invalid Jait worker".into()))?
        }
        Some(worker) if worker["kind"] == "agent" => {
            let agent_id = worker["agentId"]
                .as_str()
                .filter(|id| valid_saved_agent_id(id));
            let Some(agent_id) = agent_id else {
                return Err(invalid(
                    "invalid_worker",
                    Some(id),
                    "worker agentId must be a saved agent id from the Agents page".into(),
                ));
            };
            TextWorker::Agent {
                agent_id: agent_id.into(),
                snapshot: None,
            }
        }
        Some(worker) if worker["kind"] == "none" => TextWorker::CheckOnly,
        Some(_) => return Err(CreateRun::Unsupported),
    };
    let priority = match task.get("priority") {
        None => 0,
        Some(p) => match p.as_i64().filter(|p| (-10..=10).contains(p)) {
            Some(p) => p,
            None => {
                return Err(invalid(
                    "invalid_priority",
                    Some(id),
                    "priority must be an integer from -10 to 10".into(),
                ));
            }
        },
    };
    let claims = match task.get("resources") {
        None => TaskClaims::default(),
        Some(Value::Object(obj)) => {
            if !obj
                .keys()
                .all(|key| ["reads", "writes", "protects"].contains(&key.as_str()))
            {
                return Err(invalid(
                    "invalid_resources",
                    Some(id),
                    "resources may only contain reads, writes, and protects".into(),
                ));
            }
            TaskClaims {
                reads: parse_claim_list(obj.get("reads"), id, "reads")?,
                writes: parse_claim_list(obj.get("writes"), id, "writes")?,
                protects: parse_claim_list(obj.get("protects"), id, "protects")?,
            }
        }
        Some(_) => {
            return Err(invalid(
                "invalid_resources",
                Some(id),
                "resources must be an object".into(),
            ));
        }
    };
    let depends_on = match task.get("dependsOn") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            if items.len() > 64 {
                return Err(invalid(
                    "invalid_depends_on",
                    Some(id),
                    "dependsOn may list at most 64 tasks".into(),
                ));
            }
            let mut deps = Vec::with_capacity(items.len());
            for item in items {
                let Some(dep) = item.as_str() else {
                    return Err(invalid(
                        "invalid_depends_on",
                        Some(id),
                        "dependsOn entries must be task ID strings".into(),
                    ));
                };
                if dep == id {
                    return Err(invalid(
                        "self_dependency",
                        Some(id),
                        format!("task \"{id}\" cannot depend on itself"),
                    ));
                }
                if !deps.iter().any(|existing: &String| existing == dep) {
                    deps.push(dep.to_owned());
                }
            }
            deps
        }
        Some(_) => {
            return Err(invalid(
                "invalid_depends_on",
                Some(id),
                "dependsOn must be an array".into(),
            ));
        }
    };
    let verification = parse_verification(task.get("verification"), id)?;
    if matches!(worker, TextWorker::Agent { .. }) {
        if verification.is_empty() {
            return Err(invalid(
                "missing_verification",
                Some(id),
                "every task needs at least one verification gate".into(),
            ));
        }
        // An omitted claim grants workspace writes in the reference gateway.
        if !task.contains_key("resources")
            || !claims.reads.is_empty()
            || !claims.writes.is_empty()
            || task
                .get("tools")
                .is_some_and(|tools| tools.as_array().is_none_or(|tools| !tools.is_empty()))
        {
            return Err(CreateRun::Unsupported);
        }
    }
    if matches!(worker, TextWorker::CheckOnly) {
        if !claims.writes.is_empty() || !task.contains_key("resources") {
            return Err(invalid("invalid_worker", Some(id), "worker none runs no agent, so it cannot declare writes; use reads for the files its gates check".into()));
        }
        if task.contains_key("tools") {
            return Err(invalid(
                "invalid_tools",
                Some(id),
                "tools cannot be set for a none worker".into(),
            ));
        }
        if verification.is_empty() {
            return Err(invalid(
                "missing_verification",
                Some(id),
                "every task needs at least one verification gate".into(),
            ));
        }
    }
    Ok((
        TextTask {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            timeout_seconds,
            max_attempts: max_attempts as u32,
            depends_on,
            claims,
            verification,
            worker,
        },
        priority,
    ))
}

type ParsedPlanTasks = (Vec<String>, Vec<(TextTask, i64)>);

fn parse_plan_tasks(raw_tasks: &[Value]) -> Result<ParsedPlanTasks, CreateRun> {
    if raw_tasks.is_empty() {
        return Err(CreateRun::Invalid(vec![issue(
            "empty_plan",
            None,
            "a plan needs at least one task",
        )]));
    }
    if raw_tasks.len() > 64 {
        return Err(CreateRun::Invalid(vec![issue(
            "too_many_tasks",
            None,
            "a plan may have at most 64 tasks",
        )]));
    }
    let mut parsed = Vec::with_capacity(raw_tasks.len());
    let mut seen = std::collections::HashSet::new();
    for (idx, raw) in raw_tasks.iter().enumerate() {
        let (task, priority) = parse_task(raw, idx)?;
        if !seen.insert(task.id.clone()) {
            return Err(CreateRun::Invalid(vec![issue(
                "duplicate_task_id",
                Some(&task.id),
                format!("duplicate task id \"{}\"", task.id),
            )]));
        }
        parsed.push((task, priority));
    }
    for (task, _) in &parsed {
        for dep in &task.depends_on {
            if !seen.contains(dep) {
                return Err(CreateRun::Invalid(vec![issue(
                    "unknown_dependency",
                    Some(&task.id),
                    format!("task \"{}\" depends on unknown task \"{}\"", task.id, dep),
                )]));
            }
        }
    }

    let dependencies = parsed
        .iter()
        .map(|(task, _)| (task.id.as_str(), task.depends_on.as_slice()))
        .collect::<Vec<_>>();
    let order = topological_order(&dependencies).map_err(|cycle| {
        CreateRun::Invalid(vec![issue(
            "cycle",
            cycle.first().copied(),
            format!("dependency cycle: {}", cycle.join(" -> ")),
        )])
    })?;
    Ok((order, parsed))
}

fn resolve_saved_text_agent(
    db: &Connection,
    owner: &str,
    agent_id: &str,
) -> rusqlite::Result<Result<SavedTextAgent, String>> {
    let Some(raw) = crate::routes::threads::select_persona_agent(db, agent_id, owner)? else {
        return Ok(Err("not found among your saved agents".into()));
    };
    let Ok(profile) = crate::tools::persona_agents::parse_profile(&raw) else {
        return Ok(Err("its saved profile is invalid".into()));
    };
    let name = profile["name"].as_str().unwrap_or_default();
    if profile["paused"] == true {
        return Ok(Err(format!(
            "{name} is paused; resume the agent before running the plan"
        )));
    }
    let provider = profile["providerId"].as_str().unwrap_or_default();
    if provider != "jait" {
        return Ok(Err(format!(
            "{name} runs on provider {provider}, which cannot carry workflow tasks"
        )));
    }
    let trimmed_name = crate::text::js_trim(name);
    let role = crate::text::js_trim(profile["role"].as_str().unwrap_or_default());
    let model = profile["model"]
        .as_str()
        .map(crate::text::js_trim)
        .filter(|model| !model.is_empty())
        .map(str::to_owned);
    Ok(Ok(SavedTextAgent {
        name: if trimmed_name.is_empty() {
            agent_id
        } else {
            trimmed_name
        }
        .into(),
        role: role.into(),
        persona: profile["persona"].as_str().unwrap_or_default().into(),
        allowed_tools: profile["allowedTools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        base: SavedTextAgentBase::Jait { model },
    }))
}

fn claims_conflict(a: &TaskClaims, b: &TaskClaims) -> bool {
    let touches = |writes: &[String], other: &TaskClaims| {
        writes.iter().any(|w| {
            other.writes.iter().any(|x| x == w)
                || other.reads.iter().any(|x| x == w)
                || other.protects.iter().any(|x| x == w)
        })
    };
    touches(&a.writes, b) || touches(&b.writes, a)
}

fn propagate_blocked(
    tx: &Transaction<'_>,
    run: &str,
    failed_id: &str,
    tasks: &[TextTask],
    now: &str,
) -> rusqlite::Result<()> {
    let mut stack = vec![failed_id.to_owned()];
    let mut visited = std::collections::HashSet::new();
    visited.insert(failed_id.to_owned());
    while let Some(cur) = stack.pop() {
        for task in tasks {
            if task.depends_on.iter().any(|dep| dep == &cur) && visited.insert(task.id.clone()) {
                let reason = format!(r#"blocked by failed dependency "{failed_id}""#);
                tx.execute(
                    "UPDATE orchestration_task_runs
                     SET state = 'blocked', last_error = ?3, finished_at = ?4, updated_at = ?4
                     WHERE run_id = ?1 AND task_id = ?2 AND state IN ('pending', 'ready')",
                    params![run, task.id, reason, now],
                )?;
                stack.push(task.id.clone());
            }
        }
    }
    Ok(())
}

fn recompute_run_status(tx: &Transaction<'_>, run: &str, now: &str) -> rusqlite::Result<()> {
    let mut stmt = tx.prepare("SELECT state FROM orchestration_task_runs WHERE run_id = ?1")?;
    let states: Vec<String> = stmt
        .query_map([run], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let has_state = |state: &str| states.iter().any(|value| value == state);
    let (run_state, finished) = if has_state("running") || has_state("verifying") {
        ("running", None)
    } else if has_state("interrupted") {
        ("interrupted", None)
    } else if has_state("ready") || has_state("pending") {
        ("running", None)
    } else if !states.is_empty() && states.iter().all(|state| state == "passed") {
        ("passed", Some(now))
    } else if has_state("failed") || has_state("blocked") {
        ("failed", Some(now))
    } else {
        ("cancelled", None)
    };
    tx.execute(
        "UPDATE orchestration_runs SET status = ?2, error = NULL, updated_at = ?3, finished_at = ?4
         WHERE id = ?1 AND status IN ('running', 'interrupted')",
        params![run, run_state, now, finished],
    )?;
    Ok(())
}

pub enum AttemptHistory {
    RunMissing,
    TaskMissing,
    Found(Vec<Value>),
}

pub enum CancelRun {
    Found { run: Value, changed: bool },
    Missing,
    Final(String),
}

const CANCEL_REASON: &str = "cancelled by operator";
const RESTART_REASON: &str =
    "gateway restarted before the attempt finished; outcome unknown, not retried automatically";

pub struct PlanRunStore<'a>(pub &'a Connection);

fn stored_json(row: &Row<'_>, column: &str) -> rusqlite::Result<Value> {
    let raw: Option<String> = row.get(column)?;
    Ok(raw
        .as_deref()
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or(Value::Null))
}

fn completed_dependencies(
    db: &Connection,
    run: &str,
    dependency_ids: &[String],
) -> rusqlite::Result<Vec<CompletedDependency>> {
    if dependency_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = db.prepare(
        "SELECT prior.task_id, prior.result
         FROM json_each(?2) dependency
         JOIN orchestration_task_runs prior
           ON prior.run_id = ?1 AND prior.task_id = dependency.value
         WHERE prior.state = 'passed'
         ORDER BY dependency.key",
    )?;
    let rows = statement.query_map(params![run, json!(dependency_ids).to_string()], |row| {
        Ok((row.get(0)?, stored_json(row, "result")?))
    })?;
    let mut summaries = Vec::new();
    for row in rows {
        let (task_id, report) = row?;
        if let Some(summary) = report["summary"].as_str() {
            summaries.push(CompletedDependency {
                task_id,
                summary: summary.into(),
            });
        }
    }
    Ok(summaries)
}

fn text_queue_full(db: &Connection, owner: &str) -> rusqlite::Result<bool> {
    let (total, owned): (i64, i64) = db.query_row(
        "SELECT count(*), coalesce(sum(user_id = ?1), 0) FROM orchestration_runs
         WHERE status = 'running' AND paused = 0 AND json_valid(definition)
           AND json_extract(definition, '$.rustQueue') = ?2",
        params![owner, TEXT_QUEUE],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    Ok(total >= 64 || owned >= 8)
}

impl PlanRunStore<'_> {
    pub fn create_text_run(
        &self,
        owner: &str,
        plan: &str,
        max_workers: Option<u8>,
        origin_session: Option<&str>,
    ) -> rusqlite::Result<CreateRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let now = now();
        if AgentControlService::new(&tx, &|| now.clone()).is_halted(owner)? {
            return Ok(CreateRun::Halted);
        }
        let Some(plan) = PlanService::new(&tx)
            .get(plan)?
            .filter(|plan| plan.user_id.as_deref() == Some(owner))
        else {
            return Ok(CreateRun::Missing);
        };
        let unapproved: Vec<_> = plan
            .tasks
            .iter()
            .filter(|task| task.is_object() && task["status"] != "approved")
            .map(|task| {
                let id = task["id"].as_str();
                let label = id
                    .map(|id| format!("\"{id}\""))
                    .unwrap_or_else(|| "(unnamed)".into());
                let status = task["status"].as_str().unwrap_or("not approved");
                issue(
                    "task_not_approved",
                    id,
                    format!("task {label} is {status}; approve it before running the plan"),
                )
            })
            .collect();
        if !unapproved.is_empty() {
            return Ok(CreateRun::Invalid(unapproved));
        }
        let (order, mut parsed_tasks) = match parse_plan_tasks(&plan.tasks) {
            Ok(parsed) => parsed,
            Err(result) => return Ok(result),
        };
        let mut agent_issues = Vec::new();
        for (task, _) in &mut parsed_tasks {
            if let TextWorker::Agent { agent_id, snapshot } = &mut task.worker {
                match resolve_saved_text_agent(&tx, owner, agent_id)? {
                    Ok(resolved) => *snapshot = Some(resolved),
                    Err(reason) => agent_issues.push(issue(
                        "agent_unavailable",
                        Some(&task.id),
                        format!("agent {agent_id}: {reason}"),
                    )),
                }
            }
        }
        if !agent_issues.is_empty() {
            return Ok(CreateRun::Invalid(agent_issues));
        }
        let Some(max_workers) = max_workers else {
            return Ok(CreateRun::Invalid(vec![issue(
                "invalid_workers",
                None,
                "maxWorkers must be an integer from 1 to 8",
            )]));
        };
        if text_queue_full(&tx, owner)? {
            return Ok(CreateRun::Full);
        }
        let run = crate::db::identifiers::uuidv7().to_string();
        let task_defs: Vec<Value> = parsed_tasks
            .iter()
            .map(|(task, priority)| {
                let mut definition = json!(task);
                definition["priority"] = json!(priority);
                if matches!(&task.worker, TextWorker::Agent { .. }) {
                    definition["tools"] = json!([]);
                }
                definition
            })
            .collect();
        let mut definition = json!({"order": order, "tasks": task_defs, "rustQueue": TEXT_QUEUE});
        if let Some(session) = origin_session
            && super::sessions::SessionService::new(&tx)
                .get(session, Some(owner))?
                .is_some()
        {
            definition["originSessionId"] = json!(session);
        }
        let definition = definition.to_string();
        tx.execute(
            "INSERT INTO orchestration_runs (id, plan_id, user_id, repo_id, title, status, max_workers, definition, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'running', ?6, ?7, ?8, ?8)",
            params![run, plan.id, owner, plan.repo_id, plan.title, max_workers, definition, now],
        )?;
        for (task, _) in &parsed_tasks {
            let initial = if task.depends_on.is_empty() {
                "ready"
            } else {
                "pending"
            };
            tx.execute(
                "INSERT INTO orchestration_task_runs (run_id, task_id, state, updated_at) VALUES (?1, ?2, ?3, ?4)",
                params![run, task.id, initial, now],
            )?;
        }
        let view = PlanRunStore(&tx)
            .get(owner, &run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(CreateRun::Created(view))
    }

    pub fn resume_text_run(
        &self,
        owner: &str,
        run: &str,
        decisions: &[InspectionDecision],
    ) -> rusqlite::Result<ResumeRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let saved = tx.query_row(
            "SELECT status, paused, definition FROM orchestration_runs WHERE id = ?1 AND user_id = ?2",
            params![run, owner],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?, row.get::<_, String>(2)?)),
        ).optional()?;
        let Some((status, paused, definition)) = saved else {
            return Ok(ResumeRun::Missing);
        };
        let now = now();
        if AgentControlService::new(&tx, &|| now.clone()).is_halted(owner)? {
            return Ok(ResumeRun::Halted);
        }
        let conflict = |message| Ok(ResumeRun::Conflict(message));
        if !matches!(status.as_str(), "running" | "interrupted") {
            return conflict(format!("run is {status}; there is nothing to resume"));
        }
        let definition: Value = serde_json::from_str(&definition)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        if definition["rustQueue"] != TEXT_QUEUE {
            return Ok(ResumeRun::Unsupported);
        }
        let tasks: Vec<TextTask> = serde_json::from_value(definition["tasks"].clone())
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let task_by_id: HashMap<&str, &TextTask> =
            tasks.iter().map(|t| (t.id.as_str(), t)).collect();
        let mut stmt = tx.prepare(
            "SELECT task_id, state, attempt_count FROM orchestration_task_runs WHERE run_id = ?1",
        )?;
        let rows: HashMap<String, (String, u32)> = stmt
            .query_map([run], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (row.get::<_, String>(1)?, row.get::<_, u32>(2)?),
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        drop(stmt);

        let mut inspections: HashMap<String, (bool, String)> = HashMap::new();
        for decision in decisions {
            let Some((state, attempt_count)) = rows.get(&decision.task_id) else {
                return conflict(format!(r#"task "{}" is not interrupted"#, decision.task_id));
            };
            let Some(task) = task_by_id.get(decision.task_id.as_str()) else {
                return conflict(format!(r#"task "{}" is not interrupted"#, decision.task_id));
            };
            if state != "interrupted" {
                return conflict(format!(r#"task "{}" is not interrupted"#, decision.task_id));
            }
            if inspections.contains_key(&decision.task_id) {
                return conflict(format!(
                    r#"duplicate decision for task "{}""#,
                    decision.task_id
                ));
            }
            let note = crate::text::js_trim(&decision.note);
            if !(1..=500).contains(&note.encode_utf16().count()) {
                return conflict(format!(
                    r#"inspection note for "{}" must be 1-500 characters"#,
                    decision.task_id
                ));
            }
            let retry = decision.decision == InspectionAction::Retry;
            if retry && *attempt_count >= task.max_attempts.saturating_add(MANUAL_RETRY_BUDGET) {
                return conflict(format!(
                    r#"task "{}" has no attempts left; decide fail instead"#,
                    decision.task_id
                ));
            }
            inspections.insert(decision.task_id.clone(), (retry, note.to_owned()));
        }
        for (task_id, (state, _)) in &rows {
            if state == "interrupted" && !inspections.contains_key(task_id) {
                return conflict(format!(
                    r#"task "{task_id}" was interrupted; inspect it and record a retry or fail decision"#
                ));
            }
            if state == "running" && paused {
                return conflict(format!(
                    r#"task "{task_id}" is still shutting down its previous attempt"#
                ));
            }
        }
        let will_run = inspections.values().any(|(retry, _)| *retry)
            || rows.values().any(|(state, _)| state == "ready");
        // Interrupted runs are outside the dispatch queue even without an explicit pause.
        if (paused || status == "interrupted") && will_run && text_queue_full(&tx, owner)? {
            return Ok(ResumeRun::Full);
        }
        for (task_id, (retry, note)) in &inspections {
            let (next, action, finished) = if *retry {
                ("ready", "resumed", None)
            } else {
                ("failed", "failed", Some(&now))
            };
            tx.execute(
                "UPDATE orchestration_task_runs SET state = ?3, last_error = ?4, finished_at = ?5, updated_at = ?6
                 WHERE run_id = ?1 AND task_id = ?2 AND state = 'interrupted'",
                params![run, task_id, next, format!("{action} after inspection: {note}"), finished, now],
            )?;
            if !*retry {
                propagate_blocked(&tx, run, task_id, &tasks, &now)?;
            }
        }
        if paused || !inspections.is_empty() {
            recompute_run_status(&tx, run, &now)?;
            tx.execute(
                "UPDATE orchestration_runs SET paused = 0 WHERE id = ?1",
                [run],
            )?;
        }
        let view = PlanRunStore(&tx)
            .get(owner, run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(ResumeRun::Resumed(view))
    }

    pub(super) fn claim_text_attempt(
        &self,
        active_owners: &str,
        owner_provider_workers: i64,
    ) -> rusqlite::Result<Option<TextAttempt>> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let mut stmt = tx.prepare(
            "WITH ready AS (
                 SELECT r.id, r.user_id, r.repo_id, r.max_workers, r.definition,
                        t.attempt_count, t.task_id,
                        min(t.updated_at) OVER (PARTITION BY r.id) AS ready_since
                 FROM orchestration_runs r JOIN orchestration_task_runs t ON t.run_id = r.id
                 WHERE r.status = 'running' AND r.paused = 0 AND t.state = 'ready'
                   AND json_valid(r.definition) AND json_extract(r.definition, '$.rustQueue') = ?1
                   AND NOT EXISTS (SELECT 1 FROM agent_control a WHERE a.user_id = r.user_id AND a.halted = 1)
                   AND r.user_id NOT IN (
                       SELECT value FROM json_each(?2) GROUP BY value HAVING count(*) >= ?3
                   )
             )
             SELECT ready.id, ready.user_id, ready.repo_id, ready.max_workers,
                    ready.definition, ready.attempt_count, ready.task_id
             FROM ready
             JOIN json_each(ready.definition, '$.tasks') task
               ON json_extract(task.value, '$.id') = ready.task_id
             JOIN json_each(ready.definition, '$.order') position ON position.value = ready.task_id
             ORDER BY ready.ready_since, ready.id,
                      coalesce(json_extract(task.value, '$.priority'), 0) DESC, position.key",
        )?;
        let mut candidates =
            stmt.query(params![TEXT_QUEUE, active_owners, owner_provider_workers])?;
        let mut selected = None;
        while let Some(row) = candidates.next()? {
            let run: String = row.get(0)?;
            let owner: String = row.get(1)?;
            let repo_id: Option<String> = row.get(2)?;
            let max_workers: i64 = row.get(3)?;
            let def_raw: String = row.get(4)?;
            let previous: u32 = row.get(5)?;
            let task_id: String = row.get(6)?;
            let definition: Value = serde_json::from_str(&def_raw)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            let tasks: Vec<TextTask> = serde_json::from_value(definition["tasks"].clone())
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            let Some(task) = tasks.iter().find(|t| t.id == task_id).cloned() else {
                continue;
            };
            if previous >= task.max_attempts.saturating_add(MANUAL_RETRY_BUDGET) {
                continue;
            }
            let mut running_stmt = tx.prepare(
                "SELECT task_id FROM orchestration_task_runs WHERE run_id = ?1 AND state = 'running'",
            )?;
            let running_ids: Vec<String> = running_stmt
                .query_map([&run], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            drop(running_stmt);
            if running_ids.len() as i64 >= max_workers.max(1) {
                continue;
            }
            let conflicts = running_ids.iter().any(|rid| {
                tasks
                    .iter()
                    .find(|t| t.id == *rid)
                    .is_some_and(|other| claims_conflict(&task.claims, &other.claims))
            });
            if conflicts {
                continue;
            }
            selected = Some((run, owner, repo_id, previous, task));
            break;
        }
        drop(candidates);
        drop(stmt);
        let Some((run, owner, repo_id, previous, task)) = selected else {
            return Ok(None);
        };
        let repo_path = PlanRunStore(&tx).owned_local_root(&owner, repo_id.as_deref())?;
        let completed_dependencies = completed_dependencies(&tx, &run, &task.depends_on)?;
        let id = crate::db::identifiers::uuidv7().to_string();
        let number = previous + 1;
        let now = now();
        tx.execute("INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, started_at)
                    VALUES (?1, ?2, ?3, ?4, 'running', ?5)", params![id, run, task.id, number, now])?;
        tx.execute(
            "UPDATE orchestration_task_runs SET state = 'running', attempt_count = ?3,
                    current_attempt_id = ?4, started_at = coalesce(started_at, ?5), updated_at = ?5
                    WHERE run_id = ?1 AND task_id = ?2",
            params![run, task.id, number, id, now],
        )?;
        let plan_id = tx.query_row(
            "UPDATE orchestration_runs SET updated_at = ?2 WHERE id = ?1 RETURNING plan_id",
            params![run, now],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(Some(TextAttempt {
            run,
            plan_id,
            owner,
            id,
            task,
            number,
            repo_id,
            repo_path,
            completed_dependencies,
        }))
    }

    fn owned_local_root(
        &self,
        owner: &str,
        repo_id: Option<&str>,
    ) -> rusqlite::Result<Option<std::path::PathBuf>> {
        let Some(id) = repo_id else {
            return Ok(None);
        };
        Ok(RepositoryService::new(self.0)
            .get(id)?
            .filter(|repo| repo.user_id.as_deref() == Some(owner) && repo.device_id.is_none())
            .map(|repo| std::path::PathBuf::from(repo.local_path))
            .filter(|root| root.is_absolute()))
    }

    pub(super) fn text_attempt_verification_root(
        &self,
        attempt: &TextAttempt,
    ) -> rusqlite::Result<Option<std::path::PathBuf>> {
        if !self.text_attempt_admitted(attempt)? {
            return Ok(None);
        }
        let repo_id: Option<String> = self.0.query_row(
            "SELECT repo_id FROM orchestration_runs WHERE id = ?1 AND user_id = ?2",
            params![attempt.run, attempt.owner],
            |row| row.get(0),
        )?;
        if repo_id != attempt.repo_id {
            return Ok(None);
        }
        let root = self.owned_local_root(&attempt.owner, repo_id.as_deref())?;
        Ok(root.filter(|root| attempt.repo_path.as_ref() == Some(root)))
    }

    pub(super) fn text_attempt_admitted(&self, attempt: &TextAttempt) -> rusqlite::Result<bool> {
        self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM orchestration_runs r JOIN orchestration_task_runs t ON t.run_id = r.id
             WHERE r.id = ?1 AND r.user_id = ?2 AND r.status = 'running' AND r.paused = 0
               AND t.task_id = ?3 AND t.current_attempt_id = ?4 AND t.state = 'running'
               AND NOT EXISTS (SELECT 1 FROM agent_control a WHERE a.user_id = r.user_id AND a.halted = 1))",
            params![attempt.run, attempt.owner, attempt.task.id, attempt.id], |row| row.get(0),
        )
    }

    pub(super) fn finish_text_attempt(
        &self,
        attempt: &TextAttempt,
        mut outcome: TextOutcome,
    ) -> rusqlite::Result<bool> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        if !PlanRunStore(&tx).text_attempt_admitted(attempt)? {
            outcome = TextOutcome::Interrupted(DEFAULT_HALTED_MESSAGE);
        }
        let (state, next, error, report, verification) = match outcome {
            TextOutcome::Passed {
                report,
                verification,
            } => (
                "passed",
                "passed",
                None,
                Some(report),
                Some(Value::Array(verification)),
            ),
            TextOutcome::Failed {
                error,
                report,
                verification,
                retryable,
            } => {
                let next = if retryable && attempt.number < attempt.task.max_attempts {
                    "ready"
                } else {
                    "failed"
                };
                (
                    "failed",
                    next,
                    Some(error),
                    report,
                    verification.map(Value::Array),
                )
            }
            TextOutcome::Interrupted(reason) => (
                "interrupted",
                "interrupted",
                Some(reason.into()),
                None,
                None,
            ),
        };
        let now = now();
        let finished = (next != "ready").then_some(&now);
        if tx.execute(
            "UPDATE orchestration_task_runs SET state = ?4, current_attempt_id = NULL, last_error = ?5,
             result = ?6, verification = ?7, updated_at = ?8, finished_at = ?9
             WHERE run_id = ?1 AND task_id = ?2 AND current_attempt_id = ?3 AND state = 'running'",
            params![attempt.run, attempt.task.id, attempt.id, next, error,
                report.as_ref().map(ToString::to_string), verification.as_ref().map(ToString::to_string), now, finished],
        )? == 0 { return Ok(false) }
        let saved = if report.is_some() || verification.is_some() {
            Some(json!({"report": report, "verification": verification}).to_string())
        } else {
            None
        };
        tx.execute("UPDATE orchestration_attempts SET state = ?2, outcome = ?3, error = ?4, finished_at = ?5
                    WHERE id = ?1 AND state = 'running'", params![attempt.id, state, saved, error, now])?;

        let def_raw: String = tx.query_row(
            "SELECT definition FROM orchestration_runs WHERE id = ?1",
            [&attempt.run],
            |row| row.get(0),
        )?;
        let definition: Value = serde_json::from_str(&def_raw)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let tasks: Vec<TextTask> = serde_json::from_value(definition["tasks"].clone())
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;

        if next == "passed" {
            // Unlock any pending task whose dependencies are all passed.
            let mut stmt =
                tx.prepare("SELECT task_id, state FROM orchestration_task_runs WHERE run_id = ?1")?;
            let states: HashMap<String, String> = stmt
                .query_map([&attempt.run], |row| Ok((row.get(0)?, row.get(1)?)))?
                .collect::<rusqlite::Result<_>>()?;
            drop(stmt);
            for task in &tasks {
                if states.get(&task.id).map(String::as_str) == Some("pending")
                    && task
                        .depends_on
                        .iter()
                        .all(|dep| states.get(dep).map(String::as_str) == Some("passed"))
                {
                    tx.execute(
                        "UPDATE orchestration_task_runs SET state = 'ready', updated_at = ?3
                         WHERE run_id = ?1 AND task_id = ?2 AND state = 'pending'",
                        params![attempt.run, task.id, now],
                    )?;
                }
            }
        } else if next == "failed" {
            propagate_blocked(&tx, &attempt.run, &attempt.task.id, &tasks, &now)?;
        }

        recompute_run_status(&tx, &attempt.run, &now)?;
        tx.commit()?;
        Ok(true)
    }

    /// Mirrors Node `OrchestrationStore.pauseRunsForUser`: a halt pauses every
    /// unfinished run so an operator can inspect and resume it; it never cancels.
    pub(crate) fn pause_owner_runs(
        &self,
        owner: &str,
    ) -> rusqlite::Result<Vec<(String, Option<String>)>> {
        let mut statement = self.0.prepare(
            "UPDATE orchestration_runs SET paused = 1, updated_at = ?2
             WHERE user_id = ?1 AND status IN ('running', 'interrupted') RETURNING id, plan_id",
        )?;
        statement
            .query_map(params![owner, now()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect()
    }

    pub fn recover_interrupted(&self, now: &str) -> rusqlite::Result<()> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE orchestration_attempts AS a SET state = 'interrupted', error = ?1, finished_at = ?2
             WHERE a.state IN ('running', 'verifying') AND EXISTS (
                 SELECT 1 FROM orchestration_task_runs t
                 WHERE t.run_id = a.run_id AND t.task_id = a.task_id
                   AND t.current_attempt_id = a.id AND t.state IN ('running', 'verifying')
             )",
            params![RESTART_REASON, now],
        )?;
        tx.execute(
            "UPDATE orchestration_runs AS r SET status = 'interrupted', finished_at = NULL
             WHERE r.status <> 'cancelled' AND EXISTS (
                 SELECT 1 FROM orchestration_task_runs t
                 WHERE t.run_id = r.id AND t.state IN ('running', 'verifying')
             )",
            [],
        )?;
        tx.execute(
            "UPDATE orchestration_task_runs
             SET state = 'interrupted', current_attempt_id = NULL, last_error = ?1,
                 finished_at = ?2, updated_at = ?2
             WHERE state IN ('running', 'verifying')",
            params![RESTART_REASON, now],
        )?;
        tx.execute(
            "UPDATE orchestration_runs SET paused = 1, updated_at = ?1
             WHERE status IN ('running', 'interrupted')",
            [now],
        )?;
        tx.commit()
    }

    pub fn cancel(&self, owner: &str, run: &str, now: &str) -> rusqlite::Result<CancelRun> {
        self.cancel_with_reason(owner, run, now, CANCEL_REASON)
    }

    pub(crate) fn cancel_with_reason(
        &self,
        owner: &str,
        run: &str,
        now: &str,
        reason: &str,
    ) -> rusqlite::Result<CancelRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let status: Option<String> = tx
            .query_row(
                "SELECT status FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
                params![owner, run],
                |row| row.get(0),
            )
            .optional()?;
        match status.as_deref() {
            None => return Ok(CancelRun::Missing),
            Some("running" | "interrupted") => {
                tx.execute(
                    "UPDATE orchestration_attempts AS a SET state = 'cancelled', error = ?2, finished_at = ?3
                     WHERE a.run_id = ?1 AND a.state IN ('running', 'verifying') AND EXISTS (
                         SELECT 1 FROM orchestration_task_runs t
                         WHERE t.run_id = a.run_id AND t.task_id = a.task_id
                           AND t.current_attempt_id = a.id AND t.state IN ('running', 'verifying')
                     )",
                    params![run, reason, now],
                )?;
                tx.execute(
                    "UPDATE orchestration_task_runs
                     SET state = 'cancelled', current_attempt_id = NULL, finished_at = ?2, updated_at = ?2
                     WHERE run_id = ?1 AND state NOT IN ('passed', 'failed', 'cancelled')",
                    params![run, now],
                )?;
                tx.execute(
                    "UPDATE orchestration_runs SET status = 'cancelled', error = ?3, finished_at = ?4, updated_at = ?4
                     WHERE user_id = ?1 AND id = ?2",
                    params![owner, run, reason, now],
                )?;
            }
            Some("cancelled") => {}
            Some(final_state) => return Ok(CancelRun::Final(final_state.to_owned())),
        }
        let view = PlanRunStore(&tx)
            .get(owner, run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        tx.commit()?;
        Ok(CancelRun::Found {
            run: view,
            changed: status.as_deref() != Some("cancelled"),
        })
    }

    pub fn list(&self, owner: &str) -> rusqlite::Result<Vec<Value>> {
        let mut statement = self.0.prepare(&format!(
            "SELECT {RUN_COLUMNS} FROM orchestration_runs WHERE user_id = ?1 ORDER BY created_at DESC"
        ))?;
        statement
            .query_map([owner], |row| self.project(row))?
            .collect()
    }

    pub fn get(&self, owner: &str, id: &str) -> rusqlite::Result<Option<Value>> {
        self.0
            .query_row(
                &format!(
                    "SELECT {RUN_COLUMNS} FROM orchestration_runs WHERE user_id = ?1 AND id = ?2"
                ),
                params![owner, id],
                |row| self.project(row),
            )
            .optional()
    }

    pub(crate) fn integration_repository(
        &self,
        owner: &str,
        run: &str,
    ) -> rusqlite::Result<Option<IntegrationRepository>> {
        Ok(self.integration_run(owner, run)?.map(|(_, repo)| repo))
    }

    pub(crate) fn integration_run(
        &self,
        owner: &str,
        run: &str,
    ) -> rusqlite::Result<Option<(String, IntegrationRepository)>> {
        let row = self
            .0
            .query_row(
                "SELECT status, repo_id FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
                params![owner, run],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?;
        let Some((status, repo)) = row else {
            return Ok(None);
        };
        let path = match repo {
            Some(id) => RepositoryService::new(self.0)
                .get(&id)?
                .filter(|repo| repo.user_id.as_deref() == Some(owner) && repo.device_id.is_none())
                .map(|repo| std::path::PathBuf::from(repo.local_path)),
            None => None,
        };
        Ok(Some((
            status,
            path.map_or(
                IntegrationRepository::Unavailable,
                IntegrationRepository::Local,
            ),
        )))
    }

    fn project(&self, row: &Row<'_>) -> rusqlite::Result<Value> {
        let id: String = row.get("id")?;
        let definition: String = row.get("definition")?;
        let definition: Definition = serde_json::from_str(&definition).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                row.as_ref()
                    .column_index("definition")
                    .expect("selected definition"),
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })?;
        let integration_branch = definition
            .tasks
            .iter()
            .any(|task| !task.claims.reads.is_empty() || !task.claims.writes.is_empty())
            .then(|| format!("jait/wf/{id}/integration"));
        let tasks = self.tasks(&id, &definition)?;
        Ok(json!({
            "id": id,
            "planId": row.get::<_, Option<String>>("plan_id")?,
            "title": row.get::<_, String>("title")?,
            "status": row.get::<_, String>("status")?,
            "paused": row.get::<_, bool>("paused")?,
            "maxWorkers": row.get::<_, i64>("max_workers")?,
            "error": row.get::<_, Option<String>>("error")?,
            "createdAt": row.get::<_, String>("created_at")?,
            "updatedAt": row.get::<_, String>("updated_at")?,
            "finishedAt": row.get::<_, Option<String>>("finished_at")?,
            "workerSessionId": format!("workflow:{id}"),
            // A native workflow owner must supply live approvals. A chat
            // session with the same string ID does not grant access.
            "pendingApprovals": [],
            "originSessionId": definition.origin_session_id,
            "integrationBranch": integration_branch,
            "tasks": tasks,
        }))
    }

    fn tasks(&self, run: &str, definition: &Definition) -> rusqlite::Result<Vec<Value>> {
        let by_id: HashMap<_, _> = definition
            .tasks
            .iter()
            .map(|task| (task.id.as_str(), task))
            .collect();
        let mut statement = self.0.prepare(
            "SELECT task_id, state, attempt_count, current_attempt_id, last_error, agent_ref, \
             worktree_ref, verification, result, started_at, finished_at \
             FROM orchestration_task_runs WHERE run_id = ?1",
        )?;
        let mut rows = statement.query([run])?;
        let mut views = HashMap::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get("task_id")?;
            let Some(task) = by_id.get(id.as_str()) else {
                continue;
            };
            let view = json!({
                "taskId": id,
                "title": task.title,
                "state": row.get::<_, String>("state")?,
                "dependsOn": task.depends_on,
                "resources": {
                    "reads": task.claims.reads,
                    "writes": task.claims.writes,
                    "protects": task.claims.protects.as_deref().unwrap_or_default(),
                },
                "workerLabel": task.worker.as_ref().map_or_else(|| "jait".into(), StoredWorker::label),
                "tools": task.projected_tools(),
                "attemptCount": row.get::<_, i64>("attempt_count")?,
                "maxAttempts": task.max_attempts,
                "currentAttemptId": row.get::<_, Option<String>>("current_attempt_id")?,
                "lastError": row.get::<_, Option<String>>("last_error")?,
                "agentRef": row.get::<_, Option<String>>("agent_ref")?,
                "worktreeRef": row.get::<_, Option<String>>("worktree_ref")?,
                "verification": stored_json(row, "verification")?,
                "result": stored_json(row, "result")?,
                "startedAt": row.get::<_, Option<String>>("started_at")?,
                "finishedAt": row.get::<_, Option<String>>("finished_at")?,
            });
            views.insert(id, view);
        }
        Ok(definition
            .order
            .iter()
            .filter_map(|id| views.get(id).cloned())
            .collect())
    }

    pub fn attempts(&self, owner: &str, run: &str, task: &str) -> rusqlite::Result<AttemptHistory> {
        let task_exists = self.0.query_row(
            "SELECT EXISTS (SELECT 1 FROM orchestration_task_runs WHERE run_id = ?2 AND task_id = ?3) \
             FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
            params![owner, run, task],
            |row| row.get::<_, bool>(0),
        ).optional()?;
        match task_exists {
            None => return Ok(AttemptHistory::RunMissing),
            Some(false) => return Ok(AttemptHistory::TaskMissing),
            Some(true) => {}
        }
        let mut statement = self.0.prepare(
            "SELECT id, attempt_no, state, agent_ref, worktree_ref, outcome, error, started_at, finished_at \
             FROM orchestration_attempts WHERE run_id = ?1 AND task_id = ?2 ORDER BY attempt_no",
        )?;
        let attempts = statement
            .query_map(params![run, task], |row| {
                let outcome = stored_json(row, "outcome")?;
                Ok(json!({
                    "id": row.get::<_, String>("id")?,
                    "attemptNo": row.get::<_, i64>("attempt_no")?,
                    "state": row.get::<_, String>("state")?,
                    "agentRef": row.get::<_, Option<String>>("agent_ref")?,
                    "worktreeRef": row.get::<_, Option<String>>("worktree_ref")?,
                    "error": row.get::<_, Option<String>>("error")?,
                    "startedAt": row.get::<_, String>("started_at")?,
                    "finishedAt": row.get::<_, Option<String>>("finished_at")?,
                    "result": outcome["report"],
                    "verification": outcome["verification"],
                }))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(AttemptHistory::Found(attempts))
    }
}
