use super::*;
use crate::{
    db::identifiers::uuidv7,
    services::agent_work::{SOURCES, SQL, enabled, sources::Sources},
    text::js_unsigned_integer,
    time::default_clock,
};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

type Reply = rusqlite::Result<(u16, Value)>;
fn error(code: u16, message: &str) -> Reply {
    Ok((code, json!({"error":message})))
}
fn key(s: &str) -> bool {
    !s.is_empty() && s.encode_utf16().count() <= 512 && !s.chars().any(|c| c < ' ')
}
fn rows(db: &Connection, name: &str, user: &str, agent: &str) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = db.prepare(&SQL[name])?;
    let columns: Vec<String> = stmt.column_names().map(String::from).collect();

    stmt.query_map([user, agent], |row| {
        let mut value = json!({});
        for (i, column) in columns.iter().enumerate() {
            value[column.as_str()] = match column.as_str() {
                "rule" => serde_json::from_str(&row.get::<_, String>(i)?)
                    .map_err(|_| rusqlite::Error::InvalidQuery)?,
                "paused" => json!(row.get::<_, bool>(i)?),
                "revision" | "syncedAt" | "noteRevision" | "dueAt" => {
                    json!(row.get::<_, Option<i64>>(i)?)
                }
                _ => json!(row.get::<_, Option<String>>(i)?),
            };
        }
        Ok(value)
    })?
    .collect()
}
fn create(
    db: &Connection,
    user: &str,
    agent: &str,
    sources: Option<&Sources>,
    mut rule: Value,
    preview: bool,
    now: i64,
) -> Reply {
    let Some(fields) = rule.as_object_mut() else {
        return error(400, "Invalid responsibility");
    };
    if fields.keys().any(|k| {
        !matches!(
            k.as_str(),
            "source"
                | "purpose"
                | "peers"
                | "roomId"
                | "dailyRuns"
                | "leadMinutes"
                | "expiresAt"
                | "quietStartUtc"
                | "quietEndUtc"
                | "resource"
                | "accountId"
        )
    }) {
        return error(400, "Invalid responsibility");
    }
    for field in ["purpose", "roomId", "resource", "accountId"] {
        if let Some(Value::String(value)) = fields.get_mut(field) {
            *value = crate::text::js_trim(value).to_owned();
        }
    }
    if let Some(Value::Array(peers)) = fields.get_mut("peers") {
        for peer in peers {
            if let Value::String(value) = peer {
                *value = crate::text::js_trim(value).to_owned();
            }
        }
    }
    // JSON 8.0 and 8 have the same value in the reference schema.
    for name in [
        "dailyRuns",
        "leadMinutes",
        "quietStartUtc",
        "quietEndUtc",
        "expiresAt",
    ] {
        if let Some(value) = fields.get_mut(name) {
            let Some(number) = js_unsigned_integer(value) else {
                return error(400, "Invalid responsibility");
            };
            *value = json!(number);
        }
    }
    fields.entry("peers").or_insert(json!([]));
    fields.entry("dailyRuns").or_insert(json!(8));
    fields.entry("leadMinutes").or_insert(json!(30));
    let source = rule["source"].as_str().unwrap_or_default();
    let (tool, table) = match source {
        "manual" | "webhook" => ("", ""),
        "memory" => ("memory.search", "sessions"),
        "reminder" => ("memory.search", "reminders"),
        "job" => ("cron.list", "scheduled_jobs"),
        "messenger" => ("messenger.messages", ""),
        "calendar" => ("calendar_events", "calendar_accounts"),
        "email" => ("email_list", "email_accounts"),
        _ => return error(400, "Invalid responsibility"),
    };
    let Some(peers) = rule["peers"].as_array() else {
        return error(400, "Invalid responsibility");
    };
    let room = rule["roomId"].as_str();
    let resource = rule["resource"].as_str();
    let account = rule["accountId"].as_str();
    if matches!(source, "calendar" | "email" | "messenger") != rule.get("accountId").is_some()
        || (rule.get("accountId").is_some() && !account.is_some_and(key))
    {
        return error(400, "Invalid responsibility");
    }
    if !rule["purpose"]
        .as_str()
        .is_some_and(|p| !p.is_empty() && p.encode_utf16().count() <= 2000)
        || peers.len() > 8
        || (!peers.is_empty() && room.is_none())
        || (rule.get("roomId").is_some() && !room.is_some_and(key))
        || (if matches!(source, "manual" | "webhook" | "email") {
            rule.get("resource").is_some()
        } else {
            !resource.is_some_and(key)
        })
        || rule
            .get("expiresAt")
            .is_some_and(|t| !t.as_i64().is_some_and(|v| v > 0 && v <= 8640000000000000))
        || !rule["dailyRuns"]
            .as_u64()
            .is_some_and(|n| (1..=48).contains(&n))
        || !rule["leadMinutes"].as_u64().is_some_and(|n| n <= 1440)
        || (["quietStartUtc", "quietEndUtc"]
            .iter()
            .any(|k| rule.get(*k).is_some())
            && !["quietStartUtc", "quietEndUtc"]
                .iter()
                .all(|k| rule[*k].as_u64().is_some_and(|n| n <= 23)))
    {
        return error(400, "Invalid responsibility");
    }
    let mut audience = Vec::with_capacity(peers.len() + 1);
    for peer in peers {
        let Some(id) = peer.as_str().filter(|s| key(s) && !audience.contains(s)) else {
            return error(400, "Invalid responsibility");
        };
        audience.push(id);
    }
    if audience.contains(&agent)
        || (matches!(source, "email" | "calendar" | "messenger") && sources.is_none())
        || rule["expiresAt"].as_i64().is_some_and(|t| t <= now)
        || db
            .prepare(&SQL["denied"])?
            .exists(params![user, tool, peers.len() as i64])?
        || (!table.is_empty()
            && !db
                .prepare(&format!(
                    "SELECT 1 FROM {table} WHERE user_id=? AND id=?{}",
                    if account.is_some() {
                        " AND status='connected'"
                    } else {
                        ""
                    }
                ))?
                .exists(params![user, account.or(resource)])?)
    {
        return error(403, "Check source access, Jait model and team membership");
    }
    audience.insert(0, agent);
    for target in &audience {
        if !db.prepare(&SQL["grant"])?.exists(params![
            target,
            user,
            room,
            room,
            tool,
            tool,
            peers.len() as i64
        ])? {
            return error(403, "Check source access, Jait model and team membership");
        }
    }
    if source == "messenger" && !sources.is_some_and(|s| s.allows_room(user, &rule)) {
        return error(403, "Check source access, Jait model and team membership");
    }
    if preview {
        return Ok((
            200,
            json!({"rule":rule,"audience":audience,"workspace":"general"}),
        ));
    }
    let id = uuidv7().to_string();
    let resource = account
        .map(|a| json!([a, resource.unwrap_or("inbox")]).to_string())
        .unwrap_or_else(|| resource.unwrap_or(&id).to_owned());
    let mut result = json!({"id":id,"revision":1});
    let hash = if source == "webhook" {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|_| rusqlite::Error::InvalidQuery)?;
        let secret = hex::encode(bytes);
        result["secret"] = json!(secret);
        Some(hex::encode(Sha256::digest(secret.as_bytes())))
    } else {
        None
    };
    db.execute(
        &SQL["create"],
        params![
            id,
            user,
            agent,
            source,
            resource,
            rule.to_string(),
            now,
            hash
        ],
    )?;
    if source == "manual" {
        db.query_row(
            &SQL["event"],
            params![user, source, id, id, "1", now, None::<i64>, 0],
            |_| Ok(()),
        )?;
    }
    Ok((200, result))
}
fn handle(
    db: &Connection,
    user: &str,
    agent: &str,
    body: Option<Value>,
    now: i64,
    sources: Option<&Sources>,
) -> Reply {
    if !db.prepare(&SQL["owner"])?.exists([user, agent])? {
        return error(404, "Agent unavailable");
    }
    let Some(body) = body else {
        let available = if sources.is_some() {
            SOURCES
        } else {
            crate::services::agent_work::INTERNAL_SOURCES
        };
        return Ok((
            200,
            json!({"sources":available,"subscriptions":rows(db,"subscriptions",user,agent)?,"work":rows(db,"work",user,agent)?}),
        ));
    };
    let action = body["action"].as_str().unwrap_or_default();
    // Every required field is checked below. Reject surplus fields before any write.
    let field_count = match action {
        "preview" | "create" => 2,
        "pause" | "note" => 4,
        "remove" | "retry" => 3,
        _ => return error(400, "Invalid responsibility"),
    };
    if body.as_object().map(|fields| fields.len()) != Some(field_count) {
        return error(400, "Invalid responsibility");
    }
    if matches!(action, "preview" | "create") {
        return create(
            db,
            user,
            agent,
            sources,
            body["rule"].clone(),
            action == "preview",
            now,
        );
    }
    let (Some(id), Some(rev)) = (
        body["id"].as_str().filter(|s| key(s)),
        js_unsigned_integer(&body["revision"])
            .filter(|n| *n <= 9_007_199_254_740_991)
            .and_then(|n| i64::try_from(n).ok()),
    ) else {
        return error(400, "Invalid responsibility");
    };
    let changed = match action {
        "pause" if body["paused"].is_boolean() => db.query_row(
            &SQL["edit"],
            params![body["paused"].as_bool(), id, user, agent, rev],
            |_| Ok(()),
        ),
        "note"
            if body["note"]
                .as_str()
                .is_some_and(|s| s.encode_utf16().count() <= 4000) =>
        {
            db.query_row(
                &SQL["note"],
                params![body["note"].as_str(), id, rev, user, agent],
                |_| Ok(()),
            )
        }
        "retry" => db.query_row(
            &SQL["retry"],
            params![now, id, rev, user, agent],
            |_| Ok(()),
        ),
        "remove" => db.query_row(&SQL["remove"], params![id, user, agent, rev], |_| Ok(())),
        _ => return error(400, "Invalid responsibility"),
    }
    .optional()?;
    if changed.is_none() {
        return error(409, "Work changed or unavailable");
    }
    Ok((200, json!({"ok":true})))
}
fn subscription_no_store(mut response: Response) -> Response {
    response.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

pub(super) async fn subscriptions(
    Path(agent): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    if !enabled() {
        return error_response(404, "Unavailable");
    }
    let user = match auth::require_user(&state.auth, request.headers()).await {
        Ok(user) => user.id,
        Err(r) => return *r,
    };
    let body = if request.method() == "POST" {
        let Ok(bytes) = axum::body::to_bytes(request.into_body(), 65536).await else {
            return subscription_no_store(error_response(400, "Invalid body"));
        };
        let Ok(v) = serde_json::from_slice(&bytes) else {
            return subscription_no_store(error_response(400, "Invalid body"));
        };
        Some(v)
    } else {
        None
    };
    let sources = state.responsibility_sources.clone();
    let response = match run(&state, move |db| {
        let behavior = if body.is_some() {
            rusqlite::TransactionBehavior::Immediate
        } else {
            rusqlite::TransactionBehavior::Deferred
        };
        let tx = rusqlite::Transaction::new_unchecked(db, behavior)?;
        let result = handle(
            &tx,
            &user,
            &agent,
            body,
            default_clock()(),
            sources.as_ref(),
        )?;
        tx.commit()?;
        Ok(result)
    })
    .await
    {
        Ok((code, data)) => json_response(code, data),
        Err(r) => *r,
    };
    subscription_no_store(response)
}
pub(super) async fn hook(
    Path(id): Path<String>,
    State(state): State<ThreadRoutes>,
    request: Request,
) -> Response {
    if !enabled() {
        return error_response(404, "Unavailable");
    }
    let (parts, body) = request.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 8192).await else {
        return json_response(
            413,
            json!({"statusCode":413,"code":"FST_ERR_CTP_BODY_TOO_LARGE",
                   "error":"Payload Too Large","message":"Request body is too large"}),
        );
    };
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Event {
        item: String,
        revision: String,
        timestamp: Value,
    }
    let Ok(e) = serde_json::from_slice::<Event>(&bytes) else {
        return error_response(400, "Invalid event");
    };
    // The webhook schema uses opaque, length-bounded identifiers. Validate
    // them before checking credentials, independently of subscription rules.
    let now = default_clock()();
    let event_key = |s: &str| !s.contains('\0') && (1..=512).contains(&s.encode_utf16().count());
    let Some(timestamp) = js_unsigned_integer(&e.timestamp).and_then(|v| i64::try_from(v).ok())
    else {
        return error_response(400, "Invalid event");
    };
    if timestamp <= 0
        || now.abs_diff(timestamp) > 300_000
        || !event_key(&e.item)
        || !event_key(&e.revision)
    {
        return error_response(400, "Invalid event");
    }
    let mut tokens = parts.headers.get_all("x-hook-token").iter();
    let (Some(token), None) = (tokens.next(), tokens.next()) else {
        return error_response(401, "Unauthorized");
    };
    let hash = hex::encode(Sha256::digest(token.as_bytes()));
    match run(&state, move |db| {
        let now = default_clock()();
        if now.abs_diff(timestamp) > 300_000 {
            return error(400, "Invalid event");
        }
        let tx =
            rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        let Some((user, expected)) = tx
            .query_row(&SQL["webhook"], params![id, now], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })
            .optional()?
        else {
            return error(401, "Unauthorized");
        };
        if !expected.is_some_and(|s| bool::from(s.as_bytes().ct_eq(hash.as_bytes()))) {
            return error(401, "Unauthorized");
        }
        tx.query_row(
            &SQL["event"],
            params![user, "webhook", id, e.item, e.revision, now, None::<i64>, 0],
            |_| Ok(()),
        )
        .optional()?;
        tx.commit()?;
        Ok((200, json!({"ok":true})))
    })
    .await
    {
        Ok((code, data)) => json_response(code, data),
        Err(r) => *r,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_subscription_lifecycle() {
        let db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute(
            "INSERT INTO persona_agents VALUES('a','u',?,'v1')",
            [json!({"providerId":"jait"}).to_string()],
        )
        .unwrap();
        let request =
            json!({"action":"create","rule":{"purpose":"Prepare brief","source":"manual"}});
        assert_eq!(
            handle(&db, "other", "a", Some(request.clone()), 1000, None)
                .unwrap()
                .0,
            404
        );
        let (code, data) = handle(&db, "u", "a", Some(request), 1000, None).unwrap();
        assert_eq!(code, 200);
        let list = handle(&db, "u", "a", None, 1000, None).unwrap().1;
        assert_eq!(list["work"][0]["state"], "ready");
        assert_eq!(list["subscriptions"][0]["paused"], false);
        let pause = json!({"action":"pause","id":data["id"],"paused":true,"revision":1});
        for code in [200, 409] {
            assert_eq!(
                handle(&db, "u", "a", Some(pause.clone()), 1000, None)
                    .unwrap()
                    .0,
                code
            );
        }
    }

    #[test]
    fn previews_match_live_rules_grants_defaults_and_denials() {
        use crate::services::agent_work::contract_tests::{reference, team};
        let db = team();
        let now = 1_800_000_000_000;
        let expected = reference();
        let visibility = handle(&db, "owner", "manager", None, now, None).unwrap().1;
        assert_eq!(visibility["sources"], expected["visibility"]);
        let rules = expected["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 23);
        for (i, case) in rules.iter().enumerate() {
            let mut rule = case["input"].clone();
            if rule["dailyRuns"] == 48 {
                rule["dailyRuns"] = json!(48.0);
            }
            let (code, result) = handle(
                &db,
                "owner",
                "manager",
                Some(json!({"action":"preview","rule":rule})),
                now,
                None,
            )
            .unwrap();
            assert_eq!(json!(code), case["status"], "case {i}: {result}");
            assert_eq!(result["rule"], case["rule"], "case {i}");
        }
        let after = handle(&db, "owner", "manager", None, now, None).unwrap().1;
        assert_eq!(after["subscriptions"], json!([]));
        assert_eq!(after["work"], json!([]));
    }
}
