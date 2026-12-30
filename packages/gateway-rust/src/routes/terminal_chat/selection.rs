//! The paired client shares the active composer's selection, never arbitrary UI state.
use super::{
    Connection, Map, SessionRecord, SessionService, SessionSummary, Value, json, providers,
};
use crate::services::json_state::SessionStateService;
use serde::Serialize;
use sha2::{Digest, Sha256};

const KEYS: [&str; 4] = [
    "chat.provider",
    "chat.cliModels",
    "chat.reasoningEffort",
    "chat.mode",
];

pub(crate) fn affects_selection(key: &str) -> bool {
    KEYS.contains(&key)
}

fn valid_model(model: &str) -> bool {
    !model.trim().is_empty() && model.len() <= 256 && !model.chars().any(|c| {
        c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

fn valid_mode(mode: &str) -> bool {
    matches!(mode, "agent" | "ask" | "plan")
}

pub(super) fn valid_patch(patch: &Map<String, Value>) -> bool {
    patch.iter().all(|(key, value)| {
        let validate: fn(&str) -> bool = match key.as_str() {
            "provider" => providers::is_terminal_chat_provider,
            "model" => valid_model,
            "reasoningEffort" => super::super::chat::valid_reasoning_effort,
            "mode" => valid_mode,
            _ => return false,
        };
        value.is_null() || value.as_str().is_some_and(validate)
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Selection {
    provider: String,
    model: Option<String>,
    reasoning_effort: Option<String>,
    mode: String,
}

impl Selection {
    /// Prefer the live composer. Older terminal clients wrote only the sidebar
    /// summary. Never resurrect a cleared field from an older summary.
    pub(super) fn read(
        db: &Connection,
        session: &SessionRecord,
    ) -> rusqlite::Result<(Self, Map<String, Value>)> {
        let mut state =
            SessionStateService::new(db).get(&session.id, Some(&KEYS.map(String::from)))?;
        let legacy = if state.keys().all(|key| key == "chat.mode") {
            session
                .metadata
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        } else {
            None
        };
        let summary = legacy.as_ref().map(|value| &value["chat"]).filter(|chat| {
            chat["provider"]
                .as_str()
                .is_some_and(providers::is_terminal_chat_provider)
        });
        let provider = state
            .get("chat.provider")
            .or_else(|| summary.map(|chat| &chat["provider"]))
            .and_then(Value::as_str)
            .filter(|id| providers::is_terminal_chat_provider(id))
            .unwrap_or("jait");
        let models = state.get("chat.cliModels").and_then(Value::as_object);
        let model = models
            .and_then(|m| m.get(provider))
            .or_else(|| summary.map(|chat| &chat["model"]))
            .and_then(Value::as_str)
            .filter(|v| valid_model(v))
            .map(str::to_owned);
        let reasoning_effort = state
            .get("chat.reasoningEffort")
            .or_else(|| summary.map(|chat| &chat["reasoningEffort"]))
            .and_then(Value::as_str)
            .filter(|v| super::super::chat::valid_reasoning_effort(v))
            .map(str::to_owned);
        let mode = state
            .get("chat.mode")
            .and_then(Value::as_str)
            .filter(|v| valid_mode(v))
            .unwrap_or("agent");
        let selection = Self {
            provider: provider.to_owned(),
            model,
            reasoning_effort,
            mode: mode.to_owned(),
        };
        let models = match state.remove("chat.cliModels") {
            Some(Value::Object(models)) => models,
            _ => Map::new(),
        };
        Ok((selection, models))
    }

    /// The caller checks the binding, writes both representations, then commits
    /// before waking subscribers. Null is an explicit reset, omission is a patch.
    pub(super) fn update(
        db: &Connection,
        session: &SessionRecord,
        owner: &str,
        patch: &Map<String, Value>,
    ) -> rusqlite::Result<Self> {
        let (mut choice, mut models) = Self::read(db, session)?;
        if let Some(value) = patch.get("provider") {
            let provider = value.as_str().unwrap_or("jait");
            if choice.provider != provider {
                choice.provider = provider.to_owned();
                choice.model = models
                    .get(provider)
                    .and_then(Value::as_str)
                    .filter(|v| valid_model(v))
                    .map(str::to_owned);
                choice.reasoning_effort = None;
            }
        }
        if let Some(value) = patch.get("model") {
            choice.model = value.as_str().map(str::to_owned);
        }
        if let Some(value) = patch.get("reasoningEffort") {
            choice.reasoning_effort = value.as_str().map(str::to_owned);
        }
        if let Some(value) = patch.get("mode") {
            choice.mode = value.as_str().unwrap_or("agent").to_owned();
        }
        models.insert(choice.provider.clone(), json!(choice.model));
        let state = Map::from_iter([
            ("chat.provider".into(), json!(choice.provider)),
            ("chat.cliModels".into(), Value::Object(models)),
            (
                "chat.reasoningEffort".into(),
                json!(choice.reasoning_effort),
            ),
            ("chat.mode".into(), json!(choice.mode)),
        ]);
        SessionStateService::new(db).set(&session.id, &state)?;
        SessionService::new(db).update_chat_selection(
            &session.id,
            json!(choice).as_object().unwrap(),
            Some(owner),
        )?;
        Ok(choice)
    }

    pub(super) fn revision(&self) -> String {
        hex::encode(Sha256::digest(json!(self).to_string().as_bytes()))
    }

    pub(super) fn snapshot(&self, session: SessionRecord) -> Value {
        let mut summary = json!(SessionSummary::from(session));
        summary["selection"] = json!(self);
        summary["revision"] = json!(self.revision());
        summary
    }
}
