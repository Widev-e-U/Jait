use super::{
    PlanTools, ToolExecutionContext, ToolResult, bad_input, changed, draft::Draft, failed, id,
    missing, only, refused, success,
};
use crate::{
    services::{
        agent_control::DEFAULT_HALTED_MESSAGE,
        plan_runs::{CancelRun, CreateRun, InspectionDecision, PlanRunStore, ResumeRun},
        plans::{CreatePlan, PlanService},
        repositories::{RepositoryRecord, RepositoryService},
        users::UserService,
    },
    text::js_trim,
};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(super) enum Action {
    Draft(Draft),
    Start {
        plan: String,
        workers: u8,
    },
    Cancel {
        run: String,
        reason: String,
    },
    Resume {
        run: String,
        decisions: Vec<InspectionDecision>,
    },
    Apply {
        run: String,
        partial: bool,
        cleanup: bool,
    },
    Cleanup {
        run: String,
        delete: bool,
    },
}

impl Action {
    pub fn parse(name: &str, input: &Value) -> Result<Self, ToolResult> {
        let run = || id(&input["runId"], 200);
        let flag = |name: &str, default: bool| match input.get(name) {
            None => Ok(default),
            Some(value) => value.as_bool().ok_or_else(bad_input),
        };
        Ok(match name {
            "plan.create" => Self::Draft(Draft::parse(input)?),
            "plan.run.start" => {
                only(input, &["planId", "maxWorkers"])?;
                let workers = match input.get("maxWorkers") {
                    None => 2,
                    Some(n) => n
                        .as_f64()
                        .filter(|n| n.fract() == 0.0 && (1.0..=8.0).contains(n))
                        .ok_or_else(bad_input)? as u8,
                };
                Self::Start {
                    plan: id(&input["planId"], 200)?,
                    workers,
                }
            }
            "plan.run.cancel" => {
                only(input, &["runId", "reason"])?;
                let reason = match input.get("reason") {
                    None => "cancelled from chat",
                    Some(r) => js_trim(r.as_str().ok_or_else(bad_input)?),
                };
                if !(1..=500).contains(&reason.encode_utf16().count()) {
                    return Err(bad_input());
                }
                Self::Cancel {
                    run: run()?,
                    reason: reason.into(),
                }
            }
            "plan.run.resume" => {
                only(input, &["runId", "decisions"])?;
                let decisions: Vec<InspectionDecision> = match input.get("decisions") {
                    None => vec![],
                    Some(v) => serde_json::from_value(v.clone()).map_err(|_| bad_input())?,
                };
                if decisions.len() > 200 || !decisions.iter().all(InspectionDecision::valid) {
                    return Err(bad_input());
                }
                Self::Resume {
                    run: run()?,
                    decisions,
                }
            }
            "plan.run.apply" => {
                only(input, &["runId", "allowPartial", "cleanup"])?;
                Self::Apply {
                    run: run()?,
                    partial: flag("allowPartial", false)?,
                    cleanup: flag("cleanup", true)?,
                }
            }
            "plan.run.cleanup" => {
                only(input, &["runId", "deleteMergedBranches"])?;
                Self::Cleanup {
                    run: run()?,
                    delete: flag("deleteMergedBranches", false)?,
                }
            }
            _ => return Err(bad_input()),
        })
    }

    pub fn summary(&self, state: &State) -> String {
        let title = state.visible["title"].as_str().unwrap_or_default();
        match self {
            Self::Draft(_) => format!("Save {title} as a draft for task approval"),
            Self::Start { workers, .. } => {
                format!("Start approved plan {title} with up to {workers} workers")
            }
            Self::Resume { .. } => format!("Resume {title} with the reviewed decisions"),
            Self::Cancel { .. } => format!("Stop plan run {title}"),
            Self::Apply { partial: true, .. } => {
                format!("Apply the review branch for {title}, including partial results")
            }
            Self::Apply { .. } => format!("Apply the review branch for {title}"),
            Self::Cleanup { delete: true, .. } => {
                format!("Remove clean worktrees and merged workflow branches for {title}")
            }
            Self::Cleanup { .. } => format!("Remove clean worktrees for {title}"),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct State {
    pub(super) visible: Value,
    digest: [u8; 32],
}

fn owned(repo: Option<RepositoryRecord>, owner: &str) -> Result<RepositoryRecord, ToolResult> {
    repo.filter(|r| r.user_id.as_deref() == Some(owner))
        .ok_or_else(|| refused("Repository not found."))
}
fn destination(repo: &RepositoryRecord) -> Value {
    json!({"repoId":repo.id,"name":repo.name,"deviceId":repo.device_id,"path":repo.local_path,"updatedAt":repo.updated_at})
}

impl PlanTools {
    pub(super) fn observe(
        &self,
        db: &Connection,
        name: &str,
        ctx: &ToolExecutionContext,
        action: &Action,
    ) -> Result<State, ToolResult> {
        self.authorize(db, ctx, name)?;
        let owner = &ctx.user_id;
        let repos = RepositoryService::new(db);
        let mut hidden = Value::Null;
        let mut visible = match action {
            Action::Draft(draft) => {
                let repo = owned(
                    match &draft.repo {
                        Some(key) => repos.get(key),
                        None => repos.find_by_path(
                            ctx.project_root.to_str().ok_or_else(bad_input)?,
                            Some(owner),
                        ),
                    }
                    .map_err(|_| failed())?,
                    owner,
                )?;
                json!({"repository":destination(&repo),"title":draft.title,"tasks":draft.tasks,"order":draft.order})
            }
            Action::Start { plan, .. } => {
                let plan = PlanService::new(db)
                    .get(plan)
                    .map_err(|_| failed())?
                    .filter(|p| p.user_id.as_deref() == Some(owner))
                    .ok_or_else(|| refused("Plan not found."))?;
                let repo = owned(repos.get(&plan.repo_id).map_err(|_| failed())?, owner)?;
                if plan.tasks.is_empty() || plan.tasks.iter().any(|t| t["status"] != "approved") {
                    return Err(refused(
                        "Approve every task in the Plan view before starting a run.",
                    ));
                }
                let worker = self.routes.worker.as_ref().ok_or_else(failed)?;
                let (visible, stamp) = crate::services::plan_runs::workers::review(
                    db,
                    owner,
                    &plan.tasks,
                    &worker.providers,
                )
                .ok_or_else(|| {
                    refused("A task or saved worker cannot run with these permissions.")
                })?;
                hidden = stamp;
                let mut preview = json!({"repository":destination(&repo),"planId":plan.id,"title":plan.title,"tasks":plan.tasks,"updatedAt":plan.updated_at});
                if visible.as_array().is_some_and(|a| !a.is_empty()) {
                    preview["resolvedWorkers"] = visible;
                }
                preview
            }
            Action::Cancel { run, .. }
            | Action::Resume { run, .. }
            | Action::Apply { run, .. }
            | Action::Cleanup { run, .. } => {
                let view = PlanRunStore(db)
                    .get(owner, run)
                    .map_err(|_| failed())?
                    .ok_or_else(missing)?;
                let (repo_id,definition):(Option<String>,String)=db.query_row(
                    "SELECT repo_id,definition FROM orchestration_runs WHERE user_id=?1 AND id=?2",
                    params![owner,run],|r|Ok((r.get(0)?,r.get(1)?))).map_err(|_|failed())?;
                let status = view["status"].as_str().ok_or_else(failed)?;
                let mut target = json!({"runId":run,"title":view["title"],"planId":view["planId"],"status":status,"paused":view["paused"],"updatedAt":view["updatedAt"]});
                // Cancellation must remain possible if a checkout was removed.
                if !matches!(action, Action::Cancel { .. }) {
                    let repo = owned(
                        repos
                            .get(repo_id.as_deref().ok_or_else(missing)?)
                            .map_err(|_| failed())?,
                        owner,
                    )?;
                    target["repository"] = destination(&repo);
                }
                if matches!(action, Action::Apply { .. } | Action::Cleanup { .. }) {
                    use crate::routes::plan_runs::IntegrationAdmission;
                    let partial = !matches!(action, Action::Apply { partial: false, .. });
                    match self
                        .routes
                        .authorize_integration(db, owner, run, partial)
                        .map_err(|_| failed())?
                    {
                        IntegrationAdmission::Ready(path)
                            if path.to_str() == target["repository"]["path"].as_str() => {}
                        IntegrationAdmission::Ready(_) => return Err(changed()),
                        IntegrationAdmission::Unknown => return Err(missing()),
                        IntegrationAdmission::Refused(reason) => return Err(refused(reason)),
                    }
                }
                hidden = json!([definition, view]);
                target
            }
        };
        if matches!(action, Action::Start { .. } | Action::Resume { .. }) {
            if !self.routes.worker.as_ref().is_some_and(|w| w.accepting()) {
                return Err(refused("Plan workers are unavailable."));
            }
            let settings = UserService::new(db)
                .get_settings(owner)
                .map_err(|_| failed())?;
            visible["accountSelection"] = json!({"provider":settings.chat_provider,"backend":settings.jait_backend,"model":settings.selected_model});
            // Only a digest is retained. The model endpoint or credential must
            // not change while the user is deciding whether to dispatch.
            hidden = json!([hidden, settings.api_keys, settings.disabled_tools]);
        }
        let digest = Sha256::digest(serde_json::to_vec(&hidden).map_err(|_| failed())?).into();
        Ok(State { visible, digest })
    }

    pub(super) async fn inspect(
        &self,
        name: &str,
        ctx: &ToolExecutionContext,
        action: Arc<Action>,
    ) -> Result<State, ToolResult> {
        let (service, name, ctx) = (self.clone(), name.to_owned(), ctx.clone());
        self.routes
            .auth
            .with_database(move |db| Ok(service.observe(db, &name, &ctx, &action)))
            .await
            .map_err(|_| failed())?
    }

    pub(super) async fn commit(
        &self,
        name: String,
        ctx: ToolExecutionContext,
        action: Arc<Action>,
        expected: Arc<State>,
    ) -> Result<ToolResult, ToolResult> {
        let service = self.clone();
        self.routes
            .auth
            .with_database(move |db| Ok(service.store(db, &name, &ctx, &action, &expected)))
            .await
            .map_err(|_| failed())?
    }

    fn store(
        &self,
        db: &Connection,
        name: &str,
        ctx: &ToolExecutionContext,
        action: &Action,
        expected: &State,
    ) -> Result<ToolResult, ToolResult> {
        let tx =
            Transaction::new_unchecked(db, TransactionBehavior::Immediate).map_err(|_| failed())?;
        if self.observe(&tx, name, ctx, action)? != *expected {
            return Err(changed());
        }
        let owner = &ctx.user_id;
        let (reply, view, notify) = match action {
            Action::Draft(draft) => {
                let repo = expected.visible["repository"]["repoId"]
                    .as_str()
                    .ok_or_else(failed)?;
                let plan = PlanService::new(&tx)
                    .create(CreatePlan {
                        repo_id: repo.into(),
                        user_id: Some(owner.clone()),
                        title: draft.title.clone(),
                        tasks: Some(draft.tasks.clone()),
                    })
                    .map_err(|_| failed())?;
                if ctx.cancellation.is_cancelled() {
                    return Err(changed());
                }
                tx.commit().map_err(|_| failed())?;
                (self.events)(owner, "plan.created", json!({"plan":plan}));
                return Ok(success(
                    format!(
                        "Saved draft {} with {} proposed tasks. The owner must approve each task in the Plan view.",
                        plan.title,
                        plan.tasks.len()
                    ),
                    json!({"planId":plan.id,"repoId":plan.repo_id,"approvalRequired":true,"order":draft.order,"plan":plan}),
                ));
            }
            Action::Start { plan, workers } => match PlanRunStore::create_text_run_in(
                &tx,
                &self.routes.worker.as_ref().ok_or_else(failed)?.providers,
                owner,
                plan,
                Some(*workers),
                Some(&ctx.session_id),
            )
            .map_err(|_| failed())?
            {
                CreateRun::Created(view) => ("Plan run started", view, true),
                CreateRun::Invalid(issues) => {
                    return Err(ToolResult {
                        ok: false,
                        message: "Plan validation failed. No run started.".into(),
                        data: Some(json!({"issues":issues})),
                    });
                }
                CreateRun::Missing => return Err(refused("Plan not found.")),
                CreateRun::Full => return Err(refused("Plan run queue is full.")),
                CreateRun::Halted => return Err(refused(DEFAULT_HALTED_MESSAGE)),
                CreateRun::Unsupported => {
                    return Err(refused(
                        "The selected worker, tools or verification checks are unavailable in this queue.",
                    ));
                }
            },
            Action::Resume { run, decisions } => {
                match PlanRunStore::resume_text_run_in(&tx, owner, run, decisions)
                    .map_err(|_| failed())?
                {
                    ResumeRun::Resumed(view) => ("Plan run resumed", view, true),
                    ResumeRun::Missing => return Err(missing()),
                    ResumeRun::Halted => return Err(refused(DEFAULT_HALTED_MESSAGE)),
                    ResumeRun::Full => return Err(refused("Plan run queue is full.")),
                    ResumeRun::Unsupported => {
                        return Err(refused("This run cannot be resumed by the native queue."));
                    }
                    ResumeRun::Conflict(reason) => return Err(refused(&reason)),
                }
            }
            Action::Cancel { run, reason } => match PlanRunStore::cancel_in(
                &tx,
                owner,
                run,
                &crate::security::protocols::now_iso8601(),
                reason,
            )
            .map_err(|_| failed())?
            {
                CancelRun::Found { run, changed } => ("Plan run cancelled", run, changed),
                CancelRun::Missing => return Err(missing()),
                CancelRun::Final(_) => return Err(refused("A finished run cannot be cancelled.")),
            },
            _ => return Err(bad_input()),
        };
        let run = view["id"].as_str().ok_or_else(failed)?;
        if ctx.cancellation.is_cancelled() {
            return Err(changed());
        }
        tx.commit().map_err(|_| failed())?;
        if notify {
            (self.routes.events)(owner, run, view["planId"].as_str());
        }
        if let Some(worker) = &self.routes.worker {
            if matches!(action, Action::Cancel { .. }) {
                worker.cancel_run(owner, run);
            } else {
                worker.wake();
            }
        }
        Ok(success(reply, view))
    }
}
