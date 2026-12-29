use std::{collections::HashMap, io::ErrorKind, path::Path};

use serde_json::Value;

use super::{bun_route_tables::syntax::single_named_import, matches_script, read_scanned_source};
use crate::security::{path_guard::PathGuard, scoped_file::ScopedFileRoot};

const SCAN: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/scan.mjs");
const EXTRACT: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/extract.mjs");
const RESOLVE: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/resolve.mjs");
const NUXT: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/nuxt.mjs");
const COMMON: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/common.mjs");
const MAX_TOTAL_BYTES: u64 = 4 * 1024 * 1024;

pub(super) fn scope(
    scan: &mut Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> bool {
    let Some(corrections) = corrections(scan, root, project, skill) else {
        return false;
    };
    for (index, path) in corrections {
        scan["edges"][index]["to"] = Value::String(path);
    }
    true
}

fn sibling_stem<'a>(import: &'a str, suffix: &str) -> Option<&'a str> {
    let stem = import.strip_prefix("./")?.strip_suffix(suffix)?;
    (!stem.is_empty()
        && stem
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
    .then_some(stem)
}

fn corrections(
    scan: &Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> Option<Vec<(usize, String)>> {
    let files = scan.get("files")?.as_array()?;
    let edges = scan.get("edges")?.as_array()?;
    let mut by_caller = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        if let Some(from) = edge.get("from").and_then(Value::as_str) {
            by_caller
                .entry(from)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(index));
        }
    }
    if by_caller.is_empty()
        || ![
            ("scripts/scan.mjs", SCAN),
            ("scripts/lib/extract.mjs", EXTRACT),
            ("scripts/lib/resolve.mjs", RESOLVE),
            ("scripts/lib/nuxt.mjs", NUXT),
            ("scripts/lib/common.mjs", COMMON),
        ]
        .into_iter()
        .all(|(path, expected)| matches_script(skill, path, expected))
    {
        return None;
    }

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
    let mut budget = MAX_TOTAL_BYTES;
    let mut corrections = Vec::new();
    for file in files {
        let Some(from) = file.get("path").and_then(Value::as_str) else {
            continue;
        };
        let (runtime_suffix, typed_suffix) =
            match Path::new(from).extension().and_then(|ext| ext.to_str()) {
                Some("mts") => (".mjs", "mts"),
                Some("cts") => (".cjs", "cts"),
                _ => continue,
            };
        let Some(Some(&index)) = by_caller.get(from).map(|result| result.as_ref()) else {
            continue;
        };
        let edge = &edges[index];
        let (Some(to), Some([name])) = (
            edge["to"].as_str(),
            edge["names"].as_array().map(Vec::as_slice),
        ) else {
            continue;
        };
        // Merged, dynamic and duplicate records cannot uniquely establish the import.
        if edge.as_object()?.len() != 3 || from == to || !matches!(by_path.get(from), Some(Some(_)))
        {
            continue;
        }
        let Some(source) = read_scanned_source(from, file, project, &guard, &mut budget) else {
            continue;
        };
        let Some((binding, specifier)) = single_named_import(&source) else {
            continue;
        };
        let Some(stem) = sibling_stem(specifier, runtime_suffix) else {
            continue;
        };
        let runtime = Path::new(from).with_file_name(format!("{stem}{runtime_suffix}"));
        let runtime_name = runtime.to_str()?;
        let typed_target = runtime.with_extension(typed_suffix);
        let target_name = typed_target.to_str()?;
        if name.as_str() != Some(binding)
            || typed_target == Path::new(from)
            || runtime.with_extension("ts") != Path::new(to)
            || by_path.contains_key(runtime_name)
            || !guard.is_allowed(runtime_name)
            || !matches!(project.metadata(&runtime), Err(error) if error.kind() == ErrorKind::NotFound)
        {
            continue;
        }
        let (Some(Some(generic)), Some(Some(typed))) = (by_path.get(to), by_path.get(target_name))
        else {
            continue;
        };
        if read_scanned_source(to, generic, project, &guard, &mut budget).is_some()
            && read_scanned_source(target_name, typed, project, &guard, &mut budget).is_some()
        {
            corrections.push((index, target_name.to_owned()));
        }
    }
    (!corrections.is_empty()).then_some(corrections)
}
