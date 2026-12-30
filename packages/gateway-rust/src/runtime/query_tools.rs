//! Tool adapters share the composed graph service and the authenticated
//! owner's settings. Never take a project root or owner from tool input.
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
    devices: Option<(Arc<super::node_ws::ComposedNodes>, DesktopHub)>,
}

pub(super) const RESOURCE_WORKER: &str = "resource.worker";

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
    let mut targets = computer_tools::definition(COMPUTER_TARGETS).clone();
    targets["description"] = json!(
        "List your connected desktop nodes and nodeId for remote terminal commands. terminalGranted reports terminal permission. available describes keyboard and mouse support only."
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
        }
    }

    pub(crate) fn with_devices(
        mut self,
        nodes: Arc<super::node_ws::ComposedNodes>,
        hub: DesktopHub,
    ) -> Self {
        self.devices = Some((nodes, hub));
        self
    }
    pub(crate) fn workflow(&self, repository: Option<PathBuf>) -> Self {
        Self {
            graph: self.graph.clone(),
            repository,
            devices: None,
        }
    }

    pub(super) fn web_reviewer(&self) -> crate::security::consent_executor::ActionReviewer {
        web::reviewer(self.graph.auth.worker())
    }

    pub(super) fn register(self, registry: &mut ToolRegistry<RegistryAuthority>) {
        for definition in definitions() {
            if (definition["name"] == RESOURCE_WORKER || definition["name"] == COMPUTER_TARGETS)
                && self.devices.is_none()
            {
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
                            value=service.execute(name,input,exec)=>value,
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
                "No paired desktops are connected."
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
