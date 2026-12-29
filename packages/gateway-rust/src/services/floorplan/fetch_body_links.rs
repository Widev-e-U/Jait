use std::{collections::HashMap, path::Path};

use serde_json::Value;

use super::{bun_route_tables::syntax::literal_fetch_bodies, matches_script, read_scanned_source};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

const SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const EXTRACT: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/extract.mjs");
const ROUTES: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/routes.mjs");
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn scope(
    scan: &mut Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> bool {
    let Some(removed) = body_link_indices(scan, root, project, skill) else {
        return false;
    };
    let mut next = removed.into_iter().peekable();
    let mut index = 0;
    scan["http"]
        .as_array_mut()
        .expect("validated HTTP links")
        .retain(|_| {
            let keep = next.next_if_eq(&index).is_none();
            index += 1;
            keep
        });
    true
}

type Destination<'a> = (&'a str, &'a str, &'a str);

fn destination<'a>(row: &'a Value, file_key: &str) -> Option<Destination<'a>> {
    Some((
        row.get(file_key)?.as_str()?,
        row.get("method")?.as_str()?,
        row.get("path")?.as_str()?,
    ))
}

fn ordinary_route_line(route: &Value) -> Option<u64> {
    let known = [
        "file", "method", "path", "line", "handler", "doc", "mw", "mountMw",
    ];
    if !route
        .as_object()?
        .keys()
        .all(|key| known.contains(&key.as_str()))
    {
        return None;
    }
    route.get("line")?.as_u64().filter(|line| *line > 0)
}

fn body_link_indices(
    scan: &Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> Option<Vec<usize>> {
    let links = scan.get("http")?.as_array()?;
    if links.is_empty()
        || ![
            ("scripts/scan.mjs", SCAN),
            ("scripts/lib/extract.mjs", EXTRACT),
            ("scripts/lib/routes.mjs", ROUTES),
        ]
        .into_iter()
        .all(|(path, expected)| matches_script(skill, path, expected))
    {
        return None;
    }

    let routes = scan.get("routes")?.as_array()?;
    let mut route_lines = HashMap::new();
    for row in routes {
        if let Some(key) = destination(row, "file") {
            route_lines
                .entry(key)
                .and_modify(|stored| *stored = None)
                .or_insert_with(|| ordinary_route_line(row));
        }
    }

    let mut by_caller = HashMap::<_, Vec<_>>::new();
    for (index, row) in links.iter().enumerate() {
        if let Some(path) = row.get("from").and_then(Value::as_str) {
            by_caller.entry(path).or_default().push((index, row));
        }
    }
    let files = scan.get("files")?.as_array()?;
    let mut files_by_path = HashMap::new();
    for file in files {
        if let Some(path) = file.get("path").and_then(Value::as_str) {
            files_by_path
                .entry(path)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(file));
        }
    }

    let guard = PathGuard::new(root, &[], false).ok()?;
    let mut budget = MAX_TOTAL_BYTES;
    let mut removed = Vec::new();
    // Read in scan order so the shared file budget produces stable results.
    for file in files {
        let Some(path) = file.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Some(caller_links) = by_caller.remove(path) else {
            continue;
        };
        if !matches!(files_by_path.get(path), Some(Some(_)))
            || !matches!(file["lang"].as_str(), Some("javascript" | "typescript"))
            || !matches!(
                Path::new(path).extension().and_then(|ext| ext.to_str()),
                Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts")
            )
            || caller_links.len() < 2
        {
            continue;
        }
        let Some(source) = read_scanned_source(path, file, project, &guard, &mut budget) else {
            continue;
        };
        if !source.contains("fetch") || !source.contains("body") {
            continue;
        }
        let Some(bodies) = literal_fetch_bodies(&source) else {
            continue;
        };
        for body in bodies {
            let same_statement =
                |row: &Value| row["line"] == body.line && row["method"] == body.method;
            if !caller_links
                .iter()
                .any(|(_, row)| same_statement(row) && row["call"] == body.url)
            {
                continue;
            }
            for &(index, row) in &caller_links {
                if !same_statement(row) || row["path"] != body.body || row["call"] != body.body {
                    continue;
                }
                let Some(key) = destination(row, "to") else {
                    continue;
                };
                if !route_lines
                    .get(&key)
                    .and_then(|line| *line)
                    .is_some_and(|line| row["routeLine"] == line)
                    || caller_links
                        .iter()
                        .filter(|(_, other)| destination(other, "to") == Some(key))
                        .nth(1)
                        .is_some()
                {
                    continue;
                }
                removed.push(index);
            }
        }
    }
    removed.sort_unstable();
    (!removed.is_empty()).then_some(removed)
}
