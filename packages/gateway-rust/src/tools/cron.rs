//! Cron tool presentation and scheduler dispatch. Scheduling and authorization
//! remain owned by the explicitly supplied scheduler service.
use crate::{
    contracts::bounded_json::Utf16Text,
    services::calendar::{js_text, truthy},
    text::js_trim,
    tools::list_preview::format_ellipsed_list,
};
use serde_json::{Value, json};

pub trait CronScheduler {
    /// Receives the exact service operation and argument list. Errors propagate.
    fn call(&self, operation: &str, args: Vec<Value>) -> Result<Value, String>;
}

pub struct CronContext<'a> {
    pub user_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub project_root: &'a str,
}

pub fn metadata(operation: &str) -> Option<Value> {
    let (description, parameters) = match operation {
        "add" => (
            "Add a scheduled cron job",
            json!({"type":"object","properties":{
                "name":{"type":"string"},"cron":{"type":"string"},"toolName":{"type":"string"},
                "input":{"type":"object"},"sessionId":{"type":"string"},"projectRoot":{"type":"string"}
            },"required":["name","cron","toolName"]}),
        ),
        "list" => (
            "List configured cron jobs",
            json!({"type":"object","properties":{}}),
        ),
        "remove" => (
            "Remove a cron job by id",
            json!({"type":"object","properties":{"id":{"type":"string"}},"required":["id"]}),
        ),
        "update" => (
            "Update cron job fields",
            json!({"type":"object","properties":{
                "id":{"type":"string"},"name":{"type":"string"},"cron":{"type":"string"},
                "enabled":{"type":"boolean"},"input":{"type":"object"}
            },"required":["id"]}),
        ),
        _ => return None,
    };
    Some(
        json!({"name":format!("cron.{operation}"),"description":description,"tier":"standard",
        "category":"scheduler","source":"builtin","parameters":parameters}),
    )
}

fn string(value: &Value, fallback: &str) -> String {
    value.as_str().unwrap_or(fallback).to_owned()
}
fn nullish_default(value: &Value) -> Value {
    if value.is_null() {
        json!({})
    } else {
        value.clone()
    }
}
/// TS `withJaitDestination(job, "jobs.job", { jobId: job.id }, label)`:
/// spread the job record and attach the jobs-page destination link.
fn with_job_destination(data: Value, label: &str) -> Value {
    // TS `withJaitDestination` leaves data unchanged when the destination
    // parameter is not a valid destination string (see jait-destinations.ts).
    let valid_id = data.get("id").and_then(Value::as_str).filter(|id| {
        id.encode_utf16().count() <= 512
            && !js_trim(id).is_empty()
            && *id != "."
            && *id != ".."
            && !id.chars().any(char::is_control)
    });
    let Some(job_id) = valid_id else {
        return data;
    };
    let job_id = job_id.to_string();
    let link = json!({"kind":"jait-link","href":format!("/jobs?jobId={job_id}"),"label":label});
    match data {
        Value::Object(mut map) => {
            map.insert("destinationLinks".into(), json!([link]));
            Value::Object(map)
        }
        Value::Array(items) => {
            let mut map = serde_json::Map::new();
            for (index, item) in items.into_iter().enumerate() {
                map.insert(index.to_string(), item);
            }
            map.insert("destinationLinks".into(), json!([link]));
            Value::Object(map)
        }
        _ => {
            let mut map = serde_json::Map::new();
            map.insert("destinationLinks".into(), json!([link]));
            Value::Object(map)
        }
    }
}

pub fn execute(
    scheduler: &impl CronScheduler,
    operation: &str,
    input: &Value,
    context: CronContext<'_>,
) -> Result<Value, String> {
    match operation {
        "add" => {
            if context.user_id.is_none_or(|user| user.is_empty()) {
                return Ok(
                    json!({"ok":false,"message":"A scheduled job requires an owning account."}),
                );
            }
            let session_id = string(&input["sessionId"], "default");
            let project_root = string(&input["projectRoot"], context.project_root);
            if (session_id != "default" && Some(session_id.as_str()) != context.session_id)
                || project_root != context.project_root
            {
                return Ok(
                    json!({"ok":false,"message":"Schedule the job from the chat and project where it will run."}),
                );
            }
            let raw = string(&input["toolName"], "");
            let raw = js_trim(&raw);
            let tool_name = raw.replacen('_', ".", 1);
            let mut request = json!({
                "name":string(&input["name"],""),"cron":string(&input["cron"],""),
                "toolName":tool_name,"input":nullish_default(&input["input"]),
                "sessionId":session_id,
                "projectRoot":project_root
            });
            if let Some(user_id) = context.user_id {
                request["userId"] = json!(user_id);
            }
            let job = scheduler.call("create", vec![request])?;
            Ok(
                json!({"ok":true,"message":"Cron job created","changeFields":["schedule","toolName","input"],"data":with_job_destination(job,"View scheduled job")}),
            )
        }
        "list" => {
            let jobs = scheduler.call("list", vec![json!(context.user_id)])?;
            let rows = jobs.as_array().ok_or("scheduler list must return jobs")?;
            let lines: Vec<_> = rows
                .iter()
                .map(|job| {
                    let field =
                        |name: &str| job.get(name).map(js_text).unwrap_or("undefined".into());
                    Utf16Text(
                        format!(
                            "• {} — \"{}\" → {}{}",
                            field("name"),
                            field("cron"),
                            field("toolName"),
                            if truthy(&job["enabled"]) {
                                ""
                            } else {
                                " [disabled]"
                            }
                        )
                        .encode_utf16()
                        .collect(),
                    )
                })
                .collect();
            let preview = format_ellipsed_list(&lines, Some(25.0));
            // List previews do not truncate individual strings or UTF-16 units.
            let preview = String::from_utf16(&preview.0).map_err(|_| "invalid scheduler string")?;
            let message = format!(
                "{} cron job(s){}",
                rows.len(),
                if rows.is_empty() {
                    ".".into()
                } else {
                    format!(":\n{preview}")
                }
            );
            Ok(json!({"ok":true,"message":message,"data":{"jobs":jobs}}))
        }
        "remove" => {
            let removed = scheduler.call(
                "remove",
                vec![json!(string(&input["id"], "")), json!(context.user_id)],
            )?;
            Ok(
                json!({"ok":removed,"message":if truthy(&removed) {"Cron job removed"} else {"Cron job not found"},"data":{"removed":removed}}),
            )
        }
        "update" => {
            let id = string(&input["id"], "");
            let mut patch = serde_json::Map::new();
            for name in ["name", "cron"] {
                if let Some(v @ Value::String(_)) = input.get(name) {
                    patch.insert(name.into(), v.clone());
                }
            }
            if let Some(v @ Value::Bool(_)) = input.get("enabled") {
                patch.insert("enabled".into(), v.clone());
            }
            if let Some(v) = input.get("input") {
                patch.insert("input".into(), v.clone());
            }
            let updated = scheduler.call(
                "update",
                vec![json!(id), Value::Object(patch), json!(context.user_id)],
            )?;
            if truthy(&updated) {
                let change_fields: Vec<Value> = ["name", "cron", "enabled", "input"]
                    .into_iter()
                    .filter(|name| {
                        input
                            .as_object()
                            .map(|fields| fields.contains_key(*name))
                            .unwrap_or(false)
                    })
                    .map(|name| json!(name))
                    .collect();
                Ok(
                    json!({"ok":true,"message":"Cron job updated","changeFields":change_fields,"data":with_job_destination(updated,"View updated job")}),
                )
            } else {
                Ok(json!({"ok":false,"message":"Cron job not found","data":{"id":id}}))
            }
        }
        _ => Err("unknown cron operation".into()),
    }
}
