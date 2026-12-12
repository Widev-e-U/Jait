//! Turn-scoped access to the gateway's question tools from a local ACP child.
use crate::execution::process_runner::ProcessCancellation;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex, OnceLock},
};

pub(crate) const TOKEN_PREFIX: &str = "jait-acp-";

pub(crate) fn admits_tool(tool: &str) -> bool {
    tool == "user.ask"
}

#[derive(Clone, Default)]
pub(crate) struct Grants(Arc<GrantState>);

#[derive(Default)]
struct GrantState {
    endpoint: OnceLock<SocketAddr>,
    active: Mutex<HashMap<String, Grant>>,
}

#[derive(Clone)]
pub(crate) struct Grant {
    pub owner: String,
    pub session: String,
    pub project_id: Option<String>,
    pub root: String,
    pub revoked: ProcessCancellation,
}

pub(crate) struct Lease {
    grants: Grants,
    token: String,
    endpoint: SocketAddr,
    revoked: ProcessCancellation,
}

impl Grants {
    pub(crate) fn set_endpoint(&self, mut addr: SocketAddr) {
        if addr.ip().is_unspecified() {
            addr.set_ip(match addr.ip() {
                IpAddr::V4(_) => std::net::Ipv4Addr::LOCALHOST.into(),
                IpAddr::V6(_) => std::net::Ipv6Addr::LOCALHOST.into(),
            });
        }
        let _ = self.0.endpoint.set(addr);
    }

    pub(crate) fn issue(
        &self,
        owner: String,
        session: String,
        project_id: Option<String>,
        root: String,
    ) -> Option<Lease> {
        let endpoint = *self.0.endpoint.get()?;
        let token = format!("{TOKEN_PREFIX}{}", uuid::Uuid::new_v4());
        let revoked = ProcessCancellation::default();
        self.0.active.lock().unwrap().insert(
            token.clone(),
            Grant {
                owner,
                session,
                project_id,
                root,
                revoked: revoked.clone(),
            },
        );
        Some(Lease {
            grants: self.clone(),
            token,
            endpoint,
            revoked,
        })
    }

    pub(crate) fn lookup(&self, token: &str) -> Option<Grant> {
        self.0.active.lock().unwrap().get(token).cloned()
    }
}

impl Lease {
    pub(crate) fn servers(&self) -> Vec<Value> {
        let base = format!("http://{}/mcp", self.endpoint);
        [("jait_core", "core"), ("jait", "deferred")]
            .into_iter()
            .map(|(name, set)| json!({
                "type": "http", "name": name, "url": format!("{base}?toolSet={set}"),
                "headers": [{"name": "Authorization", "value": format!("Bearer {}", self.token)}],
            }))
            .collect()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.revoked.cancel();
        self.grants.0.active.lock().unwrap().remove(&self.token);
    }
}
