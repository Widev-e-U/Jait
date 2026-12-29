use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde_json::Value;

use super::{matches_script, read_scanned_source};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

#[path = "bun_route_tables/syntax.rs"]
pub(super) mod syntax;

const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;
const SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const EXTRACT: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/extract.mjs");
const ROUTES: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/routes.mjs");
const TABLES: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/route-tables.mjs");

type Route<'a> = (&'a str, &'a str, &'a str);
type Declaration<'a> = (Route<'a>, u64);

pub(super) fn scope(
    scan: &mut Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> bool {
    let Some((routes, calls)) = keep_rows(scan, root, project, skill) else {
        return false;
    };
    for (name, keep) in [("routes", routes), ("http", calls)] {
        let mut keep = keep.into_iter();
        scan[name]
            .as_array_mut()
            .expect("validated scan rows")
            .retain(|_| keep.next().expect("one decision per scan row"));
    }
    true
}

fn route<'a>(row: &'a Value, file_key: &str) -> Option<Route<'a>> {
    Some((
        row.get(file_key)?.as_str()?,
        row.get("method")?.as_str()?,
        row.get("path")?.as_str()?,
    ))
}

fn declaration<'a>(row: &'a Value, file_key: &str, line_key: &str) -> Option<Declaration<'a>> {
    Some((route(row, file_key)?, row.get(line_key)?.as_u64()?))
}

fn keep_rows(
    scan: &Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> Option<(Vec<bool>, Vec<bool>)> {
    let routes = scan.get("routes")?.as_array()?;
    let calls = scan.get("http")?.as_array()?;
    if routes.is_empty()
        || ![
            ("scripts/scan.mjs", SCAN),
            ("scripts/lib/extract.mjs", EXTRACT),
            ("scripts/lib/routes.mjs", ROUTES),
            ("scripts/lib/route-tables.mjs", TABLES),
        ]
        .into_iter()
        .all(|(path, expected)| matches_script(skill, path, expected))
    {
        return None;
    }
    let files = scan.get("files")?.as_array()?;
    let mut by_path = HashMap::new();
    for file in files {
        if let Some(path) = file.get("path").and_then(Value::as_str) {
            by_path
                .entry(path)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(file));
        }
    }

    let guard = PathGuard::new(root, &[], false).ok()?;
    let mut remaining = MAX_TOTAL_BYTES;
    let mut by_file = HashMap::new();
    let mut decisions = HashMap::<Declaration<'_>, bool>::new();
    for row in routes {
        let Some((key @ (file, _, path), line)) = declaration(row, "file", "line") else {
            continue;
        };
        let ambiguous_origin = ["framework", "defFile", "config", "mountMw"]
            .iter()
            .any(|field| row.get(field).is_some());
        let Some(Some(file_data)) = by_path.get(file) else {
            continue;
        };
        let unrelated = by_file.entry(file).or_insert_with(|| {
            if !matches!(
                file_data["lang"].as_str(),
                Some("javascript" | "typescript")
            ) || !matches!(
                Path::new(file).extension().and_then(|ext| ext.to_str()),
                Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts")
            ) {
                return HashMap::new();
            }
            read_scanned_source(file, file_data, project, &guard, &mut remaining)
                .and_then(|code| {
                    let keys = syntax::unrelated_paths(&code)?;
                    let mut paths = HashMap::<u64, HashSet<String>>::new();
                    for (line, path) in keys {
                        paths.entry(line).or_default().insert(path.to_owned());
                    }
                    Some(paths)
                })
                .unwrap_or_default()
        });
        let matches = !ambiguous_origin
            && unrelated
                .get(&line)
                .is_some_and(|paths| paths.contains(path));
        decisions
            .entry((key, line))
            .and_modify(|remove| *remove = false)
            .or_insert(matches);
    }

    let mut ambiguous_files = HashSet::new();
    let mut ambiguous_routes = HashSet::new();
    for call in calls {
        let Some(file) = call.get("to").and_then(Value::as_str) else {
            return None;
        };
        let Some(key) = route(call, "to") else {
            ambiguous_files.insert(file);
            continue;
        };
        match call.get("routeLine").and_then(Value::as_u64) {
            Some(line) if decisions.contains_key(&(key, line)) => {}
            _ => {
                ambiguous_routes.insert(key);
            }
        }
    }
    let removed: HashSet<_> = decisions
        .into_iter()
        .filter_map(|(id @ (key @ (file, _, _), _), remove)| {
            (remove && !ambiguous_files.contains(file) && !ambiguous_routes.contains(&key))
                .then_some(id)
        })
        .collect();
    if removed.is_empty() {
        return None;
    }

    let retained = |row, file_key, line_key| {
        declaration(row, file_key, line_key).is_none_or(|key| !removed.contains(&key))
    };
    Some((
        routes
            .iter()
            .map(|row| retained(row, "file", "line"))
            .collect(),
        calls
            .iter()
            .map(|row| retained(row, "to", "routeLine"))
            .collect(),
    ))
}
