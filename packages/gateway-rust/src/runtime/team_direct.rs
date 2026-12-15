//! A direct relay carries its private permissions only into the admitted turn.
//! It cannot create a team room or enter the ordinary, unscoped chat queue.
use super::super::{profile_chat_in_transaction, with_service};
use super::{Host, ResultValue, Scope, denied, error, invalid, team_root};
use crate::{
    execution::process_runner::ProcessCancellation,
    security::{consent_executor::RuntimeMode, http_auth::AuthUser},
    services::{
        agent_control::AgentControlService,
        projects::{ProjectService, local_execution_allowed},
        sessions::{SessionRecord, SessionService},
        team_chat::{PersonaAgentProfile, TeamChatService},
        team_handoff_authority::ThreadHandoff,
        users::UserService,
    },
};
use rusqlite::{Connection, OptionalExtension, Result, params};
use serde_json::{Value, json};
use std::path::PathBuf;

const UNAVAILABLE: &str = "The agent's direct chat is unavailable.";
const WRONG_PROJECT: &str = "The direct chat must be in the same project.";

pub(crate) struct DirectRelay {
    pub(crate) user: AuthUser,
    pub(crate) agent: PersonaAgentProfile,
    pub(crate) session: String,
    pub(crate) prompt: String,
    pub(crate) grant: Option<ThreadHandoff>,
    pub(crate) cancellation: ProcessCancellation,
    pub(crate) root: PathBuf,
    pub(crate) project: Option<String>,
    source: String,
    profile: String,
}

fn profile(db: &Connection, owner: &str, id: &str) -> Result<Option<String>> {
    db.query_row(
        "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
        params![id, owner],
        |r| r.get(0),
    )
    .optional()
}

impl DirectRelay {
    // Check both endpoints again after model preparation. A changed chat,
    // agent, sharing setting, project or halt invalidates the whole admission.
    pub(crate) fn valid(&self, db: &Connection) -> Result<bool> {
        let owner = &self.user.id;
        if self.cancellation.is_cancelled()
            || AgentControlService::new(db, &String::new).is_halted(owner)?
            || profile(db, owner, &self.agent.id)?.as_ref() != Some(&self.profile)
            || !local_execution_allowed(db, owner, self.project.as_deref())?
        {
            return Ok(false);
        }
        if let Some(project) = &self.project
            && !ProjectService::new(db)
                .get(project, Some(owner))?
                .is_some_and(|p| {
                    p.root_path.as_deref().map(std::path::Path::new) == Some(self.root.as_path())
                })
        {
            return Ok(false);
        }
        let sessions = SessionService::new(db);
        let consent_session = self
            .grant
            .as_ref()
            .map(|g| &g.consent_session_id)
            .filter(|id| *id != &self.source);
        for id in [&self.session, &self.source]
            .into_iter()
            .chain(consent_session)
        {
            let Some(row) = sessions.get(id, Some(owner))? else {
                return Ok(false);
            };
            if row.status.as_deref() != Some("active") || !row.allows_local_execution(db, owner)? {
                return Ok(false);
            }
            if (id == &self.session || id == &self.source) && !self.same_project(&row) {
                return Ok(false);
            }
            if id == &self.session
                && (row.shared_with_project
                    || !row
                        .metadata
                        .and_then(|m| serde_json::from_str::<Value>(&m).ok())
                        .is_some_and(|m| {
                            m["chatPersonaAgentId"] == self.agent.id && m.get("teamWork").is_none()
                        }))
            {
                return Ok(false);
            }
        }
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE session_id=?1)",
            [&self.session],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
        with_service(db, |s| {
            s.members(owner, &self.agent.id).as_slice() == std::slice::from_ref(&self.agent)
                && s.profile_for_session(owner, &self.source).is_none()
        })
    }
    fn same_project(&self, session: &SessionRecord) -> bool {
        session.project_id == self.project
            && session
                .project_path
                .as_deref()
                .is_none_or(|p| std::path::Path::new(p) == self.root)
    }
}

impl Host<'_> {
    pub(super) fn direct(
        &self,
        service: &TeamChatService<'_>,
        id: &str,
        content: &str,
    ) -> ResultValue {
        let owner = &self.ctx.user_id;
        let root = team_root(id, &service.agents(owner)).map_err(denied)?;
        if service.members(owner, &root).len() != 1 {
            return Ok(Value::Null);
        }
        if self.persona.is_some() || self.work.is_some() || self.thread.is_some() {
            return Err(error(
                "A saved agent or work thread cannot relay into another direct chat.",
            ));
        }
        if crate::text::js_trim(content).is_empty() {
            return Err(error("Message content is required."));
        }
        let agent = service
            .profile_by_id(owner, id)
            .filter(|a| !a.paused && !a.provider_id.is_empty() && a.id == root)
            .ok_or_else(|| error(UNAVAILABLE))?;
        let source = SessionService::new(self.db)
            .get(&self.ctx.session_id, Some(owner))
            .map_err(invalid)?
            .ok_or_else(|| error(UNAVAILABLE))?;
        let session = profile_chat_in_transaction(self.db, owner, id, Some(&source))
            .map_err(invalid)?
            .ok_or_else(|| error(UNAVAILABLE))?;
        if session.id == source.id
            || session.project_id != source.project_id
            || session.project_path != source.project_path
        {
            return Err(error(WRONG_PROJECT));
        }
        let raw = profile(self.db, owner, id)
            .map_err(invalid)?
            .ok_or_else(|| error(UNAVAILABLE))?;
        let parsed: Value = serde_json::from_str(&raw).map_err(|_| error(UNAVAILABLE))?;
        if parsed["chatSessionId"] != session.id {
            return Err(error(UNAVAILABLE));
        }
        let mut scope: Scope = self.scope.clone();
        if let Some(tools) = parsed.get("allowedTools") {
            let tools = super::strings(tools)?;
            if !tools.is_empty() {
                scope.intersect(tools.into_iter().collect());
            }
        }
        let privileged = self.ctx.runtime_mode == RuntimeMode::FullAccess && !scope.supervised;
        if agent.provider_id != "jait" && (!privileged || scope.allowed.is_some()) {
            return Err(error(
                "The selected provider cannot enforce this handoff's permissions.",
            ));
        }
        let grant = (agent.provider_id == "jait").then(|| {
            ThreadHandoff::relay(
                privileged,
                scope.allowed.map(|names| {
                    let mut items = names.into_iter().collect::<Vec<_>>();
                    items.sort();
                    items
                }),
                scope.consent_session.as_deref().unwrap_or(&source.id),
                None,
            )
        });
        let user = UserService::new(self.db)
            .find_by_id(owner)
            .map_err(invalid)?
            .ok_or_else(|| error(UNAVAILABLE))?;
        let relay = DirectRelay {
            user: AuthUser {
                id: user.id,
                username: user.username,
            },
            agent: agent.clone(),
            session: session.id.clone(),
            source: source.id,
            prompt: format!(
                "A participant in another chat relayed this direct message to you. Answer it here in this direct chat.\n{}",
                json!({"source":"chat","request":crate::text::utf16_truncate(content,20000)})
            ),
            root: self.ctx.project_root.clone(),
            project: source.project_id,
            profile: raw,
            grant,
            cancellation: self.ctx.cancellation.clone(),
        };
        if !relay.valid(self.db).map_err(invalid)? {
            return Err(error(UNAVAILABLE));
        }
        self.relay.set(relay).map_err(|_| error(UNAVAILABLE))?;
        let href = format!(
            "/chat?sessionId={}",
            url::form_urlencoded::byte_serialize(session.id.as_bytes()).collect::<String>()
        );
        Ok(
            json!({"ok":true,"message":format!("Delivered to {}'s direct chat.",agent.name),
            "data":{"agentId":id,"sessionId":session.id,"destinationLinks":[{"href":href,"label":format!("Open {}'s chat",agent.name)}]}}),
        )
    }
}
