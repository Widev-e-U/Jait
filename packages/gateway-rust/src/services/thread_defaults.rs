//! Inherited thread selections. Callers must authorize user and session identifiers.
use super::{json_state::SessionStateService, users::UserService};
use serde::Serialize;
use serde_json::Value;
#[derive(Clone, Debug, Default, Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSelectionDefaults {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_mode: Option<String>,
}
pub fn normalize_reasoning_effort(value: &Value) -> Option<String> {
    let text = crate::text::js_trim(value.as_str()?);
    let bytes = text.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !bytes[0].is_ascii_alphanumeric()
        || !bytes
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(c))
    {
        return None;
    }
    Some(text.into())
}
/// Resolve the provider/model a chat-spawned thread must run on.
///
/// Only the selection the user recorded on the *origin chat* is ever returned
/// (`chat.provider` + `chat.cliModels[provider]`). The account-level default
/// provider and any model remembered for another provider are deliberately not
/// consulted: substituting them is exactly how a chat running on one provider
/// silently handed its spawned threads to a different provider and model.
///
/// A missing value is reported as missing. Callers must stop and let the user
/// choose; they must never guess.
///
/// `_user_id` / `_users` are unused for selection; they are kept so callers can
/// pass their existing context (same shape as the TS reference).
pub fn resolve_thread_selection_defaults(
    _user_id: Option<&str>,
    session_id: Option<&str>,
    _users: Option<&UserService<'_>>,
    state: Option<&SessionStateService<'_>>,
) -> rusqlite::Result<ThreadSelectionDefaults> {
    read_selection(session_id, state, false)
}

/// An existing chat can carry its owner's runtime choice into another chat
/// or a continuation. A thread provider change cannot set permissions.
pub fn resolve_chat_selection(
    session_id: Option<&str>,
    state: Option<&SessionStateService<'_>>,
) -> rusqlite::Result<ThreadSelectionDefaults> {
    read_selection(session_id, state, true)
}

fn read_selection(
    session_id: Option<&str>,
    state: Option<&SessionStateService<'_>>,
    chat: bool,
) -> rusqlite::Result<ThreadSelectionDefaults> {
    let mut result = ThreadSelectionDefaults::default();
    let session_id = session_id
        .map(crate::text::js_trim)
        .filter(|v| !v.is_empty());
    let (Some(session_id), Some(state)) = (session_id, state) else {
        return Ok(result);
    };
    let mut keys = vec![
        "chat.provider".into(),
        "chat.cliModels".into(),
        "chat.reasoningEffort".into(),
    ];
    if chat {
        keys.push("chat.providerRuntimeMode".into())
    }
    let values = state.get(session_id, Some(&keys))?;
    result.provider_id = values
        .get("chat.provider")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .filter(|v| !v.is_empty())
        .map(String::from);
    result.runtime_mode = values
        .get("chat.providerRuntimeMode")
        .and_then(Value::as_str)
        .filter(|v| ["full-access", "supervised"].contains(v))
        .map(String::from);
    if let Some(provider) = result.provider_id.as_ref().filter(|v| !v.is_empty()) {
        result.model = values
            .get("chat.cliModels")
            .and_then(Value::as_object)
            .and_then(|v| v.get(provider))
            .and_then(Value::as_str)
            .map(crate::text::js_trim)
            .filter(|v| !v.is_empty())
            .map(String::from);
    }
    result.reasoning_effort = values
        .get("chat.reasoningEffort")
        .and_then(normalize_reasoning_effort);
    Ok(result)
}

/// A per-turn execution selection carried by a session turn request. Chat and
/// thread are both sessions, so both turn paths accept exactly these fields:
/// 'providerId', 'model', 'reasoningEffort'. A field that is
/// absent stays absent, meaning "keep the session's stored selection"; an
/// explicit 'null' model/effort means "that provider's default".
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionTurnSelection {
    pub provider_id: Option<String>,
    pub model: Option<Option<String>>,
    pub reasoning_effort: Option<Option<String>>,
}

/// The selection a thread was started with, as stored on the thread row.
#[derive(Clone, Copy, Debug, Default)]
pub struct StoredTurnSelection<'a> {
    pub provider_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub reasoning_effort: Option<&'a str>,
}

/// Normalize the native provider spelling for downstream turn dispatch.
/// The thread row stores 'jait' explicitly, while the composed turn request
/// carries no explicit provider for the native backend.
pub fn turn_provider_key(provider_id: Option<&str>) -> Option<&str> {
    provider_id.filter(|id| *id != "jait")
}

/// Parse the optional per-turn selection fields from a turn request body.
pub fn parse_session_turn_selection(body: &Value) -> SessionTurnSelection {
    let mut selection = SessionTurnSelection::default();
    let Some(object) = body.as_object() else {
        return selection;
    };
    if let Some(provider_id) = object.get("providerId").and_then(Value::as_str) {
        let provider_id = crate::text::js_trim(provider_id);
        if !provider_id.is_empty() && provider_id.encode_utf16().count() <= 100 {
            selection.provider_id = Some(provider_id.into());
        }
    }
    if let Some(model) = object.get("model") {
        selection.model = Some(
            model
                .as_str()
                .map(crate::text::js_trim)
                .filter(|model| !model.is_empty())
                .map(|model| crate::text::utf16_truncate(model, 200)),
        );
    }
    if let Some(effort) = object.get("reasoningEffort") {
        selection.reasoning_effort = Some(normalize_reasoning_effort(effort));
    }
    selection
}

/// Whether a turn request asks to run on a different selection than the one
/// the session was started with. A native provider session cannot change
/// provider, model or effort mid-session, so a difference
/// means the turn must restart the underlying provider session (replaying
/// the saved history) instead of reusing it. Bindings on the session itself
/// -- persona agent, working directory, origin chat -- are not part of the
/// selection and never change here.
pub fn session_turn_selection_differs(
    stored: &StoredTurnSelection<'_>,
    selection: &SessionTurnSelection,
) -> bool {
    if let Some(provider_id) = selection.provider_id.as_deref()
        && stored.provider_id != Some(provider_id)
    {
        return true;
    }
    if let Some(model) = &selection.model
        && model.as_deref() != stored.model
    {
        return true;
    }
    if let Some(effort) = &selection.reasoning_effort
        && effort.as_deref() != stored.reasoning_effort
    {
        return true;
    }
    false
}

/// The provider a turn runs on: the requested pick, else the stored one.
pub fn effective_provider_id(
    stored: Option<&str>,
    selection: &SessionTurnSelection,
) -> Option<String> {
    selection
        .provider_id
        .clone()
        .or_else(|| stored.map(str::to_owned))
}

/// Whether the effective provider differs from the stored one.
pub fn turn_provider_changed(stored: Option<&str>, selection: &SessionTurnSelection) -> bool {
    effective_provider_id(stored, selection).as_deref() != stored
}

/// The model a switching turn runs on. An explicit pick (including 'null'
/// for the provider default) wins; on a provider change with no pick the old
/// provider's model pin must not leak into the new provider.
pub fn effective_model(
    stored: Option<&str>,
    provider_changed: bool,
    selection: &SessionTurnSelection,
) -> Option<String> {
    match &selection.model {
        Some(model) => model.clone(),
        None if provider_changed => None,
        None => stored.map(str::to_owned),
    }
}

/// The reasoning effort a switching turn runs on, with the same rules as
/// 'effective_model'.
pub fn effective_reasoning_effort(
    stored: Option<&str>,
    provider_changed: bool,
    selection: &SessionTurnSelection,
) -> Option<String> {
    match &selection.reasoning_effort {
        Some(effort) => effort.clone(),
        None if provider_changed => None,
        None => stored.map(str::to_owned),
    }
}

#[cfg(test)]
mod session_turn_selection_tests {
    use super::*;
    use serde_json::json;

    fn stored() -> StoredTurnSelection<'static> {
        StoredTurnSelection {
            provider_id: Some("codex"),
            model: Some("gpt-5-codex"),
            reasoning_effort: Some("high"),
        }
    }

    #[test]
    fn absent_fields_keep_the_stored_selection() {
        let selection = parse_session_turn_selection(&json!({"message": "continue"}));
        assert_eq!(selection, SessionTurnSelection::default());
        assert!(!session_turn_selection_differs(&stored(), &selection));
        let same =
            parse_session_turn_selection(&json!({"providerId": "codex", "model": "gpt-5-codex"}));
        assert!(!session_turn_selection_differs(&stored(), &same));
    }

    #[test]
    fn explicit_null_model_is_the_provider_default_and_differs_from_a_pin() {
        let selection =
            parse_session_turn_selection(&json!({"providerId": "claude-code", "model": null}));
        assert_eq!(
            selection,
            SessionTurnSelection {
                provider_id: Some("claude-code".into()),
                model: Some(None),
                ..SessionTurnSelection::default()
            }
        );
        assert!(session_turn_selection_differs(&stored(), &selection));
        let pinned = StoredTurnSelection {
            model: None,
            ..stored()
        };
        assert!(!session_turn_selection_differs(
            &pinned,
            &SessionTurnSelection {
                model: Some(None),
                ..SessionTurnSelection::default()
            }
        ));
    }

    #[test]
    fn model_and_effort_can_change_but_a_turn_cannot_change_runtime_permissions() {
        assert!(session_turn_selection_differs(
            &stored(),
            &SessionTurnSelection {
                model: Some(Some("other-model".into())),
                ..SessionTurnSelection::default()
            }
        ));
        assert!(session_turn_selection_differs(
            &stored(),
            &SessionTurnSelection {
                reasoning_effort: Some(Some("low".into())),
                ..SessionTurnSelection::default()
            }
        ));
        for mode in ["supervised", "full-access"] {
            let pick = parse_session_turn_selection(&json!({"runtimeMode":mode}));
            assert_eq!(pick, SessionTurnSelection::default());
            assert!(!session_turn_selection_differs(&stored(), &pick));
        }
        // A malformed effort normalizes to the provider-default marker (null);
        // a blank provider and an unknown runtime mode are dropped entirely.
        assert_eq!(
            parse_session_turn_selection(
                &json!({"providerId": "  ", "reasoningEffort": "has space", "runtimeMode": "yolo"})
            ),
            SessionTurnSelection {
                reasoning_effort: Some(None),
                ..SessionTurnSelection::default()
            }
        );
    }

    #[test]
    fn provider_selection_comparisons_use_raw_ids_and_switching_clears_pins() {
        let stored_jait = StoredTurnSelection {
            provider_id: Some("jait"),
            ..stored()
        };
        let pick_jait = parse_session_turn_selection(&json!({"providerId": "jait"}));
        assert!(!session_turn_selection_differs(&stored_jait, &pick_jait));
        assert!(!turn_provider_changed(Some("jait"), &pick_jait));

        // An explicit native pick differs from a thread with no stored provider,
        // matching TS's raw `providerId !== thread.providerId` comparison.
        let missing_provider = StoredTurnSelection {
            provider_id: None,
            ..stored()
        };
        assert!(session_turn_selection_differs(
            &missing_provider,
            &pick_jait
        ));
        assert!(turn_provider_changed(None, &pick_jait));
        assert_eq!(effective_model(Some("gpt-5-codex"), true, &pick_jait), None);
        assert_eq!(
            effective_reasoning_effort(Some("high"), true, &pick_jait),
            None
        );

        let switch = parse_session_turn_selection(&json!({"providerId": "claude-code"}));
        assert!(turn_provider_changed(Some("codex"), &switch));
        assert_eq!(effective_model(Some("gpt-5-codex"), true, &switch), None);
        assert_eq!(
            effective_reasoning_effort(Some("high"), true, &switch),
            None
        );
        assert_eq!(
            effective_model(Some("gpt-5-codex"), false, &SessionTurnSelection::default()),
            Some("gpt-5-codex".into())
        );
    }
}
