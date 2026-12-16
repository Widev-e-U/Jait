//! Normalization and access checks shared by draft validation and run admission.
use super::{CreateRun, NativeWorker, TaskClaims, issue, normalize_gate_path, valid_task_id};
use serde_json::Value;

const TEST_PROTECT_GLOBS: &[&str] = &[
    "**/*.test.*",
    "**/*.spec.*",
    "**/*_test.*",
    "**/test_*.*",
    "**/__tests__",
    "**/tests",
    "**/test",
    "**/spec",
    "**/testdata",
    "**/fixtures",
    "**/vitest.config.*",
    "**/vitest.workspace.*",
    "**/jest.config.*",
    "**/playwright.config.*",
    "**/karma.conf.*",
    "**/pytest.ini",
    "**/conftest.py",
    "**/tox.ini",
    "**/phpunit.xml*",
    "**/.mocharc*",
];
const READ_TOOLS: &[&str] = &["file.read", "file.list", "file.stat", "search"];
const WRITE_TOOLS: &[&str] = &["file.write", "file.patch", "terminal.run"];
const OTHER_TOOLS: &[&str] = &[
    "web.search",
    "web.fetch",
    "codegraph.query",
    "codegraph.path",
];

pub(super) fn path_key(raw: &str) -> Option<String> {
    let text = crate::text::js_trim(raw);
    if !text.is_empty()
        && !text.starts_with('/')
        && text.encode_utf16().count() <= 240
        && text.split('/').all(|segment| matches!(segment, "" | "."))
    {
        return Some(".".to_owned());
    }
    normalize_gate_path(text)
}

fn list(raw: Option<&Value>, task_id: &str, field: &str) -> Result<Vec<String>, CreateRun> {
    let invalid = |message: String| {
        CreateRun::Invalid(vec![issue("invalid_resource", Some(task_id), message)])
    };
    let Some(value) = raw else { return Ok(vec![]) };
    let items = value
        .as_array()
        .ok_or_else(|| invalid(format!("resources.{field} must be an array of strings")))?;
    let limit = if field == "protects" { 50 } else { 100 };
    if items.len() > limit {
        return Err(invalid(format!(
            "resources.{field} may list at most {limit} entries"
        )));
    }
    let mut keys = Vec::with_capacity(items.len());
    for item in items {
        let key = item
            .as_str()
            .map(crate::text::js_trim)
            .and_then(|text| {
                if let Some(name) = text.strip_prefix("name:") {
                    (field != "protects" && valid_task_id(name)).then(|| text.to_owned())
                } else {
                    path_key(text)
                }
            })
            .ok_or_else(|| invalid(format!("invalid resource claim in resources.{field}")))?;
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    Ok(keys)
}

fn has_path(keys: &[String]) -> bool {
    keys.iter().any(|key| !key.starts_with("name:"))
}

pub(super) fn parse(raw: Option<&Value>, id: &str) -> Result<TaskClaims, CreateRun> {
    let error = |code, message: &str| CreateRun::Invalid(vec![issue(code, Some(id), message)]);
    let Some(value) = raw else {
        return Ok(TaskClaims {
            writes: vec![".".into()],
            ..TaskClaims::default()
        });
    };
    let obj = value
        .as_object()
        .ok_or_else(|| error("invalid_resource", "resources must be an object"))?;
    if !obj
        .keys()
        .all(|key| matches!(&**key, "reads" | "writes" | "protects" | "protectTests"))
    {
        return Err(error("invalid_resource", "unknown resource field"));
    }
    let reads = list(obj.get("reads"), id, "reads")?;
    let writes = list(obj.get("writes"), id, "writes")?;
    if reads.iter().any(|read| writes.contains(read)) {
        return Err(error(
            "contradictory_resource",
            "Declare a resource under writes only when it is also read",
        ));
    }
    let mut protects = list(obj.get("protects"), id, "protects")?;
    let protect_tests = match obj.get("protectTests") {
        None => false,
        Some(Value::Bool(v)) => *v,
        _ => {
            return Err(error(
                "invalid_resource",
                "resources.protectTests must be a boolean",
            ));
        }
    };
    if (protect_tests || !protects.is_empty()) && !has_path(&writes) {
        return Err(error(
            "contradictory_resource",
            "Protected paths need at least one path under resources.writes",
        ));
    }
    for key in &protects {
        if !key.contains(['*', '?'])
            && writes.iter().filter(|w| !w.starts_with("name:")).any(|w| {
                key == "."
                    || key == w
                    || w.strip_prefix(key)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
        {
            return Err(error(
                "contradictory_resource",
                "A declared write is inside a protected path",
            ));
        }
    }
    if protect_tests {
        for entry in TEST_PROTECT_GLOBS {
            if !protects.iter().any(|k| k == entry) {
                protects.push((*entry).into());
            }
        }
    }
    Ok(TaskClaims {
        reads,
        writes,
        protects,
    })
}

pub(super) fn tools(
    raw: Option<&Value>,
    id: &str,
    claims: &TaskClaims,
    worker: &NativeWorker,
) -> Result<Option<Vec<String>>, CreateRun> {
    let Some(value) = raw else { return Ok(None) };
    let invalid =
        |message: &str| CreateRun::Invalid(vec![issue("invalid_tools", Some(id), message)]);
    if !matches!(
        worker,
        NativeWorker::Jait { .. } | NativeWorker::Agent { .. }
    ) {
        return Err(invalid(
            "Only Jait and saved-agent workers may specify tools",
        ));
    }
    let tools = value
        .as_array()
        .filter(|a| a.len() <= READ_TOOLS.len() + WRITE_TOOLS.len() + OTHER_TOOLS.len())
        .ok_or_else(|| invalid("tools must be an array of workflow tool names"))?;
    let can_write = has_path(&claims.writes);
    let can_read = can_write || has_path(&claims.reads);
    let mut out = Vec::new();
    for tool in tools {
        let name = tool
            .as_str()
            .ok_or_else(|| invalid("Tool names must be strings"))?;
        if READ_TOOLS.contains(&name) {
            if !can_read {
                return Err(invalid("This tool needs a declared read or write path"));
            }
        } else if WRITE_TOOLS.contains(&name) {
            if !can_write {
                return Err(invalid("This tool needs a declared write path"));
            }
        } else if !OTHER_TOOLS.contains(&name) {
            return Err(invalid("Tool is unavailable to workflow workers"));
        }
        if !out.iter().any(|entry| entry == name) {
            out.push(name.to_owned());
        }
    }
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn normalize_before_detecting_conflicts_and_expanding_test_protections() {
        assert_eq!(parse(None, "a").ok().unwrap().writes, ["."]);
        for invalid in [
            json!({"reads":["src/./"],"writes":["src"]}),
            json!({"writes":["src/sub"],"protects":["src"]}),
            json!({"writes":["src/sub"],"protects":["name:abc"]}),
            json!({"writes":["name:shared"],"protectTests":true}),
            json!({"writes":["docs"],"protectTests":"false"}),
            json!({"protects":["**/tests"]}),
            json!({"reads":["a/../b"]}),
        ] {
            assert!(parse(Some(&invalid), "a").is_err(), "{invalid}");
        }
        let claims=parse(Some(&json!({"writes":["src/./","src","name:db"],"protects":["src/test","**/tests"],"protectTests":true})),"a").ok().unwrap();
        assert_eq!(claims.writes, ["src", "name:db"]);
        assert_eq!(claims.protects.len(), TEST_PROTECT_GLOBS.len() + 1);
        assert!(
            claims
                .protects
                .contains(&"**/playwright.config.*".to_owned())
        );
        // Protections restrict a writer. They don't acquire a second resource.
        let other = parse(Some(&json!({"writes":["other/tests"]})), "b")
            .ok()
            .unwrap();
        assert!(!super::super::claims_conflict(&claims, &other));
    }
    #[test]
    fn tools_require_an_explicit_capability_and_sufficient_scope() {
        let worker = NativeWorker::default();
        for (raw, tool) in [
            (json!({"reads":["name:queue"]}), "file.read"),
            (json!({"reads":["."]}), "terminal.run"),
            (json!({"writes":["src"]}), "settings.update"),
        ] {
            let claims = parse(Some(&raw), "a").ok().unwrap();
            assert!(tools(Some(&json!([tool])), "a", &claims, &worker).is_err());
        }
        let claims = parse(Some(&json!({"reads":["src"]})), "a").ok().unwrap();
        assert_eq!(
            tools(
                Some(&json!(["search", "file.read", "search"])),
                "a",
                &claims,
                &worker
            )
            .ok()
            .flatten()
            .unwrap(),
            ["search", "file.read"]
        );
    }
}
