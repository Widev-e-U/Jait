use std::{collections::HashMap, path::Path};

use serde_json::Value;

use super::{
    bun_route_tables::syntax::literal_only_call_names, matches_script, read_scanned_source,
};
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
    let Some(keep) = keep_edges(scan, root, project, skill) else {
        return false;
    };
    let mut keep = keep.into_iter();
    scan["edges"]
        .as_array_mut()
        .expect("validated import edges")
        .retain(|_| keep.next().expect("one decision per import edge"));
    true
}

fn plain_script(path: &str, file: &Value) -> bool {
    file["category"] == "code"
        && file.get("tooLarge").is_none()
        && matches!(
            (
                file["lang"].as_str(),
                Path::new(path).extension().and_then(|ext| ext.to_str())
            ),
            (Some("javascript"), Some("js" | "mjs")) | (Some("typescript"), Some("ts" | "mts"))
        )
}

fn endpoints(edge: &Value) -> Option<(&str, &str)> {
    Some((edge.get("from")?.as_str()?, edge.get("to")?.as_str()?))
}

fn single_name(edge: &Value) -> Option<&str> {
    let fields = edge.as_object()?;
    // The pinned scanner omits count for a single edge and dynamic for a static edge.
    if fields.len() != 3 || !fields.contains_key("from") || !fields.contains_key("to") {
        return None;
    }
    let [name] = fields.get("names")?.as_array()?.as_slice() else {
        return None;
    };
    name.as_str()
}

fn keep_edges(
    scan: &Value,
    root: &Path,
    project: &ScopedFileRoot,
    skill: &ScopedFileRoot,
) -> Option<Vec<bool>> {
    let edges = scan.get("edges")?.as_array()?;
    let files = scan.get("files")?.as_array()?;
    let mut unique_edges = HashMap::new();
    for (index, edge) in edges.iter().enumerate() {
        let Some(pair) = endpoints(edge) else {
            continue;
        };
        unique_edges
            .entry(pair)
            .and_modify(|stored| *stored = None)
            .or_insert(Some(index));
    }
    let mut unique_files = HashMap::new();
    for file in files {
        if let Some(path) = file.get("path").and_then(Value::as_str) {
            unique_files
                .entry(path)
                .and_modify(|stored| *stored = None)
                .or_insert(Some(file));
        }
    }

    let guard = PathGuard::new(root, &[], false).ok()?;
    let mut by_caller = HashMap::<_, Vec<_>>::new();
    for ((from, to), index) in unique_edges {
        if let Some(index) = index
            && let Some(name) = single_name(&edges[index])
            && from != to
            && unique_files
                .get(to)
                .and_then(|file| *file)
                .is_some_and(|file| plain_script(to, file))
            && guard.is_allowed(to)
        {
            by_caller.entry(from).or_default().push((index, name));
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

    let mut budget = MAX_TOTAL_BYTES;
    let mut keep = vec![true; edges.len()];
    let mut changed = false;
    // Spend the read budget in scanner order.
    for file in files {
        let Some(path) = file.get("path").and_then(Value::as_str) else {
            continue;
        };
        let Some(candidates) = by_caller.remove(path) else {
            continue;
        };
        if !matches!(unique_files.get(path), Some(Some(_))) || !plain_script(path, file) {
            continue;
        }
        let Some(source) = read_scanned_source(path, file, project, &guard, &mut budget) else {
            continue;
        };
        // For plain scripts the pinned extractor can emit explicit edges only from
        // imports, re-exports or require calls. Quote and comment handling must
        // not hide these markers from this check.
        if ["import", "require", "from"]
            .into_iter()
            .any(|marker| source.contains(marker))
        {
            continue;
        }
        let Some(quoted_names) = literal_only_call_names(&source) else {
            continue;
        };
        for (index, name) in candidates {
            if quoted_names.contains(name) {
                keep[index] = false;
                changed = true;
            }
        }
    }
    changed.then_some(keep)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_single_static_name_is_eligible() {
        let single = json!({"from": "a.ts", "to": "b.ts", "names": ["useProjects"]});
        assert_eq!(single_name(&single), Some("useProjects"));
        for edge in [
            json!({"from": "a.ts", "to": "b.ts"}),
            json!({"from": "a.ts", "to": "b.ts", "names": ["a", "b"]}),
            json!({"from": "a.ts", "to": "b.ts", "names": ["a"], "count": 2}),
            json!({"from": "a.ts", "to": "b.ts", "names": ["a"], "dynamic": true}),
        ] {
            assert_eq!(single_name(&edge), None, "{edge}");
        }

        let script = json!({"category": "code", "lang": "typescript"});
        assert!(plain_script("pages/example.ts", &script));
        assert!(!plain_script("pages/example.tsx", &script));
        assert!(!plain_script("pages/example.vue", &script));
    }
}
