//! Native port of `packages/gateway/src/tools/mcp-tool-names.ts`.
//!
//! Translates between dotted Jait tool names and underscore-encoded MCP tool
//! names while refusing ambiguous collisions.

use crate::{
    providers::jait_mcp::JAIT_CORE_MCP_SERVER_NAME,
    tools::registry::{MCP_EXPOSED_CORE_TOOL_NAMES, RegisteredTool, ToolRegistry},
};
use std::{collections::HashSet, rc::Rc};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum McpToolSet {
    #[default]
    All,
    Core,
    Deferred,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JaitMcpToolReference {
    pub server: Option<String>,
    pub name: String,
}

pub enum ResolveMcpTool<C> {
    Resolved(Rc<RegisteredTool<C>>),
    Ambiguous(Vec<String>),
    Missing,
}

pub fn encode_mcp_tool_name(name: &str) -> String {
    name.replace('.', "_")
}

pub fn list_tools_for_mcp<C: Clone>(
    registry: &ToolRegistry<C>,
    tool_set: McpToolSet,
    disabled: &HashSet<String>,
) -> Vec<Rc<RegisteredTool<C>>> {
    let tools = registry.list_for_mcp(disabled);
    match tool_set {
        McpToolSet::All => tools,
        McpToolSet::Core => tools
            .into_iter()
            .filter(|tool| {
                tool.definition["name"]
                    .as_str()
                    .is_some_and(|name| MCP_EXPOSED_CORE_TOOL_NAMES.contains(&name))
            })
            .collect(),
        McpToolSet::Deferred => tools
            .into_iter()
            .filter(|tool| {
                tool.definition["name"]
                    .as_str()
                    .is_none_or(|name| !MCP_EXPOSED_CORE_TOOL_NAMES.contains(&name))
            })
            .collect(),
    }
}

/// Resolve the tool a client means by the name it was shown in `tools/list`.
///
pub(crate) fn resolve_advertised_name<T>(
    name: &str,
    direct: Option<T>,
    advertised: impl FnOnce() -> Vec<T>,
    canonical_name: impl Fn(&T) -> &str,
) -> Result<Option<T>, Vec<String>> {
    if direct.is_some() {
        return Ok(direct);
    }
    // A canonical name may contain both dots and underscores. A shared alias
    // cannot identify a tool without its exact registered name.
    let matches: Vec<_> = advertised()
        .into_iter()
        .filter(|tool| encode_mcp_tool_name(canonical_name(tool)) == name)
        .collect();
    if matches.len() > 1 {
        return Err(matches
            .iter()
            .map(|tool| canonical_name(tool).to_owned())
            .collect());
    }
    Ok(matches.into_iter().next())
}

/// Exact dotted and raw lookups keep historical precedence; when both miss,
/// advertised tools in `tool_set` are matched by encoded name and ambiguous
/// collisions are refused rather than guessed.
pub fn resolve_mcp_tool<C: Clone>(
    registry: &ToolRegistry<C>,
    raw_name: &str,
    tool_set: McpToolSet,
    disabled: &HashSet<String>,
) -> ResolveMcpTool<C> {
    let direct = registry
        .get(&raw_name.replace('_', "."))
        .or_else(|| registry.get(raw_name));
    match resolve_advertised_name(
        raw_name,
        direct,
        || list_tools_for_mcp(registry, tool_set, disabled),
        |tool| tool.definition["name"].as_str().unwrap_or_default(),
    ) {
        Ok(Some(tool)) => ResolveMcpTool::Resolved(tool),
        Ok(None) => ResolveMcpTool::Missing,
        Err(names) => ResolveMcpTool::Ambiguous(names),
    }
}

/// Presentation lookup. Execution still applies the route's scope and consent checks.
pub fn find_registered_mcp_tool_name<C: Clone>(
    registry: &ToolRegistry<C>,
    reference: &JaitMcpToolReference,
    disabled: &HashSet<String>,
) -> String {
    let tool_set = match reference.server.as_deref() {
        Some(server) if server == JAIT_CORE_MCP_SERVER_NAME => McpToolSet::Core,
        Some(server) if !server.is_empty() => McpToolSet::Deferred,
        _ => McpToolSet::All,
    };
    match resolve_mcp_tool(registry, &reference.name, tool_set, disabled) {
        ResolveMcpTool::Resolved(tool) => tool.definition["name"]
            .as_str()
            .unwrap_or(&reference.name)
            .to_owned(),
        _ => reference.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        contracts::bounded_json::Utf16Text,
        tools::registry::{ExecutePort, RegistryResult},
    };
    use serde_json::json;

    fn noop() -> ExecutePort<()> {
        Rc::new(|_, _, _| {
            Box::pin(async {
                Ok(RegistryResult {
                    ok: json!(true),
                    message: Utf16Text::from("ok".to_owned()),
                    data: None,
                })
            })
        })
    }

    fn register(registry: &mut ToolRegistry<()>, name: &str, tier: &str, source: &str) {
        registry.register(
            json!({
                "name": name,
                "description": format!("Tool {name}"),
                "tier": tier,
                "category": "gateway",
                "source": source,
                "parameters": {"type": "object", "properties": {}}
            }),
            noop(),
        );
    }

    #[test]
    fn encodes_lists_and_resolves_unique_and_ambiguous_mcp_tool_names() {
        assert_eq!(
            encode_mcp_tool_name("project.assign_repository"),
            "project_assign_repository"
        );

        let mut registry = ToolRegistry::new(Rc::new(|| "id".to_owned()));
        register(&mut registry, "todo", "core", "builtin");
        register(
            &mut registry,
            "project.assign_repository",
            "standard",
            "builtin",
        );
        register(&mut registry, "mcp.add_server", "standard", "builtin");
        register(&mut registry, "mcp.add.server", "standard", "builtin");

        let disabled = HashSet::new();
        let core_names: Vec<String> = list_tools_for_mcp(&registry, McpToolSet::Core, &disabled)
            .into_iter()
            .map(|t| t.definition["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(core_names, vec!["todo"]);

        let deferred_names: Vec<String> =
            list_tools_for_mcp(&registry, McpToolSet::Deferred, &disabled)
                .into_iter()
                .map(|t| t.definition["name"].as_str().unwrap().to_owned())
                .collect();
        assert_eq!(
            deferred_names,
            vec![
                "project.assign_repository",
                "mcp.add_server",
                "mcp.add.server"
            ]
        );

        match resolve_mcp_tool(
            &registry,
            "project_assign_repository",
            McpToolSet::Deferred,
            &disabled,
        ) {
            ResolveMcpTool::Resolved(tool) => {
                assert_eq!(tool.definition["name"], "project.assign_repository");
            }
            _ => panic!("expected unique underscore-containing tool to resolve"),
        }

        // Direct dotted match wins for `mcp_add_server` -> `mcp.add.server`.
        match resolve_mcp_tool(&registry, "mcp_add_server", McpToolSet::Deferred, &disabled) {
            ResolveMcpTool::Resolved(tool) => {
                assert_eq!(tool.definition["name"], "mcp.add.server");
            }
            _ => panic!("expected dotted match precedence"),
        }

        // Two underscore variants with no dotted match must be refused as ambiguous.
        let mut ambiguous = ToolRegistry::new(Rc::new(|| "id".to_owned()));
        register(&mut ambiguous, "mcp.a_b.c", "standard", "builtin");
        register(&mut ambiguous, "mcp.a.b_c", "standard", "builtin");
        match resolve_mcp_tool(&ambiguous, "mcp_a_b_c", McpToolSet::Deferred, &disabled) {
            ResolveMcpTool::Ambiguous(names) => {
                assert_eq!(names, vec!["mcp.a_b.c", "mcp.a.b_c"]);
            }
            _ => panic!("expected ambiguous collision to be rejected"),
        }

        assert_eq!(
            find_registered_mcp_tool_name(
                &registry,
                &JaitMcpToolReference {
                    server: Some("jait".into()),
                    name: "project_assign_repository".into(),
                },
                &disabled,
            ),
            "project.assign_repository"
        );
        assert_eq!(
            find_registered_mcp_tool_name(
                &registry,
                &JaitMcpToolReference {
                    server: Some(JAIT_CORE_MCP_SERVER_NAME.into()),
                    name: "project_assign_repository".into(),
                },
                &disabled,
            ),
            "project_assign_repository"
        );
    }
}
