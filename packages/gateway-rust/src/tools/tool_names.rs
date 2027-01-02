//! Canonical native tool names, checked against the TypeScript constants.
use crate::{
    providers::jait_mcp::{JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME},
    text::js_trim,
};
use serde_json::{Map, Value};

pub(crate) fn parse_jait_mcp_tool_reference(value: &str) -> Option<(&'static str, &str)> {
    static NAME: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i-u)^(?:functions[._]|default_api:)?(?:mcp[._]+(jait_core|jait)[._]+|(jait_core|jait)[:/])([a-z0-9._-]+)$").expect("valid Jait MCP tool name pattern")
    });
    let mut name = js_trim(value);
    if let Some(rest) = name.get(3..)
        && name.as_bytes()[..3].eq_ignore_ascii_case(b"run")
        && js_trim(rest).len() != rest.len()
    {
        name = js_trim(rest);
    }
    let matched = NAME.captures(name)?;
    let server = matched.get(1).or_else(|| matched.get(2))?.as_str();
    let server = if server.eq_ignore_ascii_case(JAIT_CORE_MCP_SERVER_NAME) {
        JAIT_CORE_MCP_SERVER_NAME
    } else {
        JAIT_DEFERRED_MCP_SERVER_NAME
    };
    Some((server, matched.get(3)?.as_str()))
}

fn read_jait_mcp_server_name(value: Option<&Value>) -> Option<&'static str> {
    match js_trim(value?.as_str()?) {
        JAIT_CORE_MCP_SERVER_NAME => Some(JAIT_CORE_MCP_SERVER_NAME),
        JAIT_DEFERRED_MCP_SERVER_NAME => Some(JAIT_DEFERRED_MCP_SERVER_NAME),
        _ => None,
    }
}

pub(crate) fn read_jait_mcp_tool_wrapper(
    args: &Map<String, Value>,
) -> Option<(&'static str, &str)> {
    if let Some(server) = read_jait_mcp_server_name(args.get("server"))
        && let Some(name) = args.get("tool").and_then(Value::as_str).map(js_trim)
        && !name.is_empty()
    {
        return Some((server, name));
    }
    let server = read_jait_mcp_server_name(args.get("ServerName"))?;
    let name = js_trim(args.get("ToolName")?.as_str()?);
    (!name.is_empty()).then_some((server, name))
}

pub(crate) fn decode_legacy_jait_mcp_tool_name(name: &str) -> String {
    if name.contains('.') {
        name.to_owned()
    } else {
        name.replace('_', ".")
    }
}

// Keep the enum, reference keys and both lookup directions in declaration order.
macro_rules! tool_names {
    ($($variant:ident => $name:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum ToolName {
            $($variant,)+
        }

        impl ToolName {
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $name,)+
                }
            }

            pub fn key(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant),)+
                }
            }

            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        pub const ALL_TOOL_NAMES: &[ToolName] = &[$(ToolName::$variant,)+];
    };
}

tool_names! {
    TerminalRun => "terminal.run",
    TerminalStream => "terminal.stream",
    JaitTerminal => "jait.terminal",
    FileRead => "file.read",
    FileWrite => "file.write",
    FilePatch => "file.patch",
    FileList => "file.list",
    FileStat => "file.stat",
    ImageView => "image.view",
    OsQuery => "os.query",
    OsInstall => "os.install",
    OsTool => "os.tool",
    OsToolAlt => "os_tool",
    ComputerTargets => "computer.targets",
    ComputerSession => "computer.session",
    ComputerObserve => "computer.observe",
    ComputerAct => "computer.act",
    SurfacesList => "surfaces.list",
    SurfacesStart => "surfaces.start",
    SurfacesStop => "surfaces.stop",
    CronAdd => "cron.add",
    CronList => "cron.list",
    CronRemove => "cron.remove",
    CronUpdate => "cron.update",
    GatewayStatus => "gateway.status",
    ProjectCreate => "project.create",
    ProjectAssignRepository => "project.assign_repository",
    ProjectTransfer => "project.transfer",
    ProjectEditorOpen => "project.editor.open",
    JaitTodos => "jait.todos",
    UserAsk => "user.ask",
    UserNotify => "user.notify",
    ChannelSend => "channel.send",
    ChannelRemind => "channel.remind",
    SkillsManage => "skills.manage",
    ExtensionsManage => "extensions.manage",
    McpAddServer => "mcp.add_server",
    ScreenShare => "screen.share",
    ScreenCapture => "screen.capture",
    ScreenRecord => "screen.record",
    BrowserNavigate => "browser.navigate",
    BrowserSnapshot => "browser.snapshot",
    BrowserInspect => "browser.inspect",
    BrowserClick => "browser.click",
    BrowserType => "browser.type",
    BrowserSelect => "browser.select",
    BrowserScroll => "browser.scroll",
    BrowserWait => "browser.wait",
    BrowserScreenshot => "browser.screenshot",
    BrowserRecord => "browser.record",
    BrowserSandboxStart => "browser.sandbox.start",
    WindowsSandboxStart => "windows.sandbox.start",
    WindowsSandboxStop => "windows.sandbox.stop",
    LinuxDesktopSandboxStart => "linux.desktop.sandbox.start",
    LinuxDesktopSandboxStop => "linux.desktop.sandbox.stop",
    WebFetch => "web.fetch",
    WebSearch => "web.search",
    BrowserProfiles => "browser.profiles",
    BrowserOpen => "browser.open",
    BrowserClose => "browser.close",
    BrowserRestart => "browser.restart",
    BrowserStatus => "browser.status",
    BrowserLogs => "browser.logs",
    PreviewStart => "preview.start",
    PreviewOpen => "preview.open",
    PreviewStop => "preview.stop",
    PreviewRestart => "preview.restart",
    PreviewStatus => "preview.status",
    PreviewLogs => "preview.logs",
    PreviewInspect => "preview.inspect",
    MemorySave => "memory.save",
    MemorySearch => "memory.search",
    MemoryList => "memory.list",
    MemoryUpdate => "memory.update",
    MemoryForget => "memory.forget",
    SessionSearch => "session.search",
    ChatTraces => "chat.traces",
    SessionSql => "session.sql",
    VoiceSpeak => "voice.speak",
    AgentSpawn => "agent.spawn",
    AgentMessage => "agent.message",
    ThreadControl => "thread.control",
    ToolsList => "tools.list",
    ToolsSearch => "tools.search",
    NetworkScan => "network.scan",
    CoreRead => "read",
    CoreEdit => "edit",
    CoreExecute => "execute",
    CoreSearch => "search",
    CoreWeb => "web",
    CoreAgent => "agent",
    CoreTodo => "todo",
    CoreJait => "jait",
}

/// The managed machine service can execute on the gateway, SSH or a node.
/// Its use needs the same terminal grant on every transport.
pub(crate) const MACHINE_TOOLS: [&str; 4] = [
    "machine.list",
    "machine.doctor",
    "machine.run",
    "machine.exec",
];

/// Read-only discovery of the user's machine records and installed workflows.
/// All transports must keep these out of implicit or paired project access.
pub(crate) const MACHINES: &str = "network.machines";
pub(crate) const PERSONAL_QUERIES: [&str; 3] = [MACHINES, "skills.search", "skills.read"];
pub(crate) fn is_personal_query(name: &str) -> bool {
    PERSONAL_QUERIES.contains(&name)
}

/// Both private inventory and worker access require an explicit, owned project session.
pub(crate) fn owned_session_tools() -> impl Iterator<Item = &'static str> {
    PERSONAL_QUERIES.into_iter().chain(MACHINE_TOOLS)
}

pub(crate) fn requires_owned_session(name: &str) -> bool {
    owned_session_tools().any(|tool| tool == name)
}

/// Legacy name to canonical name, in the reference's `BROWSER_TOOL_REPLACEMENTS` order.
pub const BROWSER_TOOL_REPLACEMENTS: &[(&str, &str)] = &[
    ("preview.open", "browser.open"),
    ("preview.stop", "browser.close"),
    ("preview.restart", "browser.restart"),
    ("preview.status", "browser.status"),
    ("preview.logs", "browser.logs"),
    ("preview.inspect", "browser.open"),
    ("browser.inspect", "browser.open"),
];

/// Canonical policies win when explicitly configured; legacy policies remain a fallback.
pub fn policy_names(name: &str) -> Vec<&str> {
    let canonical = BROWSER_TOOL_REPLACEMENTS
        .iter()
        .find(|(legacy, _)| *legacy == name)
        .map_or(name, |(_, canonical)| *canonical);
    std::iter::once(canonical)
        .chain(
            BROWSER_TOOL_REPLACEMENTS
                .iter()
                .filter(|(_, target)| *target == canonical)
                .map(|(legacy, _)| *legacy),
        )
        .collect()
}
pub fn is_tool_disabled(name: &str, disabled: &std::collections::HashSet<String>) -> bool {
    if disabled.is_empty() {
        return false;
    }
    // These names lead to the same terminal executor on every transport.
    const TERMINAL: [&str; 3] = ["terminal.run", "jait.terminal", "execute"];
    if (TERMINAL.contains(&name) || MACHINE_TOOLS.contains(&name))
        && TERMINAL.iter().any(|alias| disabled.contains(*alias))
    {
        return true;
    }
    policy_names(name)
        .into_iter()
        .any(|candidate| disabled.contains(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_discovery_respects_each_terminal_alias() {
        for name in ["terminal.run", "execute", "jait.terminal"] {
            let disabled = std::collections::HashSet::from([name.to_owned()]);
            for alias in ["terminal.run", "execute", "jait.terminal"] {
                assert!(is_tool_disabled(alias, &disabled));
            }
            for tool in MACHINE_TOOLS {
                assert!(is_tool_disabled(tool, &disabled));
            }
            assert!(!is_tool_disabled(MACHINES, &disabled));
            assert!(!is_tool_disabled("tools.execute", &disabled));
        }
    }

    #[test]
    fn canonical_names_round_trip_without_aliasing() {
        for &tool in ALL_TOOL_NAMES {
            assert_eq!(ToolName::from_name(tool.as_str()), Some(tool));
            assert_eq!(tool.key(), format!("{tool:?}"));
        }
        assert_eq!(ToolName::from_name(""), None);
        assert_eq!(ToolName::from_name("unknown.tool"), None);
    }
}
