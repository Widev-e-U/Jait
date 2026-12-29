use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{
    bun_route_tables::syntax::private_serverless_functions, matches_script, read_scanned_bytes,
    read_scanned_source,
};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

const SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const SERVERLESS: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/serverless.mjs");
const ROUTES: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/routes.mjs");
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

type Route<'a> = (&'a str, &'a str, &'a str);

fn route<'a>(row: &'a Value, file_key: &str) -> Option<Route<'a>> {
    Some((
        row.get(file_key)?.as_str()?,
        row.get("method")?.as_str()?,
        row.get("path")?.as_str()?,
    ))
}

pub(super) fn matches_scanner(skill: &ScopedFileRoot) -> bool {
    matches_script(skill, "scripts/scan.mjs", SCAN)
        && matches_script(skill, "scripts/lib/serverless.mjs", SERVERLESS)
        && matches_script(skill, "scripts/lib/routes.mjs", ROUTES)
}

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
            .expect("validated Serverless scan rows")
            .retain(|_| keep.next().expect("one decision per scan row"));
    }
    true
}

fn keep_rows(
    scan: &Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> Option<(Vec<bool>, Vec<bool>)> {
    let routes = scan.get("routes")?.as_array()?;
    let calls = scan.get("http")?.as_array()?;
    if !routes.iter().any(|row| row.get("directOrigin").is_some()) || !matches_scanner(skill) {
        return None;
    }

    let guard = PathGuard::new(root, &[], false).ok()?;
    let mut budget = MAX_TOTAL_BYTES;
    let mut files = HashMap::new();
    for file in scan.get("files")?.as_array()? {
        if let Some(path) = file.get("path").and_then(Value::as_str) {
            files
                .entry(path)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(file));
        }
    }
    let mut route_counts = HashMap::new();
    for row in routes {
        if let Some(key) = route(row, "file") {
            *route_counts.entry(key).or_insert(0) += 1;
        }
    }

    let mut configs = HashMap::new();
    let mut sources = HashMap::new();
    let mut removed = HashSet::new();
    let mut keep_routes = Vec::with_capacity(routes.len());
    for row in routes {
        let drop = (|| {
            let key @ (file, _, _) = route(row, "file")?;
            let origin = row.get("directOrigin")?;
            if row["framework"] != "serverless"
                || row.get("wrapFile").is_some()
                || row.get("wrapLine").is_some()
                || row.get("wrapName").is_some()
                || route_counts.get(&key) != Some(&1)
                || !matches!(
                    Path::new(file).extension().and_then(|ext| ext.to_str()),
                    Some("js" | "mjs" | "ts" | "mts")
                )
            {
                return None;
            }

            let config = row.get("config")?.as_str()?;
            let config_hash = configs.entry(config).or_insert_with(|| {
                let info = files.get(config).and_then(|file| *file)?;
                if info["category"] != "config" {
                    return None;
                }
                let bytes = read_scanned_bytes(config, info, project, &guard, &mut budget)?;
                Some(hex::encode(Sha256::digest(bytes)))
            });
            if config_hash.as_deref()? != origin.get("config")?.as_str()? {
                return None;
            }
            let source = sources.entry(file).or_insert_with(|| {
                let info = files.get(file).and_then(|file| *file)?;
                let text = read_scanned_source(file, info, project, &guard, &mut budget)?;
                let hash = hex::encode(Sha256::digest(text.as_bytes()));
                let names: HashSet<String> = private_serverless_functions(&text)?
                    .into_iter()
                    .map(str::to_owned)
                    .collect();
                Some((hash, names))
            });
            let (hash, names) = source.as_ref()?;
            if hash != origin.get("source")?.as_str()?
                || !names.contains(row.get("handler")?.as_str()?)
            {
                return None;
            }
            let line = row.get("line")?.as_u64().filter(|line| *line > 0)?;
            Some((key, line))
        })();
        if let Some(key) = drop {
            removed.insert(key);
        }
        keep_routes.push(drop.is_none());
    }
    if removed.is_empty() {
        return None;
    }
    let keep_calls = calls
        .iter()
        .map(|row| {
            let matched = route(row, "to").zip(row.get("routeLine").and_then(Value::as_u64));
            !matched.is_some_and(|key| removed.contains(&key))
        })
        .collect();
    Some((keep_routes, keep_calls))
}
