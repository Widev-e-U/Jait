use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::file_labels::matches_script;
use crate::security::scoped_file::ScopedFileRoot;

const BUNDLED_SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const BUNDLED_ROUTES: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/routes.mjs");
const BUNDLED_EDGE_FUNCTIONS: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/supabase-functions.mjs");

pub(super) fn scope(scan: &mut Value, skill: &ScopedFileRoot) -> bool {
    let Some((routes, calls)) = keep_rows(scan) else {
        return false;
    };
    if !matches_script(skill, "scripts/scan.mjs", BUNDLED_SCAN)
        || !matches_script(skill, "scripts/lib/routes.mjs", BUNDLED_ROUTES)
        || !matches_script(
            skill,
            "scripts/lib/supabase-functions.mjs",
            BUNDLED_EDGE_FUNCTIONS,
        )
    {
        return false;
    }

    // The builder reconstructs its route indexes from these two arrays.
    for (name, keep) in [("routes", routes), ("http", calls)] {
        let mut keep = keep.into_iter();
        scan[name]
            .as_array_mut()
            .expect("validated scan rows")
            .retain(|_| keep.next().expect("one decision per scan row"));
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct RouteKey<'a> {
    file: &'a str,
    method: &'a str,
    path: &'a str,
}

impl<'a> RouteKey<'a> {
    fn read(value: &'a Value, file_key: &str) -> Option<Self> {
        let file = value.get(file_key)?.as_str()?;
        let method = value.get("method")?.as_str()?;
        let path = value.get("path")?.as_str()?;
        (!method.is_empty() && path.starts_with('/')).then_some(Self { file, method, path })
    }
}

#[derive(Default)]
struct Observations {
    lines: HashSet<u64>,
    equivalent_route: bool,
    ambiguous_call: bool,
}

fn keep_rows(scan: &Value) -> Option<(Vec<bool>, Vec<bool>)> {
    let mut mounts: HashMap<_, _> = scan
        .get("files")?
        .as_array()?
        .iter()
        .filter_map(|file| {
            if file
                .get("tooLarge")
                .is_some_and(|flag| flag.as_bool() != Some(false))
            {
                return None;
            }
            let path = file.get("path")?.as_str()?;
            Some((path, format!("/functions/v1/{}", entry_name(path)?)))
        })
        .collect();
    if mounts.is_empty() {
        return None;
    }

    let routes = scan.get("routes")?.as_array()?;
    let calls = scan.get("http")?.as_array()?;
    let confirmed: HashSet<_> = routes
        .iter()
        .filter_map(|route| {
            let key = RouteKey::read(route, "file")?;
            declaration_line(route)?;
            in_mount(key.path, mounts.get(key.file)?).then_some(key.file)
        })
        .collect();
    mounts.retain(|file, _| confirmed.contains(file));

    let mut observations = HashMap::<_, Observations>::new();
    for route in routes {
        let Some(key) = RouteKey::read(route, "file") else {
            continue;
        };
        let Some(mount) = mounts.get(key.file) else {
            continue;
        };
        if in_mount(key.path, mount) {
            continue;
        }
        let entry = observations.entry(key).or_default();
        if let Some(line) = declaration_line(route) {
            entry.lines.insert(line);
        } else {
            entry.equivalent_route = true;
        }
    }

    let mut incomplete_calls = HashSet::new();
    for call in calls {
        let Some(key) = RouteKey::read(call, "to") else {
            if let Some(file) = call.get("to").and_then(Value::as_str) {
                incomplete_calls.insert(file);
            }
            continue;
        };
        if let (Some(entry), Some(line)) = (observations.get_mut(&key), call.get("routeLine")) {
            entry.ambiguous_call |= line
                .as_u64()
                .is_none_or(|line| !entry.lines.contains(&line));
        }
    }

    let keep_route = |route: &Value| {
        RouteKey::read(route, "file").is_none_or(|key| {
            declaration_line(route).is_none()
                || incomplete_calls.contains(key.file)
                || observations
                    .get(&key)
                    .is_none_or(|entry| entry.ambiguous_call && !entry.equivalent_route)
        })
    };
    let routes: Vec<_> = routes.iter().map(keep_route).collect();
    if routes.iter().all(|keep| *keep) {
        return None;
    }
    let calls = calls
        .iter()
        .map(|call| {
            RouteKey::read(call, "to").is_none_or(|key| {
                incomplete_calls.contains(key.file)
                    || observations.get(&key).is_none_or(|entry| {
                        entry.lines.is_empty() || entry.equivalent_route || entry.ambiguous_call
                    })
            })
        })
        .collect();
    Some((routes, calls))
}

fn entry_name(path: &str) -> Option<&str> {
    if path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return None;
    }
    let mut parts = path.rsplit('/');
    let (stem, extension) = parts.next()?.rsplit_once('.')?;
    let name = parts.next()?;
    let mut bytes = name.bytes();
    (stem == "index"
        && matches!(extension, "ts" | "js" | "mts" | "mjs" | "tsx" | "jsx")
        && bytes
            .next()
            .is_some_and(|first| first.is_ascii_alphanumeric())
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && parts.next() == Some("functions")
        && parts.next() == Some("supabase"))
    .then_some(name)
}

fn in_mount(path: &str, mount: &str) -> bool {
    path == mount
        || path
            .strip_prefix(mount)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn declaration_line(route: &Value) -> Option<u64> {
    // The scanner records ordinary router declarations without these origin fields.
    // Direct Supabase fallbacks and independently attributed routes supply them.
    if route.get("framework").is_some()
        || route.get("config").is_some()
        || route.get("defFile").is_some()
    {
        return None;
    }
    route.get("line")?.as_u64().filter(|line| *line > 0)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const ENTRY: &str = "apps/example/supabase/functions/notify/index.ts";

    fn route(file: &str, path: &str, line: u64) -> Value {
        json!({"file": file, "method": "GET", "path": path, "line": line})
    }

    fn call(path: &str, route_line: u64) -> Value {
        json!({"from": "client.ts", "to": ENTRY, "method": "GET", "path": path,
            "line": 40, "routeLine": route_line})
    }

    #[test]
    fn ambiguous_call_preserves_its_route_and_leaves_other_pairs_eligible() {
        let scan = json!({
            "files": [{"path": ENTRY}],
            "routes": [
                route(ENTRY, "/functions/v1/notify", 1),
                route(ENTRY, "/ambiguous", 2),
                route(ENTRY, "/functions/v1/notify-preview", 3)
            ],
            "http": [call("/ambiguous", 20), call("/functions/v1/notify-preview", 3)]
        });
        assert_eq!(
            keep_rows(&scan),
            Some((vec![true, true, false], vec![true, false]))
        );
    }

    #[test]
    fn an_equivalent_independent_route_preserves_its_inferred_call() {
        let mut independent = route(ENTRY, "/shared", 8);
        independent["framework"] = json!("serverless");
        let scan = json!({
            "files": [{"path": ENTRY}],
            "routes": [
                route(ENTRY, "/functions/v1/notify/detail", 1),
                route(ENTRY, "/shared", 2),
                independent
            ],
            "http": [call("/shared", 2)]
        });
        assert_eq!(
            keep_rows(&scan),
            Some((vec![true, false, true], vec![true]))
        );
    }

    #[test]
    fn imported_routes_and_direct_fallback_cannot_confirm_an_entry_mount() {
        let mut direct = route(ENTRY, "/functions/v1/notify", 8);
        direct["framework"] = json!("supabase-edge");
        direct["method"] = json!("ANY");
        let scan = json!({
            "files": [{"path": ENTRY}],
            "routes": [
                direct,
                route("apps/example/supabase/functions/notify/router.ts", "/functions/v1/notify", 1),
                route(ENTRY, "/detached", 2)
            ],
            "http": [call("/detached", 2)]
        });
        assert!(keep_rows(&scan).is_none());
    }
}
