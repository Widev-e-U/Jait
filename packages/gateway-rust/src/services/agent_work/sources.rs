use super::*;
use crate::{
    routes::messenger::NativeMessengerService,
    services::{
        calendar::service::CalendarService,
        email::{EmailService, ListMessagesOptions},
    },
};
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
    v.as_str().unwrap_or_default().chars().take(n).collect()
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
            items.insert(
                m["id"].as_str()?.into(),
                Item {
                    revision: digest(m["body"].as_str()?),
                    evidence: json!([m["sender"], m["timestamp"], clip(&m["body"], 4000)])
                        .to_string(),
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
            let start = chrono::DateTime::parse_from_rfc3339(e["start"].as_str()?)
                .ok()?
                .timestamp_millis();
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
fn persist(
    db: &mut Connection,
    row: &Source,
    items: Option<&Items>,
    now: i64,
) -> rusqlite::Result<bool> {
    let (user, source, resource) = &row.key;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // A profile may pause while its connector request is in flight.
    let active_registration = format!(
        "{} AND EXISTS (SELECT 1 FROM persona_agents p
            WHERE p.user_id=s.user_id AND p.id=s.agent_id
            AND coalesce(json_extract(p.data,'$.paused'),0)=0)",
        SQL["register"]
    );
    if !tx
        .prepare(&active_registration)?
        .exists(params![user, source, resource])?
    {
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
    async fn fetch(&self, row: &Source) -> Option<Items> {
        let (user, source, _) = &row.key;
        let rule = &row.rule;
        let account = rule["accountId"].as_str()?;
        let now = default_clock()();
        let data=match source.as_str(){
 "messenger"=>self.messenger.agent_snapshot(user,rule["resource"].as_str()?)?,
 "calendar"=>self.calendar.list_events(Some(user),Some(account),&json!({"calendarId":rule["resource"],"limit":250,"timeMin":iso(now).ok()?,"timeMax":iso(now+604800000).ok()?})).await.ok()?,
 "email"=>self.email.list_messages(Some(user),Some(account),ListMessagesOptions{folder:Some("inbox".into()),query:None,limit:Some(50.)}).await.ok()?,_=>return None};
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
            let snapshot = self
                .messenger
                .agent_snapshot(&w.user, w.rule["resource"].as_str()?)?;
            if project(source, &w.rule, &snapshot, now)?
                .get(&w.item)?
                .revision
                != item.revision
            {
                return None;
            }
        }
        Some(json!(item.evidence.chars().take(6000).collect::<String>()))
    }
    pub(super) async fn sync(&self, worker: &DatabaseWorker) {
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
        for row in rows
            .into_iter()
            .filter(|r| {
                now - r.synced >= if r.key.1 == "messenger" { 5000 } else { 60000 }
                    || !self
                        .cache
                        .lock()
                        .is_ok_and(|cache| cache.contains_key(&r.key))
            })
            .take(4)
        {
            let key = row.key.clone();
            let items = tokio::time::timeout(Duration::from_secs(12), self.fetch(&row))
                .await
                .ok()
                .flatten();
            let saved = items.clone();
            let registered = worker
                .run_mut(move |db| Ok(persist(db, &row, saved.as_ref(), default_clock()())?))
                .await
                .unwrap_or(false);
            if let Ok(mut cache) = self.cache.lock() {
                if let Some(items) = items.filter(|_| registered) {
                    cache.insert(key, items);
                } else {
                    cache.remove(&key);
                }
            }
        }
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
}
