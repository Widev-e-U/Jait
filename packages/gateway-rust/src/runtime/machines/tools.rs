//! Only the owner API can enroll a machine or change privileged grants.
//! Agents see status, named tasks and a separate, individually reviewed shell.
use super::*;
use crate::security::consent_executor::{
    ActionReviewer, ExecutionOrigin, ReviewedAction, ToolDelegate, ToolResult,
};
use serde::Deserialize;

pub(crate) use crate::tools::tool_names::MACHINE_TOOLS as NAMES;

pub(crate) fn definitions() -> Vec<Value> {
    let mut list = Vec::new();
    for (name, title, description, risk, level, required) in [
        (
            "machine.list",
            "Agent machines",
            "List this project's enrolled machines, approved task names, readiness, reservations and recent job outcomes. Use Network → Machines for setup.",
            "low",
            "none",
            vec![],
        ),
        (
            "machine.doctor",
            "Check machine health",
            "Refresh resource, dependency, checkout and service health for one enrolled project machine. Does not authorize a restart.",
            "high",
            "once",
            vec!["machineId"],
        ),
        (
            "machine.run",
            "Run an approved machine task",
            "Run an exact owner-approved task on an eligible machine for this project. Omit machineId for resource-aware placement. Uses the existing checkout on that machine. Pin revision for committed work. Never retry an interrupted job without checking its effects.",
            "high",
            "once",
            vec!["task"],
        ),
        (
            "machine.exec",
            "Review a machine command",
            "Request one command in a specific project machine's workspace. Requires individual approval. No saved admin password is available to this shell. Never include a secret.",
            "high",
            "always",
            vec!["machineId", "command"],
        ),
    ] {
        let mut properties = json!({});
        if name != "machine.list" {
            properties["machineId"] =
                json!({"type":"string","description":"The id from machine.list."});
        }
        if name == "machine.run" {
            properties["task"] =
                json!({"type":"string","description":"An approved task name from machine.list."});
        }
        if name == "machine.exec" {
            properties["command"] = json!({"type":"string","minLength":1,"maxLength":4096});
        }
        if matches!(name, "machine.run" | "machine.exec") {
            properties["revision"] = json!({"type":"string","description":"Require an exact full Git commit ID on that machine."});
            properties["yieldTimeMs"] = json!({"type":"integer","minimum":0,"maximum":30000,"description":"Return a tracked execution after this many milliseconds. Default 10000. Jait reports completion."});
        }
        list.push(json!({"name":name,"displayName":title,"description":description,"page":"network",
            "source":"builtin","category":"network","tier":"standard","risk":risk,"defaultConsentLevel":level,
            "parameters":{"type":"object","additionalProperties":false,"required":required,"properties":properties}}));
    }
    list
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Work {
    machine_id: Option<String>,
    task: Option<String>,
    command: Option<String>,
    revision: Option<String>,
    yield_time_ms: Option<u64>,
}

fn fail(msg: &str) -> ToolResult {
    ToolResult::message(false, msg)
}

impl Machines {
    async fn project(
        &self,
        ctx: &ToolExecutionContext,
        tool: &str,
    ) -> Result<String, &'static str> {
        if !matches!(
            ctx.origin,
            ExecutionOrigin::User | ExecutionOrigin::Agent | ExecutionOrigin::Mcp
        ) || ctx.session_id.starts_with("channel:")
            || ctx.user_id.is_empty()
            || ctx.session_id.is_empty()
            || !ctx.project_root.is_absolute()
        {
            return Err(BLOCKED);
        }
        let tool = tool.to_owned();
        let (owner, id, root) = (
            ctx.user_id.clone(),
            ctx.session_id.clone(),
            ctx.project_root.clone(),
        );
        self.auth
            .with_database(move |db| {
                let disabled = crate::services::users::UserService::new(db)
                    .get_disabled_tools(&owner)?
                    .into_iter()
                    .collect();
                if crate::tools::remote_executor::disabled("terminal.run", &disabled)
                    || crate::tools::remote_executor::disabled(&tool, &disabled)
                {
                    return Ok(None);
                }
                let Some(s) = SessionService::new(db).get(&id, Some(&owner))? else {
                    return Ok(None);
                };
                if s.user_id.as_ref() != Some(&owner)
                    || s.status.as_deref() != Some("active")
                    || !s.allows_local_execution(db, &owner)?
                    || s.project_path.as_deref() != root.to_str()
                    || !ProjectSourceRestrictions::load(db, &owner)?.is_empty()
                {
                    return Ok(None);
                }
                let Some(project) = s.project_id else {
                    return Ok(None);
                };
                Ok(
                    (store::project_root(db, &owner, &project)? == s.project_path)
                        .then_some(project),
                )
            })
            .await
            .map_err(|_| FAILED)?
            .ok_or("Select an active project you own to use agent machines.")
    }

    pub(crate) async fn query(
        &self,
        name: &str,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Result<Value, &'static str> {
        let project = self.project(ctx, name).await?;
        let fields = input.as_object().ok_or(BLOCKED)?;
        match name {
            "machine.list" if fields.is_empty() => {}
            "machine.doctor" if fields.len() == 1 => {
                let id = input["machineId"].as_str().ok_or(UNAVAILABLE)?;
                let m = self.get(&ctx.user_id, id).await?;
                if m.config.project_id != project
                    || Some(m.project_root.as_str()) != ctx.project_root.to_str()
                {
                    return Err(BLOCKED);
                }
                self.check(&ctx.user_id, m, Some(&ctx.session_id), true)
                    .await?;
            }
            _ => return Err("Use the reviewed machine action."),
        }
        let data = self.overview(ctx.user_id.clone(), Some(project)).await?;
        let message = if data["machines"].as_array().is_some_and(Vec::is_empty) {
            "No machines enrolled for this project. Use Network → Machines."
        } else {
            "Project machines and recent jobs."
        };
        Ok(json!({"ok":true,"message":message,"data":data}))
    }

    pub(crate) fn reviewer(&self) -> ActionReviewer {
        let service = self.clone();
        Arc::new(move |name, input, ctx| {
            let service = service.clone();
            Box::pin(async move { service.review(name, input, ctx).await.map_err(fail) })
        })
    }

    async fn review(
        &self,
        name: &str,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Result<ReviewedAction, &'static str> {
        let project = self.project(ctx, name).await?;
        let work: Work =
            serde_json::from_value(input.clone()).map_err(|_| "Invalid machine request.")?;
        let wait = work.yield_time_ms.unwrap_or(10_000);
        if wait > 30_000
            || work
                .revision
                .as_deref()
                .is_some_and(|s| !machines::valid_revision(s))
            || work
                .machine_id
                .as_deref()
                .is_some_and(|v| !machines::label(v, 64))
            || match name {
                "machine.run" => {
                    work.task.as_deref().is_none_or(|v| !machines::label(v, 48))
                        || work.command.is_some()
                }
                "machine.exec" => {
                    work.machine_id.is_none()
                        || work.task.is_some()
                        || work
                            .command
                            .as_deref()
                            .is_none_or(|v| !machines::valid_command(v))
                }
                _ => true,
            }
        {
            return Err("Select a task or request one command on a specific machine.");
        }
        let (owner, p) = (ctx.user_id.clone(), project.clone());
        let candidates = self
            .auth
            .with_database(move |db| store::list(db, &owner, Some(&p)))
            .await
            .map_err(|_| FAILED)?;
        let mut pins = Vec::new();
        let mut targets = Vec::new();
        let mut reviewed = None;
        for m in candidates {
            if work.machine_id.as_ref().is_some_and(|id| id != &m.id)
                || ctx.project_root.to_str() != Some(&m.project_root)
                || !m.config.policy.enabled
            {
                continue;
            }
            let command = match (&work.task, &work.command) {
                (Some(task), None) => {
                    let Some(task) = m.task(task) else {
                        continue;
                    };
                    if !crate::security::consent_executor::machine_routine_allowed(&task.command) {
                        continue;
                    }
                    task.command.clone()
                }
                (None, Some(command)) if m.config.policy.allow_commands => {
                    reviewed = Some((m.version.clone(), command.clone()));
                    command.clone()
                }
                _ => continue,
            };
            let tool = if work.command.is_some() {
                "machine.exec"
            } else {
                "machine.run"
            };
            if let Ok(d) = self
                .dispatch(&ctx.user_id, &m, tool, Some(&ctx.session_id), None)
                .await
            {
                pins.push((m.version, d.check));
                targets.push(json!({"name":m.config.name,"machineId":m.id,"directory":m.config.directory,
                    "destination":m.config.target.resource(),"command":command,"isolated":m.config.policy.isolated}));
            }
        }
        if pins.is_empty() {
            return Err(
                "No connected machine permits this task in the current project. Check Network → Machines.",
            );
        }
        let mut preview = input.as_object().ok_or(BLOCKED)?.clone();
        let summary = if targets.len() == 1 {
            format!(
                "Run {} on {}",
                work.task.as_deref().unwrap_or("one command"),
                targets[0]["name"].as_str().unwrap_or_default()
            )
        } else {
            format!(
                "Choose one of {} approved machines for {}",
                targets.len(),
                work.task.as_deref().unwrap_or("this task")
            )
        };
        preview.insert("machines".into(), json!(targets));
        let expected = (
            ctx.action_id.clone(),
            ctx.user_id.clone(),
            ctx.session_id.clone(),
            name.to_owned(),
            input.clone(),
        );
        let service = self.clone();
        let effect: ToolDelegate = Arc::new(move |name, input, ctx, permit| {
            let matched = ctx.action_id == expected.0
                && ctx.user_id == expected.1
                && ctx.session_id == expected.2
                && name == expected.3
                && input == &expected.4
                && !ctx.cancellation.is_cancelled();
            let req = store::Request {
                owner: ctx.user_id.clone(),
                project: project.clone(),
                session: ctx.session_id.clone(),
                root: ctx.project_root.to_string_lossy().to_string(),
                id: work.machine_id.clone(),
                task: work.task.clone(),
                revision: work.revision.as_ref().map(|s| s.to_ascii_lowercase()),
                reviewed: reviewed.clone(),
                versions: pins.iter().map(|(v, _)| v.clone()).collect(),
            };
            let (service, pins) = (service.clone(), pins.clone());
            Box::pin(async move {
                if !matched || permit.authority.is_none() {
                    return Ok(fail(BLOCKED));
                }
                Ok(service
                    .run(ctx, permit, req, pins, wait)
                    .await
                    .unwrap_or_else(fail))
            })
        });
        Ok(ReviewedAction {
            summary,
            preview,
            effect,
        })
    }
}
