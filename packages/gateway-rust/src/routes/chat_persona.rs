//! Resolve saved agents on the database worker. Only the public ID survives
//! recovery. Instructions, capabilities and provider choice come from the owner.
use super::{ChatRoutes, TurnSelection, auth, response};
use crate::{
    runtime::team_chat_mount::with_service,
    services::{
        agent_control::{AgentControlService, agent_halted_body},
        sessions::{SessionRecord, SessionService},
        team_handoff_authority::{self, ThreadHandoff},
    },
    text::js_trim,
};
use axum::response::Response;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) enum Choice {
    #[default]
    Inherit,
    Clear,
    Selected {
        id: String,
        #[serde(skip)]
        resolved: Option<Box<Resolved>>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
    profile_hash: [u8; 32],
    non_skill_hash: [u8; 32],
    public: Value,
    instructions: String,
    provider: String,
    model: Option<String>,
    tools: Option<Vec<String>>,
    grant: Option<ThreadHandoff>,
}

impl Choice {
    pub(super) fn parse(value: Option<Value>) -> Result<Self, Box<Response>> {
        match value {
            None => Ok(Self::Inherit),
            Some(Value::Null) => Ok(Self::Clear),
            Some(Value::String(id)) if !js_trim(&id).is_empty() && id.len() <= 256 => {
                Ok(Self::Selected {
                    id: js_trim(&id).into(),
                    resolved: None,
                })
            }
            _ => Err(Box::new(response(
                400,
                json!({"error":"VALIDATION_ERROR","details":"Invalid personaAgentId"}),
            ))),
        }
    }

    pub(crate) fn omitted(&self) -> bool {
        matches!(self, Self::Inherit)
    }

    pub(crate) fn id(&self) -> Option<&str> {
        match self {
            Self::Selected { id, .. } => Some(id),
            _ => None,
        }
    }

    fn details(&self) -> Option<&Resolved> {
        match self {
            Self::Selected { resolved, .. } => resolved.as_deref(),
            _ => None,
        }
    }

    pub(crate) fn instructions(&self) -> Option<&str> {
        self.details().map(|d| d.instructions.as_str())
    }

    pub(crate) fn snapshot(&self) -> Option<&Value> {
        self.details().map(|d| &d.public)
    }

    // Runs in the transaction that appends the first event. A failed append
    // must not change the chat's identity. JSON null explicitly detaches it.
    pub(crate) fn bind(
        &self,
        db: &Connection,
        owner: &str,
        session: &str,
        attached_skills: bool,
    ) -> rusqlite::Result<bool> {
        if self.omitted() {
            return Ok(true);
        }
        let Some(row) = SessionService::new(db).get(session, Some(owner))? else {
            return Ok(false);
        };
        if row.user_id.as_deref() != Some(owner)
            || row.status.as_deref() != Some("active")
            || !row.allows_local_execution(db, owner)?
        {
            return Ok(false);
        }
        let Ok(mut current) = resolve(db, owner, &row, self)? else {
            return Ok(false);
        };
        // A revocation during ranking can leave this turn with no skill text.
        // In that case the skill allowlist was not used. Still compare all
        // other fields, the full effective instructions and tool permissions.
        // Any turn carrying skills must match the complete original policy.
        if !attached_skills
            && let (
                Some(expected),
                Choice::Selected {
                    resolved: Some(live),
                    ..
                },
            ) = (self.details(), &mut current)
            && expected.non_skill_hash == live.non_skill_hash
        {
            live.profile_hash = expected.profile_hash;
        }
        if current != *self {
            return Ok(false);
        }
        Ok(db.execute("UPDATE sessions SET metadata=json_set(COALESCE(metadata,'{}'),'$.chatPersonaAgentId',?1)
                        WHERE id=?2 AND user_id=?3 AND status='active'",
            params![self.id(),session,owner])?==1)
    }
}

type Refusal = (u16, Value);

// Profile PUTs replace the whole document. Key order and a redundant
// backlink to the very same, independently assigned session aren't policy.
// Retain a different link, a nonempty history, or any change to the session
// assignment. Never use this comparison for a prompt carrying skill text.
fn non_skill_profile_hash(mut profile: Value, bound_session: Option<&str>) -> [u8; 32] {
    if let Some(fields) = profile.as_object_mut() {
        for key in ["skillIds", "usesAllSkills", "updatedAt"] {
            fields.shift_remove(key);
        }
        if fields
            .get("legacyChatThreadIds")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            fields.shift_remove("legacyChatThreadIds");
        }
        if let Some(session) = bound_session
            && fields.get("chatSessionId").and_then(Value::as_str) == Some(session)
        {
            fields.shift_remove("chatSessionId");
        }
    }
    profile.sort_all_objects();
    Sha256::digest(serde_json::to_vec(&(bound_session, profile)).expect("serializable profile"))
        .into()
}

pub(super) fn resolve_on_db(
    db: &Connection,
    owner: &str,
    row: &SessionRecord,
    choice: &Choice,
) -> rusqlite::Result<Result<Choice, Refusal>> {
    resolve(db, owner, row, choice)
}

fn resolve(
    db: &Connection,
    owner: &str,
    row: &SessionRecord,
    choice: &Choice,
) -> rusqlite::Result<Result<Choice, Refusal>> {
    // Fast path for personal chats with no metadata and omitted persona choice:
    // if the owner has no persona agents at all, nothing can be bound.
    if choice.omitted()
        && row
            .metadata
            .as_deref()
            .is_none_or(|raw| !raw.contains("teamWork") && !raw.contains("chatPersonaAgentId"))
    {
        let has_any: bool = db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM persona_agents WHERE user_id=?1)")?
            .query_row([owner], |r| r.get(0))?;
        if !has_any {
            return Ok(Ok(Choice::Inherit));
        }
    }
    let metadata = row
        .metadata
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .unwrap_or_default();
    let team = !metadata["teamWork"].is_null();
    let selected = with_service(db, |service| {
        let bound = service.profile_for_session(owner, &row.id);
        if team && !choice.omitted() && choice.id() != bound.as_ref().map(|p| p.id.as_str()) {
            return Err((
                409,
                json!({"error":"PERSONA_CONFLICT","details":"Team work retains its assigned agent"}),
            ));
        }
        let profile = match choice {
            Choice::Clear => None,
            Choice::Inherit => bound,
            Choice::Selected { id, .. } => service.profile_by_id(owner, id),
        };
        let Some(profile) = profile else {
            if choice.id().is_some()
                || team
                || (choice.omitted() && !metadata["chatPersonaAgentId"].is_null())
            {
                return Err((
                    404,
                    json!({"error":"NOT_FOUND","details":"Agent profile not found"}),
                ));
            }
            return Ok(None);
        };
        let instructions = service
            .context(owner, &row.id, Some(&profile))
            .ok()
            .flatten()
            .ok_or_else(|| (409, json!({"error":"PERSONA_CONTEXT_UNAVAILABLE"})))?;
        Ok(Some((profile, instructions)))
    })?;
    let (agent, instructions) = match selected {
        Err(err) => return Ok(Err(err)),
        Ok(None) => return Ok(Ok(choice.clone())),
        Ok(Some(selected)) => selected,
    };
    let state = AgentControlService::new(db, &String::new).get_state(owner)?;
    if state.halted {
        return Ok(Err((
            409,
            json!(agent_halted_body(&state, Some("agent-chat"))),
        )));
    }
    if agent.paused {
        return Ok(Err((
            409,
            json!({"error":"AGENT_PAUSED","details":"Agent is paused"}),
        )));
    }
    let raw: Option<String> = db
        .query_row(
            "SELECT data FROM persona_agents WHERE id=?1 AND user_id=?2",
            params![agent.id, owner],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = raw.filter(|_| !agent.provider_id.trim().is_empty()) else {
        return Ok(Err((
            404,
            json!({"error":"NOT_FOUND","details":"Agent profile not found"}),
        )));
    };
    let value: Value = serde_json::from_str(&raw).unwrap_or_default();
    let tools = match value.get("allowedTools") {
        None => None,
        Some(tools) => match serde_json::from_value::<Vec<String>>(tools.clone()) {
            Ok(tools) if tools.is_empty() => None,
            Ok(tools) if tools.iter().all(|s| !s.trim().is_empty()) => Some(tools),
            _ => return Ok(Err((403, json!({"error":"TEAM_TOOL_SCOPE_INVALID"})))),
        },
    };
    let mut public = json!({"id":agent.id,"name":agent.name,"avatar":agent.avatar,"role":agent.role,"providerId":agent.provider_id});
    if let Some(model) = &agent.model {
        public["model"] = json!(model);
    }
    let grant = team_handoff_authority::for_thread(db, owner, &row.id)?;
    let bound_session = (!team
        && grant.is_none()
        && metadata["chatPersonaAgentId"].as_str() == Some(agent.id.as_str()))
    .then_some(row.id.as_str());
    Ok(Ok(Choice::Selected {
        id: agent.id,
        resolved: Some(Box::new(Resolved {
            profile_hash: Sha256::digest(raw.as_bytes()).into(),
            non_skill_hash: non_skill_profile_hash(value, bound_session),
            public,
            instructions,
            provider: agent.provider_id,
            model: agent.model,
            tools,
            grant,
        })),
    }))
}

pub(super) fn apply_resolved(
    session_id: &str,
    resolved: Choice,
    selection: &mut TurnSelection,
) {
    if let Some(persona) = resolved.details() {
        selection.provider = Some(persona.provider.clone());
        selection.operator_acp = false;
        selection.model.clone_from(&persona.model);
        // A saved tool allowlist only narrows the turn. No persona switch
        // changes an existing handoff's consent session or elevates access.
        let mut grant = selection.handoff.take();
        if let Some(stored) = &persona.grant {
            grant = Some(ThreadHandoff::relay(
                false,
                stored.allowed_tools.clone(),
                &stored.consent_session_id,
                grant,
            ));
        }
        if let Some(tools) = &persona.tools {
            grant = Some(ThreadHandoff::relay(
                false,
                Some(tools.clone()),
                session_id,
                grant,
            ));
        }
        selection.handoff = grant;
    }
    selection.persona = resolved;
}

pub(super) async fn apply(
    state: &ChatRoutes,
    owner: &str,
    row: &SessionRecord,
    selection: &mut TurnSelection,
) -> Result<(), Box<Response>> {
    let owner = owner.to_owned();
    let session = row.clone();
    let choice = selection.persona.clone();
    let resolved = state
        .auth
        .with_read_database(move |db| Ok(resolve(db, &owner, &session, &choice)?))
        .await
        .map_err(|_| Box::new(auth::internal_error()))?
        .map_err(|(status, body)| Box::new(response(status, body)))?;
    apply_resolved(&row.id, resolved, selection);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn skill_revocation_ignores_only_redundant_links_and_keeps_other_policy() {
        let before = json!({"name":"A","skillIds":["old"],"usesAllSkills":false,"allowedTools":["read"],
            "updatedAt":"yesterday","legacyChatThreadIds":[],"chatSessionId":"s"});
        let after = json!({"allowedTools":["read"],"name":"A","skillIds":[],"updatedAt":"today"});
        let bound = |profile| non_skill_profile_hash(profile, Some("s"));
        let original = bound(before.clone());
        assert_eq!(original, bound(after.clone()));
        assert_ne!(original, non_skill_profile_hash(after.clone(), None));
        assert_ne!(
            non_skill_profile_hash(before, None),
            non_skill_profile_hash(after.clone(), None)
        );
        for (key, value) in [
            ("chatSessionId", json!("other")),
            ("legacyChatThreadIds", json!(["previous"])),
            ("allowedTools", json!([])),
            ("paused", json!(true)),
            ("name", json!("B")),
            ("providerId", json!("different")),
            ("reportsToId", json!("manager")),
        ] {
            let mut changed = after.clone();
            changed[key] = value;
            assert_ne!(original, bound(changed), "{key}");
        }
    }
}
