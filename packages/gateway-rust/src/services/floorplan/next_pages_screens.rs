use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
};

use serde::Deserialize;
use serde_json::Value;

use super::file_labels::{matches_script, read_scoped_json};
use crate::security::scoped_file::ScopedFileRoot;

const MAX_ARCHITECTURE_BYTES: u64 = 1024 * 1024;
const SCREENS: &[u8] =
    include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/screens.mjs");
const COMMON: &[u8] = include_bytes!("../../../../gateway/skills/floorplan/scripts/lib/common.mjs");

#[derive(Deserialize)]
struct Architecture {
    include: Option<Vec<String>>,
    #[serde(default)]
    ignore: Vec<String>,
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    kind: String,
    parent: Option<String>,
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
}

impl Architecture {
    // Limit this proof to flat maps and the bundled glob language's literal
    // names and recursive directory suffixes. The builder owns other shapes.
    fn supported(&self) -> bool {
        let mut ids = HashSet::new();
        self.nodes.len() <= 128
            && self
                .include
                .as_ref()
                .is_none_or(|include| include.iter().any(|kind| kind == "code"))
            && simple_patterns(&self.ignore)
            && self.nodes.iter().all(|node| {
                node.parent.is_none()
                    && ids.insert(node.id.as_str())
                    && simple_patterns(&node.paths)
                    && simple_patterns(&node.exclude)
            })
    }

    fn app(&self, path: &str) -> Option<&str> {
        if self
            .ignore
            .iter()
            .any(|pattern| matches_path(pattern, path))
        {
            return None;
        }
        let mut best = None;
        let mut tied = false;
        for node in &self.nodes {
            if node
                .exclude
                .iter()
                .any(|pattern| matches_path(pattern, path))
            {
                continue;
            }
            let Some(score) = node
                .paths
                .iter()
                .filter(|pattern| matches_path(pattern, path))
                .map(|pattern| pattern.trim_end_matches("**").len())
                .max()
            else {
                continue;
            };
            match best {
                Some((_, highest)) if highest > score => {}
                Some((_, highest)) if highest == score => tied = true,
                _ => {
                    best = Some((node, score));
                    tied = false;
                }
            }
        }
        let (node, _) = best?;
        (!tied && node.kind != "test").then_some(node.id.as_str())
    }
}

fn simple_patterns(patterns: &[String]) -> bool {
    patterns.len() <= 128
        && patterns.iter().all(|pattern| {
            pattern == "**"
                || pattern
                    .strip_suffix("/**")
                    .unwrap_or(pattern)
                    .split('/')
                    .all(safe_component)
        })
}

fn matches_path(pattern: &str, path: &str) -> bool {
    if pattern == "**" {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix("**") {
        return path.starts_with(prefix);
    }
    path == pattern
        || path
            .strip_prefix(pattern)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn safe_component(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..")
        && segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn is_test_dir(segment: &str) -> bool {
    matches!(
        segment.to_ascii_lowercase().as_str(),
        "test"
            | "tests"
            | "__tests__"
            | "spec"
            | "e2e"
            | "cypress"
            | "playwright"
            | "__mocks__"
            | "fixtures"
            | "stories"
    )
}

struct PagePath<'a> {
    base: &'a str,
    original: String,
    intended: String,
}

fn page_path(path: &str) -> Option<PagePath<'_>> {
    let stem = path.strip_suffix(".tsx")?;
    if stem
        .split('/')
        .any(|part| !safe_component(part) || is_test_dir(part))
    {
        return None;
    }
    let (base, page) = if let Some(page) = stem.strip_prefix("pages/") {
        ("", page)
    } else {
        let (prefix, page) = stem.split_once("/pages/")?;
        (&stem[..prefix.len() + 1], page)
    };
    let base = base.strip_suffix("/src/").map_or_else(
        || if base == "src/" { "" } else { base },
        |prefix| &base[..prefix.len() + 1],
    );
    let segments = page.split('/').collect::<Vec<_>>();
    if segments.first() == Some(&"api")
        || segments.iter().any(|part| {
            part.starts_with('_')
                || !part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
    {
        return None;
    }
    let intended = segments.strip_suffix(&["index"]).unwrap_or(&segments);
    let original = segments
        .iter()
        .copied()
        .filter(|segment| *segment != "index")
        .collect::<Vec<_>>();
    Some(PagePath {
        base,
        original: format!("/{}", original.join("/")),
        intended: format!("/{}", intended.join("/")),
    })
}

struct Page<'a> {
    index: usize,
    base: &'a str,
    intended: String,
}

pub(super) fn restore(scan: &mut Value, project: &ScopedFileRoot, skill: &ScopedFileRoot) -> bool {
    let prepare = || -> Option<Vec<(usize, String)>> {
        let files = scan.get("files")?.as_array()?;
        if !files.iter().any(|file| {
            file["path"]
                .as_str()
                .is_some_and(|path| path.contains("/index/") && path.ends_with(".tsx"))
        }) {
            return None;
        }
        if !matches_script(skill, "scripts/lib/screens.mjs", SCREENS)
            || !matches_script(skill, "scripts/lib/common.mjs", COMMON)
        {
            return None;
        }
        let architecture: Architecture = read_scoped_json(
            project,
            &Path::new(super::FLOORPLAN_DIR).join("architecture.json"),
            MAX_ARCHITECTURE_BYTES,
        )
        .ok()?;
        changes(scan, &architecture)
    };
    let Some(changes) = prepare() else {
        return false;
    };
    if changes.is_empty() {
        return false;
    }
    for (index, url) in changes {
        scan["files"][index]["screens"][0]["url"] = Value::String(url);
    }
    true
}

fn changes(scan: &Value, architecture: &Architecture) -> Option<Vec<(usize, String)>> {
    if !architecture.supported() {
        return None;
    }
    let next_files: BTreeSet<_> = scan
        .get("extEdges")?
        .as_array()?
        .iter()
        .filter(|edge| edge["pkg"] == "npm:next")
        .filter_map(|edge| edge["from"].as_str())
        .collect();
    let mut paths = HashSet::new();
    let mut occupied = HashMap::<Option<&str>, HashMap<String, usize>>::new();
    let mut pages = HashMap::<(&str, &str), Vec<Page<'_>>>::new();
    let mut destinations = HashMap::<(&str, String), usize>::new();

    for (index, file) in scan.get("files")?.as_array()?.iter().enumerate() {
        let path = file["path"].as_str()?;
        if !paths.insert(path) {
            return None;
        }
        let Some(hints) = file.get("screens") else {
            continue;
        };
        let hints = hints.as_array()?;
        let app = architecture.app(path);
        for hint in hints {
            // Routed hints can suppress the builder's Next Pages entries.
            if ["comp", "spec", "target", "files"]
                .iter()
                .any(|field| hint.get(*field).is_some())
            {
                return None;
            }
            let raw = hint["url"].as_str()?;
            if raw.contains(['(', ')']) {
                return None;
            }
            let url = raw.trim().split(['?', '#']).next()?;
            let parts = url
                .split('/')
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            *occupied
                .entry(app)
                .or_default()
                .entry(format!("/{}", parts.join("/")))
                .or_default() += 1;
        }
        let [hint] = hints.as_slice() else {
            continue;
        };
        if file["category"] != "code" || hint["fw"] != "next-pages" {
            continue;
        }
        let (Some(page), Some(app)) = (page_path(path), app) else {
            continue;
        };
        let url = hint["url"].as_str()?;
        if page.original != url
            || !next_files
                .range(page.base..)
                .next()
                .is_some_and(|from| from.starts_with(page.base))
        {
            continue;
        }
        if page.intended != url {
            *destinations
                .entry((app, page.intended.clone()))
                .or_default() += 1;
        }
        pages.entry((app, url)).or_default().push(Page {
            index,
            base: page.base,
            intended: page.intended,
        });
    }

    let mut changes = Vec::new();
    for ((app, url), group) in pages {
        let [ordinary, nested] = group.as_slice() else {
            continue;
        };
        let (ordinary, nested) = if ordinary.intended == url {
            (ordinary, nested)
        } else {
            (nested, ordinary)
        };
        let app_urls = occupied.get(&Some(app))?;
        let unknown_collision = occupied
            .get(&None)
            .is_some_and(|urls| urls.contains_key(url) || urls.contains_key(&nested.intended));
        if ordinary.intended == url
            && nested.intended != url
            && ordinary.base == nested.base
            && !unknown_collision
            && app_urls.get(url) == Some(&2)
            && !app_urls.contains_key(&nested.intended)
            && destinations.get(&(app, nested.intended.clone())) == Some(&1)
        {
            changes.push((nested.index, nested.intended.clone()));
        }
    }
    Some(changes)
}
