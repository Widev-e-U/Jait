use super::{ProviderUsageService, save, status};
use crate::services::subscription_usage_fetchers::{CLAUDE_USAGE_WINDOWS, ClaudeUsageWindow};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

struct Window<'a> {
    kind: &'a str,
    used: f64,
    reset: Option<String>,
    payg: bool,
    metadata: Value,
}

fn timestamp(date: DateTime<Utc>) -> String {
    date.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn reset(value: &Value) -> Option<String> {
    value
        .as_str()?
        .parse::<DateTime<Utc>>()
        .ok()
        .filter(|d| d.timestamp_millis() > 0)
        .map(timestamp)
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn windows<'a>(provider: &str, body: &'a Value) -> Result<Vec<Window<'a>>, String> {
    let mut windows = Vec::new();
    match provider {
        "muse-code" => {
            let allowance = &body["allowance"];
            for (key, kind, label, minutes) in [
                ("window", "window", "Session window", None),
                ("weekly", "seven_day", "Weekly limit", Some(10080)),
            ] {
                let window = &allowance[key];
                let Some(percent) = window["usedPercent"].as_f64() else {
                    continue;
                };
                let reset = window["resetsAtMs"]
                    .as_i64()
                    .filter(|v| *v > 0)
                    .and_then(DateTime::from_timestamp_millis)
                    .map(timestamp);
                windows.push(Window{kind,used:percent/100.,reset,payg:false,metadata:json!({"label":label,"planType":text(&allowance["tier"]),"windowDurationMins":minutes})});
            }
        }
        "antigravity-acp" => {
            if !body["status"].is_null() && body["status"] != "SUCCESS" {
                return Err("Antigravity usage request failed".into());
            }
            for group in body["command"]["data"]["groups"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let Some(name) = text(&group["name"]) else {
                    continue;
                };
                for bucket in group["buckets"].as_array().into_iter().flatten() {
                    let (Some(kind), Some(remaining)) =
                        (text(&bucket["id"]), bucket["remaining_fraction"].as_f64())
                    else {
                        continue;
                    };
                    let (label, minutes) = match text(&bucket["window"]) {
                        Some("5h") => ("5-hour limit", Some(300)),
                        Some("weekly") => ("Weekly limit", Some(10080)),
                        _ => (text(&bucket["name"]).unwrap_or(kind), None),
                    };
                    windows.push(Window{kind,used:1.-remaining,reset:reset(&bucket["reset_time"]),payg:false,metadata:json!({"label":label,"groupName":name,"groupDescription":text(&group["description"]),"windowDurationMins":minutes})});
                }
            }
        }
        "mistral-vibe" => {
            match body["status"].as_str() {
                Some("missing_key" | "unauthorized") => {
                    return Err("Sign in to Mistral Vibe to refresh its usage.".into());
                }
                Some("ready") => {}
                _ => return Err("Mistral Vibe usage is temporarily unavailable.".into()),
            }
            let budget = &body["budget"];
            let plan = text(&body["plan"]["title"]);
            let payg = budget["paygEnabled"] == true;
            if let Some(percent) = budget["usagePercentage"].as_f64().filter(|v| *v >= 0.) {
                windows.push(Window {
                    kind: "monthly",
                    used: percent / 100.,
                    reset: reset(&budget["resetAt"]),
                    payg,
                    metadata: json!({"planType":plan}),
                });
            }
            if let Some(week) = budget["windows"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["name"] == "week"))
                && let Some(percent) = week["usagePercentage"].as_f64().filter(|v| *v >= 0.)
            {
                windows.push(Window {
                    kind: "seven_day",
                    used: percent / 100.,
                    reset: reset(&week["resetsAt"]),
                    payg,
                    metadata: json!({"planType":plan, "windowDurationMins":10080}),
                });
            }
            if windows.is_empty() {
                return Err("Mistral Vibe did not report a subscription allowance.".into());
            }
        }
        _ => return Err("Unsupported usage provider".into()),
    }
    if windows.is_empty() {
        return Err("No allowance reported. Check this profile’s sign-in.".into());
    }
    Ok(windows)
}

impl ProviderUsageService {
    /// A successful OAuth response is a complete snapshot of the subscription
    /// windows. Keep unrelated chat-only observations, including overage.
    pub(crate) async fn replace_claude_usage(
        &self,
        id: String,
        windows: Vec<ClaudeUsageWindow>,
    ) -> Result<(), String> {
        if windows.is_empty() {
            return Err("Claude returned no usage windows.".into());
        }
        let account = id.clone();
        let windows = self.db.run(move |db| {
            let tx = db.unchecked_transaction()?;
            for kind in CLAUDE_USAGE_WINDOWS {
                tx.execute(
                    "DELETE FROM provider_usage WHERE account_id=?1 AND provider_type='claude-code' AND rate_limit_type=?2",
                    (&account, kind),
                )?;
            }
            for window in &windows {
                let reset = super::epoch(&json!(window.resets_at));
                let metadata = json!({
                    "rateLimitType": window.kind,
                    "status": if window.utilization >= 1.0 { "rejected" } else { "allowed" },
                    "utilization": window.utilization,
                    "resetsAt": window.resets_at,
                    "resetSource": reset.as_str().map(|_| "provider-reported"),
                });
                save(
                    &tx, &account, window.kind, "claude-code", metadata["status"].clone(),
                    json!(window.utilization), reset, false, metadata,
                )?;
            }
            tx.commit()?;
            Ok(windows)
        }).await.map_err(|error| error.to_string())?;
        for kind in CLAUDE_USAGE_WINDOWS {
            let value = windows
                .iter()
                .find(|window| window.kind == kind)
                .map(|w| w.utilization);
            self.update_claude_warning(
                id.clone(),
                kind.to_owned(),
                value,
                value.is_some_and(|v| v >= 0.9),
            )?;
        }
        Ok(())
    }

    pub(crate) async fn record_subscription(
        &self,
        id: String,
        mut provider: String,
        body: Value,
    ) -> Result<(), String> {
        if provider == "muse" {
            provider = "muse-code".into()
        }
        self.db
            .run(move |db| {
                let updated = windows(&provider, &body)?;
                let tx = db.unchecked_transaction()?;
                tx.execute(
                    "DELETE FROM provider_usage WHERE account_id=?1 AND provider_type=?2",
                    (&id, &provider),
                )?;
                for mut window in updated {
                    let used = window.used.clamp(0., 1.);
                    let state = if window.payg && used >= 1. {
                        "allowed_warning"
                    } else {
                        status(used, false)
                    };
                    if window.reset.is_some() {
                        window.metadata["resetSource"] = json!("provider-reported");
                    }
                    save(
                        &tx,
                        &id,
                        window.kind,
                        &provider,
                        json!(state),
                        json!(used),
                        json!(window.reset),
                        window.payg && window.used > 1.,
                        window.metadata,
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::worker::DatabaseWorker;

    #[test]
    fn usage_refresh_vibe_records_reported_weekly_budget_and_distinguishes_sign_in() {
        let body = json!({"status":"ready","budget":{"usagePercentage":25,
            "windows":[{"name":"week","usagePercentage":64,"resetsAt":"2099-03-01T01:00:00Z"}]}});
        let limits = windows("mistral-vibe", &body).unwrap();
        assert_eq!(limits.len(), 2);
        assert_eq!(limits[1].kind, "seven_day");
        assert_eq!(limits[1].used, 0.64);
        assert_eq!(limits[1].reset.as_deref(), Some("2099-03-01T01:00:00.000Z"));
        for state in ["missing_key", "unauthorized"] {
            let failure = windows("mistral-vibe", &json!({"status":state}))
                .err()
                .unwrap();
            assert!(failure.contains("Sign in to Mistral Vibe"));
        }
        let failure = windows("mistral-vibe", &json!({"status":"ready"}))
            .err()
            .unwrap();
        assert!(failure.contains("allowance") && !failure.contains("sign-in"));
    }

    #[tokio::test]
    async fn vibe_monthly_limits_distinguish_exhaustion_and_overage() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let db = DatabaseWorker::new(db, std::num::NonZeroU16::new(4).unwrap()).unwrap();
        let service = ProviderUsageService::new(db.clone(), None);
        let reset = "2027-01-01T00:00:00.000Z";
        for (used, payg, expected, overage) in [
            (89, false, "allowed", false),
            (90, false, "allowed_warning", false),
            (100, false, "rejected", false),
            (100, true, "allowed_warning", false),
            (110, true, "allowed_warning", true),
            (110, false, "rejected", false),
        ] {
            service.record_subscription(
                "test-vibe".into(),
                "mistral-vibe".into(),
                json!({"status":"ready","budget":{"usagePercentage":used,"paygEnabled":payg,"resetAt":reset},"plan":{"title":"Trial"}}),
            ).await.unwrap();
            let row = db.run(|db| {
                let mut statement = db.prepare(
                    "SELECT rate_limit_type,status,utilization,resets_at,is_using_overage,json_extract(raw_json,'$.planType')
                     FROM provider_usage WHERE account_id='test-vibe' AND provider_type='mistral-vibe'"
                )?;
                let row = statement.query_one([], |r| {
                    Ok(json!([r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, f64>(2)?,
                        r.get::<_, String>(3)?, r.get::<_, bool>(4)?, r.get::<_, String>(5)?]))
                })?;
                Ok(row)
            }).await.unwrap();
            assert_eq!(
                row,
                json!([
                    "monthly",
                    expected,
                    f64::from(used.min(100)) / 100.,
                    reset,
                    overage,
                    "Trial"
                ])
            );
        }
    }

    #[tokio::test]
    async fn usage_replaces_complete_windows_and_retains_last_good_on_failure() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::migrate_database(&db).unwrap();
        let db = DatabaseWorker::new(db, std::num::NonZeroU16::new(4).unwrap()).unwrap();
        let service = ProviderUsageService::new(db.clone(), None);
        service
            .record_subscription(
                "a".into(),
                "muse".into(),
                json!({"allowance":{"window":{"usedPercent":10},"weekly":{"usedPercent":54}}}),
            )
            .await
            .unwrap();
        service
            .record_subscription(
                "a".into(),
                "muse-code".into(),
                json!({"allowance":{"weekly":{"usedPercent":60}}}),
            )
            .await
            .unwrap();
        assert!(
            service
                .record_subscription("a".into(), "muse".into(), json!({}))
                .await
                .is_err()
        );
        service.record_subscription("b".into(),"antigravity-acp".into(),json!({"command":{"data":{"groups":[{"name":"Cloud","buckets":[{"id":"test","window":"5h","remaining_fraction":0.75}]}]}}})).await.unwrap();
        service
            .record_subscription(
                "c".into(),
                "mistral-vibe".into(),
                json!({"status":"ready","budget":{"usagePercentage":110,"paygEnabled":true}}),
            )
            .await
            .unwrap();
        db.run(|db|{
            let mut query=db.prepare("SELECT account_id,rate_limit_type,utilization,is_using_overage FROM provider_usage ORDER BY account_id")?;
            let rows=query.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,f64>(2)?,r.get::<_,bool>(3)?)))?.collect::<Result<Vec<_>,_>>()?;
            assert_eq!(rows,vec![("a".into(),"seven_day".into(),0.6,false),("b".into(),"test".into(),0.25,false),("c".into(),"monthly".into(),1.,true)]);
            Ok(())
        }).await.unwrap();
    }
}
