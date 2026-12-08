//! Owner-scoped usage from retained assistant context flow.
use crate::db::worker::OperationError;
use chrono::{DateTime, Datelike, Days, Months, Utc};
use rusqlite::{Connection, params};
use serde::Serialize;
use serde_json::Value;

#[derive(Clone, Copy)]
pub(crate) enum Period {
    Month,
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
}

impl History {
    fn add_reply(&mut self, date: &str, metrics: &[Value]) {
        let Ok(index) = self
            .buckets
            .binary_search_by(|bucket| bucket.date.as_str().cmp(date))
        else {
            return;
        };
        let mut priced = true;
        let mut has_tokens = false;
        let mut amount = 0.0;
        let currency = metrics
            .first()
            .and_then(|first| first["cost"]["currency"].as_str());
        let bucket = &mut self.buckets[index];
        for usage in metrics {
            let Some(tokens) = positive_tokens(usage) else {
                priced = false;
                continue;
            };
            has_tokens = true;
            if usage["tokenUsageEstimated"] == true {
                bucket.estimated_tokens += tokens;
            } else {
                bucket.reported_tokens += tokens;
            }
            let cost = &usage["cost"];
            if let Some(value) = cost["amount"]
                .as_f64()
                .filter(|value| value.is_finite() && *value >= 0.0)
                && cost["basis"] == "configured-rates"
                && cost["currency"].as_str() == currency
            {
                amount += value;
            } else {
                priced = false;
            }
        }
        if !has_tokens {
            return;
        }
        self.tracked_replies += 1;
        if priced
            && let Some(currency) = currency.filter(|code| {
                code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_uppercase())
            })
        {
            if let Some(cost) = self.costs.iter_mut().find(|cost| cost.currency == currency) {
                cost.amount += amount;
                cost.replies += 1;
            } else {
                self.costs.push(Cost {
                    currency: currency.to_owned(),
                    amount,
                    replies: 1,
                });
            }
        }
    }
}

fn positive_tokens(usage: &Value) -> Option<f64> {
    let total = &usage["totalTokens"];
    let tokens = if total.is_null() {
        numeric_counter(usage.get("promptTokens")?)?
            + numeric_counter(usage.get("completionTokens")?)?
    } else {
        total.as_f64()?
    };
    (tokens > 0.0 && tokens <= 9_007_199_254_740_991.0 && tokens.fract() == 0.0).then_some(tokens)
}

fn numeric_counter(value: &Value) -> Option<f64> {
    match value {
        Value::Null => Some(0.0),
        Value::Bool(value) => Some(f64::from(u8::from(*value))),
        Value::String(value) => {
            let value = crate::text::js_trim(value);
            if value.is_empty() {
                Some(0.0)
            } else {
                value.parse().ok()
            }
        }
        _ => value.as_f64(),
    }
}

pub(crate) fn load(
    db: &Connection,
    user: &str,
    period: Period,
    now: DateTime<Utc>,
) -> Result<History, OperationError> {
    let today = now.date_naive();
    let monthly = matches!(period, Period::Year);
    let dates: Vec<_> = if monthly {
        let this_month = today.with_day(1).expect("months have a first day");
        (0..12)
            .rev()
            .map(|offset| this_month - Months::new(offset))
            .collect()
    } else {
        (0..30)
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
    };
    let from = format!("{}T00:00:00.000Z", history.buckets[0].date);
    let until = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let mut statement = db.prepare(
        "SELECT substr(m.created_at, 1, ?4), CASE WHEN json_valid(m.context_flow) THEN
           CASE WHEN json_extract(m.context_flow, '$.usageSummary.totalTokens') > 0
             THEN json_array(json_extract(m.context_flow, '$.usageSummary'))
             ELSE (SELECT json_group_array(json_extract(value, '$.metrics'))
               FROM json_each(m.context_flow, '$.rounds') WHERE type = 'object')
           END
         END
         FROM sessions s JOIN messages m ON m.session_id = s.id
         WHERE s.user_id = ?1 AND m.role = 'assistant' AND m.created_at >= ?2
           AND m.created_at <= ?3 AND m.context_flow IS NOT NULL",
    )?;
    let mut rows = statement.query(params![user, from, until, if monthly { 7 } else { 10 }])?;
    while let Some(row) = rows.next()? {
        let mut date = row.get::<_, String>(0)?;
        if monthly {
            date.push_str("-01");
        }
        if let Some(usage) = row.get::<_, Option<String>>(1)? {
            let metrics: Vec<Value> = serde_json::from_str(&usage)?;
            history.add_reply(&date, &metrics);
        }
    }
    Ok(history)
}
