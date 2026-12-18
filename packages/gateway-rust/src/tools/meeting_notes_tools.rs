//! Native `meeting.notes.*` tools over the owner-scoped Markdown note store.
use crate::{
    db::worker::DatabaseWorker,
    services::{meeting_notes::MeetingNotes, users::UserService},
};
use serde_json::{Value, json};
use std::sync::LazyLock;

const BODY_LIMIT: usize = 24 * 1024 * 1024;
const READ_PAGE_UNITS: usize = 8_000;
const OWNER_ONLY: &str = "Meeting notes are available only to the gateway owner.";

pub fn definitions() -> &'static Vec<Value> {
    static DATA: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("meeting-notes-metadata.json"))
            .expect("embedded meeting note tool definitions")
    });
    &DATA
}

fn failure(message: &str) -> Value {
    json!({"ok": false, "message": message})
}

fn destination_link(id: &str) -> Value {
    json!([{
        "href": format!("/memory?meeting={id}"),
        "label": "Open meeting note in Memory"
    }])
}

fn valid_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
        && uuid::Uuid::parse_str(value).is_ok()
}

fn integer(value: &Value, min: i64, max: i64) -> Option<i64> {
    value.as_i64().filter(|number| (min..=max).contains(number))
}

fn defaulted_integer(input: &Value, key: &str, default: i64, min: i64, max: i64) -> Option<i64> {
    match input.get(key) {
        None => Some(default),
        Some(value) => integer(value, min, max),
    }
}

/// Executes one note tool against `connection`. The caller has already checked
/// owner status; `user` scopes every query to that owner's notes.
pub(crate) fn execute_as_owner(
    connection: &rusqlite::Connection,
    name: &str,
    input: &Value,
    user: &str,
) -> Value {
    let notes = MeetingNotes::new(connection);
    match name {
        "meeting.notes.list" => {
            if !input.is_object() && !input.is_null() {
                return failure("Invalid meeting note list parameters.");
            }
            let query = match input.get("query") {
                None => "",
                Some(Value::String(query)) if query.encode_utf16().count() <= 256 => query,
                _ => return failure("Invalid meeting note list parameters."),
            };
            let Some(offset) = defaulted_integer(input, "offset", 0, 0, 2_147_483_647) else {
                return failure("Invalid meeting note list parameters.");
            };
            let Some(limit) = defaulted_integer(input, "limit", 25, 1, 100) else {
                return failure("Invalid meeting note list parameters.");
            };
            let mut rows = match notes.list(user, limit + 1, offset, query.trim()) {
                Ok(rows) => rows,
                Err(_) => return failure("Meeting notes are unavailable."),
            };
            let has_more = rows.len() as i64 > limit;
            rows.truncate(limit as usize);
            let page: Vec<Value> = rows
                .into_iter()
                .filter_map(|note| serde_json::to_value(note).ok())
                .collect();
            json!({
                "ok": true,
                "message": format!("Found {} meeting notes.", page.len()),
                "data": {
                    "notes": page,
                    "nextOffset": if has_more { json!(offset + limit) } else { Value::Null }
                }
            })
        }
        "meeting.notes.read" => {
            let Some(id) = input.get("id").and_then(Value::as_str) else {
                return failure("Invalid meeting note read parameters.");
            };
            let Some(offset) = defaulted_integer(input, "offset", 0, 0, 2_147_483_647) else {
                return failure("Invalid meeting note read parameters.");
            };
            if !valid_uuid(id) {
                return failure("Invalid meeting note read parameters.");
            }
            let page = match notes.read_page(user, id, offset as usize, READ_PAGE_UNITS) {
                Ok(page) => page,
                Err(_) => return failure("Meeting notes are unavailable."),
            };
            let Some(page) = page else {
                return failure("Meeting note not found.");
            };
            let mut data = serde_json::to_value(page).unwrap_or_else(|_| json!({}));
            data["destinationLinks"] = destination_link(id);
            json!({"ok": true, "message": "Read meeting note.", "data": data})
        }
        "meeting.notes.update" => {
            let Some(id) = input.get("id").and_then(Value::as_str) else {
                return failure("Invalid meeting note edit.");
            };
            let Some(revision) = input.get("revision") else {
                return failure("Invalid meeting note edit.");
            };
            let Some(markdown) = input.get("markdown").and_then(Value::as_str) else {
                return failure("Invalid meeting note edit.");
            };
            let Some(revision) = integer(revision, 1, 2_147_483_646) else {
                return failure("Invalid meeting note edit.");
            };
            if !valid_uuid(id) {
                return failure("Invalid meeting note edit.");
            }
            // Match `Buffer.byteLength(JSON.stringify(parsed.data))` in TS. Key
            // order does not change the encoded byte count.
            let payload = json!({"markdown": markdown, "revision": revision, "id": id});
            let bytes = serde_json::to_vec(&payload)
                .map(|encoded| encoded.len())
                .unwrap_or(usize::MAX);
            if bytes > BODY_LIMIT {
                return failure("Invalid meeting note edit.");
            }
            let saved = match notes.update(user, id, markdown, revision as i32) {
                Ok(saved) => saved,
                Err(_) => return failure("Meeting notes are unavailable."),
            };
            let Some(revision) = saved else {
                return failure(
                    "Meeting note missing or changed. Read the note again before updating.",
                );
            };
            json!({
                "ok": true,
                "message": "Updated meeting note.",
                "data": {
                    "id": id,
                    "revision": revision,
                    "destinationLinks": destination_link(id)
                }
            })
        }
        _ => failure("Unknown meeting note tool."),
    }
}

pub async fn execute(
    db: &DatabaseWorker,
    name: &str,
    input: &Value,
    user_id: Option<&str>,
) -> Value {
    let Some(user_id) = user_id.filter(|user| !user.is_empty()).map(str::to_owned) else {
        return failure(OWNER_ONLY);
    };
    let name = name.to_owned();
    let input = input.clone();
    let result = db
        .clone()
        .run(move |connection| {
            let owner = UserService::new(connection).is_owner(&user_id)?;
            Ok(if owner {
                execute_as_owner(connection, &name, &input, &user_id)
            } else {
                failure(OWNER_ONLY)
            })
        })
        .await;
    result.unwrap_or_else(|_| failure("Meeting notes are unavailable."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE users (id TEXT PRIMARY KEY, created_at TEXT NOT NULL);
             CREATE TABLE meeting_notes (
                 id TEXT PRIMARY KEY,
                 user_id TEXT NOT NULL,
                 path TEXT NOT NULL,
                 started_at TEXT NOT NULL,
                 markdown TEXT NOT NULL,
                 revision INTEGER NOT NULL
             );",
        )
        .unwrap();
        db
    }

    const ID: &str = "11111111-1111-4111-8111-111111111111";

    fn seed_notes(db: &Connection) {
        db.execute(
            "INSERT INTO users (id, created_at) VALUES ('owner', '2026-01-01T00:00:00Z'), ('member', '2026-01-02T00:00:00Z')",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO meeting_notes VALUES (?1, 'owner', 'Meetings/2026/One.md', '2026-01-02T03:04:05Z', 'héllo 😀 world', 3)",
            [ID],
        )
        .unwrap();
        db.execute(
            "INSERT INTO meeting_notes VALUES ('33333333-3333-4333-8333-333333333333', 'owner', 'Meetings/2025/Two.md', '2025-01-02T03:04:05Z', 'second note', 1)",
            [],
        )
        .unwrap();
        db.execute(
            "INSERT INTO meeting_notes VALUES ('22222222-2222-4222-8222-222222222222', 'member', 'Secret.md', '2026-01-01T00:00:00Z', 'private', 1)",
            [],
        )
        .unwrap();
    }

    #[test]
    fn list_and_page_read_match_ts_outputs() {
        let db = database();
        seed_notes(&db);
        let listed = execute_as_owner(&db, "meeting.notes.list", &json!({"limit": 1}), "owner");
        assert_eq!(listed["message"], "Found 1 meeting notes.");
        assert_eq!(listed["data"]["notes"][0]["id"], ID);
        assert_eq!(
            listed["data"]["notes"][0]["startedAt"],
            "2026-01-02T03:04:05Z"
        );
        assert_eq!(listed["data"]["nextOffset"], 1);

        let searched = execute_as_owner(
            &db,
            "meeting.notes.list",
            &json!({"query": "  😀  "}),
            "owner",
        );
        assert_eq!(searched["data"]["notes"].as_array().unwrap().len(), 1);

        let first = execute_as_owner(
            &db,
            "meeting.notes.read",
            &json!({"id": ID, "offset": 0}),
            "owner",
        );
        assert_eq!(first["message"], "Read meeting note.");
        assert_eq!(first["data"]["revision"], 3);
        assert_eq!(
            first["data"]["destinationLinks"][0]["href"],
            format!("/memory?meeting={ID}")
        );
    }

    #[test]
    fn update_requires_matching_revision_and_scopes_to_owner() {
        let db = database();
        seed_notes(&db);
        let updated = execute_as_owner(
            &db,
            "meeting.notes.update",
            &json!({"id": ID, "revision": 3, "markdown": "new body"}),
            "owner",
        );
        assert_eq!(updated["message"], "Updated meeting note.");
        assert_eq!(updated["data"]["id"], ID);
        assert_eq!(updated["data"]["revision"], 4);

        let stale = execute_as_owner(
            &db,
            "meeting.notes.update",
            &json!({"id": ID, "revision": 3, "markdown": "overwrite"}),
            "owner",
        );
        assert_eq!(
            stale["message"],
            "Meeting note missing or changed. Read the note again before updating."
        );
        let other_owner = execute_as_owner(
            &db,
            "meeting.notes.read",
            &json!({"id": "22222222-2222-4222-8222-222222222222"}),
            "owner",
        );
        assert_eq!(other_owner["message"], "Meeting note not found.");
    }

    #[test]
    fn validation_errors_match_ts() {
        let db = database();
        seed_notes(&db);
        assert_eq!(
            execute_as_owner(&db, "meeting.notes.list", &json!({"limit": 101}), "owner")["message"],
            "Invalid meeting note list parameters."
        );
        assert_eq!(
            execute_as_owner(
                &db,
                "meeting.notes.read",
                &json!({"id": "not-a-uuid"}),
                "owner"
            )["message"],
            "Invalid meeting note read parameters."
        );
        assert_eq!(
            execute_as_owner(
                &db,
                "meeting.notes.update",
                &json!({"id": ID, "revision": 0, "markdown": ""}),
                "owner"
            )["message"],
            "Invalid meeting note edit."
        );
        for input in [
            json!({"query": null}),
            json!({"offset": null}),
            json!({"limit": null}),
            json!([]),
            json!("bad"),
        ] {
            assert_eq!(
                execute_as_owner(&db, "meeting.notes.list", &input, "owner")["message"],
                "Invalid meeting note list parameters."
            );
        }
        assert_eq!(
            execute_as_owner(
                &db,
                "meeting.notes.read",
                &json!({"id": ID, "offset": null}),
                "owner"
            )["message"],
            "Invalid meeting note read parameters."
        );
        assert_eq!(
            execute_as_owner(&db, "meeting.notes.list", &json!(null), "owner")["ok"],
            true
        );
    }
}
