//! Stored team handoff permissions used by thread admission and settings.
use rusqlite::{Connection, params};
use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum RuntimeMode {
    Supervised,
    FullAccess,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredAuthority {
    runtime_mode: RuntimeMode,
    allowed_tools: Option<Vec<String>>,
}

#[derive(Default)]
pub(crate) struct ThreadHandoff {
    pub(crate) has_tool_limits: bool,
    pub(crate) requires_supervision: bool,
}

/// Loads permissions for the owning room only. Across grants, any restriction stays in force.
/// Completed legacy deliveries had no recorded grant; only running ones imply supervision.
pub(crate) fn for_thread(
    db: &Connection,
    owner: &str,
    thread_id: &str,
) -> rusqlite::Result<Option<ThreadHandoff>> {
    let mut statement = db.prepare_cached(
        "SELECT m.data, d.status FROM team_room_deliveries d
         JOIN team_room_messages m ON m.id = d.message_id AND m.room_id = d.room_id
         JOIN team_rooms r ON r.id = d.room_id
         WHERE d.session_id = ?1 AND r.user_id = ?2
           AND d.status IN ('running','completed','delivered','failed','interrupted','blocked','cancelled')",
    )?;
    let mut rows = statement.query(params![thread_id, owner])?;
    let mut handoff = None;
    while let Some(row) = rows.next()? {
        let data: String = row.get(0)?;
        let message: Value = serde_json::from_str(&data).map_err(invalid_message)?;
        if !message["handoffAuthority"].is_null() {
            let scope: StoredAuthority =
                serde_json::from_value(message["handoffAuthority"].clone())
                    .map_err(invalid_message)?;
            let handoff = handoff.get_or_insert_with(ThreadHandoff::default);
            handoff.has_tool_limits |= scope.allowed_tools.is_some();
            handoff.requires_supervision |= matches!(scope.runtime_mode, RuntimeMode::Supervised);
        } else if row.get::<_, String>(1)? == "running"
            && message["sender"]["kind"] != "user"
            && message["sender"]["sourceSessionId"]
                .as_str()
                .is_some_and(|id| !id.is_empty())
        {
            handoff
                .get_or_insert_with(ThreadHandoff::default)
                .requires_supervision = true;
        }
    }
    Ok(handoff)
}

fn invalid_message(error: serde_json::Error) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(error))
}
