//! How a local ACP adapter exposes Jait tools. Configuration is per child.
//! No changes are made to global provider settings or to saved accounts.
use crate::text::js_trim;
use serde_json::{Value, json};

pub(crate) const CONFIG: &str = "OPENCODE_CONFIG_CONTENT";

const DIRECT: &[&str] = &[
    "codex",
    "claude-code",
    "claude_code",
    "pi",
    "pi-gemini",
    "muse",
    "muse-code",
    "muse_code",
    "antigravity-acp",
    "cursor",
    "cursor-agent-acp",
    "deepagents",
    "deepagents-acp",
    "copilot",
    "github-copilot",
];
const DENIED: &[&str] = &[
    "shell",
    "bash",
    "edit",
    "write",
    "patch",
    "multiedit",
    "read",
    "grep",
    "glob",
    "list",
    "webfetch",
    "websearch",
    "question",
    "subagent",
    "task",
    "skill",
    "lsp",
    "todo",
    "todowrite",
    "external_directory",
    "automation",
    "generate_image",
    "generate_video",
];

#[derive(Debug, PartialEq, Eq)]
enum Surface {
    Direct,
    CodeMode,
    Unknown,
}
fn surface(provider: &str) -> Surface {
    let id = js_trim(provider).to_ascii_lowercase();
    let matches = |known: &str| {
        id.strip_prefix(known)
            .is_some_and(|tail| tail.is_empty() || tail.starts_with(['-', '_']))
    };
    if id != "opencode-go" && matches("opencode") {
        Surface::CodeMode
    } else if DIRECT.iter().any(|known| matches(known)) {
        Surface::Direct
    } else {
        Surface::Unknown
    }
}

/// Preserve operator-specific fields, including other MCP restrictions. V2
/// applies ordered permissions after legacy entries, with the last match
/// winning. Place the same denials after any existing ordered rules as well.
pub(crate) fn overlay(provider: &str, existing: Option<&str>) -> Option<String> {
    if surface(provider) != Surface::CodeMode {
        return None;
    }
    let mut config = match existing.map(js_trim).filter(|s| !s.is_empty()) {
        Some(value) => serde_json::from_str::<Value>(value).ok()?,
        None => json!({}),
    };
    let fields = config.as_object_mut()?;
    let legacy = fields.entry("permission").or_insert_with(|| json!({}));
    if let Some(policy) = legacy.as_str() {
        if !matches!(policy, "allow" | "ask" | "deny") {
            return None;
        }
        *legacy = json!({"*":policy});
    }
    let rules = legacy.as_object_mut()?;
    for action in DENIED {
        rules.shift_remove(*action);
        rules.insert((*action).to_owned(), json!("deny"));
    }
    if let Some(ordered) = fields.get_mut("permissions") {
        let ordered = ordered.as_array_mut()?;
        ordered.extend(
            DENIED
                .iter()
                .map(|name| json!({"action":name,"resource":"*","effect":"deny"})),
        );
    }
    Some(config.to_string())
}

/// Advertise only paths from the scoped Jait servers. A path is a discovery
/// hint and carries no authority to execute a tool.
pub(crate) fn instructions(provider: &str, terminal: bool, project_tools: bool) -> Option<String> {
    // TS `formatProviderToolCallingInstructions`: direct providers get only
    // the gateway Code Mode preference, as a bare sentence.
    const GATEWAY_CODE_MODE: &str = "Prefer each server's tools_execute for chaining calls or filtering large results when available.";
    let help = match surface(provider) {
        Surface::Direct => {
            let terminal_hint = if project_tools {
                " For project commands, use jait.terminal. Use Jait tool discovery for the rest of the project tools."
            } else if terminal {
                " For project commands, call mcp__jait_core__terminal_run directly with one command for approval. Jait’s tools_execute searches its own scoped catalog and cannot dispatch terminal.run."
            } else {
                " This turn has no Jait project terminal. Report that limitation when the user requests host commands."
            };
            return Some(format!("{GATEWAY_CODE_MODE}{terminal_hint}"));
        }
        Surface::CodeMode => {
            "OpenCode exposes Jait's MCP tools through Code Mode. Use the native sandbox directly. Do not nest tools_execute inside it. Inside execute, call search({ query: \"capability\", limit: 20 }) and await the exact path it returns with the tool's normal arguments. Core paths start with tools.jait_core and deferred paths with tools.jait. Use Jait tools for every action. Never fall back to native shell, file, web or question tools.".to_owned()
        }
        Surface::Unknown => {
            format!(
                "{GATEWAY_CODE_MODE} Use Jait tools exactly as the provider exposes them. \
                 For direct MCP functions, use the displayed names, such as mcp__jait_core__user_ask. \
                 For Code Mode, call search({{ query: \"capability\", limit: 20 }}) inside execute \
                 and await the exact returned path. Core paths start with tools.jait_core and deferred paths with tools.jait."
            )
        }
    };
    let command = if project_tools {
        " For project commands, discover jait.terminal and use the exact path returned by the tool catalog."
    } else if terminal {
        " For shell commands discover terminal.run (tools.jait_core.terminal_run in Code Mode). Submit only the single command for approval."
    } else {
        ""
    };
    Some(format!(
        "<providerToolCalling>\n{help}{command} Discovery never grants authorization. If no matching Jait tools are available, report the limitation.\n</providerToolCalling>"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_surface_classifies_registered_accounts_without_changing_the_api_backend() {
        for name in ["OpenCode", "opencode-private", " OPENCODE_user "] {
            assert_eq!(surface(name), Surface::CodeMode);
            let advice = instructions(name, true, false).unwrap();
            assert!(
                advice.contains("tools.jait_core.terminal_run")
                    && advice.contains("search({ query:")
                    && advice.contains("Do not nest tools_execute inside it")
            );
            assert!(!instructions(name, false, false).unwrap().contains("terminal_run"));
        }
        for name in ["opencode-go", "opencodex", "custom", ""] {
            assert_eq!(surface(name), Surface::Unknown);
            assert!(overlay(name, None).is_none());
        }
        for name in [
            "codex",
            "pi-gemini",
            "claude-code-user",
            "github-copilot",
            "cursor-agent-acp",
        ] {
            assert_eq!(surface(name), Surface::Direct);
            let direct = instructions(name, true, false).expect("direct instructions");
            assert!(
                direct.contains("tools_execute for chaining calls")
                    && direct.contains("mcp__jait_core__terminal_run")
                    && !direct.contains("providerToolCalling")
            );
            assert!(overlay(name, None).is_none());
            assert!(instructions(name, false, true).unwrap().contains("jait.terminal"));
        }
    }

    #[test]
    fn mixed_tool_surface_advertises_discovery_for_both_scoped_servers() {
        let advice = instructions("future-provider", false).unwrap();
        for expected in [
            "Prefer each server's tools_execute",
            "mcp__jait_core__user_ask",
            "search({ query:",
            "await the exact returned path",
            "Core paths start with tools.jait_core and deferred paths with tools.jait.",
            "Discovery never grants authorization.",
        ] {
            assert!(advice.contains(expected), "{advice}");
        }
        assert!(!advice.contains("terminal_run"));
    }

    #[test]
    fn tool_surface_preserves_unrelated_configuration_and_enforces_both_rule_formats() {
        let input = json!({"model":"fixture","permission":{"bash":"allow","*":"ask","other_tool":"deny"},
            "permissions":[{"action":"*","resource":"*","effect":"allow"}]});
        let cfg = overlay("opencode", Some(&input.to_string())).unwrap();
        let value: Value = serde_json::from_str(&cfg).unwrap();
        assert_eq!(value["model"], "fixture");
        assert_eq!(value["permission"]["other_tool"], "deny");
        assert_eq!(value["permission"]["*"], "ask");
        assert_eq!(value["permissions"][0], input["permissions"][0]);
        for (i, key) in DENIED.iter().enumerate() {
            assert_eq!(value["permission"][*key], "deny");
            assert_eq!(
                value["permissions"][i + 1],
                json!({"action":key,"resource":"*","effect":"deny"})
            );
        }
        for key in ["execute", "codemode"] {
            assert!(value["permission"].get(key).is_none());
        }
        let global = overlay("opencode", Some(r#"{"permission":"deny"}"#)).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&global).unwrap()["permission"]["*"],
            "deny"
        );
        for bad in ["[1,2]", "{not json", "false"] {
            assert!(overlay("opencode", Some(bad)).is_none());
        }
    }
}
