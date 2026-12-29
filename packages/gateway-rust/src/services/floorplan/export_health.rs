use std::{
    collections::HashMap,
    io::{self, BufReader},
    path::Path,
};

use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::read_json_with_optional_bom;
use crate::security::scoped_file::ScopedFileRoot;

#[derive(Deserialize)]
struct SavedDismissals {
    dismissed: Vec<Value>,
}

pub(super) fn read_dismissals(root: &Path, file: &Path) -> io::Result<Vec<Value>> {
    let relative = file.strip_prefix(root).map_err(io::Error::other)?;
    let scope = ScopedFileRoot::open_canonical(root)?;
    let file = scope.open_regular(relative)?;
    let saved: SavedDismissals = read_json_with_optional_bom(BufReader::new(file))?;
    Ok(saved.dismissed)
}

pub(super) fn apply_dismissals(health: &mut Map<String, Value>, mut dismissals: Vec<Value>) {
    dismissals.retain_mut(|record| {
        let Some(fields) = record.as_object_mut() else {
            return false;
        };
        fields.remove("reason");
        fields.get("id").is_some_and(Value::is_string)
    });

    if let Some(issues) = health.get("issues").and_then(Value::as_array) {
        let mut by_id = HashMap::new();
        for record in &dismissals {
            if let Some(id) = record["id"].as_str() {
                by_id.entry(id).or_insert(record);
            }
        }

        let mut counts = [0; 3];
        for issue in issues {
            let dismissal = issue["id"].as_str().and_then(|id| by_id.get(id));
            if dismissal.is_some_and(|record| matches_issue(issue, record)) {
                continue;
            }
            match issue["severity"].as_str() {
                Some("high") => counts[0] += 1,
                Some("medium") => counts[1] += 1,
                Some("low") => counts[2] += 1,
                _ => {}
            }
        }
        let [high, medium, low] = counts;
        health.insert(
            "summary".into(),
            json!({ "high": high, "medium": medium, "low": low }),
        );
    }

    if dismissals.is_empty() {
        health.remove("dismissed");
    } else {
        health.insert("dismissed".into(), Value::Array(dismissals));
    }
}

fn matches_issue(issue: &Value, dismissal: &Value) -> bool {
    match dismissal.get("severity") {
        None | Some(Value::Null) => {}
        Some(Value::String(severity)) if severity.is_empty() || issue["severity"] == *severity => {}
        _ => return false,
    }

    let mut remaining = HashMap::new();
    for location in dismissal["locations"].as_array().into_iter().flatten() {
        if let Some(location) = location.as_str() {
            let file = location.rsplit_once(':').map_or(location, |(file, _)| file);
            *remaining.entry(file).or_insert(0_u64) += 1;
        }
    }

    for location in issue["locations"].as_array().into_iter().flatten() {
        let Some(count) = location["file"]
            .as_str()
            .and_then(|file| remaining.get_mut(file))
        else {
            return false;
        };
        let Some(next) = count.checked_sub(1) else {
            return false;
        };
        *count = next;
    }
    true
}
