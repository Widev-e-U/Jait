//! Bind management to one authenticated interactive caller. The consent
//! executor owns prompts and cancellation. The hub owns long-lived sessions.
use super::{Config, Connection, Document, Hub, config, manifest, wire};
use crate::{
    security::consent_executor::{
        ActionReviewer, ExecutionOrigin, ReviewedAction, ToolExecutionContext, ToolResult,
    },
    services::users::UserService,
};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};

const REVIEW: &str = "mcp.review_tools";
const ADD: &str = "mcp.add_server";

fn refused(message: &str) -> ToolResult {
    ToolResult::message(false, message)
}
fn changed() -> ToolResult {
    refused("MCP configuration changed during review. Review it again.")
}
fn unavailable() -> ToolResult {
    refused("Could not load the current MCP definitions.")
}

fn slug(name: &str) -> Option<String> {
    let mut id = String::new();
    let mut separator = false;
    for ch in name.to_lowercase().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            if separator {
                id.push('-');
            }
            id.push(ch);
            separator = false;
        } else {
            separator = true;
        }
    }
    let id = id.trim_matches('-');
    manifest::valid_id(id).then(|| id.to_owned())
}

fn selected<'a>(doc: &'a Document, id: &str) -> Option<&'a Value> {
    doc.rows()
        .iter()
        .find(|row| row["id"] == id)
        .filter(|r| doc.current(r))
}

fn checked_name(input: &Value) -> Option<(&str, String)> {
    let name = input["name"].as_str()?.trim();
    if name.len() > 128 || name.chars().any(char::is_control) {
        return None;
    }
    Some((name, slug(name)?))
}

fn public_preview(row: &Value, replaces: bool) -> Value {
    let mut result = json!({"serverId":row["id"],"name":row["name"],"transport":row["transport"],"replace":replaces});
    for key in ["url", "command", "args", "cwd"] {
        if let Some(value) = row.get(key) {
            result[key] = value.clone();
        }
    }
    for key in ["headers", "env"] {
        if let Some(map) = row[key].as_object() {
            result[key] = json!(map.keys().collect::<Vec<_>>());
        }
    }
    result
}

enum Action {
    Review {
        peer: Arc<Connection>,
        digest: String,
    },
    Add {
        row: Value,
        previous: Option<Value>,
    },
}

impl Hub {
    pub(crate) async fn manager(&self, user: &str) -> Option<Self> {
        self.owner(user).await.then(|| self.clone())
    }

    pub(crate) fn management_definitions() -> [Value; 2] {
        let mut add = json!({
            "name":ADD,"description":"Save or replace an MCP server and connect it. Review definitions with mcp.review_tools before using them. Keep credentials out of chat and regular tool arguments.",
            "parameters":{"type":"object","properties":{
                "name":{"type":"string"},"transport":{"type":"string","enum":["http","stdio"]},
                "url":{"type":"string"},"command":{"type":"string"},"args":{"type":"array","items":{"type":"string"}},
                "cwd":{"type":"string"},"env":{"type":"object","additionalProperties":{"type":"string"}},
                "headers":{"type":"object","additionalProperties":{"type":"string"}}
            },"required":["name","transport"],"additionalProperties":false},
            "discovery":{"aliases":["add mcp server","register mcp server","connect mcp","mcp.add"]}
        });
        let mut review = json!({
            "name":REVIEW,"description":"Ask the owner to review a configured MCP server's live tool definitions before publishing them.",
            "parameters":{"type":"object","properties":{"serverId":{"type":"string"}},"required":["serverId"],"additionalProperties":false}
        });
        for definition in [&mut add, &mut review] {
            definition["category"] = json!("gateway");
            definition["tier"] = json!("standard");
            definition["source"] = json!("builtin");
            definition["risk"] = json!("high");
            definition["defaultConsentLevel"] = json!("dangerous");
        }
        [add, review]
    }

    pub(crate) fn reviewer(self) -> ActionReviewer {
        Arc::new(move |name, input, ctx| {
            let hub = self.clone();
            Box::pin(async move {
                tokio::select! {biased;
                    ()=hub.0.closed.wait_cancelled()=>Err(unavailable()),
                    result=tokio::time::timeout(Duration::from_secs(20),hub.prepare(name,input,ctx))=>result.unwrap_or_else(|_|Err(unavailable())),
                }
            })
        })
    }

    async fn authorized_manager(&self, name: &str, ctx: &ToolExecutionContext) -> bool {
        if self.0.closed.is_cancelled()
            || ctx.cancellation.is_cancelled()
            || !matches!(ctx.origin, ExecutionOrigin::Agent | ExecutionOrigin::User)
            || ctx.session_id.starts_with("channel:")
        {
            return false;
        }
        let owner = ctx.user_id.clone();
        let tool = name.to_owned();
        let allowed = self
            .0
            .auth
            .with_database(move |db| {
                let service = UserService::new(db);
                if !service.is_owner(&owner)? {
                    return Ok(false);
                }
                let disabled = service
                    .get_settings(&owner)?
                    .disabled_tools
                    .into_iter()
                    .collect();
                Ok(!crate::tools::tool_names::is_tool_disabled(
                    &tool, &disabled,
                ))
            })
            .await
            .unwrap_or(false);
        allowed
            && super::super::chat_tools::session_effect_authority(
                self.0.auth.clone(),
                self.0.project.clone(),
            )(ctx)
            .await
            .is_ok()
    }

    // Only the application runtime can own transports that survive this turn.
    // Dropping the JoinSet also aborts an abandoned connection attempt.
    async fn fresh(&self, row: Value, private: bool) -> Option<Arc<Connection>> {
        let config = Config::from_row(&row)?;
        let hub = self.clone();
        let mut tasks = tokio::task::JoinSet::new();
        tasks.spawn_on(
            async move { hub.connect(row, config, private).await },
            self.0.runtime.get()?,
        );
        tokio::time::timeout(Duration::from_secs(10), tasks.join_next())
            .await
            .ok()??
            .ok()?
    }

    fn peer(&self, id: &str) -> Option<Arc<Connection>> {
        self.0.servers.lock().ok()?.get(id).cloned()
    }

    fn replace(&self, id: &str, peer: Option<Arc<Connection>>) -> Option<()> {
        let mut servers = self.0.servers.lock().ok()?;
        if self.0.closed.is_cancelled() {
            return None;
        }
        if let Some(old) = servers.remove(id)
            && !peer
                .as_ref()
                .is_some_and(|p| Arc::ptr_eq(&p.session, &old.session))
        {
            old.session.revoke()
        }
        if let Some(peer) = peer {
            servers.insert(id.to_owned(), peer);
        }
        Some(())
    }

    async fn update_status(&self, doc: &Document) {
        let rows=doc.rows().iter().take(32).filter_map(|row|{
            let config=Config::from_row(row)?;
            if !doc.current(row){return None}
            if let Some(peer)=self.peer(&config.id).filter(|p|p.raw==*row && p.session.ready()){
                return Some(peer.status());
            }
            Some(json!({"id":config.id,"name":config.display_name(),"status":"error","toolCount":0,"publishedToolCount":0}))
        }).collect();
        config::publish_status(self.0.state_dir.clone(), rows).await;
    }

    async fn prepare(
        &self,
        name: &str,
        input: &Value,
        ctx: &ToolExecutionContext,
    ) -> Result<ReviewedAction, ToolResult> {
        let _guard = self.0.changes.lock().await;
        if !self.authorized_manager(name, ctx).await {
            return Err(refused("An interactive owner session is required."));
        }
        let doc = Document::read(self.0.state_dir.clone())
            .await
            .ok_or_else(changed)?;
        let (action, summary, preview) = match name {
            REVIEW => {
                let id = input["serverId"]
                    .as_str()
                    .filter(|s| manifest::valid_id(s))
                    .ok_or_else(|| refused("A configured server ID is required."))?;
                let row = selected(&doc, id)
                    .ok_or_else(|| refused("MCP server is missing or disabled."))?;
                let peer = match self
                    .peer(id)
                    .filter(|peer| peer.raw == *row && peer.session.ready())
                {
                    Some(peer) => peer,
                    None => {
                        let next = self
                            .fresh(row.clone(), doc.private)
                            .await
                            .ok_or_else(unavailable)?;
                        if !Document::read(self.0.state_dir.clone())
                            .await
                            .is_some_and(|d| d.current(row) && d.private == doc.private)
                        {
                            return Err(changed());
                        }
                        self.replace(id, Some(next.clone()))
                            .ok_or_else(unavailable)?;
                        next
                    }
                };
                if peer.config.transport == "stdio" && !doc.private {
                    return Err(changed());
                }
                let manifest = peer.session.manifest().await.ok_or_else(unavailable)?;
                if peer
                    .config
                    .contains_credential(&json!(manifest.rows).to_string())
                {
                    return Err(unavailable());
                }
                if peer.approved() && peer.manifest.digest == manifest.digest {
                    return Err(ToolResult::message(
                        true,
                        "The current MCP definitions are already available.",
                    ));
                }
                let preview =
                    json!({"serverId":id,"digest":manifest.digest,"definitions":manifest.rows});
                let summary = format!("Review {} tool definition(s) for {id}", manifest.rows.len());
                (
                    Action::Review {
                        peer,
                        digest: manifest.digest,
                    },
                    summary,
                    preview,
                )
            }
            ADD => {
                let row = self.registration(input, &doc, ctx).await?;
                let id = row["id"].as_str().ok_or_else(changed)?;
                let previous = selected(&doc, id).cloned();
                if previous.is_none()
                    && (doc.rows().len() >= 32 || doc.rows().iter().any(|r| r["id"] == id))
                {
                    return Err(refused("Server limit reached or ambiguous MCP server ID."));
                }
                let preview = public_preview(&row, previous.is_some());
                let verb = if previous.is_some() { "Replace" } else { "Add" };
                let summary = if row["transport"] == "stdio" {
                    format!("{verb} MCP server {id} and run the listed command now and on startup")
                } else {
                    format!("{verb} MCP server {id} and connect to the listed URL")
                };
                (Action::Add { row, previous }, summary, preview)
            }
            _ => return Err(unavailable()),
        };
        let hub = self.clone();
        let action = Arc::new(action);
        let effect: crate::security::consent_executor::ToolDelegate = Arc::new(
            move |name, _, ctx, _permit| {
                let hub = hub.clone();
                let action = action.clone();
                Box::pin(async move {
                    let result = tokio::select! {biased;
                        ()=hub.0.closed.wait_cancelled()=>unavailable(),
                        ()=ctx.cancellation.wait_cancelled()=>refused("Cancelled"),
                        result=tokio::time::timeout(Duration::from_secs(25),hub.apply(name,&action,ctx))=>result.unwrap_or_else(|_|Err(unavailable())).unwrap_or_else(|r|r)
                    };
                    Ok(result)
                })
            },
        );
        Ok(ReviewedAction {
            summary,
            preview: preview.as_object().cloned().unwrap_or_default(),
            effect,
        })
    }

    async fn apply(
        &self,
        name: &str,
        action: &Action,
        ctx: &ToolExecutionContext,
    ) -> Result<ToolResult, ToolResult> {
        // A cancelled async caller can drop this future while the blocking
        // publisher is still writing its temporary file. Hold the same lock
        // there through revalidation, publication, and the final read.
        let guard = Arc::new(self.0.changes.clone().lock_owned().await);
        if !self.authorized_manager(name, ctx).await {
            return Err(changed());
        }
        let dir = self.0.state_dir.clone();
        let doc = Document::read(dir.clone()).await.ok_or_else(changed)?;
        let mut next = doc.value.clone();
        let rows = next["servers"].as_array_mut().ok_or_else(changed)?;
        match action {
            Action::Review { peer, digest } if name == REVIEW => {
                let id = &peer.config.id;
                if !doc.current(&peer.raw)
                    || (peer.config.transport == "stdio" && !doc.private)
                    || !self.peer(id).is_some_and(|p| Arc::ptr_eq(&p, peer))
                {
                    return Err(changed());
                }
                let manifest = peer.session.manifest().await.ok_or_else(unavailable)?;
                if manifest.digest != *digest {
                    peer.session.revoke();
                    self.update_status(&doc).await;
                    return Err(refused(
                        "MCP definitions changed during review. Review them again.",
                    ));
                }
                let row = rows
                    .iter_mut()
                    .find(|r| r["id"] == *id)
                    .ok_or_else(changed)?;
                row["approvedToolDigest"] = json!(digest);
                let raw = row.clone();
                let config = Config::from_row(&raw).ok_or_else(changed)?;
                if !self.authorized_manager(name, ctx).await || !peer.session.ready() {
                    return Err(changed());
                }
                let saved = doc
                    .commit(dir, next, ctx.cancellation.clone(), guard.clone())
                    .await
                    .ok_or_else(changed)?;
                if !peer.session.ready() {
                    return Err(unavailable());
                }
                let count = manifest.rows.len();
                let active = Arc::new(Connection {
                    raw,
                    config,
                    session: peer.session.clone(),
                    manifest,
                });
                self.replace(id, Some(active)).ok_or_else(unavailable)?;
                self.update_status(&saved).await;
                Ok(ToolResult::message(
                    true,
                    format!("Approved {count} tool definition(s) for {id}."),
                ))
            }
            Action::Add { row, previous } if name == ADD => {
                let id = row["id"].as_str().ok_or_else(changed)?;
                if !doc.private
                    || match previous {
                        Some(old) => !doc.current(old),
                        None => rows.len() >= 32 || rows.iter().any(|r| r["id"] == id),
                    }
                {
                    return Err(changed());
                }
                rows.retain(|r| r["id"] != id);
                rows.push(row.clone());
                let saved = doc
                    .commit(dir.clone(), next, ctx.cancellation.clone(), guard.clone())
                    .await
                    .ok_or_else(changed)?;
                self.replace(id, None).ok_or_else(unavailable)?;
                if !self.authorized_manager(name, ctx).await {
                    return Err(changed());
                }
                let peer = self.fresh(row.clone(), saved.private).await;
                let live = Document::read(dir).await.ok_or_else(changed)?;
                if !live.current(row) || !live.private || !self.authorized_manager(name, ctx).await
                {
                    return Err(changed());
                }
                let connected = peer.is_some();
                let review = peer.as_ref().is_some_and(|p| !p.manifest.rows.is_empty());
                self.replace(id, peer).ok_or_else(unavailable)?;
                self.update_status(&live).await;
                if !connected {
                    return Ok(ToolResult {
                        ok: false,
                        message: format!("Saved MCP server '{id}' but could not connect."),
                        data: Some(
                            json!({"id":id,"saved":true,"status":"error","error":"Connection failed"}),
                        ),
                    });
                }
                let mut message = format!("Saved and connected MCP server '{id}'.");
                if review {
                    message.push_str(
                        " Use mcp.review_tools to review the tool definitions before use.",
                    );
                }
                Ok(ToolResult {
                    ok: true,
                    message,
                    data: Some(
                        json!({"id":id,"saved":true,"status":"connected","reviewRequired":review,"toolCount":0}),
                    ),
                })
            }
            _ => Err(changed()),
        }
    }

    async fn registration(
        &self,
        input: &Value,
        doc: &Document,
        ctx: &ToolExecutionContext,
    ) -> Result<Value, ToolResult> {
        if !doc.private {
            return Err(refused(
                "MCP setup requires a private gateway configuration file.",
            ));
        }
        let (name, id) = checked_name(input)
            .ok_or_else(|| refused("Choose a valid, non-reserved MCP server name."))?;
        let mut row = json!({"name":name,"id":id,"enabled":true});
        let invalid = || refused("Invalid MCP configuration. Check the transport and fields.");
        match input["transport"].as_str() {
            Some("http") => {
                let url = wire::validate_url(input["url"].as_str().ok_or_else(invalid)?, false)
                    .ok_or_else(invalid)?;
                if url.query().is_some() {
                    return Err(refused("Use an MCP endpoint without query credentials."));
                }
                row["url"] = json!(url.as_str());
                row["transport"] = json!("streamable-http");
                if !input["headers"].is_null() {
                    if url.scheme() != "https" {
                        return Err(invalid());
                    }
                    let headers = normalized_headers(&input["headers"]).ok_or_else(invalid)?;
                    row["headers"] = headers;
                }
                let config = Config::from_row(&row).ok_or_else(invalid)?;
                wire::headers(&config).ok_or_else(invalid)?;
            }
            Some("stdio") => {
                let project = tokio::fs::canonicalize(&self.0.project)
                    .await
                    .map_err(|_| invalid())?;
                let state = tokio::fs::canonicalize(&self.0.state_dir)
                    .await
                    .map_err(|_| invalid())?;
                if state.starts_with(&project) {
                    return Err(refused(
                        "Process servers need a private state directory outside the project.",
                    ));
                }
                let root = tokio::fs::canonicalize(&ctx.project_root)
                    .await
                    .map_err(|_| invalid())?;
                let cwd = match input.get("cwd") {
                    None => root.clone(),
                    Some(Value::String(s)) => tokio::fs::canonicalize(root.join(Path::new(s)))
                        .await
                        .map_err(|_| invalid())?,
                    _ => return Err(invalid()),
                };
                if !cwd.starts_with(&root) || !cwd.starts_with(&project) || !cwd.is_dir() {
                    return Err(invalid());
                }
                let command = input["command"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty() && s.len() <= 4096 && !s.chars().any(char::is_control)
                    })
                    .ok_or_else(invalid)?;
                row["transport"] = json!("stdio");
                row["command"] = json!(command);
                row["cwd"] = json!(cwd);
                for key in ["args", "env"] {
                    if let Some(value) = input.get(key) {
                        row[key] = value.clone();
                    }
                }
                let config = Config::from_row(&row).ok_or_else(invalid)?;
                if config.args.len() > 256
                    || config.args.iter().any(|s| s.contains('\0'))
                    || config.env.len() > 128
                    || config
                        .env
                        .iter()
                        .any(|(k, v)| k.is_empty() || k.contains(['=', '\0']) || v.contains('\0'))
                {
                    return Err(invalid());
                }
            }
            _ => return Err(invalid()),
        }
        if row.to_string().len() > 64 * 1024 {
            return Err(invalid());
        }
        Ok(row)
    }
}

fn normalized_headers(raw: &Value) -> Option<Value> {
    let mut result = serde_json::Map::new();
    let mut add = |name: &str, value: &str| {
        let key = name.trim().to_ascii_lowercase();
        if key.is_empty()
            || value.contains(['\n', '\r', '\0'])
            || result.insert(key, json!(value.trim())).is_some()
        {
            return None;
        }
        Some(())
    };
    match raw {
        Value::Array(values) => {
            for entry in values {
                let (k, v) = entry.as_str()?.split_once(':')?;
                add(k, v)?;
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                add(k, v.as_str()?)?;
            }
        }
        _ => return None,
    }
    Some(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn management_preserves_names_but_never_previews_stored_values() {
        assert_eq!(slug("  My MCP / 2! ").as_deref(), Some("my-mcp-2"));
        assert_eq!(slug("Jait"), None);
        assert!(normalized_headers(&json!(["X: 1", "x: 2"])).is_none());
        assert!(normalized_headers(&json!({"Foo":"x\r\ny"})).is_none());
        let headers =
            normalized_headers(&json!(["Authorization: Bearer private-fixture"])).unwrap();
        assert_eq!(headers["authorization"], "Bearer private-fixture");
        let preview = public_preview(
            &json!({"id":"example","headers":headers,"env":{"TOKEN":"private-fixture"}}),
            true,
        );
        assert!(!preview.to_string().contains("private-fixture"));
        assert_eq!(preview["headers"], json!(["authorization"]));
        assert_eq!(preview["env"], json!(["TOKEN"]));
        assert_eq!(preview["replace"], true);
    }
}
