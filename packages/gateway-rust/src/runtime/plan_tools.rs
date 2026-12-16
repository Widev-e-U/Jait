//! Plan tools for interactive, owner-scoped sessions. Mutations are bound
//! to individual consent decisions and use the same stores as the HTTP API.
mod action;
mod draft;
mod git;

use crate::{
    routes::{
        plan_runs::{PlanRunRoutes, attach_pending_approvals},
        repositories::RepositoryEventSink,
    },
    security::consent_executor::{
        ActionReviewer, ExecutionOrigin, ReviewedAction, ToolDelegate, ToolExecutionContext,
        ToolResult,
    },
    services::{
        plan_runs::{AttemptHistory, IntegrationRepository, PlanRunStore},
        plan_templates,
        users::UserService,
    },
    tools::plan::READS,
};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone)]
pub(crate) struct PlanTools {
    routes: PlanRunRoutes,
    events: RepositoryEventSink,
    default_root: PathBuf,
}

fn refused(reason: &str) -> ToolResult {
    ToolResult::message(false, reason)
}
fn failed() -> ToolResult {
    refused("The plan service could not complete this request.")
}
fn changed() -> ToolResult {
    refused(
        "The session, repository or plan changed. Inspect the current state before trying again.",
    )
}
fn bad_input() -> ToolResult {
    refused("Invalid plan tool input. Check the required fields and allowed values.")
}
fn missing() -> ToolResult {
    refused("Plan run not found.")
}
fn success(message: impl Into<String>, data: Value) -> ToolResult {
    ToolResult {
        ok: true,
        message: message.into(),
        data: Some(data),
    }
}

fn id(value: &Value, limit: usize) -> Result<String, ToolResult> {
    value
        .as_str()
        .filter(|s| (1..=limit).contains(&s.encode_utf16().count()))
        .map(str::to_owned)
        .ok_or_else(bad_input)
}
fn only(input: &Value, names: &[&str]) -> Result<(), ToolResult> {
    input
        .as_object()
        .filter(|obj| {
            obj.iter()
                .all(|(k, v)| names.contains(&k.as_str()) && !v.is_null())
        })
        .map(|_| ())
        .ok_or_else(bad_input)
}

enum Read {
    Result(ToolResult),
    Inspect { run: String, checkout: PathBuf },
}

impl PlanTools {
    pub fn new(routes: PlanRunRoutes, events: RepositoryEventSink, default_root: PathBuf) -> Self {
        Self {
            routes,
            events,
            default_root,
        }
    }

    fn authorize(
        &self,
        db: &Connection,
        ctx: &ToolExecutionContext,
        name: &str,
    ) -> Result<(), ToolResult> {
        if ctx.cancellation.is_cancelled()
            || !matches!(ctx.origin, ExecutionOrigin::Agent | ExecutionOrigin::User)
            || ctx.session_id.starts_with("channel:")
        {
            return Err(changed());
        }
        let row = crate::routes::chat::actions::personal_session(db, &ctx.user_id, &ctx.session_id)
            .ok_or_else(changed)?;
        if row
            .project_path
            .as_deref()
            .map(Path::new)
            .unwrap_or(&self.default_root)
            != ctx.project_root
        {
            return Err(changed());
        }
        let users = UserService::new(db);
        if users
            .find_by_id(&ctx.user_id)
            .map_err(|_| failed())?
            .is_none()
            || users
                .get_settings(&ctx.user_id)
                .map_err(|_| failed())?
                .disabled_tools
                .iter()
                .any(|t| t == name)
        {
            return Err(changed());
        }
        Ok(())
    }

    fn lookup(
        &self,
        db: &Connection,
        ctx: &ToolExecutionContext,
        name: &str,
        input: &Value,
    ) -> Result<Read, ToolResult> {
        self.authorize(db, ctx, name)?;
        let store = PlanRunStore(db);
        let owner = &ctx.user_id;
        let attach = |run: &mut Value| {
            attach_pending_approvals(db, owner, self.routes.consent.as_ref(), run)
                .map_err(|_| failed())
        };
        let reply = match name {
            "plan.template.list" => {
                only(input, &[])?;
                let catalog: Value =
                    serde_json::from_str(plan_templates::CATALOG_JSON).map_err(|_| failed())?;
                success("Plan templates", catalog["templates"].clone())
            }
            "plan.run.list" => {
                only(input, &[])?;
                let mut runs = store.list(owner).map_err(|_| failed())?;
                for run in &mut runs {
                    attach(run)?;
                }
                success("Plan runs", Value::Array(runs))
            }
            "plan.run.status" => {
                only(input, &["runId"])?;
                let mut run = store
                    .get(owner, &id(&input["runId"], 200)?)
                    .map_err(|_| failed())?
                    .ok_or_else(missing)?;
                attach(&mut run)?;
                success("Plan run", run)
            }
            "plan.run.attempts" => {
                only(input, &["runId", "taskId"])?;
                match store
                    .attempts(
                        owner,
                        &id(&input["runId"], 200)?,
                        &id(&input["taskId"], 200)?,
                    )
                    .map_err(|_| failed())?
                {
                    AttemptHistory::Found(rows) => success("Task attempts", Value::Array(rows)),
                    AttemptHistory::RunMissing => return Err(missing()),
                    AttemptHistory::TaskMissing => return Err(refused("Task not found.")),
                }
            }
            "plan.run.integration" => {
                only(input, &["runId"])?;
                let run = id(&input["runId"], 200)?;
                match store
                    .integration_repository(owner, &run)
                    .map_err(|_| failed())?
                {
                    Some(IntegrationRepository::Local(checkout)) => {
                        return Ok(Read::Inspect { run, checkout });
                    }
                    Some(IntegrationRepository::Unavailable) => return Err(git::unavailable()),
                    None => return Err(missing()),
                }
            }
            _ => return Err(bad_input()),
        };
        Ok(Read::Result(reply))
    }

    pub async fn read(&self, name: String, input: Value, ctx: &ToolExecutionContext) -> ToolResult {
        if !READS.contains(&name.as_str()) {
            return bad_input();
        }
        let service = self.clone();
        let bound = ctx.clone();
        let query = input.clone();
        let result = self
            .routes
            .auth
            .with_database(move |db| Ok(service.lookup(db, &bound, &name, &query)))
            .await;
        match result {
            Ok(Ok(Read::Result(reply))) => reply,
            Ok(Ok(Read::Inspect { run, checkout })) => {
                let view = match self.routes.integration.status(&run, &checkout).await {
                    Ok(view) => view,
                    Err(err) => return git::failure(err),
                };
                let service = self.clone();
                let bound = ctx.clone();
                let current = self
                    .routes
                    .auth
                    .with_database(move |db| {
                        Ok(service.lookup(db, &bound, "plan.run.integration", &input))
                    })
                    .await;
                if !matches!(current,Ok(Ok(Read::Inspect{checkout:actual,..})) if actual==checkout)
                {
                    return changed();
                }
                success("Review branch", json!(view))
            }
            Ok(Err(reply)) => reply,
            Err(_) => failed(),
        }
    }

    pub fn reviewer(self) -> ActionReviewer {
        Arc::new(move |name, input, ctx| {
            let service = self.clone();
            Box::pin(async move {
                let (tool, arguments) = (name.to_owned(), input.clone());
                let action =
                    tokio::task::spawn_blocking(move || action::Action::parse(&tool, &arguments))
                        .await
                        .map_err(|_| failed())??;
                let action = Arc::new(action);
                let state = service.inspect(name, ctx, action.clone()).await?;
                let mut preview = input.as_object().cloned().ok_or_else(bad_input)?;
                preview.insert("target".into(), state.visible.clone());
                let git = service.git_review(&action, &state, ctx).await?;
                if let Some(review) = &git {
                    preview.insert("integration".into(), json!(review));
                }
                let summary = action.summary(&state);
                let (tool, arguments, owner, session, root) = (
                    name.to_owned(),
                    input.clone(),
                    ctx.user_id.clone(),
                    ctx.session_id.clone(),
                    ctx.project_root.clone(),
                );
                let state = Arc::new(state);
                let git = git.map(Arc::new);
                let effect: ToolDelegate = Arc::new(move |requested, args, ctx, _permit| {
                    let exact = requested == tool
                        && *args == arguments
                        && ctx.user_id == owner
                        && ctx.session_id == session
                        && ctx.project_root == root;
                    let service = service.clone();
                    let action = action.clone();
                    let ctx = ctx.clone();
                    let state = state.clone();
                    let git = git.clone();
                    let tool = tool.clone();
                    Box::pin(async move {
                        if !exact || ctx.cancellation.is_cancelled() {
                            return Ok(changed());
                        }
                        let result = if let Some(git) = git {
                            service.execute_git(&tool, &ctx, action, state, git).await
                        } else {
                            service.commit(tool, ctx, action, state).await
                        };
                        Ok(result.unwrap_or_else(|e| e))
                    })
                });
                Ok(ReviewedAction {
                    summary,
                    preview,
                    effect,
                })
            })
        })
    }
}
