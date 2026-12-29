use std::{collections::HashMap, path::Path, sync::LazyLock};

use regex::Regex;
use serde_json::Value;

use super::{matches_script, read_scanned_source};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

const SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const EXTRACT: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/extract.mjs");
const ROUTES: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/routes.mjs");
const HEALTH: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/health.mjs");
const CSHARP: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/health-csharp.mjs");

static METHOD_GROUP: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r#"^[ \t]*app\.Map(Get|Post|Put|Patch|Delete|Head|Options)\([ \t]*"#,
        r#""(/[A-Za-z0-9/_-]+)"[ \t]*,[ \t]*"#,
        r#"([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)+)[ \t]*"#,
        r#"\)[ \t]*;[ \t]*//[^\r\n]*$"#,
    ))
    .expect("static method-group pattern")
});

pub(super) fn scope(
    scan: &mut Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> bool {
    let Some(files) = scan.get("files").and_then(Value::as_array) else {
        return false;
    };
    if !files.iter().any(|file| file["lang"] == "csharp")
        || ![
            ("scripts/scan.mjs", SCAN),
            ("scripts/lib/extract.mjs", EXTRACT),
            ("scripts/lib/routes.mjs", ROUTES),
            ("scripts/lib/health.mjs", HEALTH),
            ("scripts/lib/health-csharp.mjs", CSHARP),
        ]
        .into_iter()
        .all(|(path, expected)| matches_script(skill, path, expected))
    {
        return false;
    }
    let Some(routes) = scan.get("routes").and_then(Value::as_array) else {
        return false;
    };
    let Ok(guard) = PathGuard::new(root, &[], false) else {
        return false;
    };
    let matches = findings_to_recheck(files, routes, project, &guard);
    for &(file, issue) in &matches {
        scan["files"][file]["issues"][issue]
            .as_object_mut()
            .expect("verified route finding")
            .remove("via");
    }
    !matches.is_empty()
}

fn findings_to_recheck(
    files: &[Value],
    routes: &[Value],
    project: &ScopedFileRoot,
    guard: &PathGuard,
) -> Vec<(usize, usize)> {
    let mut by_line = HashMap::new();
    for route in routes {
        if let (Some(path), Some(line)) = (route["file"].as_str(), route["line"].as_u64()) {
            by_line
                .entry((path, line))
                .and_modify(|stored| *stored = None)
                .or_insert(Some(route));
        }
    }

    let mut path_count = HashMap::new();
    for file in files {
        if let Some(path) = file["path"].as_str() {
            *path_count.entry(path).or_insert(0_u32) += 1;
        }
    }
    let mut read_budget = 4 * 1024 * 1024;
    let mut matches = Vec::new();
    for (file_index, file) in files.iter().enumerate() {
        let (Some(path), Some(issues)) = (file["path"].as_str(), file["issues"].as_array()) else {
            continue;
        };
        if file["lang"] != "csharp"
            || !path.ends_with(".cs")
            || path_count.get(path) != Some(&1)
            || !issues.iter().any(is_inline_method_group)
        {
            continue;
        }
        let Some(source) = read_scanned_source(path, file, project, guard, &mut read_budget) else {
            continue;
        };
        let lines: Vec<_> = source.lines().collect();
        let mut findings_at = HashMap::new();
        for issue in issues.iter().filter(|issue| issue["k"] == "route") {
            if let Some(line) = issue["line"].as_u64() {
                *findings_at.entry(line).or_insert(0_u32) += 1;
            }
        }
        for (index, issue) in issues.iter().enumerate() {
            let Some(line) = issue["line"].as_u64() else {
                continue;
            };
            let Some(Some(route)) = by_line.get(&(path, line)) else {
                continue;
            };
            let source_line = line
                .checked_sub(1)
                .and_then(|line| usize::try_from(line).ok())
                .and_then(|line| lines.get(line));
            if findings_at.get(&line) == Some(&1)
                && is_inline_method_group(issue)
                && source_line.is_some_and(|text| same_declaration(text, route, issue))
            {
                matches.push((file_index, index));
            }
        }
    }
    matches
}

fn is_inline_method_group(issue: &Value) -> bool {
    issue["k"] == "route"
        && issue["via"] == "inline"
        && issue.get("guard").is_none()
        && issue.get("public").is_none()
        && issue["decos"].as_array().is_some_and(Vec::is_empty)
        && issue["handlerRef"]
            .as_str()
            .is_some_and(|handler| handler.contains('.'))
}

fn same_declaration(text: &str, route: &Value, issue: &Value) -> bool {
    let Some(matched) = METHOD_GROUP.captures(text) else {
        return false;
    };
    let [method, path, handler] = matched.extract().1;
    route["caseInsensitive"] == true
        && route.get("access").is_none()
        && route["method"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(method))
        && route["path"] == path
        && issue["handlerRef"] == handler
        && issue["method"] == route["method"]
        && issue["fn"] == route["handler"]
        && handler.rsplit('.').next() == route["handler"].as_str()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_matching_comment_only_method_group_is_rechecked() {
        let route = json!({
           "caseInsensitive": true, "method": "GET", "path": "/orders",
           "handler": "List",
        });
        let finding = json!({
            "k": "route", "via": "inline", "decos": [], "method": "GET",
            "handlerRef": "Handlers.List", "fn": "List",
        });
        assert!(is_inline_method_group(&finding));
        assert!(same_declaration(
            r#"app.MapGet("/orders", Handlers.List); // TenantAuth.Check();"#,
            &route,
            &finding,
        ));
        for text in [
            r#"app.MapGet("/orders", Handlers.List).RequireAuthorization(); // Check();"#,
            r#"app.MapGet("/orders", () => Handlers.List()); // Check();"#,
            r#"app.MapPost("/orders", Handlers.List); // Check();"#,
            r#"app.MapGet("/other", Handlers.List); // Check();"#,
            r#"app.MapGet("/orders", Handlers.Other); // Check();"#,
            r#"app.MapGet("/orders", Handlers.List); /* Check(); */"#,
        ] {
            assert!(!same_declaration(text, &route, &finding), "{text}");
        }
        let mut guarded = route;
        guarded["access"] = json!({"mounted": true});
        assert!(!same_declaration(
            r#"app.MapGet("/orders", Handlers.List); // TenantAuth.Check();"#,
            &guarded,
            &finding,
        ));
    }
}
