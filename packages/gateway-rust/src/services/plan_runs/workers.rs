//! Resolve saved workers while the run is being admitted. The frozen role,
//! prompt and tool subset belong to that run. Re-check the saved selection
//! and provider before dispatching or resuming any external effect.
use super::{CreateRun, NativeWorker, TextTask, issue, valid_model, valid_task_id};
use crate::providers::registry::ProviderRegistry;
pub(crate) use crate::providers::registry::supervised_launch as launch;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

fn saved(db: &Connection, owner: &str, id: &str) -> rusqlite::Result<Option<NativeWorker>> {
    let data: Option<String> = db
        .query_row(
            "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
            params![id, owner],
            |r| r.get(0),
        )
        .optional()?;
    let Some(profile) = data
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| crate::tools::persona_agents::parse_profile(&v).ok())
        .filter(|p| p["id"] == id && p["paused"] == false)
    else {
        return Ok(None);
    };
    let text = |field: &str| profile[field].as_str().map(str::trim).unwrap_or_default();
    let name = if text("name").is_empty() {
        id
    } else {
        text("name")
    };
    let model = profile["model"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if model.as_deref().is_some_and(|s| !valid_model(s)) {
        return Ok(None);
    }
    let base = match profile["providerId"].as_str() {
        Some("jait") => NativeWorker::Jait {
            model,
            backend: None,
        },
        Some(id) if valid_task_id(id) => NativeWorker::Acp {
            provider_id: id.into(),
            model,
        },
        _ => return Ok(None),
    };
    let allowed_tools = profile["allowedTools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.as_str().map(str::to_owned))
        .collect();
    Ok(Some(NativeWorker::Agent {
        agent_id: id.into(),
        name: Some(name.into()),
        role: Some(text("role").into()),
        persona: Some(profile["persona"].as_str().unwrap_or_default().into()),
        allowed_tools: Some(allowed_tools),
        base: Some(Box::new(base)),
    }))
}

impl NativeWorker {
    pub(crate) fn selection(&self) -> &Self {
        match self {
            Self::Agent {
                base: Some(base), ..
            } => base,
            _ => self,
        }
    }
    pub(crate) fn instructions(&self) -> String {
        match self {
            Self::Agent {
                name: Some(name),
                role: Some(role),
                persona: Some(persona),
                ..
            } => format!(
                "Your saved agent profile is {name}. Role: {role}\n{persona}\nFollow the task's verification and tool restrictions.\n"
            ),
            _ => String::new(),
        }
    }
    pub(crate) fn live(&self, db: &Connection, owner: &str) -> rusqlite::Result<bool> {
        let Self::Agent { agent_id, .. } = self else {
            return Ok(true);
        };
        Ok(saved(db, owner, agent_id)?.as_ref() == Some(self))
    }
}

impl TextTask {
    fn effective_tools(&self) -> Vec<String> {
        self.tools.clone().unwrap_or_else(|| {
            let mut tools = Vec::new();
            if self.claims.has_files() {
                tools.extend(["file.read".to_string(), "file.list".to_string()]);
            }
            if self.claims.has_writes() {
                tools.extend(["file.write".to_string(), "file.patch".to_string()]);
            }
            tools
        })
    }

    pub(super) fn resolve(
        &mut self,
        db: &Connection,
        owner: &str,
        registry: &ProviderRegistry,
    ) -> rusqlite::Result<Result<(), CreateRun>> {
        let error =
            |why: &str| CreateRun::Invalid(vec![issue("agent_unavailable", Some(&self.id), why)]);
        if let NativeWorker::Agent { agent_id, .. } = &self.worker {
            let Some(worker) = saved(db, owner, agent_id)? else {
                return Ok(Err(error("The saved agent is missing, paused or invalid.")));
            };
            if let NativeWorker::Agent {
                allowed_tools: Some(allowed),
                ..
            } = &worker
            {
                let mut tools = self.effective_tools();
                if !allowed.is_empty() {
                    tools.retain(|name| allowed.contains(name));
                }
                self.tools = Some(tools);
            }
            self.worker = worker;
        }
        if let NativeWorker::Acp { provider_id, .. } = self.worker.selection() {
            if !self.claims.has_writes() {
                return Ok(Err(CreateRun::Invalid(vec![issue(
                    "invalid_worker",
                    Some(&self.id),
                    "ACP tasks need declared filesystem writes.",
                )])));
            }
            // Legacy text-only runs have no required checks to verify a branch.
            if !self.verification.iter().any(|g| g.id.is_some()) {
                return Ok(Err(CreateRun::Unsupported));
            }
            let Some(provider) = launch(registry, owner, provider_id) else {
                return Ok(Err(error(
                    "This account has no supervised local ACP worker for that selection.",
                )));
            };
            self.tools = Some(vec![]);
            self.provider_stamp = Some(provider.stamp);
        }
        Ok(Ok(()))
    }
}

/// A chat's run-start consent binds the same resolved workers that admission
/// will store. Only public identity and the narrowed tool list reach the preview.
pub(crate) fn review(
    db: &Connection,
    owner: &str,
    tasks: &[Value],
    registry: &ProviderRegistry,
) -> Option<(Value, Value)> {
    let (_, parsed) = super::parse_plan_tasks(tasks).ok()?;
    let mut visible = vec![];
    let mut hidden = vec![];
    for (mut task, _) in parsed {
        task.resolve(db, owner, registry).ok()?.ok()?;
        if matches!(
            task.worker,
            NativeWorker::Agent { .. } | NativeWorker::Acp { .. }
        ) {
            let mut view =
                json!({"taskId":task.id,"worker":task.worker.selection(),"tools":task.tools});
            if let NativeWorker::Agent { agent_id, name, .. } = &task.worker {
                view["agentId"] = json!(agent_id);
                view["name"] = json!(name);
            }
            visible.push(view);
            hidden.push(json!([task.worker, task.provider_stamp]));
        }
    }
    Some((json!(visible), json!(hidden)))
}
