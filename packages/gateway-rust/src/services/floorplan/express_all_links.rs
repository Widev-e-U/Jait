use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde_json::{Value, json};

use super::{
    bun_route_tables::syntax::{explicit_fetch_paths, express_all_routes, literal_path},
    matches_script, read_scanned_source,
};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

const SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const EXTRACT: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/extract.mjs");
const ROUTES: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/routes.mjs");
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn restore(
    scan: &mut Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> bool {
    let Some(links) = missing_links(scan, root, project, skill) else {
        return false;
    };
    if links.is_empty() {
        return false;
    }
    scan["http"]
        .as_array_mut()
        .expect("validated HTTP links")
        .extend(links);
    true
}

fn script_file(file: &Value, path: &str) -> bool {
    matches!(file["lang"].as_str(), Some("javascript" | "typescript"))
        && matches!(
            Path::new(path).extension().and_then(|ext| ext.to_str()),
            Some("js" | "mjs" | "cjs" | "ts" | "mts" | "cts")
        )
}

fn missing_links(
    scan: &Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> Option<Vec<Value>> {
    let routes = scan.get("routes")?.as_array()?;
    if !routes.iter().any(|route| route["method"] == "ALL")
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

    let mut exact = HashMap::new();
    let mut dynamic_prefixes = HashSet::new();
    for route in routes {
        let path = route.get("path")?.as_str()?.trim_end_matches('/');
        let key = path.to_ascii_lowercase();
        if let Some((index, _)) = key
            .char_indices()
            .find(|&(_, ch)| !(ch.is_ascii_alphanumeric() || matches!(ch, '/' | '_' | '-' | '.')))
        {
            // A pattern whose literal prefix fits the URL makes it ambiguous.
            dynamic_prefixes.insert(key[..index].to_owned());
        } else {
            exact
                .entry(key)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(route));
        }
    }

    let mut candidates = HashMap::new();
    for (key, route) in exact {
        let Some(route) = route else {
            continue;
        };
        let path = route["path"].as_str()?;
        if route["method"] != "ALL"
            || !literal_path(path)
            || key
                .char_indices()
                .any(|(index, _)| dynamic_prefixes.contains(&key[..index]))
            || dynamic_prefixes.contains(&key)
            || !route.as_object()?.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "file" | "method" | "path" | "line" | "handler" | "doc"
                )
            })
        {
            continue;
        }
        candidates.insert(
            path,
            (route.get("file")?.as_str()?, route.get("line")?.as_u64()?),
        );
    }
    if candidates.is_empty() {
        return None;
    }

    let files = scan.get("files")?.as_array()?;
    let mut by_path = HashMap::new();
    for file in files {
        if let Some(path) = file["path"].as_str() {
            by_path
                .entry(path)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(file));
        }
    }

    let mut occupied = HashSet::new();
    let mut linked = HashSet::<(&str, String)>::new();
    for link in scan.get("http")?.as_array()? {
        let caller = link.get("from")?.as_str()?;
        occupied.insert((caller, link.get("line")?.as_u64()?));
        if link["method"] == "ALL" {
            linked.insert((caller, link.get("path")?.as_str()?.to_owned()));
        }
    }

    let guard = PathGuard::new(root, &[], false).ok()?;
    let mut budget = MAX_TOTAL_BYTES;
    let mut confirmed = HashMap::<_, Vec<(u64, String)>>::new();
    let mut added = Vec::new();
    // Scan order makes the shared source-read budget deterministic.
    for file in files {
        let Some(caller) = file["path"].as_str() else {
            continue;
        };
        if !matches!(by_path.get(caller), Some(Some(_))) || !script_file(file, caller) {
            continue;
        }
        let Some(source) = read_scanned_source(caller, file, project, &guard, &mut budget) else {
            continue;
        };
        if !source.contains("fetch") {
            continue;
        }
        let Some(requests) = explicit_fetch_paths(&source) else {
            continue;
        };
        for (line, url) in requests {
            let Some(&(destination, route_line)) = candidates.get(url) else {
                continue;
            };
            if caller == destination || occupied.contains(&(caller, line)) {
                continue;
            }
            let declarations = confirmed.entry(destination).or_insert_with(|| {
                let Some(Some(file)) = by_path.get(destination) else {
                    return Vec::new();
                };
                if !script_file(file, destination) {
                    return Vec::new();
                }
                read_scanned_source(destination, file, project, &guard, &mut budget)
                    .and_then(|source| {
                        express_all_routes(&source).map(|routes| {
                            routes
                                .into_iter()
                                .map(|(line, path)| (line, path.to_owned()))
                                .collect()
                        })
                    })
                    .unwrap_or_default()
            });
            let mut matching = declarations
                .iter()
                .filter(|(_, path)| path.eq_ignore_ascii_case(url));
            if !matches!(matching.next(), Some((line, path)) if *line == route_line && path == url)
                || matching.next().is_some()
                || !linked.insert((caller, url.to_owned()))
            {
                continue;
            }
            added.push(json!({
                "from": caller, "to": destination, "method": "ALL", "path": url,
                "call": url, "line": line, "routeLine": route_line
            }));
        }
    }
    Some(added)
}
