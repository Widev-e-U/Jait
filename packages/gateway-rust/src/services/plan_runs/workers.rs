//! Resolve saved workers while the run is being admitted. The frozen role,
//! prompt and admitted task tools belong to that run. Re-check the saved selection
//! and provider before dispatching or resuming any external effect.
use super::{CreateRun, NativeWorker, TextTask, issue, valid_model, valid_task_id};
use crate::providers::registry::ProviderRegistry;
pub(crate) use crate::providers::registry::supervised_launch as launch;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

fn saved(db: &Connection, owner: &str, id: &str) -> rusqlite::Result<Result<NativeWorker, String>> {
    let data: Option<String> = db
        .query_row(
            "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
            params![id, owner],
            |r| r.get(0),
        )
        .optional()?;
    let Some(data) = data else {
        return Ok(Err("not found among your saved agents".into()));
    };
    let invalid = "its saved profile is invalid";
    let Some(profile) = serde_json::from_str::<Value>(&data)
        .ok()
        .and_then(|v| crate::tools::persona_agents::parse_profile(&v).ok())
        .filter(|p| p["id"] == id)
    else {
        return Ok(Err(invalid.into()));
    };
    if profile["paused"] != false {
        let name = profile["name"].as_str().unwrap_or(id);
        return Ok(Err(format!(
            "{name} is paused; resume the agent before running the plan"
        )));
    }
    let text = |field: &str| {
        profile[field]
            .as_str()
            .map(crate::text::js_trim)
            .unwrap_or_default()
    };
    let name = if text("name").is_empty() {
        id
    } else {
        text("name")
    };
    let model = profile["model"]
        .as_str()
        .map(crate::text::js_trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if model.as_deref().is_some_and(|s| !valid_model(s)) {
        return Ok(Err(invalid.into()));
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
        _ => return Ok(Err(invalid.into())),
    };
    Ok(Ok(NativeWorker::Agent {
        agent_id: id.into(),
        name: Some(name.into()),
        role: Some(text("role").into()),
        persona: Some(profile["persona"].as_str().unwrap_or_default().into()),
        allowed_tools: Some(Vec::new()),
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
        let Self::Agent {
            agent_id,
            name,
            role,
            persona,
            base,
            ..
        } = self
        else {
            return Ok(true);
        };
        // Older snapshots include the former profile tool list. The admitted task
        // still carries the effective tool list that was approved for this run.
        Ok(matches!(
            saved(db, owner, agent_id)?,
            Ok(Self::Agent {
                name: current_name,
                role: current_role,
                persona: current_persona,
                base: current_base,
                ..
            }) if &current_name == name
                && &current_role == role
                && &current_persona == persona
                && &current_base == base
        ))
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
            let worker = match saved(db, owner, agent_id)? {
                Ok(worker) => worker,
                Err(reason) => return Ok(Err(error(&format!("agent {agent_id}: {reason}")))),
            };
            self.tools = Some(self.effective_tools());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_agent_admission_checks_owner_profile_and_provider_before_dispatch() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let profile = json!({
            "id": "agent-1", "name": "\u{feff}Rita\u{a0}", "role": " Reviewer ",
            "persona": "Thorough and terse.", "avatar": "Nova", "providerId": "jait",
            "model": " gemma4:e4b\u{feff}", "repositoryIds": [], "skillIds": [],
            "allowedTools": ["file.read"], "requiresApproval": true, "paused": false,
            "schedule": {"kind": "adaptive", "rules": ""}, "notificationChannels": [],
            "notificationEvents": []
        });
        db.execute(
            "INSERT INTO persona_agents (id, user_id, data, updated_at) VALUES ('agent-1', 'owner', ?1, 'old')",
            [profile.to_string()],
        ).unwrap();
        let draft = json!({
            "id": "verify", "title": "Verify", "worker": {"kind": "agent", "agentId": "agent-1"},
            "resources": {"reads": ["out"], "writes": ["out/result"]},
            "tools": ["file.read", "file.list"],
            "verification": [{"id": "output", "label": "Output", "check": {"kind": "artifact", "path": "out/result"}}]
        });
        let registry = ProviderRegistry::default();
        let admit = |owner: &str| {
            let Ok((mut task, _)) = super::super::parse_task(&draft, 0) else {
                panic!("invalid saved-agent task fixture");
            };
            task.resolve(&db, owner, &registry).unwrap().map(|()| task)
        };
        let Ok(resolved) = admit("owner") else {
            panic!("owner's native profile should resolve");
        };
        let snapshot = json!(resolved.worker);
        assert_eq!(snapshot["agentId"], "agent-1");
        assert_eq!(snapshot["name"], "Rita");
        assert_eq!(snapshot["role"], "Reviewer");
        assert_eq!(snapshot["persona"], "Thorough and terse.");
        assert_eq!(snapshot["allowedTools"], json!([]));
        assert_eq!(snapshot["base"]["kind"], "jait");
        assert_eq!(snapshot["base"]["model"], "gemma4:e4b");
        assert_eq!(resolved.tools.unwrap(), ["file.read", "file.list"]);
        assert!(resolved.worker.live(&db, "owner").unwrap());
        let Err(CreateRun::Invalid(issues)) = admit("other-user") else {
            panic!("a different owner must be refused");
        };
        assert_eq!(issues[0]["code"], "agent_unavailable");
        assert_eq!(
            issues[0]["message"],
            "agent agent-1: not found among your saved agents"
        );

        for (field, value, error) in [
            ("persona", json!("Edited prompt"), None),
            (
                "paused",
                json!(true),
                Some(
                    "agent agent-1: \u{feff}Rita\u{a0} is paused; resume the agent before running the plan",
                ),
            ),
            (
                "role",
                json!(["invalid"]),
                Some("agent agent-1: its saved profile is invalid"),
            ),
            (
                "providerId",
                json!("unregistered-provider"),
                Some("This account has no supervised local ACP worker for that selection."),
            ),
        ] {
            let mut changed = profile.clone();
            changed[field] = value;
            db.execute(
                "UPDATE persona_agents SET data=?1 WHERE id='agent-1'",
                [changed.to_string()],
            )
            .unwrap();
            assert!(!resolved.worker.live(&db, "owner").unwrap(), "{field}");
            let current = admit("owner");
            if let Some(message) = error {
                let Err(CreateRun::Invalid(issues)) = current else {
                    panic!("{field} must prevent dispatch");
                };
                assert_eq!(issues[0]["code"], "agent_unavailable");
                assert_eq!(issues[0]["message"], message);
            } else {
                let Ok(current) = current else {
                    panic!("the edited profile should resolve for a new run");
                };
                assert_eq!(json!(current.worker)["persona"], "Edited prompt");
            }
        }

        use crate::providers::{
            acp_adapter::{AcpAdapter, AcpDefinition},
            acp_provider::AcpProviderConfig,
        };
        let register = |node: Option<&str>| {
            registry.register(std::sync::Arc::new(AcpAdapter::new(AcpDefinition {
                config: AcpProviderConfig {
                    id: "claude-code".into(),
                    command: "fixture-admission-only".into(),
                    args: vec![],
                    provider_type: "claude-code".into(),
                    execution_node_id: node.map(str::to_owned),
                },
                modes: vec!["supervised".into()],
                env: vec![],
                name: "Admission fixture".into(),
                description: String::new(),
                availability_command: None,
                auth_enabled: false,
                registry: serde_json::Value::Null,
            })));
        };
        let mut acp_profile = profile;
        acp_profile
            .as_object_mut()
            .unwrap()
            .remove("requiresApproval");
        acp_profile["name"] = json!("\u{feff} ");
        acp_profile["role"] = json!(" Reviewer ");
        acp_profile["providerId"] = json!("claude-code");
        acp_profile["model"] = Value::Null;
        db.execute(
            "UPDATE persona_agents SET data=?1 WHERE id='agent-1'",
            [acp_profile.to_string()],
        )
        .unwrap();
        register(Some("paired-device"));
        assert!(matches!(admit("owner"), Err(CreateRun::Invalid(_))));
        register(None);
        let Ok(resolved) = admit("owner") else {
            panic!("the owner's eligible local ACP selection should resolve");
        };
        let snapshot = json!(resolved.worker);
        assert_eq!(snapshot["name"], "agent-1");
        assert_eq!(snapshot["role"], "Reviewer");
        assert_eq!(
            snapshot["base"],
            json!({"kind":"acp","providerId":"claude-code"})
        );
        assert!(resolved.provider_stamp.is_some());
        assert_eq!(resolved.tools, Some(vec![]));
    }
}

#[cfg(test)]
#[path = "worker_reference_tests.rs"]
mod worker_reference_tests;
