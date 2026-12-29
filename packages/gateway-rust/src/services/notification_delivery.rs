//! User notification receipts share the reference gateway's persisted ledger.
use super::json_state::SessionStateService;
use rusqlite::Connection;
use serde_json::{Map, Value, json};

const KEY: &str = "notification.delivery";
const MAX_ENTRIES: usize = 256;
const TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

fn list(store: &SessionStateService<'_>, scope: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stored = store.get(scope, Some(&[KEY.into()]))?;
    let Some(Value::Array(mut deliveries)) = stored.remove(KEY) else {
        return Ok(Vec::new());
    };
    let cutoff = (chrono::Utc::now().timestamp_millis() - TTL_MS) as f64;
    deliveries.retain(|entry| {
        entry["createdAt"]
            .as_f64()
            .is_some_and(|time| time >= cutoff)
    });
    Ok(deliveries)
}

pub(crate) fn visible(db: &Connection, user: &str) -> rusqlite::Result<Vec<Value>> {
    let mut deliveries = list(
        &SessionStateService::new(db),
        &format!("notifications:{user}"),
    )?;
    deliveries.retain(|entry| entry["external"].as_bool() != Some(true));
    Ok(deliveries)
}

/// Store an unread delivery once, including when a prior delivery was already read.
/// The gateway database worker serializes ledger writes with reads and acknowledgements.
pub(crate) fn publish(
    db: &Connection,
    user: &str,
    id: &str,
    notification: &Value,
) -> rusqlite::Result<bool> {
    let store = SessionStateService::new(db);
    let scope = format!("notifications:{user}");
    let mut deliveries = list(&store, &scope)?;
    if deliveries
        .iter()
        .any(|entry| entry["id"].as_str() == Some(id))
    {
        return Ok(false);
    }
    deliveries.insert(
        0,
        json!({
            "id": id,
            "createdAt": chrono::Utc::now().timestamp_millis(),
            "notification": notification,
        }),
    );
    deliveries.truncate(MAX_ENTRIES);
    save(&store, &scope, deliveries)?;
    Ok(true)
}

/// Track a delivery owned by another producer. A read receipt suppresses re-raising.
pub(crate) fn track(db: &Connection, user: &str, id: &str) -> rusqlite::Result<bool> {
    let store = SessionStateService::new(db);
    let scope = format!("notifications:{user}");
    let mut deliveries = list(&store, &scope)?;
    if let Some(entry) = deliveries
        .iter()
        .find(|entry| entry["id"].as_str() == Some(id))
    {
        return Ok(entry["external"].as_bool() == Some(true) || entry["notification"].is_object());
    }
    deliveries.insert(
        0,
        json!({
            "id": id,
            "createdAt": chrono::Utc::now().timestamp_millis(),
            "external": true,
        }),
    );
    deliveries.truncate(MAX_ENTRIES);
    save(&store, &scope, deliveries)?;
    Ok(true)
}

/// A read keeps the ID for deduplication but removes the original payload.
pub(crate) fn user_is_unread(
    db: &Connection,
    user: &str,
    notice: &Map<String, Value>,
) -> rusqlite::Result<bool> {
    let Some(id) = notice
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    else {
        return Ok(false);
    };
    let entries = list(
        &SessionStateService::new(db),
        &format!("notifications:{user}"),
    )?;
    let mut matching = entries.iter().filter(|entry| entry["id"] == id);
    Ok(matching.next().is_some_and(|entry| {
        entry.get("external").is_none() && entry["notification"].as_object() == Some(notice)
    }) && matching.next().is_none())
}

pub(crate) fn external_is_unread(db: &Connection, user: &str, id: &str) -> rusqlite::Result<bool> {
    Ok(list(
        &SessionStateService::new(db),
        &format!("notifications:{user}"),
    )?
    .iter()
    .any(|entry| entry["id"].as_str() == Some(id) && entry["external"].as_bool() == Some(true)))
}

pub(crate) fn read(db: &Connection, user: &str, id: &str) -> rusqlite::Result<bool> {
    let store = SessionStateService::new(db);
    let scope = format!("notifications:{user}");
    let mut deliveries = list(&store, &scope)?;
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
    save(&store, &scope, deliveries)?;
    Ok(true)
}

fn save(
    store: &SessionStateService<'_>,
    scope: &str,
    deliveries: Vec<Value>,
) -> rusqlite::Result<()> {
    store.set(
        scope,
        &Map::from_iter([(KEY.into(), Value::Array(deliveries))]),
    )
}

pub(crate) fn receipt(id: &str) -> Value {
    json!({"id": id, "sessionId": "", "replaceId": id, "read": true})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_receipts_are_reusable_and_only_the_latest_256_deliveries_are_kept() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let now = chrono::Utc::now().timestamp_millis();
        let day_ms = 24 * 60 * 60 * 1_000_i64;
        let mut stored: Vec<Value> = (0..256)
            .map(|index| json!({"id": format!("receipt-{index}"), "createdAt": now - 6 * day_ms}))
            .collect();
        stored.push(json!({"id": "expired", "createdAt": now - 8 * day_ms}));
        save(
            &SessionStateService::new(&db),
            "notifications:owner",
            stored,
        )
        .unwrap();

        let notice = json!({"id": "receipt-0", "title": "Reminder"});
        assert!(!publish(&db, "owner", "receipt-0", &notice).unwrap());
        assert!(visible(&db, "other").unwrap().is_empty());
        assert!(publish(&db, "other", "receipt-0", &notice).unwrap());
        assert_eq!(visible(&db, "owner").unwrap().len(), 256);

        let notice = json!({"id": "expired", "title": "New reminder"});
        assert!(publish(&db, "owner", "expired", &notice).unwrap());
        let retained = visible(&db, "owner").unwrap();
        assert_eq!(retained.len(), 256);
        assert_eq!(retained[0]["id"], "expired");
        assert_eq!(retained[0]["notification"], notice);
        assert_eq!(retained[1]["id"], "receipt-0");
        assert_eq!(retained[255]["id"], "receipt-254");
        assert_eq!(visible(&db, "other").unwrap().len(), 1);
    }
}
