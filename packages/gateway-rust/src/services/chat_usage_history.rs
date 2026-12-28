//! Owner-scoped usage from retained assistant context flow.
use crate::{
    contracts::ecmascript_json::{JsonDocument, JsonValue},
    db::worker::OperationError,
    text::parse_js_number_string,
};
use chrono::{DateTime, Datelike, Days, Months, Utc};
use rusqlite::{Connection, params};
use serde::Serialize;

#[derive(Clone, Copy)]
pub(crate) enum Period {
    Week,
    Month,
    Quarter,
    Year,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    date: String,
    reported_tokens: f64,
    estimated_tokens: f64,
}

#[derive(Serialize)]
struct Cost {
    currency: String,
    amount: f64,
    replies: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct History {
    buckets: Vec<Bucket>,
    tracked_replies: usize,
    costs: Vec<Cost>,
    providers: std::collections::BTreeSet<String>,
    models: std::collections::BTreeSet<String>,
    refreshed_at: Option<String>,
}

struct Reply {
    provider: String,
    model: String,
    reported: f64,
    estimated: f64,
    currency: Option<String>,
    amount: Option<f64>,
}

fn summarize(flow: &str) -> Option<Reply> {
    let doc = JsonDocument::parse(flow).ok()?;
    let document = &doc;
    let summary = document.field(document.root, "usageSummary").filter(|id| {
        document
            .field(*id, "totalTokens")
            .and_then(|n| numeric_counter(document, n))
            .is_some_and(|n| n > 0.0)
    });
    let metrics = if let Some(summary) = summary {
        vec![Some(summary)]
    } else {
        let JsonValue::Array(rounds) = &document.nodes[document.field(document.root, "rounds")?]
        else {
            return None;
        };
        rounds
            .iter()
            .filter(|id| matches!(document.nodes[**id], JsonValue::Object(_)))
            .map(|id| document.field(*id, "metrics"))
            .collect()
    };
    let label = |name| {
        document
            .field(document.root, name)
            .and_then(|id| document.string(id))
            .map(|s| String::from_utf16_lossy(&s.0).trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Unknown".to_owned())
    };
    let mut reported = 0.0;
    let mut estimated = 0.0;
    let mut priced = true;

    let mut amount = 0.0;
    let currency = metrics
        .first()
        .copied()
        .flatten()
        .and_then(|first| document.field(first, "cost"))
        .and_then(|cost| document.field(cost, "currency"))
        .and_then(|currency| document.string(currency))
        .filter(|currency| {
            currency.0.len() == 3 && currency.0.iter().all(|c| (65..=90).contains(c))
        });

    for usage in metrics {
        let Some(usage) = usage else {
            priced = false;
            continue;
        };
        let Some(tokens) = positive_tokens(document, usage) else {
            priced = false;
            continue;
        };

        let is_estimated = document.field(usage, "tokenUsageEstimated");
        if is_estimated.is_some_and(|id| truthy(&document.nodes[id])) {
            estimated += tokens;
        } else {
            reported += tokens;
        }
        if let Some(value) = priced_amount(document, usage, currency.map(|code| code.0.as_slice()))
        {
            amount += value;
        } else {
            priced = false;
        }
    }
    if reported == 0.0 && estimated == 0.0 {
        return None;
    }
    let currency = currency
        .filter(|_| priced)
        .map(|code| String::from_utf16_lossy(&code.0));
    Some(Reply {
        provider: label("provider"),
        model: label("model"),
        reported,
        estimated,
        amount: currency.as_ref().map(|_| amount),
        currency,
    })
}

fn priced_amount(document: &JsonDocument, usage: usize, currency: Option<&[u16]>) -> Option<f64> {
    let cost = document.field(usage, "cost")?;
    let actual_currency = document.string(document.field(cost, "currency")?)?;
    let basis = document.string(document.field(cost, "basis")?)?;
    let value = document.number(document.field(cost, "amount")?)?;
    (actual_currency.0.as_slice() == currency?
        && basis
            .0
            .iter()
            .copied()
            .eq("configured-rates".encode_utf16())
        && value.is_finite()
        && value >= 0.0)
        .then_some(value)
}

fn truthy(value: &JsonValue) -> bool {
    match value {
        JsonValue::Null => false,
        JsonValue::Boolean(value) => *value,
        JsonValue::Number(value) => *value != 0.0 && !value.is_nan(),
        JsonValue::String(value) => !value.0.is_empty(),
        JsonValue::Array(_) | JsonValue::Object(_) => true,
    }
}

fn positive_tokens(document: &JsonDocument, usage: usize) -> Option<f64> {
    let tokens = match document.field(usage, "totalTokens") {
        Some(id) if !matches!(document.nodes[id], JsonValue::Null) => document.number(id)?,
        _ => {
            numeric_counter(document, document.field(usage, "promptTokens")?)?
                + numeric_counter(document, document.field(usage, "completionTokens")?)?
        }
    };
    (tokens > 0.0 && tokens <= 9_007_199_254_740_991.0 && tokens.fract() == 0.0).then_some(tokens)
}

// Number(array) parses its comma-joined string. Only an empty or single-item
// array can produce a numeric string. Array members stringify booleans and
// objects, and leave nulls empty.
fn numeric_counter(document: &JsonDocument, mut id: usize) -> Option<f64> {
    let mut array_member = false;
    loop {
        match &document.nodes[id] {
            JsonValue::Null => return Some(0.0),
            JsonValue::Boolean(value) if !array_member => return Some(f64::from(u8::from(*value))),
            JsonValue::Number(value) => return Some(*value),
            JsonValue::String(value) => {
                return Some(parse_js_number_string(&String::from_utf16(&value.0).ok()?));
            }
            JsonValue::Array(values) if values.is_empty() => return Some(0.0),
            JsonValue::Array(values) if values.len() == 1 => {
                id = values[0];
                array_member = true;
            }
            _ => return None,
        }
    }
}

// The cursor and queue share a transaction with the derived counters. Writes on
// either side of the cursor are captured by the message triggers in migration 99.
pub(crate) fn refresh_batch(db: &mut Connection) -> Result<bool, OperationError> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (before, initialized): (Option<String>, bool) = tx.query_row(
        "SELECT before_id, refreshed_at IS NOT NULL FROM chat_usage_refresh WHERE id=1",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let read_ids = |sql: &str, cursor: Option<String>| -> rusqlite::Result<Vec<String>> {
        tx.prepare_cached(sql)?
            .query_map(rusqlite::params_from_iter(cursor), |row| row.get(0))?
            .collect()
    };
    let mut ids = if initialized {
        Vec::new()
    } else if before.is_some() {
        read_ids(
            "SELECT id FROM messages WHERE id < ?1 ORDER BY id DESC LIMIT 32",
            before,
        )?
    } else {
        read_ids("SELECT id FROM messages ORDER BY id DESC LIMIT 32", None)?
    };
    let importing = !ids.is_empty();
    if !importing {
        ids = read_ids("SELECT message_id FROM chat_usage_pending LIMIT 32", None)?;
    }
    if let Some(first) = ids.first() {
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(8);
        let mut last = first;
        let mut lookup = tx.prepare_cached(
            "SELECT session_id,created_at,context_flow FROM messages
            WHERE id=?1 AND role='assistant' AND context_flow IS NOT NULL",
        )?;
        let mut save = tx.prepare_cached(
            "INSERT OR REPLACE INTO chat_usage
            (message_id,session_id,created_at,provider,model,reported,estimated,currency,amount)
            VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        )?;
        let mut acknowledge =
            tx.prepare_cached("DELETE FROM chat_usage_pending WHERE message_id=?1")?;
        for id in &ids {
            if let Some(row) = lookup.query([id])?.next()?
                && let Some(reply) = row.get_ref(2)?.as_str().ok().and_then(summarize)
            {
                save.execute(params![
                    id,
                    row.get_ref(0)?.as_str()?,
                    row.get_ref(1)?.as_str()?,
                    reply.provider,
                    reply.model,
                    reply.reported,
                    reply.estimated,
                    reply.currency,
                    reply.amount
                ])?;
            } else {
                tx.execute("DELETE FROM chat_usage WHERE message_id=?1", [id])?;
            }
            acknowledge.execute([id])?;
            last = id;
            if std::time::Instant::now() >= deadline {
                break;
            }
        }
        if importing {
            tx.execute(
                "UPDATE chat_usage_refresh SET before_id=?1 WHERE id=1",
                [last],
            )?;
        }
    } else {
        tx.execute(
            "UPDATE chat_usage_refresh SET refreshed_at=?1,before_id=NULL WHERE id=1",
            [Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)],
        )?;
    }
    tx.commit()?;
    Ok(!ids.is_empty())
}

pub(crate) enum Range {
    Preset,
    From(DateTime<Utc>),
    All,
}

pub(crate) fn load(
    db: &Connection,
    user: &str,
    period: Period,
    now: DateTime<Utc>,
    range: Range,
    provider: Option<String>,
    model: Option<String>,
) -> Result<History, OperationError> {
    let today = now.date_naive();
    let start = match range {
        Range::Preset => None,
        Range::From(date) => Some(date),
        Range::All => {
            let first: Option<String> = db.query_row(
                "SELECT min(u.created_at) FROM sessions s JOIN chat_usage u ON u.session_id=s.id WHERE s.user_id=?1",
                [user], |row| row.get(0))?;
            Some(
                first
                    .and_then(|value| value.parse::<DateTime<Utc>>().ok())
                    .unwrap_or(now)
                    .min(now),
            )
        }
    };
    let monthly = matches!(range, Range::All)
        || matches!(period, Period::Year)
        || start.is_some_and(|date| now - date > chrono::Duration::days(90));
    let dates: Vec<_> = if let Some(start) = start {
        let mut cursor = start.date_naive();
        if monthly {
            cursor = cursor.with_day(1).unwrap();
        }
        let mut dates = Vec::new();
        while cursor <= today {
            dates.push(cursor);
            cursor = if monthly {
                cursor + Months::new(1)
            } else {
                cursor + Days::new(1)
            };
        }
        dates
    } else if monthly {
        let this_month = today.with_day(1).expect("months have a first day");
        (0..12)
            .rev()
            .map(|offset| this_month - Months::new(offset))
            .collect()
    } else {
        let count = match period {
            Period::Week => 7,
            Period::Quarter => 90,
            _ => 30,
        };
        (0..count)
            .rev()
            .map(|offset| today - Days::new(offset))
            .collect()
    };
    let mut history = History {
        buckets: dates
            .into_iter()
            .map(|date| Bucket {
                date: date.to_string(),
                ..Bucket::default()
            })
            .collect(),
        tracked_replies: 0,
        costs: Vec::new(),
        providers: Default::default(),
        models: Default::default(),
        refreshed_at: db.query_row(
            "SELECT refreshed_at FROM chat_usage_refresh WHERE id=1",
            [],
            |row| row.get(0),
        )?,
    };
    let from = start.map_or_else(
        || format!("{}T00:00:00.000Z", history.buckets[0].date),
        |date| date.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
    );
    let until = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    // Resolve ownership on every request, including after a session transfer.
    let mut statement = db.prepare(
        "SELECT substr(u.created_at,1,?4),u.provider,u.model,u.currency,total(u.amount),
                total(u.reported),total(u.estimated),count(*)
         FROM sessions s JOIN chat_usage u ON u.session_id=s.id
         WHERE s.user_id=?1 AND u.created_at BETWEEN ?2 AND ?3
         GROUP BY 1,u.provider,u.model,u.currency",
    )?;
    let mut rows = statement.query(params![user, from, until, if monthly { 7 } else { 10 }])?;
    while let Some(row) = rows.next()? {
        let mut date = row.get::<_, String>(0)?;
        if monthly {
            date.push_str("-01");
        }
        let Ok(index) = history.buckets.binary_search_by(|b| b.date.cmp(&date)) else {
            continue;
        };
        let p: String = row.get(1)?;
        let m: String = row.get(2)?;
        history.providers.insert(p.clone());
        if provider.as_ref().is_some_and(|v| !v.is_empty() && *v != p) {
            continue;
        }
        history.models.insert(m.clone());
        if model.as_ref().is_some_and(|v| !v.is_empty() && *v != m) {
            continue;
        }
        let replies = usize::try_from(row.get::<_, i64>(7)?)?;
        history.tracked_replies += replies;
        history.buckets[index].reported_tokens += row.get::<_, f64>(5)?;
        history.buckets[index].estimated_tokens += row.get::<_, f64>(6)?;
        if let Some(currency) = row.get::<_, Option<String>>(3)? {
            let amount: f64 = row.get(4)?;
            if let Some(cost) = history.costs.iter_mut().find(|c| c.currency == currency) {
                cost.amount += amount;
                cost.replies += replies;
            } else {
                history.costs.push(Cost {
                    currency,
                    amount,
                    replies,
                });
            }
        }
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumable_import_drains_concurrent_edits_before_publishing_freshness() {
        let mut db = Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch("INSERT INTO sessions(id,user_id,created_at,last_active_at) VALUES ('s','alice','2025-01-01','2025-12-01');").unwrap();
        for id in 0..40 {
            db.execute("INSERT INTO messages(id,session_id,role,content,created_at,context_flow) VALUES (?1,'s','assistant','','2025-12-08T12:00:00.000Z',?2)",params![format!("{id:02}"),r#"{"usageSummary":{"totalTokens":10}}"#]).unwrap();
        }
        db.execute("DELETE FROM chat_usage_pending", []).unwrap();
        let history = |db: &Connection, user| {
            load(
                db,
                user,
                Period::Week,
                "2025-12-08T23:59:59Z".parse().unwrap(),
                Range::Preset,
                None,
                None,
            )
            .unwrap()
        };
        assert!(refresh_batch(&mut db).unwrap());
        let end = "2026-12-08T23:59:59Z".parse().unwrap();
        let all = load(&db, "alice", Period::Month, end, Range::All, None, None).unwrap();
        assert_eq!(all.buckets.len(), 13);
        assert!(all.tracked_replies > 0);
        assert_eq!(
            load(&db, "bob", Period::Month, end, Range::All, None, None)
                .unwrap()
                .buckets
                .len(),
            1
        );
        let custom = load(
            &db,
            "alice",
            Period::Week,
            "2025-12-09T01:00:00Z".parse().unwrap(),
            Range::From("2025-12-08T12:00:01Z".parse().unwrap()),
            None,
            None,
        )
        .unwrap();
        assert_eq!(custom.buckets.len(), 2);
        assert_eq!(custom.tracked_replies, 0);
        let initial = history(&db, "alice");
        assert!((1..=32).contains(&initial.tracked_replies));
        assert!(initial.refreshed_at.is_none());
        // Edit an already imported row, and delete one ahead of the cursor.
        db.execute(
            "UPDATE messages SET context_flow=?1 WHERE id='39'",
            [r#"{"rounds":[{"metrics":{"totalTokens":20}}]}"#],
        )
        .unwrap();
        db.execute("DELETE FROM messages WHERE id='00'", [])
            .unwrap();
        for _ in 0..45 {
            if !refresh_batch(&mut db).unwrap() {
                break;
            }
            assert!(history(&db, "alice").refreshed_at.is_none());
        }
        let current = history(&db, "alice");
        assert!(current.refreshed_at.is_some());
        assert_eq!(current.tracked_replies, 39);
        assert_eq!(current.buckets[6].reported_tokens, 400.0);
        db.execute("UPDATE sessions SET user_id='bob' WHERE id='s'", [])
            .unwrap();
        assert_eq!(history(&db, "alice").tracked_replies, 0);
        assert_eq!(history(&db, "bob").tracked_replies, 39);
        assert!(!refresh_batch(&mut db).unwrap());
    }
}
