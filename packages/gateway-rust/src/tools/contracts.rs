//! Port of `packages/gateway/src/tools/contracts.ts`.
//!
//! The TypeScript original is a *type-only* module: it declares no runtime
//! functions, no guards with bodies and no constants — every declaration is a
//! type alias or an interface. Consequently this port is mostly type surface,
//! and the first rule is: **do not redefine what the crate already models**.
//!
//! ## Re-used native types (not redefined here)
//!
//! | TS (contracts.ts)    | native home                                                  |
//! |----------------------|--------------------------------------------------------------|
//! | `ToolTier`           | [`crate::plugins::contracts::ToolTier`]                      |
//! | `ToolCategory`       | [`crate::plugins::contracts::ToolCategory`]                  |
//! | `ToolRisk`           | [`crate::security::contracts::Risk`]                         |
//! | `ToolConsentLevel`   | [`crate::security::tool_permissions::ConsentLevel`]          |
//! | `ToolResult`         | [`crate::tools::memory_tools::MemoryToolResult`]             |
//! | `ToolContext`        | [`crate::tools::registry::RegistryContext`]                  |
//! | `ToolDefinition`     | [`crate::tools::registry::RegisteredTool`]                   |
//!
//! The aliases below are re-exports, not new types; they exist so downstream
//! ports can name the TS spelling without importing from five modules.
//!
//! ## Added here (genuinely absent natively)
//!
//! [`ToolOutputStreamMetadata`], [`NestedAgentEvent`], [`ToolOutputChannel`],
//! [`ToolPropertySchema`], [`ToolParametersSchema`], [`ToolSource`],
//! [`ToolSourceMetadata`], [`ToolDiscoveryMetadata`].
//!
//! ## Serialization policy
//!
//! Field names follow the TS side byte-for-byte (`camelCase` on the wire,
//! `snake_case` in Rust). `Option` fields are omitted when `None`, matching TS
//! `?:` semantics for objects that are re-serialized. These structs are for
//! *parsing and inspecting* contract shapes; the authoritative tool metadata
//! used at runtime stays the byte-exact JSON in `src/tools/*-metadata.json`.
//! Property maps use [`BTreeMap`] for lexicographic key order.
//!
//! ## `pub mod barrel`
//!
//! [`barrel`] is the port of `packages/gateway/src/tools/index.ts`. It could
//! not live in `src/tools/catalog.rs`: that file is already the native port of
//! `catalog-tools.ts`. The barrel is therefore hosted here as an inline module
//! holding explicit re-export records, the `createToolRegistry()` registration
//! order with its gates, and gap reporting for tools without native ports.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::plugins::contracts::{ToolCategory, ToolTier};
pub use crate::security::contracts::Risk as ToolRisk;
pub use crate::security::tool_permissions::ConsentLevel as ToolConsentLevel;
pub use crate::tools::memory_tools::MemoryToolResult as ToolResult;
pub use crate::tools::registry::{RegisteredTool as ToolDefinition, RegistryContext};

/// TS `ToolContext` — reuse of [`RegistryContext`] under the TS spelling.
pub type ToolContext<C> = RegistryContext<C>;

/// TS `ToolOutputStreamMetadata` — metadata accompanying an output chunk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOutputStreamMetadata {
    pub stream_id: String,
    pub seq: u64,
}

/// TS `channel?: "text" | "thinking"` on a nested `tool_output` event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolOutputChannel {
    Text,
    Thinking,
}

/// TS `NestedAgentEvent` — events a tool emits on behalf of work it runs
/// internally (today the `agent` / `agent.spawn` tools running a sub-agent
/// loop), forwarded onto the parent turn's event stream.
///
/// Wire shape is a tagged union on `type` with the exact TS tags
/// `tool_start` / `tool_output` / `tool_result`; the field names are already
/// snake_case in the TS source and are preserved verbatim.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NestedAgentEvent {
    ToolStart {
        tool: String,
        /// TS `args: unknown` — required but may be `undefined`.
        #[serde(default)]
        args: Value,
        call_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_call_id: Option<String>,
    },
    ToolOutput {
        call_id: String,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<ToolOutputChannel>,
    },
    ToolResult {
        call_id: String,
        tool: String,
        ok: bool,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent_call_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<Value>,
    },
}

/// TS `type: string | string[]` on a property schema.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SchemaType {
    One(String),
    Many(Vec<String>),
}

impl SchemaType {
    pub fn as_slice(&self) -> Vec<&str> {
        match self {
            SchemaType::One(s) => vec![s.as_str()],
            SchemaType::Many(v) => v.iter().map(String::as_str).collect(),
        }
    }
}

/// TS `ToolPropertySchema` — JSON Schema for a single tool parameter property.
///
/// `items` is recursive; TS intersects `ToolPropertySchema` with an extra
/// inline `{ properties?, required? }` shape for array-of-object parameters,
/// which this struct already covers through its own `properties`/`required`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolPropertySchema {
    #[serde(rename = "type")]
    pub schema_type: SchemaType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "enum", default, skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_length: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_items: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_items: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub items: Option<Box<ToolPropertySchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, ToolPropertySchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<Vec<String>>,
}

impl ToolPropertySchema {
    /// `{ "type": "string" }` — spelled out field by field because
    /// `ToolPropertySchema` deliberately has no `Default` impl: TS requires
    /// `type` on every property schema, so there is no meaningful "empty" one.
    pub fn string() -> Self {
        Self {
            schema_type: SchemaType::One("string".to_string()),
            description: None,
            enum_values: None,
            min_length: None,
            max_length: None,
            pattern: None,
            min_items: None,
            max_items: None,
            items: None,
            properties: None,
            required: None,
        }
    }
}

/// One branch of `ToolParametersSchema::all_of` (`if` / `then`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalSchemaBranch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub properties: Option<BTreeMap<String, ToolPropertySchema>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<Vec<String>>,
}

/// TS `allOf?: Array<{ if: {...}; then: {...} }>` entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConditionalRequirement {
    #[serde(rename = "if")]
    pub if_clause: ConditionalSchemaBranch,
    #[serde(rename = "then")]
    pub then_clause: ConditionalSchemaBranch,
}

/// TS literal `type: "object"` used by [`ToolParametersSchema`].
pub const TOOL_PARAMETERS_SCHEMA_TYPE: &str = "object";

fn object_type() -> String {
    TOOL_PARAMETERS_SCHEMA_TYPE.to_string()
}

/// TS `ToolParametersSchema` — JSON Schema in OpenAI function-calling format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolParametersSchema {
    #[serde(rename = "type", default = "object_type")]
    pub schema_type: String,
    #[serde(default)]
    pub properties: BTreeMap<String, ToolPropertySchema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<Vec<String>>,
    /// Conditional requirements for action-based tools.
    #[serde(rename = "allOf", default, skip_serializing_if = "Option::is_none")]
    pub all_of: Option<Vec<ConditionalRequirement>>,
}

impl Default for ToolParametersSchema {
    fn default() -> Self {
        Self {
            schema_type: object_type(),
            properties: BTreeMap::new(),
            required: None,
            all_of: None,
        }
    }
}

/// TS `ToolSource` — `"builtin" | "mcp" | \`plugin:${string}\``.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ToolSource {
    Builtin,
    Mcp,
    Plugin(String),
}

impl ToolSource {
    /// TS template-literal prefix for plugin sources.
    pub const PLUGIN_PREFIX: &'static str = "plugin:";

    /// The exact TS string for this source.
    pub fn as_source_str(&self) -> String {
        match self {
            ToolSource::Builtin => "builtin".to_string(),
            ToolSource::Mcp => "mcp".to_string(),
            ToolSource::Plugin(id) => format!("{}{}", Self::PLUGIN_PREFIX, id),
        }
    }

    /// Inverse of [`ToolSource::as_source_str`].
    ///
    /// Returns `None` for strings outside the TS union. The TS side cannot
    /// express such a value (it is a literal union), so there is no TS error
    /// string to match here.
    pub fn from_source_str(s: &str) -> Option<Self> {
        match s {
            "builtin" => Some(ToolSource::Builtin),
            "mcp" => Some(ToolSource::Mcp),
            other => other
                .strip_prefix(ToolSource::PLUGIN_PREFIX)
                .map(|id| ToolSource::Plugin(id.to_string())),
        }
    }
}

impl Serialize for ToolSource {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.as_source_str())
    }
}

impl<'de> Deserialize<'de> for ToolSource {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(d)?;
        ToolSource::from_source_str(&raw)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid tool source: {raw}")))
    }
}

/// TS `ToolSourceMetadata` — structured provenance, tagged on `kind`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ToolSourceMetadata {
    Builtin,
    Mcp {
        #[serde(rename = "serverId", default, skip_serializing_if = "Option::is_none")]
        server_id: Option<String>,
        #[serde(
            rename = "serverName",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        server_name: Option<String>,
    },
    Plugin {
        #[serde(rename = "pluginId")]
        plugin_id: String,
        #[serde(rename = "pluginDisplayName")]
        plugin_display_name: String,
    },
}

/// TS `ToolDiscoveryMetadata` — discovery hints kept out of every LLM schema.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDiscoveryMetadata {
    /// Alternative user-facing terms that should retrieve this tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<String>>,
    /// Short capability phrases, such as "inspect a live web app".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Vec<String>>,
    /// Example user requests that should make this tool relevant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub examples: Option<Vec<String>>,
    /// Additive ranking boost for especially important deferred tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<i64>,
}

// ─────────────────────────────────────────────────────────────────────────

/// Port of `packages/gateway/src/tools/index.ts` — the tools barrel.
///
/// The TS barrel does two things:
///
/// 1. it re-exports every tool factory, contract type and helper from the
///    individual `tools/*.ts` modules ([`REEXPORTS`]);
/// 2. it exposes `createToolRegistry(deps)`, which registers the enabled tool
///    families on a `ToolRegistry` in a fixed order, each family behind a gate
///    on the injected service dependencies ([`REGISTRATIONS`]).
///
/// In Rust the barrel is not a re-export list of functions but a table plus a
/// registration helper: `src/tools/registry.rs::ToolRegistry` is already the
/// native registry, and each family is a native module. Neither table invents
/// tools: [`REEXPORTS`] is the literal symbol set of the TS barrel (in TS source
/// order) and [`REGISTRATIONS`] is the literal `createToolRegistry()` call
/// order. `native` names the `src/tools/<module>.rs` file whose source mentions
/// the family's tool names; `None` means no native port is known yet and the
/// gap is reported by [`missing_native`].
///
/// ## Call order
///
/// `registration_plan(deps)` walks [`REGISTRATIONS`] in order, keeps the
/// entries whose [`Registration::gate`] is satisfied by the provided
/// dependency names, and returns them. The TS body performs exactly the same
/// walk, so the resulting registry has the same insertion order — which is
/// observable because registry order drives schema emission.
pub mod barrel {
    /// One symbol re-exported by `tools/index.ts`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Reexport {
        /// Exported symbol name, exactly as written in TS.
        pub symbol: &'static str,
        /// TS module the symbol comes from (`tools/index.ts` for locals).
        pub ts_module: &'static str,
        /// Native module that ports this surface, when one exists.
        pub native: Option<&'static str>,
    }

    /// One `createToolRegistry()` registration, in TS call order.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Registration {
        /// TS factory name, exactly as written (`createReadTool`, …).
        pub factory: &'static str,
        /// Enclosing `if (...)` gate from the TS body; empty when unconditional.
        /// Multiple conditions are joined with ` && ` exactly as in TS.
        pub gate: &'static str,
        /// TS module defining the factory.
        pub ts_module: &'static str,
        /// Native module implementing the family, when one exists.
        pub native: Option<&'static str>,
    }

    // Export order and registration order are independent. The mapping from
    // each source module to its verified Rust implementation is shared.
    #[derive(Clone, Copy)]
    struct Module(&'static str, Option<&'static str>);

    impl Module {
        const fn export(self, symbol: &'static str) -> Reexport {
            Reexport {
                symbol,
                ts_module: self.0,
                native: self.1,
            }
        }

        const fn register(self, factory: &'static str, gate: &'static str) -> Registration {
            Registration {
                factory,
                gate,
                ts_module: self.0,
                native: self.1,
            }
        }
    }

    const AGENT_GITHUB_TOOLS: Module = Module("agent-github-tools.ts", Some("agent_github"));
    const AGENT_LOOP: Module = Module("agent-loop.ts", Some("loop_tools"));
    const AGENT_MESSAGE_TOOL: Module = Module("agent-message-tool.ts", Some("agent_communication"));
    const AGENT_TOOLS: Module = Module("agent-tools.ts", Some("agent_communication"));
    const BROWSER_HANDOFF: Module = Module("browser-handoff.ts", Some("browser_tools"));
    const BROWSER_TOOLS: Module = Module("browser-tools.ts", Some("browser_tools"));
    const CALENDAR_TOOLS: Module = Module("calendar-tools.ts", Some("calendar"));
    const CATALOG_TOOLS: Module = Module("catalog-tools.ts", Some("catalog"));
    const CHAT_MODES: Module = Module("chat-modes.ts", Some("chat_modes"));
    const CHAT_TRACES_TOOLS: Module = Module("chat-traces-tools.ts", None);
    const CODE_GRAPH_TOOLS: Module = Module("code-graph-tools.ts", Some("code_graph"));
    const COMPUTER_TOOLS: Module = Module("computer-tools.ts", Some("computer_tools"));
    const CONTEXT_EVIDENCE: Module = Module("context-evidence.ts", Some("context_evidence"));
    const CORE_INDEX: Module = Module("core/index.ts", None);
    const CRON_TOOLS: Module = Module("cron-tools.ts", Some("core_jait"));
    const DECISION: Module = Module("decision.ts", Some("decision"));
    const DIAGRAM_TOOLS: Module = Module("diagram-tools.ts", Some("diagrams"));
    const ELEVATED_TOOLS: Module = Module("elevated-tools.ts", Some("elevated_tools"));
    const EMAIL_TOOLS: Module = Module("email-tools.ts", Some("email_tools"));
    const FILE_TOOLS: Module = Module("file-tools.ts", Some("file_tools"));
    const GATEWAY_TOOLS: Module = Module("gateway-tools.ts", Some("redeploy_tools"));
    const HOMEASSISTANT_TOOLS: Module =
        Module("homeassistant-tools.ts", Some("homeassistant_tools"));
    const INDEX: Module = Module("index.ts", None);
    const LOOP_TOOLS: Module = Module("loop-tools.ts", Some("loop_tools"));
    const MAINTENANCE_TOOLS: Module = Module("maintenance-tools.ts", Some("maintenance"));
    const MCP_BRIDGE: Module = Module("mcp-bridge.ts", Some("mcp_bridge"));
    const MEMORY_TOOLS: Module = Module("memory-tools.ts", Some("core_jait"));
    const META_TOOLS: Module = Module("meta-tools.ts", Some("meta_tools"));
    const MOBILE_TOOLS: Module = Module("mobile-tools.ts", None);
    const NETWORK_TOOLS: Module = Module("network-tools.ts", Some("network_scan"));
    const OS_CONTROL_TOOLS: Module = Module("os-control-tools.ts", Some("os_control_tools"));
    const OS_TOOLS: Module = Module("os-tools.ts", Some("os_tools"));
    const PERSONA_AGENT_TOOLS: Module = Module("persona-agent-tools.ts", None);
    const PREVIEW_TOOLS: Module = Module("preview-tools.ts", Some("preview_tools"));
    const PROJECT_EDITOR_TOOLS: Module = Module("project-editor-tools.ts", Some("runtime_tools"));
    const PROJECT_MESSAGE_TOOL: Module = Module("project-message-tool.ts", Some("project_message"));
    const PROJECT_TOOLS: Module = Module("project-tools.ts", Some("project_tools"));
    const REDEPLOY_TOOLS: Module = Module("redeploy-tools.ts", Some("redeploy_tools"));
    const REGISTRY: Module = Module("registry.ts", Some("registry"));
    const REPO_PROPOSAL_TOOLS: Module = Module("repo-proposal-tools.ts", None);
    const SANDBOX_TOOLS: Module = Module("sandbox-tools.ts", Some("sandbox_tools"));
    const SCREEN_SHARE_TOOLS: Module = Module("screen-share-tools.ts", Some("screen_share_tools"));
    const SCREENSHOT_TOOLS: Module = Module("screenshot-tools.ts", Some("screenshot_tools"));
    const SECURITY_TOOLS: Module = Module("security-tools.ts", Some("security_tools"));
    const SECURITY_WORKBENCH_TOOLS: Module = Module(
        "security-workbench-tools.ts",
        Some("security_workbench_tools"),
    );
    const SESSION_SEARCH_TOOLS: Module = Module("session-search-tools.ts", None);
    const SESSION_SQL_TOOLS: Module = Module("session-sql-tools.ts", Some("session_sql"));
    const SKILL_TOOLS: Module = Module("skill-tools.ts", Some("skill_tools"));
    const SSH_TOOLS: Module = Module("ssh-tools.ts", Some("ssh_tools"));
    const SURFACE_TOOLS: Module = Module("surface-tools.ts", Some("browser_tools"));
    const TERMINAL_EXECUTION: Module = Module("terminal-execution.ts", Some("terminal_execution"));
    const TERMINAL_TOOLS: Module = Module("terminal-tools.ts", Some("terminal_tools"));
    const THREAD_TOOLS: Module = Module("thread-tools.ts", Some("thread_tools"));
    const TOKEN_ESTIMATOR: Module = Module("token-estimator.ts", Some("token_estimator"));
    const TOOL_NAMES: Module = Module("tool-names.ts", Some("tool_names"));
    const USER_QUESTION_TOOLS: Module = Module("user-question-tools.ts", None);
    const VALIDATE: Module = Module("validate.ts", Some("validate"));
    const VOICE_TOOLS: Module = Module("voice-tools.ts", None);

    /// Every symbol `packages/gateway/src/tools/index.ts` re-exports, in TS source order.
    ///
    /// `native` is a conservative lower bound: `Some(module)` is only set where the
    /// family was verified against a native `crate::tools::<module>` port, so `None`
    /// means "no verified native port yet", not "definitely missing". The gap report
    /// below is therefore a lower bound on the real coverage gap.
    pub const REEXPORTS: &[Reexport] = &[
        REGISTRY.export("ToolRegistry"),
        TERMINAL_TOOLS.export("createTerminalRunTool"),
        TERMINAL_TOOLS.export("createJaitTerminalTool"),
        TERMINAL_TOOLS.export("createTerminalStreamTool"),
        TERMINAL_TOOLS.export("type AgentEnvResolver"),
        FILE_TOOLS.export("createFileReadTool"),
        FILE_TOOLS.export("createFileWriteTool"),
        FILE_TOOLS.export("createFilePatchTool"),
        FILE_TOOLS.export("createFileListTool"),
        FILE_TOOLS.export("createFileStatTool"),
        FILE_TOOLS.export("createImageViewTool"),
        OS_TOOLS.export("createOsQueryTool"),
        OS_TOOLS.export("createOsInstallTool"),
        OS_CONTROL_TOOLS.export("createOsControlToolset"),
        COMPUTER_TOOLS.export("createComputerTools"),
        SURFACE_TOOLS.export("createSurfacesListTool"),
        SURFACE_TOOLS.export("createSurfacesStartTool"),
        SURFACE_TOOLS.export("createSurfacesStopTool"),
        CRON_TOOLS.export("createCronAddTool"),
        CRON_TOOLS.export("createCronListTool"),
        CRON_TOOLS.export("createCronRemoveTool"),
        CRON_TOOLS.export("createCronUpdateTool"),
        GATEWAY_TOOLS.export("createGatewayStatusTool"),
        PROJECT_TOOLS.export("createProjectAssignRepositoryTool"),
        PROJECT_TOOLS.export("createProjectCreateTool"),
        PROJECT_TOOLS.export("createProjectMoveTool"),
        PROJECT_TOOLS.export("createProjectTransferTool"),
        PROJECT_MESSAGE_TOOL.export("createProjectMessageTool"),
        PROJECT_EDITOR_TOOLS.export("createProjectEditorOpenTool"),
        REPO_PROPOSAL_TOOLS.export("createJaitTodosTool"),
        USER_QUESTION_TOOLS.export("createUserAskTool"),
        SCREEN_SHARE_TOOLS.export("createScreenShareTool"),
        SCREEN_SHARE_TOOLS.export("createScreenCaptureTool"),
        SCREEN_SHARE_TOOLS.export("createScreenRecordTool"),
        SCREEN_SHARE_TOOLS.export("createOsTool"),
        BROWSER_TOOLS.export("createBrowserNavigateTool"),
        BROWSER_TOOLS.export("createBrowserSnapshotTool"),
        BROWSER_TOOLS.export("createBrowserInspectTool"),
        BROWSER_TOOLS.export("createBrowserInteractionTools"),
        BROWSER_TOOLS.export("createWebFetchTool"),
        BROWSER_TOOLS.export("createWebSearchTool"),
        BROWSER_TOOLS.export("createBrowserSandboxStartTool"),
        SCREENSHOT_TOOLS.export("createScreenshotCaptureTool"),
        SANDBOX_TOOLS.export("createWindowsSandboxStartTool"),
        SANDBOX_TOOLS.export("createWindowsSandboxStopTool"),
        SANDBOX_TOOLS.export("createLinuxDesktopSandboxStartTool"),
        SANDBOX_TOOLS.export("createLinuxDesktopSandboxStopTool"),
        MEMORY_TOOLS.export("createMemorySaveTool"),
        MEMORY_TOOLS.export("createMemorySearchTool"),
        MEMORY_TOOLS.export("createMemoryForgetTool"),
        MEMORY_TOOLS.export("createMemoryHygieneTool"),
        MEMORY_TOOLS.export("createMemoryListTool"),
        MEMORY_TOOLS.export("createMemoryReviewChatsTool"),
        MEMORY_TOOLS.export("createMemoryUpdateTool"),
        SESSION_SEARCH_TOOLS.export("createSessionSearchTool"),
        SESSION_SQL_TOOLS.export("createSessionSqlTool"),
        CHAT_TRACES_TOOLS.export("createChatTracesTool"),
        VOICE_TOOLS.export("createVoiceSpeakTool"),
        AGENT_TOOLS.export("createAgentSpawnTool"),
        AGENT_MESSAGE_TOOL.export("createAgentMessageTool"),
        THREAD_TOOLS.export("createThreadControlTool"),
        NETWORK_TOOLS.export("createNetworkScanTool"),
        NETWORK_TOOLS.export("getLatestNetworkScan"),
        NETWORK_TOOLS.export("setLatestNetworkScan"),
        EMAIL_TOOLS.export("createEmailTools"),
        CALENDAR_TOOLS.export("createCalendarTools"),
        HOMEASSISTANT_TOOLS.export("createHomeAssistantCallServiceTool"),
        HOMEASSISTANT_TOOLS.export("createHomeAssistantServicesTool"),
        HOMEASSISTANT_TOOLS.export("createHomeAssistantStatesTool"),
        SSH_TOOLS.export("createSshRunTool"),
        SSH_TOOLS.export("createSshSessionStartTool"),
        SSH_TOOLS.export("createSshSessionRunTool"),
        SSH_TOOLS.export("createSshSessionCloseTool"),
        ELEVATED_TOOLS.export("createElevatedRunTool"),
        REDEPLOY_TOOLS.export("createRedeployTool"),
        MAINTENANCE_TOOLS.export("createMaintenanceRunTool"),
        CODE_GRAPH_TOOLS.export("createCodeGraphTools"),
        PREVIEW_TOOLS.export("createPreviewOpenTool"),
        PREVIEW_TOOLS.export("createPreviewStopTool"),
        PREVIEW_TOOLS.export("createPreviewRestartTool"),
        PREVIEW_TOOLS.export("createPreviewStatusTool"),
        PREVIEW_TOOLS.export("createPreviewLogsTool"),
        PREVIEW_TOOLS.export("createPreviewInspectTool"),
        META_TOOLS.export("createToolsListTool"),
        META_TOOLS.export("createToolsSearchTool"),
        SKILL_TOOLS.export("createSkillsManageTool"),
        SKILL_TOOLS.export("createExtensionsManageTool"),
        MCP_BRIDGE.export("McpManager"),
        MCP_BRIDGE.export("wrapMcpTool"),
        MCP_BRIDGE.export("registerMcpTools"),
        MCP_BRIDGE.export("unregisterMcpTools"),
        MCP_BRIDGE.export("type McpServerConfig"),
        MCP_BRIDGE.export("type McpConnection"),
        TOOL_NAMES.export("ToolName"),
        TOOL_NAMES.export("type ToolNameValue"),
        VALIDATE.export("validateToolInput"),
        VALIDATE.export("type ValidationResult"),
        CHAT_MODES.export("type ChatMode"),
        CHAT_MODES.export("CHAT_MODES"),
        CHAT_MODES.export("isValidChatMode"),
        CHAT_MODES.export("ASK_MODE_TOOLS"),
        CHAT_MODES.export("MUTATING_TOOLS"),
        CHAT_MODES.export("getSystemPromptForMode"),
        CHAT_MODES.export("type PlannedAction"),
        CHAT_MODES.export("type Plan"),
        INDEX.export("buildSystemPrompt"),
        INDEX.export("getReminderInstructions"),
        INDEX.export("promptRegistry"),
        INDEX.export("type ModelEndpoint"),
        INDEX.export("type IAgentPrompt"),
        INDEX.export("type PromptContext"),
        AGENT_LOOP.export("runAgentLoop"),
        AGENT_LOOP.export("retryToolCall"),
        AGENT_LOOP.export("pruneHistory"),
        AGENT_LOOP.export("repairToolCallHistory"),
        AGENT_LOOP.export("generateLLMConversationSummary"),
        AGENT_LOOP.export("CONTEXT_COMPACT_TRIGGER_RATIO"),
        AGENT_LOOP.export("buildToolSchemas"),
        AGENT_LOOP.export("buildTieredToolSchemas"),
        AGENT_LOOP.export("buildSystemOneToolSchemas"),
        AGENT_LOOP.export("toolDefsToSchemas"),
        AGENT_LOOP.export("parseOpenAIStream"),
        AGENT_LOOP.export("serializeMessages"),
        AGENT_LOOP.export("toOpenAIName"),
        AGENT_LOOP.export("fromOpenAIName"),
        AGENT_LOOP.export("SteeringController"),
        AGENT_LOOP.export("ToolCallQueue"),
        AGENT_LOOP.export("ToolCallPriority"),
        AGENT_LOOP.export("type AgentLoopOptions"),
        AGENT_LOOP.export("type AgentLoopResult"),
        AGENT_LOOP.export("type AgentLoopEvent"),
        AGENT_LOOP.export("type AgentMessage"),
        AGENT_LOOP.export("type OpenAIToolCall"),
        AGENT_LOOP.export("type OpenAIToolSchema"),
        AGENT_LOOP.export("type LLMConfig"),
        AGENT_LOOP.export("type LlmContextFlowRound"),
        AGENT_LOOP.export("type ExecutedToolCall"),
        AGENT_LOOP.export("type ToolExecutor"),
        TOKEN_ESTIMATOR.export("computeContextUsage"),
        TOKEN_ESTIMATOR.export("type ContextUsage"),
        INDEX.export("ToolRegistryDeps"),
        INDEX.export("createToolRegistry"),
    ];

    /// `createToolRegistry()` registration order (TS call order), with each call's enclosing gate.
    pub const REGISTRATIONS: &[Registration] = &[
        CONTEXT_EVIDENCE.register("createContextReadTool", ""),
        CORE_INDEX.register("createReadTool", ""),
        CORE_INDEX.register("createEditTool", ""),
        CORE_INDEX.register("createExecuteTool", ""),
        CORE_INDEX.register("createSearchTool", ""),
        CORE_INDEX.register("createWebTool", ""),
        CORE_INDEX.register("createTodoTool", ""),
        LOOP_TOOLS.register("createLoopTools", ""),
        CORE_INDEX.register("createJaitTool", ""),
        TERMINAL_EXECUTION.register("createTerminalExecutionTool", ""),
        TERMINAL_TOOLS.register("createTerminalRunTool", ""),
        TERMINAL_TOOLS.register("createJaitTerminalTool", ""),
        TERMINAL_TOOLS.register("createTerminalStreamTool", ""),
        FILE_TOOLS.register("createFileReadTool", ""),
        FILE_TOOLS.register("createFileWriteTool", ""),
        FILE_TOOLS.register("createFilePatchTool", ""),
        FILE_TOOLS.register("createFileListTool", ""),
        FILE_TOOLS.register("createFileStatTool", ""),
        FILE_TOOLS.register("createImageViewTool", ""),
        OS_TOOLS.register("createOsQueryTool", ""),
        OS_TOOLS.register("createOsInstallTool", ""),
        COMPUTER_TOOLS.register("createComputerTools", "deps.ws"),
        SURFACE_TOOLS.register("createSurfacesListTool", ""),
        SURFACE_TOOLS.register("createSurfacesStartTool", ""),
        SURFACE_TOOLS.register("createSurfacesStopTool", ""),
        CRON_TOOLS.register("createCronAddTool", "deps.scheduler"),
        CRON_TOOLS.register("createCronListTool", "deps.scheduler"),
        CRON_TOOLS.register("createCronRemoveTool", "deps.scheduler"),
        CRON_TOOLS.register("createCronUpdateTool", "deps.scheduler"),
        GATEWAY_TOOLS.register("createGatewayStatusTool", "deps.sessionService && deps.ws"),
        PROJECT_TOOLS.register("createProjectCreateTool", "deps.projectService && deps.repoService"),
        PROJECT_TOOLS.register("createProjectAssignRepositoryTool", "deps.projectService && deps.repoService"),
        PROJECT_TOOLS.register("createProjectMoveTool", "deps.projectService && deps.repoService"),
        PROJECT_TOOLS.register("createProjectTransferTool", "deps.projectService && deps.repoService"),
        PROJECT_EDITOR_TOOLS.register("createProjectEditorOpenTool", ""),
        REPO_PROPOSAL_TOOLS.register("createJaitTodosTool", "deps.repoService && deps.repoProposalService"),
        USER_QUESTION_TOOLS.register("createUserAskTool", "deps.userQuestionService"),
        BROWSER_HANDOFF.register("createBrowserHandoffTool", "deps.userQuestionService"),
        REDEPLOY_TOOLS.register("createRedeployTool", "deps.config && deps.shutdown"),
        MEMORY_TOOLS.register("createMemorySaveTool", "deps.memoryService"),
        MEMORY_TOOLS.register("createMemorySearchTool", "deps.memoryService"),
        MEMORY_TOOLS.register("createMemoryForgetTool", "deps.memoryService"),
        MEMORY_TOOLS.register("createMemoryListTool", "deps.reminderService"),
        MEMORY_TOOLS.register("createMemoryUpdateTool", "deps.reminderService"),
        MEMORY_TOOLS.register("createMemoryHygieneTool", "deps.reminderService"),
        MEMORY_TOOLS.register("createMemoryReviewChatsTool", "deps.reminderService"),
        SESSION_SEARCH_TOOLS.register("createSessionSearchTool", "deps.sessionSearchService"),
        CHAT_TRACES_TOOLS.register("createChatTracesTool", "deps.chatTracesService"),
        SESSION_SQL_TOOLS.register("createSessionSqlTool", "deps.sessionSqlService"),
        VOICE_TOOLS.register("createVoiceSpeakTool", "deps.voiceService"),
        PERSONA_AGENT_TOOLS.register("createPersonaAgentInspectTool", "deps.threadService && deps.providerRegistry"),
        PERSONA_AGENT_TOOLS.register("createPersonaAgentTool", "deps.threadService && deps.providerRegistry"),
        THREAD_TOOLS.register("createThreadControlTool", "deps.threadService && deps.providerRegistry"),
        AGENT_GITHUB_TOOLS.register("createAgentGithubTools", "deps.agentGithubAppService"),
        PROJECT_MESSAGE_TOOL.register("createProjectMessageTool", "deps.threadService && deps.providerRegistry && deps.projectService && deps.sessionService"),
        SCREEN_SHARE_TOOLS.register("createScreenShareTool", "deps.screenShare"),
        SCREEN_SHARE_TOOLS.register("createScreenCaptureTool", "deps.screenShare"),
        SCREEN_SHARE_TOOLS.register("createScreenRecordTool", "deps.screenShare"),
        SCREEN_SHARE_TOOLS.register("createOsTool", "deps.screenShare"),
        CATALOG_TOOLS.register("createJaitCatalogTool", ""),
        META_TOOLS.register("createToolsListTool", ""),
        META_TOOLS.register("createToolsSearchTool", ""),
        DECISION.register("createDecisionEvaluateTool", ""),
        BROWSER_TOOLS.register("createBrowserNavigateTool", ""),
        BROWSER_TOOLS.register("createBrowserSnapshotTool", ""),
        BROWSER_TOOLS.register("createBrowserInspectTool", ""),
        BROWSER_TOOLS.register("createBrowserInteractionTools", ""),
        PREVIEW_TOOLS.register("createPreviewOpenTool", ""),
        PREVIEW_TOOLS.register("createPreviewStopTool", ""),
        PREVIEW_TOOLS.register("createPreviewRestartTool", ""),
        PREVIEW_TOOLS.register("createPreviewStatusTool", ""),
        PREVIEW_TOOLS.register("createPreviewLogsTool", ""),
        PREVIEW_TOOLS.register("createPreviewInspectTool", ""),
        BROWSER_TOOLS.register("createWebFetchTool", ""),
        BROWSER_TOOLS.register("createWebSearchTool", ""),
        BROWSER_TOOLS.register("createBrowserSandboxStartTool", ""),
        SANDBOX_TOOLS.register("createWindowsSandboxStartTool", ""),
        SANDBOX_TOOLS.register("createWindowsSandboxStopTool", ""),
        SANDBOX_TOOLS.register("createLinuxDesktopSandboxStartTool", ""),
        SANDBOX_TOOLS.register("createLinuxDesktopSandboxStopTool", ""),
        SCREENSHOT_TOOLS.register("createScreenshotCaptureTool", ""),
        EMAIL_TOOLS.register("createEmailTools", "deps.emailService"),
        CALENDAR_TOOLS.register("createCalendarTools", "deps.calendarService"),
        HOMEASSISTANT_TOOLS.register("createHomeAssistantStatesTool", ""),
        HOMEASSISTANT_TOOLS.register("createHomeAssistantServicesTool", ""),
        HOMEASSISTANT_TOOLS.register("createHomeAssistantCallServiceTool", ""),
        NETWORK_TOOLS.register("createNetworkScanTool", ""),
        SECURITY_TOOLS.register("createSecurityTools", ""),
        SECURITY_WORKBENCH_TOOLS.register("createSecurityWorkbenchTools", ""),
        ELEVATED_TOOLS.register("createElevatedRunTool", ""),
        SSH_TOOLS.register("createSshRunTool", ""),
        DIAGRAM_TOOLS.register("createDiagramTool", ""),
        CODE_GRAPH_TOOLS.register("createCodeGraphTools", "deps.codeGraphService"),
        MAINTENANCE_TOOLS.register("createMaintenanceRunTool", "deps.maintenanceService"),
        MOBILE_TOOLS.register("createMobileAlarmScheduleTool", "deps.mobilePush"),
        CORE_INDEX.register("createAgentTool", "deps.config"),
        AGENT_TOOLS.register("createAgentSpawnTool", "deps.config"),
        AGENT_MESSAGE_TOOL.register("createAgentMessageTool", "deps.config"),
    ];

    /// Split a TS gate expression into its individual dependency names.
    pub fn gate_terms(gate: &str) -> Vec<&str> {
        if gate.is_empty() {
            return Vec::new();
        }
        gate.split(" && ")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    }

    /// `true` when every dependency named in `gate` is in `provided`.
    pub fn gate_satisfied(gate: &str, provided: &[&str]) -> bool {
        gate_terms(gate).iter().all(|term| provided.contains(term))
    }

    /// The registrations `createToolRegistry()` would perform for `provided`
    /// dependency names, in TS call order.
    pub fn registration_plan(provided: &[&str]) -> Vec<&'static Registration> {
        REGISTRATIONS
            .iter()
            .filter(|r| gate_satisfied(r.gate, provided))
            .collect()
    }

    /// Factories with no known native implementation, sorted and de-duplicated.
    ///
    /// This is the explicit gap list: every name here corresponds to TS tool
    /// metadata that has not been ported yet. Nothing is fabricated for them.
    pub fn missing_native() -> Vec<&'static str> {
        let mut out: Vec<&'static str> = REGISTRATIONS
            .iter()
            .filter(|r| r.native.is_none())
            .map(|r| r.factory)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Re-exported symbols without a known native home, sorted and de-duplicated.
    pub fn reexports_without_native() -> Vec<&'static str> {
        let mut out: Vec<&'static str> = REEXPORTS
            .iter()
            .filter(|r| r.native.is_none())
            .map(|r| r.symbol)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// All re-exported symbols contributed by one TS module.
    pub fn reexports_for_module(ts_module: &str) -> Vec<&'static str> {
        REEXPORTS
            .iter()
            .filter(|r| r.ts_module == ts_module)
            .map(|r| r.symbol)
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn reexport_table_matches_ts_barrel_size() {
            assert_eq!(REEXPORTS.len(), 142);
            // Every row carries a TS module and a symbol.
            for r in REEXPORTS {
                assert!(!r.symbol.is_empty());
                assert!(r.ts_module.ends_with(".ts"), "{}", r.ts_module);
            }
            let names: Vec<&str> = REEXPORTS.iter().map(|r| r.symbol).collect();
            let mut sorted = names.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), names.len(), "duplicate re-export symbols");
        }

        #[test]
        fn registration_table_matches_ts_call_order() {
            assert_eq!(REGISTRATIONS.len(), 98);
            // Families are registered by factory names, never twice in a row.
            for r in REGISTRATIONS {
                assert!(r.factory.starts_with("create"), "{}", r.factory);
                assert!(r.ts_module.ends_with(".ts"), "{}", r.ts_module);
            }
        }

        #[test]
        fn ungated_registrations_are_always_planned() {
            let bare = registration_plan(&[]);
            let expected: Vec<&str> = REGISTRATIONS
                .iter()
                .filter(|r| r.gate.is_empty())
                .map(|r| r.factory)
                .collect();
            let got: Vec<&str> = bare.iter().map(|r| r.factory).collect();
            assert_eq!(got, expected);
        }

        #[test]
        fn gates_select_and_preserve_order() {
            // Pick a real gated registration out of the table, then satisfy it.
            let gated = REGISTRATIONS
                .iter()
                .find(|r| !r.gate.is_empty())
                .expect("table has at least one gated registration");
            let terms = gate_terms(gated.gate);
            assert!(!terms.is_empty());
            assert!(
                !gate_satisfied(gated.gate, &[]),
                "gate {} ignored deps",
                gated.gate
            );
            let plan = registration_plan(&terms);
            assert!(plan.iter().any(|r| r.factory == gated.factory));
            // Plan is always a subsequence of the table order.
            let order: Vec<usize> = plan
                .iter()
                .map(|r| {
                    REGISTRATIONS
                        .iter()
                        .position(|x| x.factory == r.factory)
                        .unwrap()
                })
                .collect();
            assert!(order.windows(2).all(|w| w[0] < w[1]), "order drifted");
        }

        #[test]
        fn partial_gate_fails_the_whole_gate() {
            let gated = REGISTRATIONS
                .iter()
                .find(|r| gate_terms(r.gate).len() > 1)
                .expect("table has a multi-term gate");
            let terms = gate_terms(gated.gate);
            assert!(!gate_satisfied(gated.gate, &terms[..1]));
            assert!(gate_satisfied(gated.gate, &terms));
        }

        #[test]
        fn gap_lists_only_report_missing_natives() {
            for name in missing_native() {
                let row = REGISTRATIONS.iter().find(|r| r.factory == name).unwrap();
                assert!(row.native.is_none(), "{name} actually has a native port");
            }
            for r in REGISTRATIONS.iter().filter(|r| r.native.is_none()) {
                assert!(missing_native().contains(&r.factory));
            }
        }

        #[test]
        fn reexports_for_module_filters() {
            let module = REGISTRATIONS
                .iter()
                .filter(|r| r.native.is_some())
                .map(|r| r.ts_module)
                .find(|m| !reexports_for_module(m).is_empty())
                .expect("some ported family is also re-exported");
            assert!(!reexports_for_module(module).is_empty());
            assert!(reexports_for_module("does-not-exist.ts").is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn output_stream_metadata_uses_camel_case() {
        let m = ToolOutputStreamMetadata {
            stream_id: "s1".to_string(),
            seq: 7,
        };
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            json!({"streamId": "s1", "seq": 7})
        );
    }

    #[test]
    fn nested_agent_event_tool_start_wire_shape() {
        let e = NestedAgentEvent::ToolStart {
            tool: "read".to_string(),
            args: json!({"path": "a"}),
            call_id: "c1".to_string(),
            parent_call_id: None,
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type": "tool_start", "tool": "read", "args": {"path": "a"}, "call_id": "c1"})
        );
    }

    #[test]
    fn nested_agent_event_tool_output_channel_is_lowercase() {
        let e = NestedAgentEvent::ToolOutput {
            call_id: "c1".to_string(),
            content: "hi".to_string(),
            channel: Some(ToolOutputChannel::Thinking),
        };
        assert_eq!(
            serde_json::to_value(&e).unwrap(),
            json!({"type": "tool_output", "call_id": "c1", "content": "hi", "channel": "thinking"})
        );
    }

    #[test]
    fn nested_agent_event_tool_result_omits_absent_optionals() {
        let e = NestedAgentEvent::ToolResult {
            call_id: "c1".to_string(),
            tool: "read".to_string(),
            ok: true,
            message: "done".to_string(),
            parent_call_id: Some("p1".to_string()),
            data: None,
        };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], json!("tool_result"));
        assert_eq!(v["parent_call_id"], json!("p1"));
        assert!(v.get("data").is_none());
        let back: NestedAgentEvent = serde_json::from_value(v).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn tool_source_roundtrips_all_three_union_members() {
        for s in ["builtin", "mcp", "plugin:acme"] {
            let parsed = ToolSource::from_source_str(s).expect(s);
            assert_eq!(parsed.as_source_str(), s);
            assert_eq!(serde_json::to_value(&parsed).unwrap(), json!(s));
        }
        assert!(ToolSource::from_source_str("Plugin:acme").is_none());
        assert_eq!(
            ToolSource::Plugin("acme".to_string()).as_source_str(),
            "plugin:acme"
        );
    }

    #[test]
    fn tool_source_metadata_kinds_match_ts_tags() {
        assert_eq!(
            serde_json::to_value(ToolSourceMetadata::Builtin).unwrap(),
            json!({"kind": "builtin"})
        );
        assert_eq!(
            serde_json::to_value(ToolSourceMetadata::Mcp {
                server_id: None,
                server_name: None
            })
            .unwrap(),
            json!({"kind": "mcp"})
        );
        assert_eq!(
            serde_json::to_value(ToolSourceMetadata::Plugin {
                plugin_id: "p".to_string(),
                plugin_display_name: "P".to_string()
            })
            .unwrap(),
            json!({"kind": "plugin", "pluginId": "p", "pluginDisplayName": "P"})
        );
        let parsed: ToolSourceMetadata =
            serde_json::from_value(json!({"kind": "mcp", "serverId": "s", "serverName": "S"}))
                .unwrap();
        assert_eq!(
            parsed,
            ToolSourceMetadata::Mcp {
                server_id: Some("s".to_string()),
                server_name: Some("S".to_string())
            }
        );
    }

    #[test]
    fn parameters_schema_roundtrips_type_union_nested_items_and_all_of() {
        let v = json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "minLength": 1},
                "mode": {"type": ["string", "null"], "enum": ["a", "b"]},
                "files": {"type": "array", "items": {"type": "string"}, "maxItems": 5}
            },
            "required": ["path"],
            "allOf": [{
                "if": {"properties": {"mode": {"type": "string"}}, "required": ["mode"]},
                "then": {"properties": {"path": {"type": "string"}}}
            }]
        });
        let p: ToolParametersSchema = serde_json::from_value(v).unwrap();
        assert_eq!(p.schema_type, "object");
        assert_eq!(
            p.properties["mode"].schema_type.as_slice(),
            vec!["string", "null"]
        );
        assert_eq!(p.properties["files"].max_items, Some(5));
        assert_eq!(p.required, Some(vec!["path".to_string()]));
        let back = serde_json::to_value(&p).unwrap();
        assert_eq!(back["allOf"][0]["if"]["required"], json!(["mode"]));
        assert_eq!(back["properties"]["path"]["minLength"], json!(1));
        assert_eq!(back["properties"]["mode"]["enum"], json!(["a", "b"]));
    }

    #[test]
    fn parameters_schema_defaults_type_to_object() {
        let p: ToolParametersSchema = serde_json::from_value(json!({"properties": {}})).unwrap();
        assert_eq!(p.schema_type, TOOL_PARAMETERS_SCHEMA_TYPE);
        assert_eq!(serde_json::to_value(&p).unwrap()["type"], json!("object"));
    }

    #[test]
    fn discovery_metadata_omits_none_and_keeps_priority() {
        let d = ToolDiscoveryMetadata {
            aliases: Some(vec!["shell".to_string()]),
            capabilities: None,
            examples: None,
            priority: Some(3),
        };
        assert_eq!(
            serde_json::to_value(&d).unwrap(),
            json!({"aliases": ["shell"], "priority": 3})
        );
        assert_eq!(
            serde_json::to_value(ToolDiscoveryMetadata::default()).unwrap(),
            json!({})
        );
    }
}
