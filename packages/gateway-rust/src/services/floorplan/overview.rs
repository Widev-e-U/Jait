use std::{
    collections::{HashMap, HashSet},
    fs::File,
    io::Read,
};

use serde::Serialize;
use serde_json::{Serializer, Value, json, ser::PrettyFormatter};

const MAX_GRAPH_BYTES: u64 = 2 * 1024 * 1024;

/// The bundled CLI strips these options before dispatching overview.
pub(super) fn supports_options(args: &[String]) -> bool {
    match args {
        [] => true,
        [flag, value] => known_option(flag, value),
        [first_flag, first_value, second_flag, second_value] => {
            first_flag != second_flag
                && known_option(first_flag, first_value)
                && known_option(second_flag, second_value)
        }
        _ => false,
    }
}

fn known_option(flag: &str, value: &str) -> bool {
    match flag {
        "--kind" => matches!(value, "module" | "file" | "endpoint" | "symbol"),
        "--limit" => {
            (1..=10).contains(&value.len()) && value.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => false,
    }
}

/// Return None for inputs that need the bundled CLI's formatting or error handling.
pub(super) fn read(graph: &mut File, max_output_chars: usize) -> Option<String> {
    if graph.metadata().ok()?.len() > MAX_GRAPH_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    graph
        .take(MAX_GRAPH_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > MAX_GRAPH_BYTES {
        return None;
    }
    let input = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let graph: Value = serde_json::from_slice(input).ok()?;
    let result = overview(&graph)?;
    let mut output = Vec::new();
    let mut serializer =
        Serializer::with_formatter(&mut output, PrettyFormatter::with_indent(b" "));
    result.serialize(&mut serializer).ok()?;
    // The bundled command adds an LF and the service caps its stdout before trimming.
    if output.len() >= max_output_chars {
        return None;
    }
    String::from_utf8(output).ok()
}

fn overview(graph: &Value) -> Option<Value> {
    let files = graph["files"].as_array()?;
    let routes = optional_array(graph.get("routes"))?;
    // The reference initializes both indexes before running any query.
    if files.iter().any(|file| !file["p"].is_string())
        || routes.iter().any(|route| !route["f"].is_string())
    {
        return None;
    }
    let mut result = json!({
        "project": graph["project"]["name"].as_str()?,
        "summary": text_or_empty(graph["project"].get("summary"))?,
        "systems": systems(graph["nodes"].as_array()?)?,
        "flows": flows(optional_array(graph.get("flows"))?)?,
        "counts": { "files": files.len(), "endpoints": routes.len() },
    });
    if let Some(recent) = graph.get("recent").filter(|value| !value.is_null()) {
        result["recentWork"] = Value::Array(recent_work(recent.as_object()?)?);
    }
    Some(result)
}

fn systems(nodes: &[Value]) -> Option<Vec<Value>> {
    let mut ids = HashSet::new();
    let mut modules = HashMap::<&str, Vec<String>>::new();
    let mut roots = Vec::new();
    for node in nodes {
        let id = node["id"].as_str()?;
        let label = node["label"].as_str()?;
        let parent = text_or_empty(node.get("parent"))?;
        if id.is_empty() || !ids.insert(id) {
            return None;
        }
        if parent.is_empty() {
            roots.push((
                id,
                json!({
                    "id": format!("n:{id}"),
                    "name": label,
                    "kind": node["kind"].as_str()?,
                    "description": text_or_empty(node.get("summary"))?,
                }),
            ));
        } else {
            modules
                .entry(parent)
                .or_default()
                .push(format!("n:{id} {label}"));
        }
    }

    Some(
        roots
            .into_iter()
            .map(|(id, mut system)| {
                system["modules"] = json!(modules.remove(id).unwrap_or_default());
                system
            })
            .collect(),
    )
}

fn flows(flows: &[Value]) -> Option<Vec<Value>> {
    flows
        .iter()
        .map(|flow| {
            let steps = flow["steps"]
                .as_array()?
                .iter()
                .map(|step| {
                    Some(format!(
                        "{} {}",
                        step["ref"].as_str()?,
                        step["note"].as_str()?
                    ))
                })
                .collect::<Option<Vec<_>>>()?;
            Some(json!({ "title": flow["title"].as_str()?, "steps": steps }))
        })
        .collect()
}

fn recent_work(recent: &serde_json::Map<String, Value>) -> Option<Vec<Value>> {
    let tasks = optional_array(recent.get("tasks"))?;
    if tasks.is_empty() {
        return Some(Vec::new());
    }
    let mut changes = vec![Vec::new(); tasks.len()];
    for item in recent.get("items")?.as_array()? {
        let index = usize::try_from(item["task"].as_u64()?).ok()?;
        if let Some(change) = changes.get_mut(index) {
            change.push(format!(
                "{} {}",
                item["id"].as_str()?,
                item["note"].as_str()?
            ));
        }
    }
    tasks
        .iter()
        .zip(changes)
        .map(|(task, changed)| {
            Some(json!({
                "title": task["title"].as_str()?,
                "request": task["request"].as_str()?,
                "summary": task["summary"].as_str()?,
                "changed": changed,
            }))
        })
        .collect()
}

fn optional_array(value: Option<&Value>) -> Option<&[Value]> {
    match value {
        None | Some(Value::Null) => Some(&[]),
        Some(value) => value.as_array().map(Vec::as_slice),
    }
}

fn text_or_empty(value: Option<&Value>) -> Option<&str> {
    match value {
        None | Some(Value::Null) => Some(""),
        Some(value) => value.as_str(),
    }
}
