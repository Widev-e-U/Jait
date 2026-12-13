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
    fn add_reply(&mut self, date: &str, document: &JsonDocument) {
        let JsonValue::Array(metrics) = &document.nodes[document.root] else {
            return;
        };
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
            .and_then(|first| document.field(*first, "cost"))
            .and_then(|cost| document.field(cost, "currency"))
            .and_then(|currency| document.string(currency))
            .filter(|currency| {
                currency.0.len() == 3 && currency.0.iter().all(|c| (65..=90).contains(c))
            });
        let bucket = &mut self.buckets[index];
        for &usage in metrics {
            let Some(tokens) = positive_tokens(document, usage) else {
                priced = false;
                continue;
            };
            has_tokens = true;
            let estimated = document.field(usage, "tokenUsageEstimated");
            if estimated.is_some_and(|id| truthy(&document.nodes[id])) {
                bucket.estimated_tokens += tokens;
            } else {
                bucket.reported_tokens += tokens;
            }
            if let Some(value) =
                priced_amount(document, usage, currency.map(|code| code.0.as_slice()))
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
        if priced && let Some(currency) = currency {
            let currency = String::from_utf16_lossy(&currency.0);
            if let Some(cost) = self.costs.iter_mut().find(|cost| cost.currency == currency) {
                cost.amount += amount;
                cost.replies += 1;
            } else {
                self.costs.push(Cost {
                    currency,
                    amount,
                    replies: 1,
                });
            }
        }
    }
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
            // SQLite preserves valid JSON with numbers outside the finite f64
            // range and lone UTF-16 surrogates. Match JSON.parse for stored rows.
            let document = JsonDocument::parse(&usage)?;
            history.add_reply(&date, &document);
        }
    }
    Ok(history)
}
