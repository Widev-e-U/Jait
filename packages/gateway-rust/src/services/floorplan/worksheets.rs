use std::{collections::BTreeMap, fs::File, io::Read};

use serde_json::{Value, json};

const MAX_GRAPH_BYTES: u64 = 2 * 1024 * 1024;
const MAX_GROUPS: usize = 40;
const MAX_ROUTES_PER_GROUP: usize = 100;
const INVALID_GRAPH: &str = "The built map has invalid worksheet data.";
const INVALID_ARGS: &str = "Use --all and/or --max-files with a whole number from 1 to 100.";

pub(super) fn preview(
    graph: File,
    args: &[String],
    max_output_bytes: usize,
) -> Result<String, &'static str> {
    let (all, max_files) = options(args)?;
    let mut bytes = Vec::new();
    graph
        .take(MAX_GRAPH_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID_GRAPH)?;
    if bytes.len() as u64 > MAX_GRAPH_BYTES {
        return Err("The built map exceeds the worksheet preview size limit.");
    }
    let input = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let graph: Value = serde_json::from_slice(input).map_err(|_| INVALID_GRAPH)?;
    let nodes = graph["nodes"].as_array().ok_or(INVALID_GRAPH)?;
    let files = graph["files"].as_array().ok_or(INVALID_GRAPH)?;
    let mut labels = BTreeMap::new();
    for node in nodes {
        let id = node["id"].as_str().ok_or(INVALID_GRAPH)?;
        let label = node["label"].as_str().filter(|label| !label.is_empty());
        labels.insert(id, label.unwrap_or(id));
    }

    let mut routes_by_file = BTreeMap::<&str, (usize, bool)>::new();
    if let Some(routes) = graph.get("routes").filter(|routes| !routes.is_null()) {
        for route in routes.as_array().ok_or(INVALID_GRAPH)? {
            let path = route["f"].as_str().ok_or(INVALID_GRAPH)?;
            let (count, pending) = routes_by_file.entry(path).or_default();
            *count += 1;
            *pending |= needs_description(route);
        }
    }

    let mut files_by_node = BTreeMap::<&str, Vec<(&str, usize)>>::new();
    for file in files {
        let path = file["p"].as_str().ok_or(INVALID_GRAPH)?;
        let node = file["n"].as_str().ok_or(INVALID_GRAPH)?;
        let (routes, pending) = routes_by_file.get(path).copied().unwrap_or_default();
        if all || pending || needs_description(file) {
            files_by_node.entry(node).or_default().push((path, routes));
        }
    }

    let mut groups = Vec::new();
    let mut worksheet_count = 0;
    let mut file_count = 0;
    let mut route_count = 0;
    for (node_id, mut files) in files_by_node {
        files.sort_by_key(|&(path, _)| path);
        let mut parts = vec![(0, 0)];
        for (_, routes) in files {
            let (files_in_part, routes_in_part) = *parts.last().expect("initial worksheet part");
            if files_in_part != 0
                && (files_in_part == max_files || routes_in_part + routes > MAX_ROUTES_PER_GROUP)
            {
                parts.push((0, 0));
            }
            let (files_in_part, routes_in_part) = parts.last_mut().expect("worksheet part");
            *files_in_part += 1;
            *routes_in_part += routes;
            file_count += 1;
            route_count += routes;
        }
        let part_count = parts.len();
        worksheet_count += part_count;
        let label = labels.get(node_id).copied().unwrap_or(node_id);
        for (index, (files, routes)) in parts.into_iter().enumerate() {
            if groups.len() == MAX_GROUPS {
                break;
            }
            groups.push(json!({
                "nodeId": node_id,
                "node": label,
                "part": (part_count > 1).then_some(index + 1),
                "parts": part_count,
                "files": files,
                "routes": routes,
            }));
        }
    }

    let audience = if graph["meta"]["audience"] == "developers" {
        "developers"
    } else {
        "everyone"
    };
    let mut output = json!({
        "audience": audience,
        "totals": { "worksheets": worksheet_count, "files": file_count, "routes": route_count },
        "worksheets": groups,
        "omittedWorksheets": worksheet_count - groups.len(),
    });
    let text = output.to_string();
    if text.len() <= max_output_bytes {
        return Ok(text);
    }
    output["worksheets"] = json!([]);
    output["omittedWorksheets"] = json!(worksheet_count);
    let summary = output.to_string();
    if summary.len() <= max_output_bytes {
        Ok(summary)
    } else {
        Err("The worksheet preview exceeds the query output limit.")
    }
}

fn options(mut args: &[String]) -> Result<(bool, usize), &'static str> {
    let mut all = false;
    let mut max_files = None;
    while !args.is_empty() {
        match args {
            [flag, rest @ ..] if flag == "--all" && !all => {
                all = true;
                args = rest;
            }
            [flag, value, rest @ ..] if flag == "--max-files" && max_files.is_none() => {
                max_files = Some(
                    value
                        .parse::<usize>()
                        .ok()
                        .filter(|value| (1..=100).contains(value))
                        .ok_or(INVALID_ARGS)?,
                );
                args = rest;
            }
            _ => return Err(INVALID_ARGS),
        }
    }
    Ok((all, max_files.unwrap_or(40)))
}

fn needs_description(entry: &Value) -> bool {
    ["auto", "review"].into_iter().any(|key| match &entry[key] {
        Value::Null | Value::Bool(false) => false,
        Value::String(value) => !value.is_empty(),
        Value::Number(value) => value.as_f64() != Some(0.0),
        _ => true,
    })
}
