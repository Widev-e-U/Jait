//! A local provider's project tools are scoped to one admitted assignment.
//! Do not reconstruct this binding from a request, a serialized turn or a thread title.
use super::*;
use crate::services::{input_requests::QuestionResume, team_handoff_authority};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Assignment {
    pub delivery_id: Option<String>,
    pub criteria: Vec<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AssignedCheck {
    owner: String,
    agent: String,
    thread: String,
    provider: String,
    workspace: String,
    project: String,
    root: String,
    room: String,
    revision: u64,
    assignment: Assignment,
    consent_source: Option<String>,
}

impl ScheduledAdmission {
    pub(crate) fn assigned_check(&self) -> Option<Arc<AssignedCheck>> {
        let project = self.project()?;
        let work = self.workspace.as_ref()?;
        let (room, revision) = project.scope()?;
        let assignment = project.assigned_tools.clone()?;
        if self.snapshot.provider_id == "jait" || !std::path::Path::new(&work.path).is_absolute() {
            return None;
        }
        Some(Arc::new(AssignedCheck {
            owner: self.snapshot.user_id.clone(),
            agent: self.snapshot.agent_id.clone(),
            thread: work.thread.clone(),
            provider: self.snapshot.provider_id.clone(),
            workspace: work.path.clone(),
            project: project.project.clone(),
            root: project.root.clone(),
            room: room.to_owned(),
            revision,
            assignment,
            consent_source: project.consent_source.clone(),
        }))
    }
}

impl AssignedCheck {
    fn matches_grant(&self, grant: &team_handoff_authority::ThreadHandoff) -> bool {
        grant.self_check
            && grant.allowed_tools.is_none()
            && grant.requires_supervision() == self.consent_source.is_none()
            && grant.consent_session_id
                == self
                    .consent_source
                    .as_ref()
                    .unwrap_or(&self.thread)
                    .as_str()
    }

    pub(crate) fn matches_turn(&self, scope: &QuestionResume) -> bool {
        use crate::providers::contracts::RuntimeMode;
        let selection = &scope.selection;
        scope.project_id.as_ref() == Some(&self.project)
            && scope.project_root == self.workspace
            && selection.provider.as_ref() == Some(&self.provider)
            && selection.terminal_node.is_none()
            && !selection.operator_acp
            && !selection.plan_mode
            && !selection.ask_mode
            && selection.persona.id().is_none()
            && selection
                .handoff
                .as_ref()
                .is_some_and(|g| self.matches_grant(g))
            && selection.runtime_mode
                == Some(if self.consent_source.is_some() {
                    RuntimeMode::FullAccess
                } else {
                    RuntimeMode::Supervised
                })
    }

    /// Check the live owner, thread, grant and milestone, including after a consent wait.
    /// Ignore progress notes, which the worker can update during an otherwise valid turn.
    pub(crate) fn current(
        &self,
        db: &Connection,
        owner: &str,
        session: &str,
    ) -> rusqlite::Result<bool> {
        if owner != self.owner || AgentControlService::new(db, &String::new).is_halted(owner)? {
            return Ok(false);
        }
        let profile: Option<String> = db.query_row(
            "SELECT a.data FROM agent_threads t
             JOIN sessions s ON s.id=t.session_id AND s.user_id=t.user_id AND s.status='active'
             JOIN persona_agents a ON a.id=t.persona_agent_id AND a.user_id=t.user_id
             WHERE t.id=?1 AND t.user_id=?2 AND t.session_id=?3 AND t.persona_agent_id=?4
               AND t.kind='delivery' AND t.status='running' AND t.provider_id=?5
               AND t.working_directory=?6 AND s.project_path=?6 AND s.project_id=?7
               AND t.execution_node_id IS NULL AND t.runtime_mode=?8
               AND NOT EXISTS (SELECT 1 FROM team_room_deliveries WHERE session_id=t.id)
               AND NOT EXISTS (SELECT 1 FROM team_room_deliveries d JOIN team_rooms r ON r.id=d.room_id
                    WHERE r.user_id=t.user_id AND d.agent_id=t.persona_agent_id AND d.status IN ('queued','running'))",
            params![self.thread,owner,session,self.agent,self.provider,self.workspace,self.project,
                if self.consent_source.is_some() {"full-access"} else {"supervised"}],
            |r| r.get(0),
        ).optional()?;
        let Some(profile) = profile.and_then(|raw| serde_json::from_str::<Value>(&raw).ok()) else {
            return Ok(false);
        };
        if profile["paused"] == true
            || profile["providerId"] != self.provider
            || !team_handoff_authority::for_thread(db, owner, &self.thread)?
                .is_some_and(|grant| self.matches_grant(&grant))
        {
            return Ok(false);
        }
        let Some(active) = project::project_check(db, owner, &self.agent, &profile)? else {
            return Ok(false);
        };
        Ok(active.project == self.project
            && active.root == self.root
            && active.scope() == Some((self.room.as_str(), self.revision))
            && active.assigned_tools.as_ref() == Some(&self.assignment)
            && active.consent_source == self.consent_source)
    }
}
