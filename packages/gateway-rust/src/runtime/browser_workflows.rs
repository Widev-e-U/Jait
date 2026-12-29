//! Revisioned browser workflows run on the gateway's consent executor. A saved
//! template is data, never a tool lease or authorization to perform a step.
mod definition;
pub(super) mod discovery;
mod store;
pub(super) mod task;
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    security::consent_executor::{
        ConsentAwareExecutor, ExecutionOrigin, ToolExecutionContext, ToolResult,
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
pub(super) use store::recover;
use store::{Run, Scope, Workflow};
use tokio::time::Instant;

const INVALID: &str = "Invalid browser workflow arguments";
const STORAGE: &str = "Browser workflow storage unavailable";
const CHANGED: &str = "Workflow revision changed. Review it before running or updating it.";
const CAPACITY: &str = "Workflow capacity reached or this chat already has a running workflow";
type Checked<T> = Result<T, &'static str>;

#[derive(Clone)]
pub(super) struct Workflows {
    db: DatabaseWorker,
    active: Arc<Mutex<HashMap<String, Active>>>,
    continuations: task::Continuations,
    discovery: discovery::Discovery,
    turn_model: Option<Arc<TurnModel>>,
}

struct TurnModel {
    user: String,
    session: String,
    model: crate::services::jait_llm::ResolvedJaitLlmConfig,
}
struct Active {
    session: String,
    cancel: ProcessCancellation,
}
struct Lease<'a> {
    owner: &'a Workflows,
    id: String,
    cancel: ProcessCancellation,
}
impl Drop for Lease<'_> {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Ok(mut active) = self.owner.active.lock() {
            active.remove(&self.id);
        }
    }
}

fn step_context(
    parent: &ToolExecutionContext,
    cancellation: ProcessCancellation,
) -> ToolExecutionContext {
    let mut child = parent.clone();
    if matches!(
        parent.origin,
        ExecutionOrigin::Agent | ExecutionOrigin::Mcp | ExecutionOrigin::User
    ) {
        child.origin = ExecutionOrigin::InteractiveBrowser;
    }
    child.cancellation = cancellation;
    child
}

// Every announced browser step needs a matching result. A driver error may
// contain typed values or paths, so never forward its text to the transcript.
fn report_step_result(
    ctx: &ToolExecutionContext,
    tool: &str,
    outcome: Result<ToolResult, String>,
) -> Checked<ToolResult> {
    let result = outcome.map_err(|_| "Browser action unavailable");
    if let Some(emit) = &ctx.on_nested_event {
        let (ok, message, data) = match &result {
            Ok(value) => (value.ok, value.message.as_str(), value.data.as_ref()),
            Err(message) => (false, *message, None),
        };
        let mut event = json!({
            "type":"tool_result", "tool":tool, "call_id":ctx.action_id,
            "ok":ok, "message":message,
        });
        if let Some(data) = data {
            event["data"] = data.clone();
        }
        emit(event);
    }
    result
}

fn owner(ctx: &ToolExecutionContext) -> Checked<Scope> {
    let root = ctx.project_root.to_str().ok_or(INVALID)?;
    if ctx.session_id.is_empty() || ctx.user_id.is_empty() || root.is_empty() {
        return Err("A workflow requires an active chat and project");
    }
    Ok(Scope {
        user: ctx.user_id.clone(),
        root: root.to_owned(),
    })
}
fn optional_id(input: &Value, key: &str) -> Checked<Option<String>> {
    match input.get(key) {
        Some(v) if definition::string(v, 1, 100) => Ok(v.as_str().map(str::to_owned)),
        Some(_) => Err(INVALID),
        None => Ok(None),
    }
}
fn revision(input: &Value) -> Checked<Option<i64>> {
    input
        .get("expectedRevision")
        .map(|v| v.as_i64().filter(|n| *n > 0).ok_or(INVALID))
        .transpose()
}
fn successful(message: impl Into<String>, data: Value) -> ToolResult {
    ToolResult {
        ok: true,
        message: message.into(),
        data: Some(data),
    }
}
fn failure(message: &str) -> ToolResult {
    ToolResult::message(false, message)
}

impl Workflows {
    pub fn new(db: DatabaseWorker) -> Self {
        Self {
            db,
            active: Default::default(),
            continuations: Default::default(),
            discovery: Default::default(),
            turn_model: None,
        }
    }

    pub(super) fn bind_jait_turn_model(
        &mut self,
        user: &str,
        session: &str,
        model: crate::services::jait_llm::ResolvedJaitLlmConfig,
    ) {
        self.turn_model = Some(Arc::new(TurnModel {
            user: user.to_owned(),
            session: session.to_owned(),
            model,
        }));
    }

    fn model_for(
        &self,
        ctx: &ToolExecutionContext,
    ) -> Option<&crate::services::jait_llm::ResolvedJaitLlmConfig> {
        self.turn_model
            .as_deref()
            .filter(|turn| turn.user == ctx.user_id && turn.session == ctx.session_id)
            .map(|turn| &turn.model)
    }

    fn acquire(&self, id: &str, session: &str) -> Checked<Lease<'_>> {
        let mut active = self.active.lock().map_err(|_| CAPACITY)?;
        if active.len() >= 4 || active.values().any(|a| a.session == session) {
            return Err(CAPACITY);
        }
        let cancel = ProcessCancellation::default();
        active.insert(
            id.to_owned(),
            Active {
                session: session.to_owned(),
                cancel: cancel.clone(),
            },
        );
        Ok(Lease {
            owner: self,
            id: id.to_owned(),
            cancel,
        })
    }

    async fn get(&self, scope: &Scope, id: String) -> Checked<Workflow> {
        let scope = scope.clone();
        self.db
            .run(move |db| Ok(scope.workflows(db, Some(&id))?.pop()))
            .await
            .map_err(|_| STORAGE)?
            .ok_or("Workflow not found")
    }

    pub async fn execute(&self, name: &str, input: &Value, ctx: &ToolExecutionContext) -> Value {
        json!(self.handle(name, input, ctx).await.unwrap_or_else(failure))
    }

    async fn handle(
        &self,
        name: &str,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Checked<ToolResult> {
        let scope = owner(ctx)?;
        match name {
            "browser.workflow.save"
                if definition::shape(input, &["id", "expectedRevision", "definition"]) =>
            {
                let id = optional_id(input, "id")?;
                let expected = revision(input)?;
                let def = definition::parse(input["definition"].clone())?;
                let cancelled = ctx.cancellation.clone();
                let saved = self
                    .db
                    .run(move |db| {
                        if cancelled.is_cancelled() {
                            return Ok(None);
                        }
                        Ok(scope.save(db, id.as_deref(), expected, &def)?)
                    })
                    .await
                    .map_err(|_| STORAGE)?
                    .ok_or(CHANGED)?;
                Ok(successful(
                    format!(
                        "Saved workflow revision {}. Review before running.",
                        saved.revision
                    ),
                    json!(saved),
                ))
            }
            "browser.workflow.get" if definition::shape(input, &["id"]) => {
                let record = self
                    .get(&scope, optional_id(input, "id")?.ok_or(INVALID)?)
                    .await?;
                Ok(successful("Saved browser workflow", json!(record)))
            }
            "browser.workflow.list" if definition::shape(input, &[]) => {
                let records = self
                    .db
                    .run(move |db| Ok(scope.workflows(db, None)?))
                    .await
                    .map_err(|_| STORAGE)?;
                Ok(successful("Saved browser workflows", json!(records)))
            }
            "browser.workflow.runs" | "browser.workflow.cancel"
                if definition::shape(input, &["runId"]) =>
            {
                let cancel = name == "browser.workflow.cancel";
                let id = optional_id(input, "runId")?;
                if cancel && id.is_none() {
                    return Err(INVALID);
                }
                let single = id.is_some();
                // Resolve ownership in SQLite before inspecting the live map.
                let mut records = self
                    .db
                    .run(move |db| Ok(scope.runs(db, id.as_deref())?))
                    .await
                    .map_err(|_| STORAGE)?;
                let data = if single {
                    let run = records.pop().ok_or("Workflow run not found")?;
                    if cancel
                        && let Some(a) = self.active.lock().map_err(|_| CAPACITY)?.get(&run.id)
                    {
                        a.cancel.cancel();
                    }
                    json!(run)
                } else {
                    json!(records)
                };
                Ok(successful(
                    if cancel {
                        "Cancellation requested. Completed actions remain applied."
                    } else {
                        "Browser workflow run history"
                    },
                    data,
                ))
            }
            _ => Err(INVALID),
        }
    }

    pub async fn run(
        &self,
        executor: &ConsentAwareExecutor,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> ToolResult {
        self.run_inner(executor, input, ctx)
            .await
            .unwrap_or_else(failure)
    }

    async fn persist(&self, scope: &Scope, run: &mut Run) -> Checked<()> {
        run.updated_at = store::now();
        let scope = scope.clone();
        let record = run.clone();
        self.db
            .run(move |db| Ok(scope.persist(db, &record)?))
            .await
            .map_err(|_| STORAGE)?
            .then_some(())
            .ok_or(STORAGE)
    }

    async fn run_inner(
        &self,
        executor: &ConsentAwareExecutor,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Checked<ToolResult> {
        if !definition::shape(input, &["id", "expectedRevision", "values"]) {
            return Err(INVALID);
        }
        let scope = owner(ctx)?;
        let workflow = self
            .get(&scope, optional_id(input, "id")?.ok_or(INVALID)?)
            .await?;
        if revision(input)? != Some(workflow.revision) {
            return Err(CHANGED);
        }
        let steps = definition::resolve(
            &workflow.definition,
            input.get("values").unwrap_or(&json!({})),
        )?;
        if ctx.cancellation.is_cancelled() {
            return Err("Workflow cancelled before starting");
        }
        let mut run = Run::new(&workflow, &ctx.session_id);
        let lease = self.acquire(&run.id, &ctx.session_id)?;
        let deadline = Instant::now() + Duration::from_secs(30 * 60);
        let initial = run.clone();
        let start_scope = scope.clone();
        self.db
            .run(move |db| Ok(start_scope.start(db, &initial)?))
            .await
            .map_err(|_| STORAGE)?
            .then_some(())
            .ok_or(CHANGED)?;
        let mut child = step_context(ctx, lease.cancel.clone());
        let mut outputs = Vec::new();
        for (index, mut step) in steps.into_iter().enumerate() {
            if child.cancellation.is_cancelled()
                || ctx.cancellation.is_cancelled()
                || Instant::now() >= deadline
            {
                run.status = "cancelled".into();
                self.persist(&scope, &mut run).await?;
                break;
            }
            let fields = step.as_object_mut().ok_or(INVALID)?;
            fields.remove("label");
            let action = fields.remove("action").ok_or(INVALID)?;
            let checkpoint = action == "checkpoint";
            let tool = if checkpoint {
                "browser.handoff".to_owned()
            } else {
                format!("browser.{}", action.as_str().ok_or(INVALID)?)
            };
            run.status = if checkpoint {
                "waiting_for_user"
            } else {
                "running"
            }
            .into();
            run.steps[index]["status"] = json!(run.status);
            self.persist(&scope, &mut run).await?;
            if let Some(output) = &ctx.on_output {
                output(format!(
                    "Workflow {}: step {}/{} — {}\n",
                    run.id,
                    index + 1,
                    run.steps.len(),
                    run.steps[index]["label"].as_str().unwrap_or_default()
                ));
            }
            child.action_id = format!("{}-{index}", run.id);
            if let Some(emit) = &ctx.on_nested_event {
                let visible = if tool == "browser.type" {
                    let mut value = step.clone();
                    if let Some(object) = value.as_object_mut() {
                        object.insert("text".into(), json!("[provided text]"));
                    }
                    value
                } else {
                    step.clone()
                };
                emit(
                    json!({"type":"tool_start","tool":tool,"args":visible,"call_id":child.action_id}),
                );
            }
            // Cancel via the normal child token and wait for cleanup. Dropping
            // a click future alone cannot establish whether the effect happened.
            let nested = executor.execute(&tool, &step, &child, Default::default());
            tokio::pin!(nested);
            let result = tokio::select! {
                biased;
                ()=ctx.cancellation.wait_cancelled()=>{child.cancellation.cancel();nested.await},
                ()=tokio::time::sleep_until(deadline)=>{child.cancellation.cancel();nested.await},
                result=&mut nested=>result,
            };
            let result = report_step_result(&child, &tool, result);
            if child.cancellation.is_cancelled() || ctx.cancellation.is_cancelled() {
                run.status = "cancelled".into();
            } else if let Ok(result) = result
                && result.ok
                && (!checkpoint || result.data.as_ref().is_some_and(|d| d["status"] == "done"))
            {
                if action == "extract" {
                    outputs.push(json!({"step":index,"data":result.data}));
                }
                run.steps[index]["status"] = json!("succeeded");
                run.next_step = index + 1;
                run.status = if run.next_step == run.steps.len() {
                    "succeeded"
                } else {
                    "running"
                }
                .into();
                self.persist(&scope, &mut run).await?;
                continue;
            } else {
                run.status = "failed".into();
            }
            run.steps[index]["status"] = json!(run.status);
            self.persist(&scope, &mut run).await?;
            break;
        }
        let mut data = json!(run);
        data["outputs"] = json!(outputs);
        Ok(ToolResult {
            ok: run.status == "succeeded",
            message: format!(
                "Workflow {}. {}/{} steps completed. Inspect browser tool results before starting another run.",
                run.status,
                run.next_step,
                run.steps.len()
            ),
            data: Some(data),
        })
    }
}

pub(super) fn definitions() -> Vec<Value> {
    let tool = |suffix: &str, description: &str, properties: Value, required: &[&str]| {
        json!({
            "name":format!("browser.workflow.{suffix}"), "category":"browser", "tier":"standard","source":"builtin","description":description,
            "parameters":{"type":"object","additionalProperties":false,"properties":properties,"required":required}
        })
    };
    let id = json!({"type":"string","minLength":1,"maxLength":100});
    let revision = json!({"type":"integer","minimum":1});
    let field = json!({"type":"string"});
    let steps = json!({"type":"array","minItems":1,"maxItems":100,"items":{"type":"object","required":["label","action"],"additionalProperties":false,"properties":{
        "label":field,"action":{"type":"string","enum":["open","navigate","click","type","select","wait","snapshot","extract","check","checkpoint"]},
        "url":field,"selector":field,"target":field,"text":field,"value":field,"timeoutMs":{"type":"integer","minimum":1,"maximum":30000},
        "message":field,"instruction":field,"fields":{"type":"array","items":{"type":"object","required":["name","description","type"],"properties":{"name":field,"description":field,"type":{"type":"string","enum":["string","number","boolean","strings"]}}}}
    }}});
    let definition = json!({"type":"object","required":["formatVersion","name","steps"],"additionalProperties":false,"properties":{
        "formatVersion":{"type":"integer","minimum":1,"maximum":1},"name":field,"description":field,
        "inputs":{"type":"array","maxItems":20,"items":{"type":"object","required":["name","description"],"properties":{"name":field,"description":field,"default":field}}},
        "steps":steps
    }});
    vec![
        tool(
            "save",
            "Save a versioned workflow for this project. The first step must open the shared preview. Reference named inputs as {{name}}. Keep secrets out of definitions and inputs. Updates require id and expectedRevision.",
            json!({"id":id,"expectedRevision":revision,"definition":definition}),
            &["definition"],
        ),
        tool(
            "list",
            "List up to 50 saved browser workflows for this project.",
            json!({}),
            &[],
        ),
        tool(
            "get",
            "Read the saved definition and revision before starting a run.",
            json!({"id":id}),
            &["id"],
        ),
        tool(
            "run",
            "Run the reviewed revision in the shared preview with normal tool permissions. Stops on cancellation, failure or an unavailable action. Use only non-secret string inputs.",
            json!({"id":id,"expectedRevision":revision,"values":{"type":"object","additionalProperties":{"type":"string","maxLength":4000}}}),
            &["id", "expectedRevision"],
        ),
        tool(
            "runs",
            "Inspect one run or the latest 50 runs in this project. History excludes input values and snapshots.",
            json!({"runId":id}),
            &[],
        ),
        tool(
            "cancel",
            "Cancel an active run in this project. Actions already completed remain applied.",
            json!({"runId":id}),
            &["runId"],
        ),
    ]
}

#[cfg(test)]
mod tests;
