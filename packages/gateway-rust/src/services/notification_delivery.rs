//! User notification receipts share the reference gateway's persisted ledger.
use super::json_state::SessionStateService;
use rusqlite::Connection;
use serde_json::{Value, json};

const KEY: &str = "notification.delivery";
const TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

pub(crate) fn read(db: &Connection, user: &str, id: &str) -> rusqlite::Result<bool> {
    let store = SessionStateService::new(db);
    let scope = format!("notifications:{user}");
    let mut stored = store.get(&scope, Some(&[KEY.into()]))?;
    let Some(deliveries) = stored.get_mut(KEY).and_then(Value::as_array_mut) else {
        return Ok(false);
    };
    let cutoff = chrono::Utc::now().timestamp_millis() - TTL_MS;
    deliveries.retain(|entry| {
        entry["createdAt"]
            .as_i64()
            .is_some_and(|time| time >= cutoff)
    });
    let Some(entry) = deliveries
        .iter_mut()
        .find(|entry| entry["id"].as_str() == Some(id))
    else {
        return Ok(false);
    };
    let Some(entry) = entry.as_object_mut() else {
        return Ok(false);
    };
    let unread = entry
        .remove("notification")
        .is_some_and(|notice| notice.is_object());
    let external = entry.remove("external").and_then(|value| value.as_bool()) == Some(true);
    if !(unread || external) {
        return Ok(false);
    }
    store.set(&scope, &stored)?;
    Ok(true)
}

pub(crate) fn receipt(id: &str) -> Value {
    json!({"id": id, "sessionId": "", "replaceId": id, "read": true})
}
