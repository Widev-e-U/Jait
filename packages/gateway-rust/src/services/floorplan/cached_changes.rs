use std::{
    collections::{BTreeMap, BTreeSet},
    io::{ErrorKind, Read},
    path::Path,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::security::scoped_file::ScopedFileRoot;

use super::FLOORPLAN_DIR;

const MAX_GRAPH_BYTES: u64 = 2 * 1024 * 1024;
const CACHE_PATH: &str = "floorplan/.cache/changes.json";

#[derive(Deserialize, Serialize)]
struct Move {
    from: String,
    to: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct FileChanges {
    new: Vec<String>,
    edited: Vec<String>,
    moved: Vec<Move>,
    deleted: Vec<String>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct RouteChanges {
    new: Vec<String>,
    moved: Vec<Move>,
    removed: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct Changes {
    since: String,
    at: String,
    #[serde(default)]
    files: FileChanges,
    #[serde(default)]
    routes: RouteChanges,
}

pub(super) fn read(root: &Path, max_output_bytes: usize) -> Result<String, &'static str> {
    let scope = ScopedFileRoot::open(root).map_err(|_| "Could not open the project folder.")?;
    let graph = scope
        .open_regular(&Path::new(FLOORPLAN_DIR).join("graph.json"))
        .map_err(
            |_| "This project has no built map yet. Run floorplan.scan and floorplan.build.",
        )?;
    let mut bytes = Vec::new();
    graph
        .take(MAX_GRAPH_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the built map.")?;
    if bytes.len() as u64 > MAX_GRAPH_BYTES {
        return Err("The built map exceeds the cached changes size limit.");
    }
    let graph: Value = parse(&bytes).map_err(|_| "The built map has invalid change data.")?;
    let files = graph["files"]
        .as_array()
        .ok_or("The built map has invalid change data.")?;
    let changes: Changes = match scope.read(Path::new(CACHE_PATH)) {
        Ok(bytes) => parse(&bytes).map_err(|_| "The cached map changes are invalid.")?,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(json!({"changedSinceMap": null, "cards": {}}).to_string());
        }
        Err(_) => return Err("Could not read the cached map changes."),
    };

    let changed_paths: BTreeSet<_> = changes
        .files
        .new
        .iter()
        .chain(&changes.files.edited)
        .chain(changes.files.moved.iter().map(|entry| &entry.to))
        .map(String::as_str)
        .collect();
    let mut cards = BTreeMap::new();
    for file in files {
        if let (Some(path), Some(name), Some(node)) = (
            file["p"].as_str(),
            file["name"].as_str(),
            file["n"].as_str(),
        ) && changed_paths.contains(path)
        {
            cards.insert(path, json!({"name": name, "node": node}));
        }
    }

    let output = json!({"changedSinceMap": changes, "cards": cards}).to_string();
    if output.len() <= max_output_bytes {
        Ok(output)
    } else {
        Err("The cached map changes exceed the query output limit.")
    }
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> serde_json::Result<T> {
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
}
