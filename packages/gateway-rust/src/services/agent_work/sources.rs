use super::*;
use crate::{
    routes::messenger::NativeMessengerService,
    services::{
        calendar::service::CalendarService,
        email::{EmailService, ListMessagesOptions},
    },
};
use futures_util::{StreamExt, stream};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

type Key = (String, String, String);
#[derive(Clone)]
struct Item {
    revision: String,
    evidence: String,
    start: Option<i64>,
}
type Items = BTreeMap<String, Item>;
#[derive(Clone)]
pub(crate) struct Sources {
    pub calendar: Arc<CalendarService>,
    pub email: Arc<EmailService>,
    pub messenger: Arc<NativeMessengerService>,
    cache: Arc<Mutex<HashMap<Key, Items>>>,
}
#[derive(Clone)]
struct Source {
    key: Key,
    rule: Value,
    cursor: Option<String>,
    synced: i64,
}
fn digest(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}
fn clip(v: &Value, n: usize) -> String {
    crate::text::utf16_truncate(v.as_str().unwrap_or_default(), n)
}
fn project(source: &str, rule: &Value, data: &Value, now: i64) -> Option<Items> {
    let account = &rule["accountId"];
    let resource = &rule["resource"];
    let mut items = Items::new();
    if source == "messenger" {
        if data["assistantAccess"] != true
            || data["status"] != "ready"
            || data["session"]["userId"] != *account
            || data["selectedRoomId"] != *resource
            || !data["rooms"]
                .as_array()?
                .iter()
                .any(|r| r["id"] == *resource && r["membership"] == "join" && r["hidden"] == false)
        {
            return None;
        }
        for m in data["messages"]
            .as_array()?
            .iter()
            .rev()
            .filter(|m| {
                ["own", "failed", "pending", "unableToDecrypt"]
                    .iter()
                    .all(|k| m[*k] == false)
            })
            .take(200)
        {
            let id = m["id"].as_str()?;
            let revision = digest(m["body"].as_str()?);
            let evidence = json!([m["sender"], m["timestamp"], clip(&m["body"], 4000)]).to_string();
            if items
                .get(id)
                .is_some_and(|item| item.revision != revision || item.evidence != evidence)
            {
                return None;
            }
            items.insert(
                id.to_owned(),
                Item {
                    revision,
                    evidence,
                    start: None,
                },
            );
        }
    } else if source == "email" {
        for m in data["messages"]
            .as_array()?
            .iter()
            .filter(|m| m["isDraft"] != true)
            .take(50)
        {
            let id = m["id"].as_str()?;
            let evidence = json!([m["from"], m["subject"], m["date"], m["snippet"]]).to_string();
            if items.get(id).is_some_and(|item| item.evidence != evidence) {
                return None;
            }
            items.insert(
                id.into(),
                Item {
                    revision: id.into(),
                    evidence,
                    start: None,
                },
            );
        }
    } else {
        let events = data["events"].as_array()?;
        if events.len() >= 250 {
            return None;
        }
        for e in events
            .iter()
            .filter(|e| e["calendarId"] == *resource && e["status"] != "cancelled")
        {
            let Some(start) = e["start"]
                .as_str()
                .and_then(crate::services::subscription_usage_fetchers::js_date_parse)
            else {
                continue;
            };
            if start <= now {
                continue;
            }
            let evidence = json!([
                e["title"],
                e["start"],
                e["end"],
                e["location"],
                clip(&e["description"], 3000)
            ])
            .to_string();
            let id = e["id"].as_str()?;
            if items.get(id).is_some_and(|item| item.evidence != evidence) {
                return None;
            }
            items.insert(
                id.into(),
                Item {
                    revision: digest(&evidence),
                    evidence,
                    start: Some(start),
                },
            );
        }
    }
    Some(items)
}
fn selected(db: &Connection, row: &Source, now: i64) -> rusqlite::Result<bool> {
    let (user, source, resource) = &row.key;
    let tool = match source.as_str() {
        "messenger" => "messenger.messages",
        "calendar" => "calendar_events",
        "email" => "email_list",
        _ => return Ok(false),
    };
    let peers = row.rule["peers"].as_array().map_or(0, Vec::len);
    if db
        .prepare_cached(&SQL["denied"])?
        .exists(params![user, tool, peers as i64])?
    {
        return Ok(false);
    }
    static SELECTED: LazyLock<String> = LazyLock::new(|| {
        format!(
            "SELECT 1 FROM ({}) WHERE user_id=?2 AND source=?3 AND resource=?4 AND cursor IS ?5",
            SQL["sources"]
        )
    });
    db.prepare_cached(&SELECTED)?
        .exists(params![now, user, source, resource, row.cursor])
}

fn persist(
    db: &mut Connection,
    row: &Source,
    items: Option<&Items>,
    now: i64,
) -> rusqlite::Result<bool> {
    let (user, source, resource) = &row.key;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // A previously selected source may have been paused, disabled, changed
    // hands or advanced its cursor while the connector call was outstanding.
    if !selected(&tx, row, now)? {
        return Ok(false);
    }
    let Some(items) = items else {
        tx.execute(
            &SQL["saveCursor"],
            params![
                user,
                source,
                resource,
                row.cursor.as_deref().unwrap_or("null"),
                now,
                "Sync unavailable"
            ],
        )?;
        tx.commit()?;
        return Ok(false);
    };
    let last: Option<Vec<(String, String)>> =
        serde_json::from_str(row.cursor.as_deref().unwrap_or("null"))
            .map_err(|_| rusqlite::Error::InvalidQuery)?;
    let initial = last.is_none();
    let before: BTreeMap<_, _> = last.unwrap_or_default().into_iter().collect();
    let after: Vec<_> = items
        .iter()
        .map(|(id, item)| (id, &item.revision))
        .collect();
    let calendar = source == "calendar";
    let gap = !calendar
        && !before.is_empty()
        && items.len() >= if source == "email" { 50 } else { 200 }
        && !items.keys().any(|id| before.contains_key(id));
    for (id, item) in items {
        if (!calendar && initial) || before.get(id) == Some(&item.revision) {
            continue;
        }
        let revision = if calendar {
            uuidv7().to_string()
        } else {
            item.revision.clone()
        };
        tx.query_row(
            &SQL["event"],
            params![user, source, resource, id, revision, now, item.start, 0],
            |_| Ok(()),
        )
        .optional()?;
    }
    if calendar {
        for id in before.keys().filter(|id| !items.contains_key(*id)) {
            tx.query_row(
                &SQL["event"],
                params![
                    user,
                    source,
                    resource,
                    id,
                    uuidv7().to_string(),
                    now,
                    None::<i64>,
                    1
                ],
                |_| Ok(()),
            )?;
        }
    }
    tx.execute(
        &SQL["saveCursor"],
        params![
            user,
            source,
            resource,
            json!(after).to_string(),
            now,
            gap.then_some("History gap")
        ],
    )?;
    tx.commit()?;
    Ok(true)
}
impl Sources {
    pub(crate) fn new(
        calendar: Arc<CalendarService>,
        email: Arc<EmailService>,
        messenger: Arc<NativeMessengerService>,
    ) -> Self {
        Self {
            calendar,
            email,
            messenger,
            cache: Default::default(),
        }
    }
    pub(crate) fn allows_room(&self, user: &str, rule: &Value) -> bool {
        let (Some(account), Some(room)) = (rule["accountId"].as_str(), rule["resource"].as_str())
        else {
            return false;
        };
        self.messenger.agent_room_allowed(user, account, room)
    }

    async fn fetch(&self, row: &Source) -> Option<Items> {
        let (user, source, _) = &row.key;
        let rule = &row.rule;
        let account = rule["accountId"].as_str()?;
        let now = default_clock()();
        let data = match source.as_str() {
            "messenger" => {
                self.messenger
                    .agent_snapshot(user, account, rule["resource"].as_str()?)?
            }
            "calendar" => self
                .calendar
                .list_events(
                    Some(user),
                    Some(account),
                    &json!({
                        "calendarId":rule["resource"],"limit":250,"timeMin":iso(now).ok()?,
                        "timeMax":iso(now+604800000).ok()?
                    }),
                )
                .await
                .ok()?,
            "email" => self
                .email
                .list_messages(
                    Some(user),
                    Some(account),
                    ListMessagesOptions {
                        folder: Some("inbox".into()),
                        query: None,
                        limit: Some(50.),
                    },
                )
                .await
                .ok()?,
            _ => return None,
        };
        if source != "messenger"
            && (data["account"]["id"] != account || data["account"]["userId"] != user.as_str())
        {
            return None;
        }
        project(source, rule, &data, now)
    }
    pub(super) fn evidence(&self, w: &Work) -> Option<Value> {
        let source = w.rule["source"].as_str()?;
        if !matches!(source, "messenger" | "calendar" | "email") {
            return Some(Value::Null);
        }
        let key = (w.user.clone(), source.into(), w.resource.clone());
        let item = self.cache.lock().ok()?.get(&key)?.get(&w.item)?.clone();
        let now = default_clock()();
        if item.start.is_some_and(|s| s <= now) {
            return None;
        }
        if source == "messenger" {
            let snapshot = self.messenger.agent_snapshot(
                &w.user,
                w.rule["accountId"].as_str()?,
                w.rule["resource"].as_str()?,
            )?;
            if project(source, &w.rule, &snapshot, now)?
                .get(&w.item)?
                .revision
                != item.revision
            {
                return None;
            }
        }
        Some(json!(crate::text::utf16_truncate(&item.evidence, 6000)))
    }
    async fn refresh(&self, worker: &DatabaseWorker, stop: &ProcessCancellation, row: Source) {
        let key = row.key.clone();
        let initial = row.clone();
        let allowed = worker
            .run(move |db| Ok(selected(db, &initial, default_clock()())?))
            .await
            .unwrap_or(false);
        let items = if allowed && !stop.is_cancelled() {
            tokio::time::timeout(Duration::from_secs(12), self.fetch(&row))
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let stopped = stop.clone();
        let messenger = self.messenger.clone();
        let published = worker
            .run_mut(move |db| {
                if stopped.is_cancelled() {
                    return Ok(None);
                }
                if row.key.1 == "messenger"
                    && !messenger.agent_room_allowed(
                        &row.key.0,
                        row.rule["accountId"].as_str().unwrap_or_default(),
                        row.rule["resource"].as_str().unwrap_or_default(),
                    )
                {
                    return Ok(None);
                }
                if persist(db, &row, items.as_ref(), default_clock()())? {
                    Ok(items)
                } else {
                    Ok(None)
                }
            })
            .await
            .ok()
            .flatten();
        if let Ok(mut cache) = self.cache.lock() {
            if let Some(items) = published.filter(|_| !stop.is_cancelled()) {
                cache.insert(key, items);
            } else {
                cache.remove(&key);
            }
        }
    }

    pub(super) async fn sync(&self, worker: &DatabaseWorker, stop: &ProcessCancellation) {
        let now = default_clock()();
        let Ok(rows) = worker
            .run(move |db| {
                let mut stmt = db.prepare(&SQL["sources"])?;
                let mut rows = Vec::new();
                let mut query = stmt.query([now])?;
                while let Some(row) = query.next()? {
                    let rule: String = row.get(3)?;
                    let Ok(rule) = serde_json::from_str(&rule) else {
                        continue;
                    };
                    rows.push(Source {
                        key: (row.get(0)?, row.get(1)?, row.get(2)?),
                        rule,
                        cursor: row.get(4)?,
                        synced: row.get::<_, Option<i64>>(5)?.unwrap_or_default(),
                    });
                }
                Ok(rows)
            })
            .await
        else {
            return;
        };
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain(|k, _| rows.iter().any(|r| &r.key == k));
        }
        let ready = rows
            .into_iter()
            .filter(|r| {
                now.saturating_sub(r.synced) >= if r.key.1 == "messenger" { 5000 } else { 60000 }
                    || !self
                        .cache
                        .lock()
                        .is_ok_and(|cache| cache.contains_key(&r.key))
            })
            .take(4);
        stream::iter(ready)
            .for_each_concurrent(4, |row| self.refresh(worker, stop, row))
            .await;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_source_scope() {
        let mut data = json!({"status":"ready","assistantAccess":true,"selectedRoomId":"r","rooms":[{"id":"r","membership":"join","hidden":false}],"session":{"userId":"a"},"messages":[{"id":"m","body":"ok","own":false,"failed":false,"pending":false,"unableToDecrypt":false}]});
        let rule = json!({"accountId":"a","resource":"r"});
        assert_eq!(project("messenger", &rule, &data, 0).unwrap().len(), 1);
        data["messages"][0]["unableToDecrypt"] = json!(true);
        assert!(project("messenger", &rule, &data, 0).unwrap().is_empty());
        data["assistantAccess"] = json!(false);
        assert!(project("messenger", &rule, &data, 0).is_none());
    }

    #[test]
    fn paused_profile_discards_pending_inbox_refresh() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            r#"INSERT INTO persona_agents VALUES('manager','owner','{"providerId":"jait"}','v1');"#,
        )
        .unwrap();
        let mut row = Source {
            key: ("owner".into(), "email".into(), "mail".into()),
            rule: json!({"accountId":"mail","resource":"mail"}),
            cursor: None,
            synced: 0,
        };
        db.execute(
            &SQL["create"],
            params![
                "sub",
                "owner",
                "manager",
                "email",
                "mail",
                row.rule.to_string(),
                0,
                None::<String>
            ],
        )
        .unwrap();

        let read_cursor = |db: &Connection| {
            db.query_row(
                "SELECT cursor,synced_ms,gap FROM agent_source_cursors",
                [],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                    ))
                },
            )
            .unwrap()
        };
        let count_events = |db: &Connection| {
            db.query_row("SELECT count(*) FROM agent_events", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        let old = json!({"id":"old","snippet":"Accepted baseline"});
        let baseline = project("email", &row.rule, &json!({"messages":[old]}), 0).unwrap();
        assert!(persist(&mut db, &row, Some(&baseline), 0).unwrap());
        let before = read_cursor(&db);
        row.cursor = Some(before.0.clone());

        let snapshot = json!({"messages":[old, {"id":"late","snippet":"Fetched before pause"}]});
        let late = project("email", &row.rule, &snapshot, 61_000).unwrap();
        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='manager'",
            [],
        )
        .unwrap();
        for items in [Some(&late), None] {
            assert!(!persist(&mut db, &row, items, 61_000).unwrap());
            assert_eq!(read_cursor(&db), before);
            assert_eq!(count_events(&db), 0);
        }

        db.execute(
            "UPDATE persona_agents SET data=json_set(data,'$.paused',json('false')) WHERE id='manager'",
            [],
        )
        .unwrap();
        assert!(persist(&mut db, &row, Some(&late), 122_000).unwrap());
        assert_ne!(read_cursor(&db).0, before.0);
        assert_eq!(count_events(&db), 1);
    }

    #[test]
    fn conflicting_email_items_preserve_cursor_until_valid_refresh() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            r#"INSERT INTO persona_agents VALUES('manager','owner','{"providerId":"jait"}','v1');"#,
        )
        .unwrap();
        let mut row = Source {
            key: ("owner".into(), "email".into(), "mail".into()),
            rule: json!({"accountId":"mail","resource":"mail"}),
            cursor: None,
            synced: 0,
        };
        db.execute(
            &SQL["create"],
            params![
                "sub",
                "owner",
                "manager",
                "email",
                "mail",
                row.rule.to_string(),
                0,
                None::<String>
            ],
        )
        .unwrap();

        let cursor = |db: &Connection| {
            db.query_row(&SQL["synced"], params!["owner", "email", "mail"], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
        };
        let count_events = |db: &Connection| {
            db.query_row("SELECT count(*) FROM agent_events", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        };
        let old = json!({"id":"old","snippet":"Accepted baseline"});
        let first = json!({"id":"new","snippet":"First projection"});
        let second = json!({"id":"new","snippet":"Second projection"});
        let project_messages =
            |messages: &[Value]| project("email", &row.rule, &json!({"messages":messages}), 0);

        let baseline = project_messages(std::slice::from_ref(&old)).unwrap();
        assert!(persist(&mut db, &row, Some(&baseline), 0).unwrap());
        row.cursor = Some(cursor(&db));
        for messages in [
            [old.clone(), first.clone(), second.clone()],
            [old.clone(), second, first.clone()],
        ] {
            let items = project_messages(&messages);
            assert!(items.is_none());
            assert!(!persist(&mut db, &row, items.as_ref(), 61_000).unwrap());
            assert_eq!(Some(cursor(&db)), row.cursor);
            assert_eq!(count_events(&db), 0);
        }

        let recovered = project_messages(&[old, first.clone(), first]).unwrap();
        assert_eq!(recovered.len(), 2);
        assert!(persist(&mut db, &row, Some(&recovered), 122_000).unwrap());
        assert_ne!(Some(cursor(&db)), row.cursor);
        assert_eq!(count_events(&db), 1);
    }

    #[test]
    fn conflicting_calendar_items_preserve_cursor_and_events() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch(
            r#"INSERT INTO persona_agents VALUES('manager','owner','{"providerId":"jait"}','v1');"#,
        )
        .unwrap();
        let mut row = Source {
            key: ("owner".into(), "calendar".into(), "primary".into()),
            rule: json!({"accountId":"cal","resource":"primary"}),
            cursor: None,
            synced: 0,
        };
        db.execute(
            &SQL["create"],
            params![
                "sub",
                "owner",
                "manager",
                "calendar",
                "primary",
                row.rule.to_string(),
                0,
                None::<String>
            ],
        )
        .unwrap();
        let first = json!({"id":"meeting","calendarId":"primary","start":"2026-12-29T01:00:00Z"});
        let second = json!({"id":"meeting","calendarId":"primary","start":"2026-12-29T02:00:00Z"});
        let snapshot = json!({"events":[first.clone(),first.clone()]});
        let items = project("calendar", &row.rule, &snapshot, 0).unwrap();
        assert_eq!(items.len(), 1);
        assert!(persist(&mut db, &row, Some(&items), 0).unwrap());
        let cursor = |db: &Connection| {
            db.query_row(
                &SQL["synced"],
                params!["owner", "calendar", "primary"],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        };
        row.cursor = Some(cursor(&db));
        for events in [[first.clone(), second.clone()], [second, first]] {
            let items = project("calendar", &row.rule, &json!({"events":events}), 0);
            assert!(items.is_none());
            assert!(!persist(&mut db, &row, items.as_ref(), 1).unwrap());
            assert_eq!(Some(cursor(&db)), row.cursor);
            assert_eq!(
                db.query_row("SELECT count(*) FROM agent_events", [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
    }

    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn private_source_projections_match_live_connectors() {
        let expected = super::super::contract_tests::reference();
        let snapshots = expected["snapshots"].as_array().unwrap();
        assert_eq!(snapshots.len(), 3);
        for case in snapshots {
            let rule = &case["rule"];
            let source = rule["source"].as_str().unwrap();
            let projected = project(source, rule, &case["data"], 1_800_000_000_000).unwrap();
            let items = case["items"].as_array().unwrap();
            assert_eq!(projected.len(), items.len());
            for item in items {
                let found = projected.get(item["id"].as_str().unwrap()).unwrap();
                assert_eq!(json!(found.revision), item["revision"]);
                assert_eq!(json!(found.evidence), item["evidence"]);
                assert_eq!(json!(found.start), item["start"]);
            }
        }
    }
}
