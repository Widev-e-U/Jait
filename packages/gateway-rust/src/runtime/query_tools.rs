//! Tool adapters share the composed graph service and the authenticated
//! owner's settings. Never take a project root or owner from tool input.
#[cfg(test)]
mod tests;
pub(crate) mod web;

use crate::{
    routes::code_graph::{CodeGraphRoutes, repository_id},
    security::consent_executor::{ExecutionOrigin, ToolExecutionContext},
    tools::{
        browser_tools,
        code_graph::{self, CodeGraphTools, GraphToolContext},
        computer_tools::{self, COMPUTER_TARGETS},
        core_io::{HostError, HostPort},
        registry::{RegistryResult, ToolRegistry},
        registry_authority::RegistryAuthority,
    },
};
use serde_json::{Value, json};
use std::{path::PathBuf, rc::Rc, sync::Arc};

type DesktopHub = std::sync::Weak<std::sync::Mutex<Option<Arc<crate::ws::WsHub>>>>;

#[derive(Clone)]
pub(crate) struct QueryTools {
    graph: CodeGraphRoutes,
    repository: Option<PathBuf>,
    machines: Option<crate::services::network_inventory::MachineInventory>,
    skills: Option<super::skills_mount::TurnSkills>,
    devices: Option<(Arc<super::node_ws::ComposedNodes>, DesktopHub)>,
    pub(super) managed_machines: Option<super::machines::Machines>,
}

pub(super) const RESOURCE_WORKER: &str = "resource.worker";
pub(super) use crate::tools::tool_names::{MACHINES, PERSONAL_QUERIES, is_personal_query};

pub(super) fn definitions() -> Vec<Value> {
    let mut list = code_graph::metadata()
        .as_array()
        .expect("graph definitions")
        .clone();
    for name in ["web.fetch", "web.search"] {
        let mut def = browser_tools::metadata(name)
            .expect("web definition")
            .clone();
        if name == "web.fetch" {
            def["parameters"]["properties"]
                .as_object_mut()
                .unwrap()
                .remove("ignoreTlsErrors");
            def["description"] = json!(
                "Fetch an HTTP or HTTPS resource with a bounded response. Private addresses, authentication headers and unverified TLS are refused."
            );
        } else {
            def["parameters"]["properties"]["provider"]["description"] = json!(
                "Search with an owner-configured provider. Use auto, openai, brave, perplexity, grok, gemini or kimi."
            );
        }
        list.push(def);
    }
    for skill in crate::tools::skill_discovery::metadata()
        .as_array()
        .expect("skill discovery tools")
    {
        let mut definition = skill.clone();
        definition["category"] = json!("skills");
        list.push(definition);
    }
    list.push(json!({
        "name":MACHINES, "displayName":"Known machines", "page":"network",
        "description":"List known machines, paired devices, servers and dated SSH evidence for this user. Read local records before considering remote access or Wake-on-LAN. No scan or connection. Follow nextOffset until null.",
        "discovery":{"aliases":[
            "my machines computers PCs servers hosts network devices NAS", "which machines can you access",
            "SSH Tailscale private network", "Wake on LAN WoL",
            "meine Server Computer Maschinen Rechner Geräte Netzwerk erreichen Zugriff aufwecken"
        ]},
        "tier":"standard", "source":"builtin","category":"network", "risk":"low", "defaultConsentLevel":"none",
        "parameters":{"type":"object","additionalProperties":false,"properties":{
            "offset":{"type":"integer","minimum":0,"description":"Use the preceding nextOffset."},
            "limit":{"type":"integer","minimum":1,"maximum":25,"description":"Maximum number of records, default 15."}
        }}
    }));
    let mut targets = computer_tools::definition(COMPUTER_TARGETS).clone();
    targets["description"] = json!(
        "List only connected paired desktops and nodeId for remote terminal commands. Other known hosts are outside this result. terminalGranted reports terminal permission. available describes keyboard and mouse support only."
    );
    list.push(targets);
    list.push(json!({
        "name": RESOURCE_WORKER,
        "displayName": "PC Resource Worker",
        "description": "List paired Windows PC resource workers and their current sharing and terminal permissions.",
        "tier": "standard",
        "category": "terminal",
        "source": "builtin",
        "risk": "high",
        "defaultConsentLevel": "once",
        "parameters": {
            "type": "object",
            "properties": {"action": {"type": "string", "enum": ["list"]}},
            "required": ["action"],
        },
    }));
    list.extend(super::machines::tools::definitions());
    list
}

fn fail(message: &str) -> RegistryResult {
    super::chat_tools::rendered_result(json!({"ok":false,"message":message}))
}

impl QueryTools {
    pub(crate) fn new(graph: CodeGraphRoutes) -> Self {
        Self {
            graph,
            repository: None,
            devices: None,
            managed_machines: None,
            machines: None,
            skills: None,
        }
    }

    pub(crate) fn with_managed_machines(mut self, machines: super::machines::Machines) -> Self {
        self.managed_machines = Some(machines);
        self
    }
    pub(crate) fn with_devices(
        mut self,
        nodes: Arc<super::node_ws::ComposedNodes>,
        hub: DesktopHub,
    ) -> Self {
        self.devices = Some((nodes, hub));
        self
    }
    pub(super) fn with_discovery(
        mut self,
        machines: crate::services::network_inventory::MachineInventory,
        skills: Option<super::skills_mount::TurnSkills>,
    ) -> Self {
        self.machines = Some(machines);
        self.skills = skills;
        self
    }

    pub(crate) fn workflow(&self, repository: Option<PathBuf>) -> Self {
        Self {
            repository,
            ..Self::new(self.graph.clone())
        }
    }

    /// Apply the same binding check to the initial menu and the live registry.
    pub(super) fn supports(&self, definition: &Value) -> bool {
        match definition["name"].as_str().unwrap_or_default() {
            RESOURCE_WORKER | COMPUTER_TARGETS => self.devices.is_some(),
            MACHINES => self.machines.is_some(),
            name if super::machines::tools::NAMES.contains(&name) => {
                self.managed_machines.is_some()
            }
            "skills.search" | "skills.read" => self.skills.is_some(),
            _ => true,
        }
    }

    pub(super) fn web_reviewer(&self) -> crate::security::consent_executor::ActionReviewer {
        web::reviewer(self.graph.auth.worker())
    }

    pub(super) fn register(self, registry: &mut ToolRegistry<RegistryAuthority>, worker: bool) {
        for definition in definitions() {
            if !self.supports(&definition) {
                continue;
            }
            let service = self.clone();
            registry.register(
                definition,
                Rc::new(move |def, input, ctx| {
                    let service = service.clone();
                    let input = input.value();
                    let name = def["name"].as_str().unwrap_or_default();
                    let exec = ctx.capabilities.execution();
                    Box::pin(async move {
                        let answer = tokio::select! {
                            biased;
                            _=exec.cancellation.wait_cancelled()=>fail("Request cancelled."),
                            value=service.execute(name,input,exec,worker)=>value,
                        };
                        Ok(answer)
                    })
                }),
            );
        }
    }

    async fn execute(
        &self,
        name: &str,
        input: Value,
        ctx: &ToolExecutionContext,
        worker: bool,
    ) -> RegistryResult {
        if ctx.user_id.is_empty()
            || ctx.session_id.is_empty()
            || !matches!(
                ctx.origin,
                ExecutionOrigin::User
                    | ExecutionOrigin::Agent
                    | ExecutionOrigin::Mcp
                    | ExecutionOrigin::Workflow
            )
        {
            return fail("An authenticated project or workflow is required.");
        }
        if is_personal_query(name) && ctx.origin == ExecutionOrigin::Workflow {
            return fail("An interactive session is required.");
        }
        if name == MACHINES {
            let Some(machines) = &self.machines else {
                return fail("Machine inventory is unavailable.");
            };
            let Some(fields) = input.as_object() else {
                return fail("Expected an object.");
            };
            if fields
                .keys()
                .any(|key| !matches!(key.as_str(), "offset" | "limit"))
            {
                return fail("Use only offset and limit.");
            }
            let offset = input.get("offset").map_or(Some(0), Value::as_u64);
            let limit = input.get("limit").map_or(Some(15), Value::as_u64);
            let (Some(offset), Some(limit @ 1..=25)) = (offset, limit) else {
                return fail("Use a nonnegative offset and a limit from 1 to 25.");
            };
            let Ok(offset) = usize::try_from(offset) else {
                return fail("Invalid offset.");
            };
            let Ok(data) = machines.page(&ctx.user_id, offset, limit as usize).await else {
                return fail(
                    "Could not read the known machine inventory. No devices were contacted.",
                );
            };
            return super::chat_tools::rendered_result(json!({"ok":true,
                "message":"Known machine records. Current remote access is untested.", "data":data}));
        }
        if matches!(name, "skills.search" | "skills.read") {
            let Some(skills) = &self.skills else {
                return fail("Skill discovery is unavailable.");
            };
            return skills
                .query(&self.graph.auth, ctx, worker, name, input)
                .await
                .map(super::chat_tools::rendered_result)
                .unwrap_or_else(|| {
                    fail("This skill request is unavailable in the current session.")
                });
        }
        if super::machines::tools::NAMES.contains(&name) {
            let Some(service) = &self.managed_machines else {
                return fail("Machine management is unavailable.");
            };
            return match service.query(name, &input, ctx).await {
                Ok(data) => super::chat_tools::rendered_result(data),
                Err(message) => fail(message),
            };
        }
        if name == COMPUTER_TARGETS {
            let Some((_, hub)) = &self.devices else {
                return fail("Desktop discovery is unavailable.");
            };
            if ctx.origin == ExecutionOrigin::Workflow {
                return fail("Desktop discovery requires an interactive session.");
            }
            let Some(hub) = hub.upgrade().and_then(|slot| slot.lock().ok()?.clone()) else {
                return fail("Desktop discovery is unavailable.");
            };
            let Some(targets) = hub.desktop_targets(&ctx.user_id).await else {
                return fail("Could not check connected desktops.");
            };
            let message = if targets.is_empty() {
                "No paired desktops are connected. This does not cover other known machines or SSH hosts."
            } else {
                "Connected desktops. Terminal commands still require the usual access checks."
            };
            return super::chat_tools::rendered_result(json!({
                "ok": true, "message": message, "data": {"targets": targets},
            }));
        }
        if name == RESOURCE_WORKER {
            if ctx.origin == ExecutionOrigin::Workflow || input["action"] != "list" {
                return fail("Only interactive resource worker discovery is available.");
            }
            let Some((directory, _)) = &self.devices else {
                return fail("Resource worker discovery is unavailable.");
            };
            let Ok(nodes) = directory.resource_workers(ctx.user_id.clone()).await else {
                return fail("Could not check connected PC resource workers.");
            };
            let message = if nodes.is_empty() {
                "No compatible PC resource workers are connected."
            } else {
                "Connected PC resource workers."
            };
            return super::chat_tools::rendered_result(json!({
                "ok": true, "message": message, "data": {"nodes": nodes},
            }));
        }
        let workflow = ctx.origin == ExecutionOrigin::Workflow;
        if matches!(name, "web.fetch" | "web.search") {
            return fail("A web request requires its reviewed action.");
        }
        let root = if workflow {
            if !matches!(name, "codegraph.query" | "codegraph.path") {
                return fail("Unavailable to workflow tasks.");
            }
            let Some(root) = &self.repository else {
                return fail("No authorized workflow repository.");
            };
            root
        } else {
            &ctx.project_root
        };
        if !root.is_absolute()
            || !tokio::fs::canonicalize(root)
                .await
                .is_ok_and(|path| path == *root)
        {
            return fail("Project checkout is unavailable.");
        }
        let backend = self.graph.backend.clone();
        let mut repo_id = Value::Null;
        if !workflow {
            let Ok(projects) = backend.list_active_projects(ctx.user_id.clone()).await else {
                return fail("Could not check the active project.");
            };
            let Some(owned) = projects.iter().find(|p| {
                p["rootPath"].as_str() == root.to_str()
                    && (p["nodeId"].is_null() || p["nodeId"] == "" || p["nodeId"] == "gateway")
            }) else {
                return fail("Choose an owned, active project on this gateway.");
            };
            let Some(id) = owned["id"].as_str().map(str::to_owned) else {
                return fail("Missing project.");
            };
            let owner = ctx.user_id.clone();
            let expected = root.clone();
            if !matches!(
                self.graph
                    .auth
                    .with_database(move |db| {
                        use crate::services::projects::{ProjectService, local_execution_allowed};
                        let current = ProjectService::new(db).get(&id, Some(&owner))?;
                        Ok(current.is_some_and(|p| {
                            p.root_path.as_deref() == expected.to_str()
                                && p.status.as_deref() == Some("active")
                        }) && local_execution_allowed(db, &owner, Some(&id))?)
                    })
                    .await,
                Ok(true)
            ) {
                return fail("The active project changed.");
            }
            repo_id = repository_id(owned);
        }
        // Workflow roots come from the lease checked immediately before
        // dispatch. Index lookup is keyed by the original checkout and user,
        // never the private task branch or a path suggested by a worker.
        let port: HostPort<GraphToolContext<()>> = Arc::new({
            let cancel = ctx.cancellation.clone();
            let session = ctx.session_id.clone();
            move |method, params, _| {
                let backend = backend.clone();
                let mut params = params.clone();
                if matches!(method, "query" | "shortestPath") {
                    params["toolSession"] = json!(session);
                }
                if method == "index" {
                    params["repositoryId"] = repo_id.clone();
                }
                let cancel = cancel.clone();
                Box::pin(async move {
                    if cancel.is_cancelled() {
                        return Err(HostError::Error("Cancelled.".into()));
                    }
                    backend.call(method,params,Some(cancel)).await.map_err(|_|HostError::Error("The code graph is unavailable for this project. Check its index status.".into()))
                })
            }
        });
        CodeGraphTools { port }
            .execute(
                name,
                &input,
                &GraphToolContext {
                    fields: json!({"projectRoot":root,"userId":ctx.user_id}),
                    capabilities: (),
                },
            )
            .await
    }
}
