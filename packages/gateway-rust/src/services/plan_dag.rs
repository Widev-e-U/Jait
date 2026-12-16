//! Dependency ordering shared by draft validation and native run admission.
use std::collections::{HashMap, HashSet};

pub(super) fn valid_task_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.-".contains(&byte))
}

pub(super) fn valid_saved_agent_id(id: &str) -> bool {
    id.len() <= 100
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.:-".contains(&byte))
}

/// Tasks must have unique IDs and refer only to dependencies in the input.
/// Each step takes the earliest-defined task whose dependencies are satisfied.
pub(super) fn topological_order<'a>(
    tasks: &[(&'a str, &'a [String])],
) -> Result<Vec<String>, Vec<&'a str>> {
    let mut order = Vec::with_capacity(tasks.len());
    let mut done = HashSet::new();
    while let Some((id, _)) = tasks.iter().find(|(id, dependencies)| {
        !done.contains(id) && dependencies.iter().all(|dep| done.contains(dep.as_str()))
    }) {
        done.insert(*id);
        order.push((*id).to_owned());
    }
    if order.len() == tasks.len() {
        return Ok(order);
    }
    let dependencies = tasks.iter().copied().collect::<HashMap<_, _>>();
    let mut stack = Vec::new();
    for (id, _) in tasks {
        if let Some(cycle) = visit(id, &dependencies, &mut done, &mut stack) {
            return Err(cycle);
        }
    }
    Err(Vec::new())
}

fn visit<'a>(
    id: &'a str,
    dependencies: &HashMap<&str, &'a [String]>,
    visited: &mut HashSet<&'a str>,
    stack: &mut Vec<&'a str>,
) -> Option<Vec<&'a str>> {
    if let Some(start) = stack.iter().position(|&task| task == id) {
        let mut cycle = stack[start..].to_vec();
        cycle.push(id);
        return Some(cycle);
    }
    if !visited.insert(id) {
        return None;
    }
    stack.push(id);
    for dependency in dependencies[id] {
        if let Some(cycle) = visit(dependency, dependencies, visited, stack) {
            return Some(cycle);
        }
    }
    stack.pop();
    None
}
