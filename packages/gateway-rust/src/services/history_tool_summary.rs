use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::contracts::bounded_json::limit_utf8;

const MAX_PREVIEW_BYTES: usize = 384;
const MAX_RESULT_BYTES: usize = 1_024;
const RESULT_FIELDS: [&str; 3] = ["message", "data", "output"];
const RESULT_METADATA: &[&str] = &[
    "terminalId",
    "surfaceId",
    "id",
    "executionId",
    "actionId",
    "exitCode",
    "timedOut",
    "status",
    "isBackground",
    "needsInteraction",
    "outputOffset",
    "outputEndOffset",
    "nextOutputOffset",
    "durationMs",
    "pid",
    "command",
    "cwd",
    "path",
    "filePath",
    "file",
    "filename",
    "startLine",
    "endLine",
    "totalLines",
    "count",
    "query",
    "url",
    "href",
    "title",
    "tool",
    "type",
    "kind",
    "line",
    "column",
    "mimeType",
    "destinationLinks",
    "pageLinks",
    "artifacts",
    "contextEvidence",
    "changes",
    "files",
    "paths",
];
const INLINE_TOOLS: &[&str] = &[
    "user.ask",
    "email.read",
    "email.view",
    "image.view",
    "diagram.render",
    "jait.link",
    "surfaces.start",
    "thread.control",
    "todo",
    "todo.write",
    "todowrite",
    "update.steps",
    "spawn.agent",
    "invoke.subagent",
    "run.subagent",
    "task",
    "wait.agent",
    "close.agent",
    "resume.agent",
    "send.input",
    "search.subagent",
];
const EDIT_TOOLS: &[&str] = &[
    "edit",
    "file.write",
    "file.patch",
    "edit.file",
    "str.replace",
    "str.replace.editor",
    "apply.patch",
    "multi.edit",
    "replace.string.in.file",
    "insert.edit.into.file",
    "multiedit",
    "write.file",
    "write.to.file",
    "write.text.file",
    "create.file",
    "patch.file",
];
const INVOCATION_FIELDS: &[&str] = &[
    "arguments",
    "Arguments",
    "args",
    "input",
    "invocation",
    "parameters",
];
const IMAGE_PATH_FIELDS: &[&str] = &[
    "path",
    "file_path",
    "filePath",
    "file",
    "filename",
    "output",
    "content",
];

static QUALIFIED_TOOL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:run\s+)?(?:functions[._]|default_api:)?(?:mcp[._]+(?:jait_core|jait)[._]+|(?:jait_core|jait)[:/])([a-z0-9._-]+)$")
        .expect("valid Jait tool name pattern")
});
static IMAGE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\.(?:png|jpe?g|gif|webp)(?:$|[\s\x{FEFF}"'\x60)\]])"#)
        .expect("valid image path pattern")
});

fn tool_name(result: &Map<String, Value>) -> String {
    let args = result.get("args").and_then(Value::as_object);
    let wrapped = args
        .and_then(crate::tools::tool_names::read_jait_mcp_tool_wrapper)
        .map(|(_, name)| name);
    let tool = result
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let title = args
        .and_then(|args| args.get("title"))
        .and_then(Value::as_str);
    let qualified = wrapped.or_else(|| {
        [Some(tool), title].into_iter().flatten().find_map(|value| {
            QUALIFIED_TOOL
                .captures(crate::text::js_trim(value))?
                .get(1)
                .map(|name| name.as_str())
        })
    });
    if let Some(name) = qualified {
        let name = name.to_ascii_lowercase();
        return if name.contains('.') {
            name
        } else {
            name.replace('_', ".")
        };
    }
    let raw = crate::text::js_trim(tool).to_ascii_lowercase();
    ["functions.", "functions_", "default_api:"]
        .into_iter()
        .find_map(|prefix| raw.strip_prefix(prefix))
        .unwrap_or(&raw)
        .replace('_', ".")
}

fn has_image_path(value: &Value) -> bool {
    value.as_str().is_some_and(|text| IMAGE_PATH.is_match(text))
}

fn can_summarize(result: &Map<String, Value>, tool: &str) -> bool {
    let args = result.get("args").unwrap_or(&Value::Null);
    let data = result.get("data").unwrap_or(&Value::Null);
    if tool.is_empty()
        || INLINE_TOOLS.contains(&tool)
        || matches!(
            tool.split('.').next(),
            Some("agent" | "subagent" | "browser" | "preview" | "security")
        )
        || tool.ends_with(".diagram.render")
        || matches!(
            args["type"].as_str(),
            Some("collabAgentToolCall" | "collab_agent_tool_call")
        )
        || data["mimeType"]
            .as_str()
            .is_some_and(|text| text.starts_with("image/"))
        || data["dataUri"]
            .as_str()
            .is_some_and(|text| text.starts_with("data:image/"))
        || result.get("message").is_some_and(has_image_path)
    {
        return false;
    }
    [
        args,
        &args["arguments"],
        &args["Arguments"],
        &args["input"],
        data,
        &data["result"],
    ]
    .into_iter()
    .all(|record| {
        IMAGE_PATH_FIELDS
            .iter()
            .all(|key| !has_image_path(&record[key]))
    })
}

fn charge(remaining: &mut usize, bytes: usize) -> bool {
    match remaining.checked_sub(bytes) {
        Some(next) => {
            *remaining = next;
            true
        }
        None => false,
    }
}

// Use the reference prefix budget. Reject large strings before encoding them
// and stop at the first collection entry that exceeds the budget.
fn fits_text(text: &str, remaining: &mut usize) -> bool {
    text.len() + 2 <= *remaining
        && serde_json::to_string(text).is_ok_and(|encoded| charge(remaining, encoded.len()))
}

fn fits_entry(value: &Value, remaining: &mut usize, depth: usize) -> bool {
    match value {
        Value::String(text) => fits_text(text, remaining),
        Value::Array(values) => {
            depth < 8
                && charge(remaining, 2)
                && values.len() <= *remaining
                && values
                    .iter()
                    .all(|value| charge(remaining, 1) && fits_entry(value, remaining, depth + 1))
        }
        Value::Object(object) => {
            depth < 8
                && charge(remaining, 2)
                && object.iter().all(|(key, value)| {
                    charge(remaining, 1)
                        && fits_text(key, remaining)
                        && fits_entry(value, remaining, depth + 1)
                })
        }
        _ => charge(remaining, value.to_string().len()),
    }
}

fn fits_preview(value: &Value) -> bool {
    let mut remaining = MAX_RESULT_BYTES;
    fits_entry(value, &mut remaining, 0)
}

fn preview_text(value: &Value) -> Option<Value> {
    Some(Value::String(limit_utf8(
        value.as_str()?,
        MAX_PREVIEW_BYTES,
        None,
    )))
}

fn preview_data(value: &Value, depth: usize) -> Option<Value> {
    if fits_preview(value) {
        return Some(value.clone());
    }
    let Some(record) = value.as_object() else {
        return preview_text(value);
    };
    let mut preview = Map::new();
    for &key in RESULT_METADATA {
        if let Some(value) = record.get(key).filter(|value| fits_preview(value)) {
            preview.insert(key.to_owned(), value.clone());
        }
    }
    for key in ["output", "stdout", "stderr", "text", "content"] {
        if let Some(text) = record.get(key).and_then(preview_text) {
            preview.insert(key.to_owned(), text);
        }
    }
    if depth < 2 {
        for key in ["data", "result", "structuredContent"] {
            if let Some(value) = record.get(key).filter(|value| value.is_object())
                && let Some(nested) = preview_data(value, depth + 1)
            {
                preview.insert(key.to_owned(), nested);
            }
        }
    }
    Some(Value::Object(preview))
}

fn fits_fields(result: &Map<String, Value>, fields: &[&str]) -> bool {
    let mut remaining = MAX_RESULT_BYTES - 2;
    fields
        .iter()
        .filter_map(|&key| result.get(key).map(|value| (key, value)))
        .all(|(key, value)| {
            charge(&mut remaining, 1)
                && fits_text(key, &mut remaining)
                && fits_entry(value, &mut remaining, 1)
        })
}

fn project_tool_result(result: &mut Map<String, Value>, tool: &str) {
    for key in RESULT_FIELDS {
        let Some(value) = result.remove(key) else {
            continue;
        };
        let preview = if key == "data" {
            preview_data(&value, 0)
        } else {
            preview_text(&value)
        };
        if let Some(mut preview) = preview {
            // Search cards need counts even when definitions and long inputs
            // are deferred until expansion. Keep the full result unchanged.
            if key == "data"
                && tool == "tools.search"
                && let Some(matches) = value["matches"].as_array()
                && let Some(summary) = preview.as_object_mut()
            {
                summary.insert("count".into(), matches.len().into());
                if let Some(queries) = value["results"].as_array() {
                    summary.insert("queryCount".into(), queries.len().into());
                }
            }
            result.insert(key.to_owned(), preview);
        }
    }
}

/// Replace oversized completed tool responses with their transcript preview.
/// The caller keeps the original response available through the detail route.
pub(crate) fn summarize_tool_result(result: &mut Map<String, Value>) -> bool {
    if fits_fields(result, &RESULT_FIELDS) {
        return false;
    }
    let tool = tool_name(result);
    if !can_summarize(result, &tool) {
        return false;
    }
    project_tool_result(result, &tool);
    true
}

fn preview_arguments(value: &Value, depth: usize) -> Option<Value> {
    if fits_preview(value) {
        return Some(value.clone());
    }
    let Some(record) = value.as_object() else {
        return preview_text(value);
    };
    Some(Value::Object(
        record
            .iter()
            .filter_map(|(key, value)| {
                let mut remaining = MAX_PREVIEW_BYTES;
                let preview = if fits_entry(value, &mut remaining, 0) {
                    Some(value.clone())
                } else if value.is_string() {
                    preview_text(value)
                } else if depth < 2 && INVOCATION_FIELDS.contains(&key.as_str()) {
                    preview_arguments(value, depth + 1)
                } else {
                    None
                };
                Some((key.clone(), preview?))
            })
            .collect(),
    ))
}

pub(crate) fn summarize_tool_call(value: &mut Value) -> bool {
    let Some(call) = value.as_object_mut() else {
        return false;
    };
    if call
        .get("callId")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
        || matches!(
            call.get("status").and_then(Value::as_str),
            Some("pending" | "running")
        )
    {
        return false;
    }

    let args = call.get("args").filter(|args| args.is_object());
    let large_args = args.is_some_and(|args| !fits_preview(args));
    let large_result = !fits_fields(call, &RESULT_FIELDS);
    let large_stream = !fits_fields(call, &["streamingOutput", "streamingArgs"]);
    if !large_args && !large_result && !large_stream {
        return false;
    }
    let tool = tool_name(call);
    if !can_summarize(call, &tool) {
        return false;
    }
    let compact_args = large_args
        && !EDIT_TOOLS.contains(&tool.as_str())
        && !args.is_some_and(|args| {
            args["kind"] == "execute"
                && (call.get("tool") == args.get("command")
                    || call.get("tool") == args.get("title"))
        });
    if !large_result && !compact_args && !large_stream {
        return false;
    }
    if compact_args && let Some(preview) = args.and_then(|args| preview_arguments(args, 0)) {
        call.insert("args".to_owned(), preview);
    }
    if large_result {
        project_tool_result(call, &tool);
    }
    if large_stream {
        call.remove("streamingArgs");
        if let Some(preview) = call
            .remove("streamingOutput")
            .as_ref()
            .and_then(preview_text)
        {
            call.insert("streamingOutput".to_owned(), preview);
        }
    }
    call.insert("detailsDeferred".to_owned(), Value::Bool(true));
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn batch_search_counts_survive_a_deferred_transcript() {
        let mut call = json!({
            "callId":"search-1", "tool":"mcp__jait_core__tools_search", "status":"success",
            "args":{"queries":vec!["query".repeat(90);3]},
            "data":{
                "results":[{"names":["a","b"]},{"names":["b"]},{"names":[]}],
                "matches":[{"name":"a","description":"x".repeat(2048)},{"name":"b"}]
            }
        });
        let mut result = call.clone();
        assert!(summarize_tool_call(&mut call));
        assert_eq!(call["detailsDeferred"], true);
        assert!(call["args"].get("queries").is_none());
        assert_eq!(call["data"], json!({"count":2,"queryCount":3}));
        assert!(summarize_tool_result(result.as_object_mut().unwrap()));
        assert_eq!(result["data"], call["data"]);
    }

    #[test]
    fn antigravity_wrapped_arguments_keep_command_preview_and_inline_exemptions() {
        let large_text = "synthetic output ".repeat(1_000);
        let mut terminal_call = json!({
            "callId": "ag-term-1",
            "tool": "execute",
            "status": "success",
            "args": {
                "ServerName": "jait_core",
                "ToolName": "jait_terminal",
                "title": "MCP Tool jait_terminal",
                "kind": "execute",
                "Arguments": {
                    "command": format!("echo start && {large_text}"),
                    "terminalId": "term-123"
                }
            },
            "data": { "output": large_text }
        });
        assert!(summarize_tool_call(&mut terminal_call));
        assert_eq!(
            terminal_call["args"]["Arguments"]["terminalId"],
            json!("term-123")
        );
        assert!(
            terminal_call["args"]["Arguments"]["command"]
                .as_str()
                .is_some_and(|cmd| cmd.starts_with("echo start && "))
        );

        let mut todo_call = json!({
            "callId": "ag-todo-1",
            "tool": "execute",
            "status": "success",
            "args": {
                "ServerName": "jait_core",
                "ToolName": "todo",
                "title": "MCP Tool todo",
                "kind": "execute",
                "Arguments": {
                    "todoList": [{ "id": 1, "title": large_text, "status": "in-progress" }]
                }
            },
            "data": { "output": large_text }
        });
        assert!(!summarize_tool_call(&mut todo_call));

        let mut image_call = json!({
            "callId": "ag-img-1",
            "tool": "execute",
            "status": "success",
            "args": {
                "ServerName": "jait",
                "ToolName": "file_read",
                "title": "MCP Tool file_read",
                "kind": "execute",
                "Arguments": { "path": ".jait/shots/capture.png" }
            },
            "data": { "output": large_text }
        });
        assert!(!summarize_tool_call(&mut image_call));
    }
}
