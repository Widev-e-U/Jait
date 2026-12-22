//! Durable orchestration state and owner-scoped run history.
mod claims;
pub(super) mod quota;
mod scope;
pub(crate) mod workers;
use super::{
    agent_control::{AgentControlService, DEFAULT_HALTED_MESSAGE},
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
pub(crate) struct TaskClaims {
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
    File {
        file_check: super::plan_file_checks::FileCheck,
    },
    Review {
        review: ReviewCheck,
    },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReviewCheck {
    pub criteria: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<super::jait_models::JaitBackend>,
}

impl ReviewCheck {
    fn parse(raw: &serde_json::Map<String, Value>) -> Result<Self, String> {
        let mut fields = raw.clone();
        fields.remove("kind");
        if fields.values().any(Value::is_null) {
            return Err("invalid review fields".into());
        }
        let mut check: Self =
            serde_json::from_value(Value::Object(fields)).map_err(|_| "invalid review fields")?;
        check.criteria = crate::text::js_trim(&check.criteria).to_owned();
        if !(1..=2000).contains(&check.criteria.encode_utf16().count()) {
            return Err("review criteria must be 1-2000 characters".into());
        }
        if check.backend.is_some() && check.model.is_none()
            || check.model.as_deref().is_some_and(|s| !valid_model(s))
        {
            return Err("invalid model or missing model for review backend".into());
        }
        if let Some(paths) = &mut check.paths {
            if !(1..=20).contains(&paths.len()) {
                return Err("review paths must list 1-20 paths".into());
            }
            let mut out = Vec::new();
            for entry in paths.iter() {
                let key = workflow_path(entry).ok_or("invalid review path")?;
                if !out.contains(&key) {
                    out.push(key);
                }
            }
            *paths = out;
        }
        Ok(check)
    }
}

fn required_gate() -> bool {
    true
}

fn default_gate_timeout() -> u64 {
    60
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct TextTask {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub worker: NativeWorker,
    #[serde(default = "default_task_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_task_attempts")]
    pub max_attempts: u32,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub claims: TaskClaims,
    #[serde(default)]
    pub worktree: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_stamp: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<String>>,
    #[serde(default)]
    pub verification: Vec<VerificationGate>,
}

/// Drafts preserve the exact worker selection. Admission separately checks
/// whether the queue can dispatch it. A missing worker uses the account selection.
#[derive(Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(super) enum NativeWorker {
    Jait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backend: Option<super::jait_models::JaitBackend>,
    },
    None,
    Agent {
        agent_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        persona: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        allowed_tools: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<Box<NativeWorker>>,
    },
    Acp {
        provider_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
}
impl Default for NativeWorker {
    fn default() -> Self {
        Self::Jait {
            model: None,
            backend: None,
        }
    }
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
    pub fn valid(&self) -> bool {
        // The reference schema is `taskId: { minLength: 1 }` with no maximum.
        !self.task_id.is_empty() && (1..=500).contains(&self.note.encode_utf16().count())
    }

    /// Ajv-style message for the first failing field, matching the Fastify
    /// schema errors the reference route returns before its handler runs.
    pub fn validation_message(&self, index: usize) -> Option<String> {
        if self.task_id.is_empty() {
            return Some(format!(
                "body/decisions/{index}/taskId must NOT have fewer than 1 characters"
            ));
        }
        let note = self.note.encode_utf16().count();
        if note == 0 {
            return Some(format!(
                "body/decisions/{index}/note must NOT have fewer than 1 characters"
            ));
        }
        if note > 500 {
            return Some(format!(
                "body/decisions/{index}/note must NOT have more than 500 characters"
            ));
        }
        None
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

#[derive(Clone)]
pub(super) struct CompletedDependency {
    pub task_id: String,
    pub summary: String,
}

#[derive(Clone)]
pub(super) struct PreviousAttempt {
    pub error: String,
    pub verification: Vec<Value>,
}

#[derive(Clone)]
pub(super) struct TextAttempt {
    pub completed_dependencies: Vec<CompletedDependency>,
    pub previous_attempt: Option<PreviousAttempt>,
    pub provider_key: String,
    pub run: String,
    pub plan_id: Option<String>,
    pub owner: String,
    pub id: String,
    pub task: TextTask,
    pub number: u32,
    pub repo_id: Option<String>,
    pub repo_path: Option<std::path::PathBuf>,
    pub workspace: Option<crate::runtime::plan_integration::workspace::Workspace>,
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

// All plan bounds are small enough to use JavaScript's JSON-number semantics.
fn integer(value: Option<&Value>, default: i64, minimum: i64, maximum: i64) -> Option<i64> {
    let number = match value {
        None => default as f64,
        Some(value) => value.as_f64()?,
    };
    (number.fract() == 0.0 && (minimum as f64..=maximum as f64).contains(&number))
        .then_some(number as i64)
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
        let Some(timeout_seconds) = integer(obj.get("timeoutSeconds"), 60, 1, 600) else {
            return Err(invalid(format!(
                "verification gate #{} timeoutSeconds must be 1-600",
                idx + 1
            )));
        };
        gates.push(VerificationGate {
            label,
            check: VerificationCheck::Command {
                command: command.to_owned(),
                timeout_seconds: timeout_seconds as u64,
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
        Some("review") => VerificationCheck::Review {
            review: ReviewCheck::parse(check).map_err(|reason| format!("gate {id:?}: {reason}"))?,
        },
        Some("content" | "json") => VerificationCheck::File {
            file_check: super::plan_file_checks::FileCheck::parse(&Value::Object(check.clone()))
                .map_err(|reason| format!("gate {id:?}: {reason}"))?,
        },
        Some("artifact") => VerificationCheck::Artifact {
            artifact_path: check
                .get("path")
                .and_then(Value::as_str)
                .and_then(normalize_gate_path)
                .ok_or_else(|| {
                    format!("gate {id:?}: artifact path must be a project-relative file")
                })?,
        },
        _ => {
            return Err(format!("gate {id:?}: unknown verification check"));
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

pub(crate) fn workflow_path(raw: &str) -> Option<String> {
    let key = claims::path_key(raw)?;
    if key == "." {
        Some(key)
    } else {
        super::plan_file_checks::verification_path(&key)
    }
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
    let timeout_seconds = integer(check.get("timeoutSeconds"), 600, 1, 3600)
        .ok_or_else(|| format!("gate {id:?} timeoutSeconds must be an integer from 1 to 3600"))?
        as u64;
    Ok(VerificationCheck::Command {
        command: command.to_owned(),
        timeout_seconds,
    })
}

fn valid_task_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

fn valid_model(model: &str) -> bool {
    (1..=200).contains(&model.len()) && model.bytes().all(|b| b.is_ascii_graphic())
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
    let Some(max_attempts) = integer(task.get("maxAttempts"), 2, 1, 5) else {
        return Err(invalid(
            "invalid_attempts",
            Some(id),
            "maxAttempts must be an integer from 1 to 5".into(),
        ));
    };
    let Some(timeout_seconds) = integer(task.get("timeoutSeconds"), 1800, 1, 86_400) else {
        return Err(invalid(
            "invalid_timeout",
            Some(id),
            "timeoutSeconds must be an integer from 1 to 86400".into(),
        ));
    };
    let worker = match task.get("worker") {
        None => NativeWorker::default(),
        Some(raw)
            if matches!(
                raw["kind"].as_str(),
                Some("none" | "jait" | "agent" | "acp")
            ) =>
        {
            if raw
                .as_object()
                .is_none_or(|o| o.values().any(Value::is_null))
            {
                return Err(invalid(
                    "invalid_worker",
                    Some(id),
                    "invalid worker fields".into(),
                ));
            }
            if raw["kind"] == "agent"
                && raw
                    .as_object()
                    .is_none_or(|o| o.keys().any(|k| !matches!(k.as_str(), "kind" | "agentId")))
            {
                return Err(invalid(
                    "invalid_worker",
                    Some(id),
                    "Only the server can resolve an agent profile.".into(),
                ));
            }
            serde_json::from_value::<NativeWorker>(raw.clone()).map_err(|_| {
                invalid(
                    "invalid_worker",
                    Some(id),
                    "invalid worker model or backend".into(),
                )
            })?
        }
        _ => {
            return Err(invalid(
                "invalid_worker",
                Some(id),
                "worker kind must be \"jait\", \"acp\", \"agent\" or \"none\"".into(),
            ));
        }
    };
    let worker_valid = match &worker {
        NativeWorker::Jait { model, backend } => {
            (backend.is_none() || model.is_some()) && model.as_deref().is_none_or(valid_model)
        }
        NativeWorker::Acp { provider_id, model } => {
            valid_task_id(provider_id) && model.as_deref().is_none_or(valid_model)
        }
        NativeWorker::Agent { agent_id, .. } => {
            agent_id.len() <= 100
                && agent_id
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphanumeric)
                && agent_id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
        }
        NativeWorker::None => true,
    };
    if !worker_valid {
        return Err(invalid(
            "invalid_worker",
            Some(id),
            "Invalid worker id, model or backend".into(),
        ));
    }
    let Some(priority) = integer(task.get("priority"), 0, -10, 10) else {
        return Err(invalid(
            "invalid_priority",
            Some(id),
            "priority must be an integer from -10 to 10".into(),
        ));
    };
    let claims = claims::parse(task.get("resources"), id)?;
    let tools = claims::tools(task.get("tools"), id, &claims, &worker)?;
    if matches!(worker, NativeWorker::Acp { .. }) && claims.writes.is_empty() {
        return Err(invalid(
            "invalid_worker",
            Some(id),
            "ACP workers need declared writes for their isolated worktree".into(),
        ));
    }
    let depends_on = match task.get("dependsOn") {
        None => Vec::new(),
        Some(Value::Array(items)) => {
            let mut deps = Vec::with_capacity(items.len());
            for item in items {
                let Some(dep) = item.as_str() else {
                    return Err(invalid(
                        "invalid_shape",
                        Some(id),
                        "dependsOn must be an array of task ids".into(),
                    ));
                };
                if dep == id {
                    return Err(invalid(
                        "self_dependency",
                        Some(id),
                        format!("task \"{id}\" cannot depend on itself"),
                    ));
                }
                if deps.iter().any(|existing: &String| existing == dep) {
                    return Err(invalid(
                        "duplicate_dependency",
                        Some(id),
                        format!("task {id:?} lists a dependency more than once"),
                    ));
                }
                deps.push(dep.to_owned());
            }
            deps
        }
        Some(_) => {
            return Err(invalid(
                "invalid_shape",
                Some(id),
                "dependsOn must be an array of task ids".into(),
            ));
        }
    };
    let verification = parse_verification(task.get("verification"), id)?;
    if verification.is_empty() {
        return Err(invalid(
            "missing_verification",
            Some(id),
            "every task needs at least one verification gate".into(),
        ));
    }
    if matches!(worker, NativeWorker::None)
        && (task.get("resources").is_none() || !claims.writes.is_empty())
    {
        return Err(invalid(
            "invalid_worker",
            Some(id),
            "none cannot declare writes. Declare reads for the files its gates check".into(),
        ));
    }
    Ok((
        TextTask {
            id: id.into(),
            title: title.into(),
            description: description.into(),
            worker,
            timeout_seconds: timeout_seconds as u64,
            max_attempts: max_attempts as u32,
            depends_on,
            claims,
            worktree: false,
            provider_stamp: None,
            tools,
            verification,
        },
        priority,
    ))
}

type ParsedPlanTasks = (Vec<String>, Vec<(TextTask, i64)>);

pub(crate) fn draft_order(raw: &[Value]) -> Result<Vec<String>, Vec<Value>> {
    match parse_plan_tasks(raw) {
        Ok((order, parsed)) => {
            for (task, _) in &parsed {
                if task.verification.is_empty()
                    || task.verification.iter().any(|gate| gate.id.is_none())
                {
                    return Err(vec![issue(
                        "missing_verification",
                        Some(&task.id),
                        "every task needs at least one labeled verification gate with an id and check",
                    )]);
                }
            }
            Ok(order)
        }
        Err(CreateRun::Invalid(issues)) => Err(issues),
        Err(_) => Err(vec![issue("invalid_worker", None, "unknown worker")]),
    }
}

impl TextTask {
    pub(super) fn supported_by_queue(&self) -> bool {
        (match self.worker.selection() {
            NativeWorker::None | NativeWorker::Jait { .. } => true,
            NativeWorker::Acp { .. } => {
                self.provider_stamp.is_some()
                    && self.claims.has_writes()
                    && self.tools.as_ref().is_some_and(Vec::is_empty)
            }
            NativeWorker::Agent { .. } => false,
        }) && self.tools.as_ref().is_none_or(|tools| {
            tools.iter().all(|tool| {
                matches!(
                    tool.as_str(),
                    "file.read"
                        | "file.list"
                        | "file.stat"
                        | "file.write"
                        | "file.patch"
                        | "terminal.run"
                        | "web.fetch"
                        | "web.search"
                        | "codegraph.query"
                        | "codegraph.path"
                ) || (cfg!(unix) && tool == "search")
            })
        })
    }
    fn needs_worktree(&self) -> bool {
        self.claims.has_writes()
            && (self.tools.as_ref().is_some_and(|tools| {
                tools.iter().any(|name| {
                    matches!(name.as_str(), "file.write" | "file.patch" | "terminal.run")
                })
            }) || self.verification.iter().any(|gate| gate.id.is_some()))
    }
}

fn parse_plan_tasks(raw_tasks: &[Value]) -> Result<ParsedPlanTasks, CreateRun> {
    if raw_tasks.is_empty() {
        return Err(CreateRun::Invalid(vec![issue(
            "empty_plan",
            None,
            "a plan needs at least one task",
        )]));
    }
    if raw_tasks.len() > 200 {
        return Err(CreateRun::Invalid(vec![issue(
            "too_many_tasks",
            None,
            "a plan may have at most 200 tasks",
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
    let mut dependency_issues = Vec::new();
    for (task, _) in &parsed {
        for dep in &task.depends_on {
            if !seen.contains(dep) {
                dependency_issues.push(issue(
                    "missing_dependency",
                    Some(&task.id),
                    format!("task \"{}\" depends on unknown task \"{}\"", task.id, dep),
                ));
            }
        }
    }
    if !dependency_issues.is_empty() {
        return Err(CreateRun::Invalid(dependency_issues));
    }

    // At every step, take the earliest-defined task whose dependencies are satisfied.
    let mut order = Vec::with_capacity(parsed.len());
    let mut done = HashSet::new();
    while let Some((task, _)) = parsed.iter().find(|(task, _)| {
        !done.contains(&task.id) && task.depends_on.iter().all(|dep| done.contains(dep))
    }) {
        done.insert(&task.id);
        order.push(task.id.clone());
    }
    if order.len() != parsed.len() {
        let cycle = find_dependency_cycle(&parsed, &done);
        return Err(CreateRun::Invalid(vec![issue(
            "cycle",
            cycle.first().copied(),
            format!("dependency cycle: {}", cycle.join(" -> ")),
        )]));
    }
    Ok((order, parsed))
}

fn find_dependency_cycle<'a>(
    tasks: &'a [(TextTask, i64)],
    done: &HashSet<&'a String>,
) -> Vec<&'a str> {
    fn visit<'a>(
        id: &'a str,
        dependencies: &HashMap<&str, &'a [String]>,
        visited: &mut HashSet<&'a str>,
        stack: &mut Vec<&'a str>,
    ) -> Option<Vec<&'a str>> {
        if let Some(start) = stack.iter().position(|&task| task == id) {
            let mut cycle = stack[start..].to_vec();
            cycle.push(id);
            return Some(cycle);
        }
        if !visited.insert(id) {
            return None;
        }
        stack.push(id);
        for dependency in dependencies[id] {
            if let Some(cycle) = visit(dependency, dependencies, visited, stack) {
                return Some(cycle);
            }
        }
        stack.pop();
        None
    }

    let dependencies = tasks
        .iter()
        .map(|(task, _)| (task.id.as_str(), task.depends_on.as_slice()))
        .collect();
    let mut visited = done.iter().map(|id| id.as_str()).collect();
    let mut stack = Vec::new();
    tasks
        .iter()
        .find_map(|(task, _)| visit(&task.id, &dependencies, &mut visited, &mut stack))
        .unwrap_or_default()
}

fn keys_overlap(a: &str, b: &str) -> bool {
    if a.starts_with("name:") || b.starts_with("name:") {
        return a == b;
    }
    a == "."
        || b == "."
        || a == b
        || a.strip_prefix(b)
            .is_some_and(|suffix| suffix.starts_with('/'))
        || b.strip_prefix(a)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn claims_conflict(a: &TaskClaims, b: &TaskClaims) -> bool {
    let touches = |writes: &[String], other: &TaskClaims| {
        writes.iter().any(|w| {
            other
                .writes
                .iter()
                .chain(&other.reads)
                .any(|x| keys_overlap(w, x))
        })
    };
    touches(&a.writes, b) || touches(&b.writes, a)
}

fn reconcile_dependencies(
    tx: &Transaction<'_>,
    run: &str,
    definition: &Value,
    tasks: &[TextTask],
    now: &str,
) -> rusqlite::Result<()> {
    let order: Vec<String> = serde_json::from_value(definition["order"].clone())
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
    let tasks_by_id: HashMap<_, _> = tasks.iter().map(|task| (task.id.as_str(), task)).collect();
    let mut statement =
        tx.prepare("SELECT task_id, state FROM orchestration_task_runs WHERE run_id = ?1")?;
    let mut states: HashMap<String, String> = statement
        .query_map([run], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    drop(statement);

    // Reconcile in the persisted topological order so each task sees its dependencies' new states.
    for id in order {
        let Some(task) = tasks_by_id.get(id.as_str()) else {
            continue;
        };
        let state_of = |id: &str| states.get(id).map(String::as_str);
        let Some(current @ ("pending" | "ready" | "blocked")) = state_of(&id) else {
            continue;
        };
        let blocker = task.depends_on.iter().find_map(|dependency| {
            let state = state_of(dependency)?;
            matches!(state, "failed" | "blocked" | "cancelled").then_some((dependency, state))
        });
        let next = if blocker.is_some() {
            "blocked"
        } else if task
            .depends_on
            .iter()
            .all(|dep| state_of(dep) == Some("passed"))
        {
            "ready"
        } else {
            "pending"
        };
        if next == current {
            continue;
        }
        let reason = blocker
            .map(|(dependency, state)| format!(r#"blocked by {state} dependency "{dependency}""#));
        tx.execute(
            "UPDATE orchestration_task_runs
             SET state = ?3, last_error = ?4, finished_at = ?5, updated_at = ?6
             WHERE run_id = ?1 AND task_id = ?2 AND state = ?7",
            params![
                run,
                id,
                next,
                reason,
                (next == "blocked").then_some(now),
                now,
                current
            ],
        )?;
        states.insert(id, next.to_owned());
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

// TypeScript uses nested verification checks and stores normalized claims.
// Keep that definition intact for rollback and store the native dispatch data beside it.
fn typescript_dispatch_tasks(definition: &Value) -> Option<Vec<TextTask>> {
    let mut tasks = definition["tasks"].as_array()?.clone();
    if definition.get("rustQueue").is_some() || definition.get("rustTasks").is_some() {
        return None;
    }
    for task in &mut tasks {
        let fields = task.as_object_mut()?;
        let claims = fields.remove("claims")?;
        fields.insert("resources".into(), claims);
        if fields
            .get("worker")
            .is_some_and(|worker| worker["kind"] == "none")
            && fields
                .get("tools")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
        {
            fields.remove("tools");
        }
        if fields.get("tools").is_none()
            && fields
                .get("worker")
                .is_none_or(|worker| worker["kind"] == "jait")
        {
            let claims = claims::parse(fields.get("resources"), "").ok()?;
            let tools = if claims.has_writes() {
                json!(["file.read", "file.list", "file.write", "file.patch"])
            } else if claims.has_files() {
                json!(["file.read", "file.list"])
            } else {
                json!([])
            };
            fields.insert("tools".into(), tools);
        }
    }
    let (order, tasks) = parse_plan_tasks(&tasks).ok()?;
    if definition["order"] != json!(order) {
        return None;
    }
    let mut native = Vec::with_capacity(tasks.len());
    for (mut task, _) in tasks {
        if !matches!(task.worker, NativeWorker::Jait { .. } | NativeWorker::None)
            || !task.supported_by_queue()
        {
            return None;
        }
        task.worktree = task.claims.has_files();
        if task.worktree && !cfg!(target_os = "linux") {
            return None;
        }
        native.push(task);
    }
    Some(native)
}

fn dispatch_tasks(definition: &Value) -> rusqlite::Result<Vec<TextTask>> {
    let tasks = definition.get("rustTasks").unwrap_or(&definition["tasks"]);
    serde_json::from_value(tasks.clone())
        .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))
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
        providers: &crate::providers::registry::ProviderRegistry,
        owner: &str,
        plan: &str,
        max_workers: Option<u8>,
    ) -> rusqlite::Result<CreateRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let result = Self::create_text_run_in(&tx, providers, owner, plan, max_workers, None)?;
        tx.commit()?;
        Ok(result)
    }

    pub(crate) fn create_text_run_in(
        tx: &Transaction<'_>,
        providers: &crate::providers::registry::ProviderRegistry,
        owner: &str,
        plan: &str,
        max_workers: Option<u8>,
        origin_session_id: Option<&str>,
    ) -> rusqlite::Result<CreateRun> {
        let now = now();
        if AgentControlService::new(tx, &|| now.clone()).is_halted(owner)? {
            return Ok(CreateRun::Halted);
        }
        let Some(plan) = PlanService::new(tx)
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
        for (task, _) in &mut parsed_tasks {
            if let Err(why) = task.resolve(tx, owner, providers)? {
                return Ok(why);
            }
        }
        if parsed_tasks
            .iter()
            .any(|(task, _)| !task.supported_by_queue())
        {
            return Ok(CreateRun::Unsupported);
        }
        // Tasks claiming reads/writes (or code-graph tools) work in git
        // worktrees, so run creation refuses plans without an owned
        // gateway-local repository before anything is persisted.
        let needs_repo = parsed_tasks.iter().any(|(task, _)| {
            !task.claims.reads.is_empty()
                || !task.claims.writes.is_empty()
                || task
                    .tools
                    .as_ref()
                    .is_some_and(|tools| tools.iter().any(|tool| tool.starts_with("codegraph.")))
        });
        if needs_repo
            && PlanRunStore(tx)
                .owned_local_root(owner, Some(plan.repo_id.as_str()))?
                .is_none()
        {
            return Ok(CreateRun::Invalid(vec![issue(
                "workspace_required",
                None,
                "workspace tasks need an owned gateway-local repository",
            )]));
        }
        let Some(max_workers) = max_workers.filter(|n| (1..=8).contains(n)) else {
            return Ok(CreateRun::Invalid(vec![issue(
                "invalid_workers",
                None,
                "maxWorkers must be an integer from 1 to 8",
            )]));
        };
        if text_queue_full(tx, owner)? {
            return Ok(CreateRun::Full);
        }
        let run = crate::db::identifiers::uuidv7().to_string();
        let isolated = parsed_tasks.iter().any(|(task, _)| task.needs_worktree());
        if isolated && !cfg!(target_os = "linux") {
            return Ok(CreateRun::Unsupported);
        }
        let task_defs: Vec<Value> = parsed_tasks
            .iter()
            .map(|(task, priority)| {
                let mut definition = json!(task);
                definition["priority"] = json!(priority);
                definition["worktree"] = json!(isolated && task.claims.has_files());
                // Native text-only plans with flat command gates predate the
                // workspace dispatcher. They must not acquire file writes.
                if !isolated && task.claims.has_writes() && task.tools.is_none() {
                    definition["tools"] = json!([]);
                }
                definition
            })
            .collect();
        let definition =
            json!({"order": order, "tasks": task_defs, "rustQueue": TEXT_QUEUE, "originSessionId": origin_session_id}).to_string();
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
        let view = PlanRunStore(tx)
            .get(owner, &run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(CreateRun::Created(view))
    }

    pub fn resume_text_run(
        &self,
        owner: &str,
        run: &str,
        decisions: &[InspectionDecision],
    ) -> rusqlite::Result<ResumeRun> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let result = Self::resume_text_run_in(&tx, owner, run, decisions)?;
        tx.commit()?;
        Ok(result)
    }

    pub(crate) fn resume_text_run_in(
        tx: &Transaction<'_>,
        owner: &str,
        run: &str,
        decisions: &[InspectionDecision],
    ) -> rusqlite::Result<ResumeRun> {
        let saved = tx.query_row(
            "SELECT status, paused, definition, repo_id FROM orchestration_runs WHERE id = ?1 AND user_id = ?2",
            params![run, owner],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?, row.get::<_, String>(2)?, row.get::<_, Option<String>>(3)?)),
        ).optional()?;
        let Some((status, paused, definition, repo_id)) = saved else {
            return Ok(ResumeRun::Missing);
        };
        let now = now();
        if AgentControlService::new(tx, &|| now.clone()).is_halted(owner)? {
            return Ok(ResumeRun::Halted);
        }
        let conflict = |message| Ok(ResumeRun::Conflict(message));
        if !matches!(status.as_str(), "running" | "interrupted") {
            return conflict(format!("run is {status}; there is nothing to resume"));
        }
        let mut definition: Value = serde_json::from_str(&definition)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(Box::new(error)))?;
        let adopting = definition["rustQueue"] != TEXT_QUEUE;
        let tasks = if adopting {
            if !paused {
                return Ok(ResumeRun::Unsupported);
            }
            let Some(tasks) = typescript_dispatch_tasks(&definition) else {
                return Ok(ResumeRun::Unsupported);
            };
            let needs_root = tasks.iter().any(|task| {
                task.worktree
                    || task.tools.iter().flatten().any(|tool| tool.starts_with("codegraph."))
                    || task.verification.iter().any(|gate| {
                        !matches!(&gate.check, VerificationCheck::Review { review } if review.paths.is_none())
                    })
            });
            if needs_root
                && PlanRunStore(tx)
                    .owned_local_root(owner, repo_id.as_deref())?
                    .is_none()
            {
                return Ok(ResumeRun::Unsupported);
            }
            tasks
        } else {
            dispatch_tasks(&definition)?
        };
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
        if adopting
            && (rows.len() != tasks.len()
                || tasks.iter().any(|task| {
                    rows.get(&task.id).is_none_or(|(state, _)| {
                        !matches!(
                            state.as_str(),
                            "pending"
                                | "ready"
                                | "interrupted"
                                | "passed"
                                | "failed"
                                | "blocked"
                                | "cancelled"
                        ) || (matches!(state.as_str(), "ready" | "interrupted")
                            && task
                                .depends_on
                                .iter()
                                .any(|id| rows.get(id).is_none_or(|(state, _)| state != "passed")))
                    })
                }))
        {
            return Ok(ResumeRun::Unsupported);
        }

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
            || rows.values().any(|(state, _)| state == "ready")
            || tasks.iter().any(|task| {
                rows.get(&task.id).is_some_and(|(state, _)| {
                    matches!(state.as_str(), "pending" | "blocked")
                        && task.depends_on.iter().all(|dependency| {
                            rows.get(dependency)
                                .is_some_and(|(state, _)| state == "passed")
                        })
                })
            });
        // Interrupted runs are outside the dispatch queue even without an explicit pause.
        if (paused || status == "interrupted") && will_run && text_queue_full(tx, owner)? {
            return Ok(ResumeRun::Full);
        }
        if adopting {
            definition["rustQueue"] = json!(TEXT_QUEUE);
            definition["rustTasks"] = json!(tasks);
            tx.execute(
                "UPDATE orchestration_runs SET definition = ?2 WHERE id = ?1",
                params![run, definition.to_string()],
            )?;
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
        }
        if paused || !inspections.is_empty() {
            reconcile_dependencies(tx, run, &definition, &tasks, &now)?;
            recompute_run_status(tx, run, &now)?;
            tx.execute(
                "UPDATE orchestration_runs SET paused = 0 WHERE id = ?1",
                [run],
            )?;
        }
        let view = PlanRunStore(tx)
            .get(owner, run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
        Ok(ResumeRun::Resumed(view))
    }

    pub(super) fn claim_text_attempt(
        &self,
        budget: &mut quota::DispatchBudget,
        in_flight: &[(String, String)],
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
        let mut candidates = stmt.query([TEXT_QUEUE])?;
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
            let tasks = dispatch_tasks(&definition)?;
            let Some(task) = tasks.iter().find(|t| t.id == task_id).cloned() else {
                continue;
            };
            if previous >= task.max_attempts.saturating_add(MANUAL_RETRY_BUDGET) {
                continue;
            }
            let mut occupied_stmt = tx.prepare(
                "SELECT task_id FROM orchestration_task_runs
                 WHERE run_id = ?1 AND state IN ('running', 'verifying')",
            )?;
            let mut occupied: HashSet<String> = occupied_stmt
                .query_map([&run], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            // Live executors hold their resource claims until they finish, even if
            // the stored task state changed while their cancellation winds down.
            occupied.extend(
                in_flight
                    .iter()
                    .filter(|(active_run, _)| active_run == &run)
                    .map(|(_, active_task)| active_task.clone()),
            );
            if occupied.contains(&task_id) || occupied.len() as i64 >= max_workers.max(1) {
                continue;
            }
            let conflicts = occupied.iter().any(|occupied_id| {
                tasks
                    .iter()
                    .find(|t| t.id == *occupied_id)
                    .is_some_and(|other| claims_conflict(&task.claims, &other.claims))
            });
            if conflicts {
                continue;
            }
            let Some(provider_key) = budget.admit(&tx, &owner, &task.worker)? else {
                continue;
            };
            selected = Some((run, owner, repo_id, previous, task, provider_key));
            break;
        }
        drop(candidates);
        drop(stmt);
        let Some((run, owner, repo_id, previous, task, provider_key)) = selected else {
            return Ok(None);
        };
        let completed_dependencies = completed_dependencies(&tx, &run, &task.depends_on)?;
        let previous_attempt = tx
            .query_row(
                "SELECT last_error, verification FROM orchestration_task_runs
                 WHERE run_id = ?1 AND task_id = ?2 AND attempt_count > 0 AND last_error <> ''",
                params![run, task.id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?)),
            )
            .optional()?
            .map(|(error, verification)| PreviousAttempt {
                error,
                verification: verification
                    .and_then(|raw| serde_json::from_str(&raw).ok())
                    .unwrap_or_default(),
            });
        let repo_path = PlanRunStore(&tx).owned_local_root(&owner, repo_id.as_deref())?;
        let id = crate::db::identifiers::uuidv7().to_string();
        let number = previous + 1;
        let now = now();
        let agent_ref = match task.worker.selection() {
            NativeWorker::Acp { provider_id, .. } => Some(format!("acp:{provider_id}:{id}")),
            NativeWorker::Jait { .. } => Some(format!("jait:{id}")),
            _ => None,
        };
        tx.execute("INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, started_at,agent_ref)
                    VALUES (?1, ?2, ?3, ?4, 'running', ?5,?6)", params![id, run, task.id, number, now,agent_ref])?;
        tx.execute(
            "UPDATE orchestration_task_runs SET state = 'running', attempt_count = ?3,
                    current_attempt_id = ?4, started_at = coalesce(started_at, ?5), updated_at = ?5, agent_ref=?6
                    WHERE run_id = ?1 AND task_id = ?2",
            params![run, task.id, number, id, now,agent_ref],
        )?;
        let plan_id = tx.query_row(
            "UPDATE orchestration_runs SET updated_at = ?2 WHERE id = ?1 RETURNING plan_id",
            params![run, now],
            |row| row.get(0),
        )?;
        tx.commit()?;
        Ok(Some(TextAttempt {
            completed_dependencies,
            previous_attempt,
            provider_key,
            run,
            plan_id,
            owner,
            id,
            task,
            number,
            repo_id,
            repo_path,
            workspace: None,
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
        if root.is_none() || root != attempt.repo_path {
            return Ok(None);
        }
        let Some(workspace) = &attempt.workspace else {
            return Ok(root);
        };
        let recorded:Option<String>=self.0.query_row(
            "SELECT worktree_ref FROM orchestration_attempts WHERE id=?1 AND run_id=?2 AND task_id=?3 AND state='running'",
            params![attempt.id,attempt.run,attempt.task.id],|r|r.get(0)).optional()?.flatten();
        Ok(recorded
            .map(std::path::PathBuf::from)
            .filter(|path| *path == workspace.path))
    }

    pub(super) fn record_workspace(
        &self,
        attempt: &TextAttempt,
        path: &std::path::Path,
    ) -> rusqlite::Result<bool> {
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        if PlanRunStore(&tx)
            .text_attempt_verification_root(attempt)?
            .is_none()
        {
            return Ok(false);
        }
        let Some(path) = path.to_str() else {
            return Ok(false);
        };
        if tx.execute("UPDATE orchestration_attempts SET worktree_ref=?1 WHERE id=?2 AND run_id=?3 AND task_id=?4 AND state='running'",params![path,attempt.id,attempt.run,attempt.task.id])?!=1 ||
            tx.execute("UPDATE orchestration_task_runs SET worktree_ref=?1 WHERE run_id=?2 AND task_id=?3 AND current_attempt_id=?4 AND state='running'",params![path,attempt.run,attempt.task.id,attempt.id])?!=1{
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }

    pub(super) fn text_attempt_admitted(&self, attempt: &TextAttempt) -> rusqlite::Result<bool> {
        if !attempt.task.worker.live(self.0, &attempt.owner)? {
            return Ok(false);
        }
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
        if tx.execute(
            "UPDATE orchestration_attempts SET state = ?2, outcome = ?3, error = ?4, finished_at = ?5
             WHERE id = ?1 AND run_id = ?6 AND task_id = ?7 AND state = 'running'",
            params![attempt.id, state, saved, error, now, attempt.run, attempt.task.id],
        )? != 1
        {
            // Dropping the transaction also rolls back the task update.
            return Ok(false);
        }

        let def_raw: String = tx.query_row(
            "SELECT definition FROM orchestration_runs WHERE id = ?1",
            [&attempt.run],
            |row| row.get(0),
        )?;
        let definition: Value = serde_json::from_str(&def_raw)
            .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
        let tasks = dispatch_tasks(&definition)?;

        reconcile_dependencies(&tx, &attempt.run, &definition, &tasks, &now)?;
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
        let tx = Transaction::new_unchecked(self.0, TransactionBehavior::Immediate)?;
        let result = Self::cancel_in(&tx, owner, run, now, CANCEL_REASON)?;
        tx.commit()?;
        Ok(result)
    }

    pub(crate) fn cancel_in(
        tx: &Transaction<'_>,
        owner: &str,
        run: &str,
        now: &str,
        reason: &str,
    ) -> rusqlite::Result<CancelRun> {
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
        let view = PlanRunStore(tx)
            .get(owner, run)?
            .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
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
        let repo = self
            .0
            .query_row(
                "SELECT repo_id FROM orchestration_runs WHERE user_id = ?1 AND id = ?2",
                params![owner, run],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        let Some(repo) = repo else { return Ok(None) };
        let path = match repo {
            Some(id) => RepositoryService::new(self.0)
                .get(&id)?
                .filter(|repo| repo.user_id.as_deref() == Some(owner) && repo.device_id.is_none())
                .map(|repo| std::path::PathBuf::from(repo.local_path)),
            None => None,
        };
        Ok(Some(path.map_or(
            IntegrationRepository::Unavailable,
            IntegrationRepository::Local,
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

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn retry_claim_carries_failed_gate_context_for_its_task() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users (id, username, password_hash, created_at, updated_at)
             VALUES ('owner', 'owner', 'unused', 'now', 'now');",
        )
        .unwrap();
        let definition = json!({
            "rustQueue": TEXT_QUEUE,
            "order": ["check"],
            "tasks": [{"id": "check", "title": "Check output", "maxAttempts": 2,
                       "worker": {"kind": "none"}}],
        });
        db.execute(
            "INSERT INTO orchestration_runs
             (id, user_id, title, status, max_workers, definition, created_at, updated_at)
             VALUES ('run', 'owner', 'Repair', 'running', 1, ?1, 'now', 'now')",
            [definition.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, updated_at)
             VALUES ('run', 'check', 'ready', 0, 'now')",
            [],
        )
        .unwrap();

        let store = PlanRunStore(&db);
        let mut budget = quota::DispatchBudget::default();
        let first = store.claim_text_attempt(&mut budget, &[]).unwrap().unwrap();
        assert!(first.previous_attempt.is_none());
        let error = "verification failed: Output exists";
        let gate = json!({"gateId": "output", "passed": false, "detail": "file missing"});
        assert!(
            store
                .finish_text_attempt(
                    &first,
                    TextOutcome::Failed {
                        error: error.into(),
                        report: Some(json!({"summary": "Completed the first attempt"})),
                        verification: Some(vec![gate.clone()]),
                        retryable: true,
                    },
                )
                .unwrap()
        );
        let AttemptHistory::Found(history) = store.attempts("owner", "run", "check").unwrap() else {
            panic!("expected the failed attempt in history");
        };
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["state"], "failed");
        assert_eq!(history[0]["verification"], json!([gate.clone()]));

        let retry = store.claim_text_attempt(&mut budget, &[]).unwrap().unwrap();
        assert_eq!(retry.task.id, "check");
        assert_eq!(retry.number, 2);
        let previous = retry.previous_attempt.unwrap();
        assert_eq!(previous.error, error);
        assert_eq!(previous.verification, vec![gate]);
    }

    #[test]
    fn finishing_requires_the_matching_active_attempt_history() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            r#"INSERT INTO users (id, username, password_hash, created_at, updated_at)
             VALUES ('owner', 'owner', 'unused', 'now', 'now');
             INSERT INTO orchestration_runs (id, user_id, title, status, max_workers, definition, created_at, updated_at)
             VALUES ('run', 'owner', 'Snapshot', 'running', 1,
                     '{"order":["task"],"tasks":[{"id":"task","title":"Task","dependsOn":[],"claims":{"reads":[],"writes":[]},"maxAttempts":2}]}',
                     'now', 'now');
             INSERT INTO orchestration_task_runs (run_id, task_id, state, attempt_count, current_attempt_id, updated_at)
             VALUES ('run', 'task', 'running', 1, 'attempt', 'now');
             INSERT INTO orchestration_attempts (id, run_id, task_id, attempt_no, state, started_at)
             VALUES ('attempt', 'run', 'task', 1, 'interrupted', 'now');"#,
        )
        .unwrap();
        let attempt = TextAttempt {
            completed_dependencies: vec![],
            previous_attempt: None,
            provider_key: String::new(),
            run: "run".into(),
            plan_id: None,
            owner: "owner".into(),
            id: "attempt".into(),
            task: serde_json::from_value(json!({"id":"task","title":"Task"})).unwrap(),
            number: 1,
            repo_id: None,
            repo_path: None,
            workspace: None,
        };
        let store = PlanRunStore(&db);
        let finish = |summary| {
            store
                .finish_text_attempt(
                    &attempt,
                    TextOutcome::Passed {
                        report: json!({"summary": summary}),
                        verification: vec![],
                    },
                )
                .unwrap()
        };
        assert!(!finish("Late report"));
        let view = store.get("owner", "run").unwrap().unwrap();
        assert_eq!(view["tasks"][0]["state"], "running");
        assert_eq!(view["tasks"][0]["currentAttemptId"], "attempt");
        assert!(view["tasks"][0]["result"].is_null());

        db.execute("UPDATE orchestration_attempts SET state = 'running'", [])
            .unwrap();
        assert!(finish("Verified report"));
        assert!(!finish("Duplicate report"));
        let view = store.get("owner", "run").unwrap().unwrap();
        assert_eq!(view["status"], "passed");
        assert_eq!(view["tasks"][0]["result"]["summary"], "Verified report");
        let AttemptHistory::Found(history) = store.attempts("owner", "run", "task").unwrap() else {
            panic!("expected one persisted attempt");
        };
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["state"], "passed");
        assert_eq!(history[0]["result"]["summary"], "Verified report");
    }

    #[test]
    fn resuming_a_plan_reconciles_blocked_dependencies_before_dispatch() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            "INSERT INTO users (id, username, password_hash, created_at, updated_at)
             VALUES ('owner', 'owner', 'unused', 'now', 'now');",
        )
        .unwrap();
        let task = |id: &str, dependencies: &[&str]| {
            json!({
                "id": id, "title": id, "dependsOn": dependencies,
                "claims": {"reads": [], "writes": []}, "maxAttempts": 1,
                "worker": {"kind": "none"},
            })
        };
        let definition = json!({
            "rustQueue": TEXT_QUEUE,
            "order": ["retry", "fail", "child", "grandchild", "join"],
            "tasks": [task("grandchild", &["child"]), task("child", &["retry"]),
                      task("retry", &[]), task("fail", &[]), task("join", &["grandchild", "fail"])],
        });
        db.execute(
            "INSERT INTO orchestration_runs
             (id, user_id, title, status, paused, max_workers, definition, created_at, updated_at)
             VALUES ('run', 'owner', 'Recovery', 'interrupted', 1, 1, ?1, 'now', 'now')",
            [definition.to_string()],
        )
        .unwrap();
        db.execute_batch(
            "INSERT INTO orchestration_task_runs
             (run_id, task_id, state, attempt_count, last_error, finished_at, updated_at)
             VALUES ('run', 'retry', 'interrupted', 1, 'interrupted', 'now', 'now'),
                    ('run', 'fail', 'interrupted', 1, 'interrupted', 'now', 'now'),
                    ('run', 'child', 'blocked', 0, 'old blocker', 'now', 'now'),
                    ('run', 'grandchild', 'blocked', 0, 'old blocker', 'now', 'now'),
                    ('run', 'join', 'pending', 0, NULL, NULL, 'now');",
        )
        .unwrap();

        let store = PlanRunStore(&db);
        let decisions = [
            InspectionDecision {
                task_id: "retry".into(),
                decision: InspectionAction::Retry,
                note: "No changes to recover".into(),
            },
            InspectionDecision {
                task_id: "fail".into(),
                decision: InspectionAction::Fail,
                note: "Reject this branch".into(),
            },
        ];
        let ResumeRun::Resumed(view) = store.resume_text_run("owner", "run", &decisions).unwrap()
        else {
            panic!("expected the interrupted plan to resume");
        };
        assert_eq!(view["status"], "running");
        assert_eq!(view["tasks"][0]["state"], "ready");
        assert_eq!(view["tasks"][1]["state"], "failed");
        for task in &view["tasks"].as_array().unwrap()[2..4] {
            assert_eq!(task["state"], "pending");
            assert!(task["lastError"].is_null());
            assert!(task["finishedAt"].is_null());
        }
        assert_eq!(view["tasks"][4]["state"], "blocked");

        let mut budget = quota::DispatchBudget::default();
        for expected in ["retry", "child", "grandchild"] {
            let attempt = store.claim_text_attempt(&mut budget, &[]).unwrap().unwrap();
            assert_eq!(attempt.task.id, expected);
            let finished = store
                .finish_text_attempt(
                    &attempt,
                    TextOutcome::Passed {
                        report: json!({"summary": "Completed"}),
                        verification: vec![],
                    },
                )
                .unwrap();
            assert!(finished);
        }
        assert!(
            store
                .claim_text_attempt(&mut budget, &[])
                .unwrap()
                .is_none()
        );
        let finished = store.get("owner", "run").unwrap().unwrap();
        assert_eq!(finished["tasks"][3]["state"], "passed");
        assert_eq!(finished["tasks"][4]["state"], "blocked");
        assert_eq!(finished["status"], "failed");
    }

    #[test]
    fn recompute_run_status_preserves_reference_task_priority() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE orchestration_runs(
                    id TEXT PRIMARY KEY, status TEXT, error TEXT, updated_at TEXT, finished_at TEXT
                 );
                 CREATE TABLE orchestration_task_runs(run_id TEXT, state TEXT);",
            )
            .unwrap();
        let cases: &[(&[&str], &str)] = &[
            (&[], "cancelled"),
            (&["passed", "passed"], "passed"),
            (&["passed", "cancelled"], "cancelled"),
            (&["failed", "passed"], "failed"),
            (&["cancelled", "blocked"], "failed"),
            (&["failed", "ready"], "running"),
            (&["pending", "blocked"], "running"),
            (&["pending", "interrupted", "ready"], "interrupted"),
            (&["interrupted", "running"], "running"),
            (&["verifying", "interrupted"], "running"),
        ];
        for (index, &(states, expected)) in cases.iter().enumerate() {
            let run_id = index.to_string();
            let tx = connection.transaction().unwrap();
            tx.execute(
                "INSERT INTO orchestration_runs(id, status) VALUES (?1, 'running')",
                [&run_id],
            )
            .unwrap();
            for state in states {
                tx.execute(
                    "INSERT INTO orchestration_task_runs(run_id, state) VALUES (?1, ?2)",
                    params![run_id, state],
                )
                .unwrap();
            }
            recompute_run_status(&tx, &run_id, "2026-01-01T00:00:00Z").unwrap();
            let status: String = tx
                .query_row(
                    "SELECT status FROM orchestration_runs WHERE id = ?1",
                    [&run_id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(status, expected, "task states {states:?}");
            tx.commit().unwrap();
        }
    }
}

#[cfg(test)]
mod plan_worker_selection_tests {
    use super::*;
    fn checks() -> Value {
        json!({"id":"verify","title":"Verify","worker":{"kind":"none"},"resources":{"reads":["out"]},
            "verification":[{"id":"gate","label":"Output","check":{"kind":"artifact","path":"out"}}]})
    }
    #[test]
    fn inspection_decision_task_id_has_no_maximum_length() {
        let decision = |task_id: &str, note: &str| InspectionDecision {
            task_id: task_id.to_owned(),
            decision: InspectionAction::Retry,
            note: note.to_owned(),
        };
        assert!(decision(&"t".repeat(500), "again").valid());
        let empty = decision("", "again");
        assert!(!empty.valid());
        assert_eq!(
            empty.validation_message(2).as_deref(),
            Some("body/decisions/2/taskId must NOT have fewer than 1 characters")
        );
        assert_eq!(
            decision("t", &"n".repeat(501))
                .validation_message(0)
                .as_deref(),
            Some("body/decisions/0/note must NOT have more than 500 characters")
        );
        assert_eq!(decision("t", "again").validation_message(0), None);
    }
    #[test]
    fn checks_cannot_decline_all_gates_claim_writes_or_acquire_tools() {
        assert!(parse_task(&checks(), 0).is_ok());
        for patch in [
            json!({"resources":{"writes":["out"]}}),
            json!({"tools":[]}),
            json!({"resources":{"reads":["/private"]}}),
            json!({"verification":[]}),
        ] {
            let mut task = checks();
            task.as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(parse_task(&task, 0).is_err());
        }
        let mut omitted = checks();
        omitted.as_object_mut().unwrap().remove("resources");
        assert!(parse_task(&omitted, 0).is_err());
    }
    #[test]
    fn rejects_malformed_dependencies_unknown_workers_and_missing_gates() {
        fn code(raw: &Value) -> String {
            match parse_task(raw, 0).err() {
                Some(CreateRun::Invalid(issues)) => issues[0]["code"].as_str().unwrap().to_string(),
                _ => panic!("expected Invalid issue"),
            }
        }
        let mut malformed = checks();
        malformed["dependsOn"] = json!("first");
        assert_eq!(code(&malformed), "invalid_shape");

        let mut array_entry = checks();
        array_entry["dependsOn"] = json!(["first", 2]);
        assert_eq!(code(&array_entry), "invalid_shape");

        let mut unknown_worker = checks();
        unknown_worker["worker"] = json!({"kind":"mystery"});
        assert_eq!(code(&unknown_worker), "invalid_worker");

        let mut ungated = checks();
        ungated.as_object_mut().unwrap().remove("verification");
        assert_eq!(code(&ungated), "missing_verification");
    }
    #[test]
    fn equivalent_json_numbers_have_the_same_plan_bounds() {
        let mut task = checks();
        task["maxAttempts"] = json!(2.0);
        task["timeoutSeconds"] = json!(1800.0);
        task["priority"] = json!(-10.0);
        let Ok((parsed, priority)) = parse_task(&task, 0) else {
            panic!("integer-valued JSON numbers should be accepted");
        };
        assert_eq!(
            (parsed.max_attempts, parsed.timeout_seconds, priority),
            (2, 1800, -10)
        );
        for (field, invalid) in [
            ("maxAttempts", json!(2.5)),
            ("timeoutSeconds", json!(0.0)),
            ("priority", json!(-11.0)),
        ] {
            let mut task = task.clone();
            task[field] = invalid;
            assert!(parse_task(&task, 0).is_err(), "accepted invalid {field}");
        }
    }

    #[test]
    fn stored_worker_does_not_silently_discard_the_selected_backend_and_model() {
        let mut task = checks();
        task["worker"] = json!({"kind":"jait","model":"user-model","backend":"openai"});
        let Ok((parsed, _)) = parse_task(&task, 0) else {
            panic!("explicit choice rejected")
        };
        let saved = json!(parsed);
        assert_eq!(saved["worker"], task["worker"]);
        assert_eq!(
            json!(serde_json::from_value::<TextTask>(saved).unwrap())["worker"],
            task["worker"]
        );
        for invalid in [
            json!({"kind":"jait","backend":"openai"}),
            json!({"kind":"jait","model":"a b"}),
            json!({"kind":"jait","model":""}),
            json!({"kind":"jait","model":"model","backend":"missing"}),
        ] {
            task["worker"] = invalid;
            assert!(parse_task(&task, 0).is_err());
        }
    }
    #[test]
    fn draft_graph_validates_future_workers_tools_and_review_before_admission() {
        let mut first = checks();
        first["id"] = json!("first");
        first["resources"] = json!({"writes":["src"],"protectTests":true});
        first["worker"] = json!({"kind":"acp","providerId":"user-choice","model":"small"});
        let mut second = checks();
        second["worker"] = json!({"kind":"agent","agentId":"agent:fixture"});
        second["dependsOn"] = json!(["first"]);
        second["tools"] = json!(["file.read", "search"]);
        second["verification"][0]["check"] =
            json!({"kind":"review","criteria":"Review output","paths":["out","out"]});
        assert_eq!(
            draft_order(&[second.clone(), first.clone()]).unwrap(),
            ["first", "verify"]
        );
        for key in ["agentId", "providerId"] {
            let mut bad = if key == "agentId" {
                second.clone()
            } else {
                first.clone()
            };
            bad["worker"][key] = json!("../outside");
            assert!(draft_order(&[bad, first.clone()]).is_err());
        }
        let mut duplicate = second.clone();
        duplicate["dependsOn"] = json!(["first", "first"]);
        assert!(draft_order(&[duplicate, first.clone()]).is_err());
        for patch in [
            json!({"criteria":""}),
            json!({"paths":["../out"]}),
            json!({"paths":["*.env"]}),
            json!({"backend":"openai"}),
        ] {
            let mut task = second.clone();
            task["verification"][0]["check"]
                .as_object_mut()
                .unwrap()
                .extend(patch.as_object().unwrap().clone());
            assert!(draft_order(&[task, first.clone()]).is_err());
        }
        let mut old = second.clone();
        old["verification"] = json!([{"command":"exit 0"}]);
        assert!(draft_order(&[old, first]).is_err());
    }
    #[test]
    fn directory_claims_serialize_descendants_and_leave_siblings_free() {
        for (a, b, overlap) in [
            (".", "src/file", true),
            ("src", "src/file", true),
            ("src", "src2", false),
            ("name:db", ".", false),
            ("name:db", "name:db", true),
            ("name:db", "name:db2", false),
        ] {
            let writer = TaskClaims {
                writes: vec![a.into()],
                ..Default::default()
            };
            let reader = TaskClaims {
                reads: vec![b.into()],
                ..Default::default()
            };
            assert_eq!(claims_conflict(&writer, &reader), overlap);
            assert_eq!(claims_conflict(&reader, &writer), overlap);
        }
    }
    #[test]
    fn collects_missing_dependency_issues_for_every_task_and_dependency() {
        let mut first = checks();
        first["id"] = json!("first");
        first["dependsOn"] = json!(["ghost-a", "ghost-b"]);
        let mut second = checks();
        second["id"] = json!("second");
        second["dependsOn"] = json!(["ghost-c"]);
        let Err(CreateRun::Invalid(issues)) = parse_plan_tasks(&[first, second]) else {
            panic!("unknown dependencies were admitted");
        };
        assert_eq!(issues.len(), 3);
        for (issue, (task, dependency)) in issues.iter().zip([
            ("first", "ghost-a"),
            ("first", "ghost-b"),
            ("second", "ghost-c"),
        ]) {
            assert_eq!(issue["code"], "missing_dependency");
            assert_eq!(issue["taskId"], task);
            assert!(issue["message"].as_str().unwrap().contains(dependency));
        }
    }
}
