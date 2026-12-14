use super::*;
use crate::services::team_chat::PersonaAgentProfile;

pub(super) fn take_request(value: &mut Value) -> Result<Option<Value>, Box<Response>> {
    match value
        .as_object_mut()
        .and_then(|object| object.remove("personaAgentId"))
    {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(Value::Null)),
        Some(Value::String(id)) if !id.trim().is_empty() => Ok(Some(json!(id.trim()))),
        _ => Err(Box::new(response(
            400,
            json!({"error":"VALIDATION_ERROR","details":"Invalid personaAgentId"}),
        ))),
    }
}

/// Resolve again at drain time. Queue state is client writable and carries no authority.
pub(super) async fn resolve(
    state: &ChatRoutes,
    owner: &str,
    input: &mut ChatBody,
    lease: Option<&TurnLease>,
) -> Result<(SessionRecord, Option<String>), Box<Response>> {
    let (session, bound) = local_turn_session(state, owner, &input.session_id, false).await?;
    let metadata = session
        .metadata
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .unwrap_or_default();
    let team = !metadata["teamWork"].is_null() && metadata["teamWork"] != false;
    let profile = match input.persona_request.as_ref() {
        None => bound.clone(),
        Some(Value::String(id)) => {
            let id = id.clone();
            let user = owner.to_owned();
            Some(
                state
                    .auth
                    .with_database(move |db| {
                        Ok(crate::runtime::team_chat_mount::chat_profile(
                            db, &user, &id,
                        ))
                    })
                    .await
                    .map_err(|_| Box::new(auth::internal_error()))?
                    .ok_or_else(|| {
                        Box::new(response(
                            404,
                            json!({"error":"NOT_FOUND","details":"Agent profile not found"}),
                        ))
                    })?,
            )
        }
        _ => None,
    };
    if team
        && (profile.is_none() || profile.as_ref().map(|p| &p.id) != bound.as_ref().map(|p| &p.id))
    {
        return Err(Box::new(response(
            409,
            json!({"error":"PERSONA_CONFLICT","details":"Team work retains its assigned agent"}),
        )));
    }
    let Some(profile) = profile else {
        return Ok((session, None));
    };
    if let Some(lease) = lease {
        lease.bind_persona(profile.id.clone());
    }
    check_agent_halt(state, owner, "agent-chat").await?;
    if profile.paused {
        return Err(Box::new(response(
            409,
            json!({"error":"AGENT_PAUSED","details":"Agent is paused"}),
        )));
    }
    configure(&mut input.selection, &profile);
    let id = profile.id.clone();
    let user = owner.to_owned();
    let sid = session.id.clone();
    let (context, grant) = state
        .auth
        .with_database(move |db| {
            let grant = team_handoff_authority::for_thread(db, &user, &sid)?;
            let context = crate::runtime::team_chat_mount::chat_context(db, &user, &sid, &profile)?;
            let scoped =
                team_handoff_authority::restrict_profile(db, &user, &profile.id, &sid, grant)?;
            Ok((context, scoped))
        })
        .await
        .map_err(|_| Box::new(auth::internal_error()))?;
    if grant.is_some() && input.selection.provider.as_deref() != Some("jait") {
        return Err(Box::new(response(
            409,
            json!({"error":"TEAM_HANDOFF_UNSUPPORTED"}),
        )));
    }
    input.selection.persona_binding = Some(team_handoff_authority::PersonaBinding {
        agent: id.clone(),
        delivery: session.id.clone(),
        thread: false,
    });
    input.selection.persona_context = Some(context);
    input.selection.handoff = grant;
    Ok((session, Some(id)))
}

fn configure(selection: &mut TurnSelection, profile: &PersonaAgentProfile) {
    let provider = profile.provider_id.trim();
    selection.provider = Some(
        if provider.is_empty() {
            "jait"
        } else {
            provider
        }
        .to_owned(),
    );
    selection.model = profile
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    selection.operator_acp = false;
}
