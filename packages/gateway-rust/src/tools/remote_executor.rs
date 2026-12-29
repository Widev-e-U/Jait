//! Remote routing over caller-authorized local/WS capabilities. Node selection
//! does not authorize execution. The local executor retains consent and scope;
//! terminal calls stay on its persistent terminal path with the owning node.
use super::{core_io::HostError, filesystem_resolver::FileSystemResolver};
use crate::{
    execution::command_timeout::TimeoutPolicy, runtime::blocking::BlockingLane,
    services::calendar::js_text, surfaces::filesystem::OutputCallback,
};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
const REMOTE_TOOLS: &[&str] = &[
    "execute",
    "terminal.run",
    "jait.terminal",
    "read",
    "file.read",
    "edit",
    "file.write",
    "file.patch",
    "file.list",
    "file.stat",
    "image.view",
    "search",
    "file.search",
    "os.query",
];
pub(crate) fn supports_target(name: &str) -> bool {
    REMOTE_TOOLS.contains(&name)
}

/// User settings apply to both the short and dotted forms on a device.
pub(crate) fn disabled(name: &str, disabled: &std::collections::HashSet<String>) -> bool {
    let aliases: &[&str] = match name {
        "read" | "file.read" => &["read", "file.read"],
        "edit" | "file.write" => &["edit", "file.write"],
        "file.search" | "search" => &["search", "file.search"],
        "terminal.run" | "execute" | "jait.terminal" => {
            &["terminal.run", "execute", "jait.terminal"]
        }
        _ => return super::tool_names::is_tool_disabled(name, disabled),
    };
    aliases
        .iter()
        .any(|alias| super::tool_names::is_tool_disabled(alias, disabled))
}

pub(crate) fn terminal(name: &str) -> bool {
    matches!(name, "execute" | "terminal.run" | "jait.terminal")
}

/// Even an invalid or null SSH selector must never silently become a plain
/// terminal on the machine that happens to own the current project.
pub fn has_ssh_target(input: &Value) -> bool {
    input.get("ssh").is_some()
}
pub(crate) const CONFLICTING_TARGETS: &str =
    "ssh cannot be combined with nodeId; choose one execution target";

/// Aliases that mean "run on the gateway machine that hosts this process".
const LOCAL_NODE_ALIASES: &[&str] = &["gateway", "local", "this"];
/// Resolve an explicit per-call device target from `nodeId`.
///
/// A chat belongs to one project, but a single call may still be aimed at a
/// different connected device. Gateway-only tools are rejected instead of being
/// silently executed locally, so a typo cannot look like a successful remote run.
/// Returning node selection here grants no authority: the caller still passes the
/// resolved id through the same node-permission check as a session binding.
pub fn resolve_call_node_target(tool: &str, input: &Value) -> Value {
    // project.move uses nodeId as its destination, not as an execution target.
    if tool == "project.move" {
        return json!({"nodeId": Value::Null, "forcesLocal": false, "input": input});
    }
    let requested = input
        .get("nodeId")
        .and_then(Value::as_str)
        .map(crate::text::js_trim)
        .filter(|id| !id.is_empty());
    let Some(node_id) = requested else {
        return json!({"nodeId": Value::Null, "forcesLocal": false, "input": input});
    };
    if has_ssh_target(input) {
        return json!({"nodeId":Value::Null,"forcesLocal":false,"input":input,"error":CONFLICTING_TARGETS});
    }
    let mut rest = input.clone();
    if let Some(object) = rest.as_object_mut() {
        object.remove("nodeId");
    }
    let lower = node_id.to_lowercase();
    if LOCAL_NODE_ALIASES.contains(&lower.as_str()) {
        return json!({"nodeId": Value::Null, "forcesLocal": true, "input": rest});
    }
    if !supports_target(tool) {
        return json!({
            "nodeId": Value::Null,
            "forcesLocal": false,
            "input": rest,
            "error": format!(
                "Tool '{tool}' cannot run on another device. Only terminal and filesystem tools accept a nodeId target."
            ),
        });
    }
    json!({"nodeId": node_id, "forcesLocal": false, "input": rest})
}
pub fn proxy_timeout_ms(name: &str, input: &Value, policy: &TimeoutPolicy) -> f64 {
    if terminal(name) && input["isBackground"] != true {
        policy.resolve(input.get("timeout")).milliseconds + 30_000.0
    } else {
        120_000.0
    }
}
#[derive(Clone, Debug)]
pub struct FsNode {
    pub id: String,
    pub platform: Option<String>,
    pub is_gateway: bool,
}
#[derive(Clone)]
pub struct RemoteContext {
    pub data: Value,
    pub on_output_chunk: Option<OutputCallback>,
}
pub type LocalExecutor = Arc<
    dyn for<'a> Fn(
            &'a str,
            &'a Value,
            &'a RemoteContext,
            Option<&'a Value>,
        ) -> BoxFuture<'a, Result<Value, HostError>>
        + Send
        + Sync,
>;
pub trait RemoteControlPlane: Send + Sync {
    fn find_node(&self, id: &str) -> Result<bool, HostError>;
    fn fs_nodes(&self) -> Result<Vec<FsNode>, HostError>;
    fn proxy<'a>(
        &'a self,
        node: &'a str,
        tool: &'a str,
        input: &'a Value,
        options: Value,
        on_output_chunk: Option<OutputCallback>,
    ) -> BoxFuture<'a, Result<Value, HostError>>;
}
/// Terminal tools keep an explicit project binding even when the node is disconnected,
/// so the executor reports that the command could not run on the project's machine.
pub async fn resolve_remote_node_for_session(
    ws: &dyn RemoteControlPlane,
    project_path: Option<&str>,
    project_node_id: Option<&str>,
    tool: Option<&str>,
    lane: &BlockingLane,
) -> Result<Option<String>, HostError> {
    if let Some(id) = project_node_id.filter(|s| !s.is_empty())
        && tool.is_some_and(terminal)
    {
        return Ok((id != "gateway").then(|| id.into()));
    }
    if let Some(id) = project_node_id.filter(|s| !s.is_empty() && *s != "gateway")
        && ws.find_node(id)?
    {
        return Ok(Some(id.into()));
    }
    let Some(path) = project_path.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let owned = path.to_owned();
    if lane
        .run(move || Path::new(&owned).exists())
        .await
        .map_err(|e| HostError::Error(e.to_string()))?
    {
        return Ok(None);
    }
    let bytes = path.as_bytes();
    let windows = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    Ok(ws
        .fs_nodes()?
        .into_iter()
        .find(|n| !n.is_gateway && (!windows || n.platform.as_deref() == Some("windows")))
        .map(|n| n.id))
}
pub struct RemoteToolExecutor {
    ws: Arc<dyn RemoteControlPlane>,
    local: LocalExecutor,
    node: Option<String>,
    resolver: FileSystemResolver,
    policy: TimeoutPolicy,
}
pub fn create_remote_tool_executor(
    ws: Arc<dyn RemoteControlPlane>,
    local: LocalExecutor,
    node: Option<String>,
    resolver: FileSystemResolver,
    policy: TimeoutPolicy,
) -> RemoteToolExecutor {
    RemoteToolExecutor {
        ws,
        local,
        node,
        resolver,
        policy,
    }
}
impl RemoteToolExecutor {
    pub async fn execute(
        &self,
        tool: &str,
        input: &Value,
        context: &RemoteContext,
        options: Option<&Value>,
    ) -> Result<Value, HostError> {
        // The authorized gateway handler owns SSH, even for a paired project.
        // Leave the original context intact for the caller's next operation.
        if terminal(tool) && has_ssh_target(input) {
            let mut local = context.clone();
            if let Some(fields) = local.data.as_object_mut() {
                fields.remove("executionNodeId");
            }
            return (self.local)(tool, input, &local, options).await;
        }
        let Some(node) = self
            .node
            .as_deref()
            .filter(|s| !s.is_empty() && REMOTE_TOOLS.contains(&tool))
        else {
            return (self.local)(tool, input, context, options).await;
        };
        if context.data["projectScopedRead"] == true {
            return Ok(json!({
                "ok": false,
                "message": "Unattended project reads require a filesystem that enforces the project boundary."
            }));
        }
        if terminal(tool) {
            if !self.ws.find_node(node)? {
                return Ok(
                    json!({"ok":false,"message":format!("Project node {node} is disconnected; terminal command was not run")}),
                );
            }
            let mut context = context.clone();
            context.data["executionNodeId"] = json!(node);
            return (self.local)(tool, input, &context, options).await;
        }
        if matches!(tool, "read" | "file.read")
            && let Some(path) = input["path"].as_str()
            && self
                .resolver
                .is_gateway_local_path_outside_project(path, context.data["projectRoot"].as_str())
                .await
                .map_err(HostError::Error)?
        {
            return (self.local)(tool, input, context, options).await;
        }
        if !self.ws.find_node(node)? {
            return (self.local)(tool, input, context, options).await;
        }
        let mut proxy_options = json!({"timeoutMs":serde_json::from_str::<Value>(ryu_js::Buffer::new().format(proxy_timeout_ms(tool,input,&self.policy))).expect("finite proxy timeout")});
        for key in ["sessionId", "projectRoot"] {
            if let Some(v) = context.data.get(key) {
                proxy_options[key] = v.clone();
            }
        }
        // Every terminal alias returned above. The reference's legacy one-shot
        // background-registration branch is therefore unreachable for this allow-list.
        match self
            .ws
            .proxy(
                node,
                tool,
                input,
                proxy_options,
                context.on_output_chunk.clone(),
            )
            .await
        {
            Ok(v) => Ok(v),
            Err(error) => Ok(
                json!({"ok":false,"message":format!("Remote execution failed: {}",match error{HostError::Error(s)=>s,HostError::Thrown(v)=>js_text(&v)})}),
            ),
        }
    }
}
