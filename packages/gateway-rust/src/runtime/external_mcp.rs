//! Live gateway-owned MCP connections. A successful handshake is distinct
//! from authority to publish the server's tools.
mod config;
mod legacy;
mod management;
#[cfg(target_os = "linux")]
mod private_header;
#[cfg(target_os = "linux")]
pub(crate) use private_header::header_destination;
mod manifest;
mod wire;

use crate::{
    execution::process_runner::ProcessCancellation,
    routes::auth::AuthState,
    security::consent_executor::{ExecutionOrigin, ToolExecutionContext},
    services::users::UserService,
};
use config::{Config, Document};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use wire::ClientSession;

#[derive(Clone)]
pub(crate) struct Hub(Arc<Inner>);
struct Inner {
    state_dir: PathBuf,
    project: PathBuf,
    auth: AuthState,
    servers: Mutex<BTreeMap<String, Arc<Connection>>>,
    changes: Arc<tokio::sync::Mutex<()>>,
    runtime: std::sync::OnceLock<tokio::runtime::Handle>,
    closed: ProcessCancellation,
}
struct Connection {
    raw: Value,
    config: Config,
    session: Arc<ClientSession>,
    manifest: manifest::Manifest,
}
impl Connection {
    fn approved(&self) -> bool {
        self.session.ready()
            && self.config.approved_tool_digest.as_deref() == Some(&self.manifest.digest)
    }
    fn status(&self) -> Value {
        let count = self.manifest.rows.len();
        let approved = self.approved();
        json!({"id":self.config.id,"name":self.config.display_name(),"status":"connected",
            "toolCount":count,"publishedToolCount":if approved{count}else{0},
            "reviewRequired":count>0 && !approved,
            "connectedAt":chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis,true)})
    }
}
#[derive(Clone)]
pub(crate) struct BoundTool {
    hub: Hub,
    peer: Arc<Connection>,
    name: String,
    pub definition: Value,
}
impl Hub {
    pub fn new(state_dir: PathBuf, project: PathBuf, auth: AuthState) -> Self {
        Self(Arc::new(Inner {
            state_dir,
            project,
            auth,
            servers: Mutex::default(),
            changes: Default::default(),
            runtime: Default::default(),
            closed: Default::default(),
        }))
    }

    async fn connect(&self, row: Value, config: Config, private: bool) -> Option<Arc<Connection>> {
        let project = &self.0.project;
        // A checkout can contain arbitrary files. Only private gateway
        // configuration outside the project can start a process at boot.
        let trusted_stdio = config.transport == "stdio"
            && private
            && self
                .0
                .state_dir
                .canonicalize()
                .ok()
                .zip(project.canonicalize().ok())
                .is_some_and(|(dir, root)| !dir.starts_with(root));
        let session = ClientSession::connect(&config, project, true, trusted_stdio).await?;
        let manifest = session.manifest().await?;
        if config.contains_credential(&json!(manifest.rows).to_string()) {
            return None;
        }
        Some(Arc::new(Connection {
            raw: row,
            config,
            session: Arc::new(session),
            manifest,
        }))
    }

    async fn attach(&self, row: &Value, document: &Document) -> Option<Value> {
        let config = Config::from_row(row)?;
        if !document.current(row) {
            return None;
        }
        let mut status = json!({"id":config.id,"name":config.display_name(),"toolCount":0});
        if !matches!(
            config.transport.as_str(),
            "http" | "streamable-http" | "stdio" | "sse"
        ) {
            status["status"] = json!("skipped");
            return Some(status);
        }
        let peer = tokio::time::timeout(
            Duration::from_secs(10),
            self.connect(row.clone(), config, document.private),
        )
        .await
        .ok()
        .flatten();
        if self.0.closed.is_cancelled() {
            return None;
        }
        if let Some(peer) = peer {
            status = peer.status();
            if let Some(previous) = self
                .0
                .servers
                .lock()
                .ok()?
                .insert(peer.config.id.clone(), peer)
            {
                previous.session.revoke()
            }
        } else {
            // SDK errors can include URLs or server-supplied response bodies.
            status["status"] = json!("error");
            status["error"] = json!("Could not establish a trusted MCP connection");
        }
        Some(status)
    }

    pub async fn bootstrap(&self, stop: ProcessCancellation) {
        let _ = self.0.runtime.set(tokio::runtime::Handle::current());
        let sweep = async {
            let _guard = self.0.changes.lock().await;
            let Some(document) = Document::read(self.0.state_dir.clone()).await else {
                return;
            };
            if document.rows().is_empty() {
                return;
            }
            let attempts = document
                .rows()
                .iter()
                .take(32)
                .map(|row| self.attach(row, &document))
                .collect::<Vec<_>>();
            let states = stream::iter(attempts).buffered(4).collect::<Vec<_>>().await;
            config::publish_status(
                self.0.state_dir.clone(),
                states.into_iter().flatten().collect(),
            )
            .await;
        };
        tokio::select! {biased;
            _=stop.wait_cancelled()=>self.close(),
            ()=sweep=>{}
        }
    }

    pub fn close(&self) {
        self.0.closed.cancel();
        if let Ok(mut servers) = self.0.servers.lock() {
            for (_, server) in std::mem::take(&mut *servers) {
                server.session.revoke();
            }
        }
    }

    pub(crate) fn has_servers(&self) -> bool {
        self.0
            .servers
            .lock()
            .is_ok_and(|servers| !servers.is_empty())
    }

    pub(crate) fn manager_if_owner(&self, is_owner: bool) -> Option<Self> {
        (!self.0.closed.is_cancelled() && is_owner).then(|| self.clone())
    }

    async fn owner(&self, user: &str) -> bool {
        if self.0.closed.is_cancelled() {
            return false;
        }
        let user = user.to_owned();
        self.0
            .auth
            .with_read_database(move |db| Ok(UserService::new(db).is_owner(&user)?))
            .await
            .unwrap_or(false)
    }

    pub async fn tools(&self, user: &str) -> Vec<BoundTool> {
        if self
            .0
            .servers
            .lock()
            .map_or(true, |servers| servers.is_empty())
            || !self.owner(user).await
        {
            return Vec::new();
        }
        let Some(document) = Document::read(self.0.state_dir.clone()).await else {
            return Vec::new();
        };
        let mut tools = Vec::new();
        let Ok(servers) = self.0.servers.lock() else {
            return tools;
        };
        for peer in servers.values() {
            if !peer.approved()
                || !document.current(&peer.raw)
                || (peer.config.transport == "stdio" && !document.private)
            {
                continue;
            }
            for row in &peer.manifest.rows {
                tools.push(BoundTool {
                    hub: self.clone(),
                    peer: peer.clone(),
                    name: row["name"].as_str().unwrap_or_default().into(),
                    definition: manifest::definition(&peer.config.id, row),
                });
            }
        }
        // OpenAI-compatible clients flatten separators. Never allow two
        // reviewed names to alias each other on that wire.
        let mut seen = Self::management_definitions()
            .into_iter()
            .map(|definition| {
                definition["name"]
                    .as_str()
                    .unwrap_or_default()
                    .replace('.', "_")
            })
            .collect::<HashSet<_>>();
        let mut ambiguous = HashSet::new();
        for tool in &tools {
            let alias = tool.alias();
            if !seen.insert(alias.clone()) {
                ambiguous.insert(alias);
            }
        }
        tools.retain(|tool| !ambiguous.contains(&tool.alias()));
        tools
    }
}
impl BoundTool {
    fn alias(&self) -> String {
        self.definition["name"]
            .as_str()
            .unwrap_or_default()
            .replace(['.', '-'], "_")
            .to_ascii_lowercase()
    }

    async fn authorized(&self, ctx: &ToolExecutionContext) -> bool {
        if !matches!(
            ctx.origin,
            ExecutionOrigin::Agent | ExecutionOrigin::Mcp | ExecutionOrigin::User
        ) || ctx.cancellation.is_cancelled()
            || !self.peer.approved()
        {
            return false;
        }
        let name = self.definition["name"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let inner = &self.hub.0;
        let owner = ctx.user_id.clone();
        let allowed = inner
            .auth
            .with_database(move |db| {
                let users = UserService::new(db);
                if !users.is_owner(&owner)? {
                    return Ok(false);
                }
                let disabled = users
                    .get_settings(&owner)?
                    .disabled_tools
                    .into_iter()
                    .collect();
                Ok(!crate::tools::tool_names::is_tool_disabled(
                    &name, &disabled,
                ))
            })
            .await
            .unwrap_or(false);
        if !allowed
            || super::chat_tools::session_effect_authority(
                inner.auth.clone(),
                inner.project.clone(),
            )(ctx)
            .await
            .is_err()
        {
            return false;
        }
        let Some(document) = Document::read(inner.state_dir.clone()).await else {
            return false;
        };
        document.current(&self.peer.raw)
            && (self.peer.config.transport != "stdio" || document.private)
            && self.peer.approved()
            && inner.servers.lock().is_ok_and(|peers| {
                peers
                    .get(&self.peer.config.id)
                    .is_some_and(|current| Arc::ptr_eq(current, &self.peer))
            })
    }

    pub async fn execute(&self, input: Value, ctx: &ToolExecutionContext) -> Value {
        let attempt = async {
            if !self.authorized(ctx).await {
                return None;
            }
            // A server can change its definitions without sending a notification.
            let current = self.peer.session.manifest().await?;
            if current.digest != self.peer.manifest.digest {
                self.peer.session.revoke();
                return Some(
                    json!({"ok":false,"message":"MCP tool definitions changed. Review them before use."}),
                );
            }
            if !self.authorized(ctx).await || ctx.cancellation.is_cancelled() {
                return None;
            }
            let result = self.peer.session.call(&self.name, input).await?;
            if self.peer.config.contains_credential(&result.to_string())
                || !self.authorized(ctx).await
            {
                return None;
            }
            Some(result)
        };
        tokio::select! {biased;
            _=ctx.cancellation.wait_cancelled()=>json!({"ok":false,"message":"MCP call cancelled"}),
            outcome=tokio::time::timeout(Duration::from_secs(60),attempt)=>outcome.ok().flatten()
                .unwrap_or_else(||json!({"ok":false,"message":"MCP call unavailable. Check the connection and tool review."})),
        }
    }
}
