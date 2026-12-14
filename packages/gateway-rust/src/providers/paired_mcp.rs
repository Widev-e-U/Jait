//! Server-issued MCP credentials for a paired provider session.
use super::jait_mcp::{JAIT_CORE_MCP_SERVER_NAME, JAIT_DEFERRED_MCP_SERVER_NAME};
use crate::execution::process_runner::ProcessCancellation;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use url::Url;

pub const TOKEN_PREFIX: &str = "jait-paired-mcp-";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    pub owner: String,
    pub thread: String,
    pub chat_session: String,
    pub project: String,
    pub project_root: String,
    pub node: String,
}

#[derive(Clone)]
pub struct Grant {
    pub scope: Scope,
    pub revoked: ProcessCancellation,
}

#[derive(Clone)]
pub struct Grants {
    endpoint: Url,
    active: Arc<Mutex<HashMap<String, Grant>>>,
}

pub struct Lease {
    grants: Grants,
    token: String,
    revoked: ProcessCancellation,
}

impl Grants {
    /// Accept an operator-configured gateway origin. Request and forwarding
    /// headers must never supply this value.
    pub fn from_public_url(public_url: &str) -> Option<Self> {
        let mut endpoint = Url::parse(public_url).ok()?;
        if endpoint.scheme() != "https"
            || endpoint.host().is_none()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.path() != "/"
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
        {
            return None;
        }
        endpoint.set_path("/mcp");
        Some(Self {
            endpoint,
            active: Arc::default(),
        })
    }

    pub fn issue(&self, scope: Scope) -> Lease {
        let token = format!("{TOKEN_PREFIX}{}", uuid::Uuid::new_v4());
        let revoked = ProcessCancellation::default();
        self.active.lock().unwrap().insert(
            token.clone(),
            Grant {
                scope,
                revoked: revoked.clone(),
            },
        );
        Lease {
            grants: self.clone(),
            token,
            revoked,
        }
    }

    /// Callers must also verify current ownership and project/device authority
    /// against the returned scope before resolving any tool context.
    pub fn lookup(&self, token: &str) -> Option<Grant> {
        self.active
            .lock()
            .unwrap()
            .get(token)
            .filter(|grant| !grant.revoked.is_cancelled())
            .cloned()
    }
}

impl Lease {
    pub fn servers(&self) -> Vec<Value> {
        [
            (JAIT_CORE_MCP_SERVER_NAME, "core"),
            (JAIT_DEFERRED_MCP_SERVER_NAME, "deferred"),
        ]
        .into_iter()
        .map(|(name, set)| {
            let mut url = self.grants.endpoint.clone();
            url.query_pairs_mut().append_pair("toolSet", set);
            json!({
                "name": name,
                "transport": "http",
                "url": url.as_str(),
                "headers": {"Authorization": format!("Bearer {}", self.token)},
            })
        })
        .collect()
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.revoked.cancel();
        self.grants.active.lock().unwrap().remove(&self.token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_configured_https_origin_can_receive_the_bearer() {
        for invalid in [
            "http://gateway.example",
            "https://user@gateway.example",
            "https://gateway.example/base",
            "https://gateway.example/?x=1",
            "https://gateway.example/# fragment",
        ] {
            assert!(Grants::from_public_url(invalid).is_none());
        }
        assert!(Grants::from_public_url("https://gateway.example:8443/").is_some());
    }

    #[test]
    fn lease_revokes_both_new_requests_and_existing_contexts() {
        let grants = Grants::from_public_url("https://gateway.example:8443/").unwrap();
        let scope = Scope {
            owner: "owner".into(),
            thread: "thread".into(),
            chat_session: "session".into(),
            project: "project".into(),
            project_root: "/workspace".into(),
            node: "device".into(),
        };
        let lease = grants.issue(scope.clone());
        let servers = lease.servers();
        assert_eq!(
            servers[0]["url"],
            "https://gateway.example:8443/mcp?toolSet=core"
        );
        assert_eq!(
            servers[1]["url"],
            "https://gateway.example:8443/mcp?toolSet=deferred"
        );
        assert_eq!(servers[0]["headers"], servers[1]["headers"]);
        assert!(grants.lookup("jait-paired-mcp-unknown").is_none());
        let token = lease.token.clone();
        let grant = grants.lookup(&token).unwrap();
        assert_eq!(grant.scope, scope);
        drop(lease);
        assert!(grants.lookup(&token).is_none());
        assert!(grant.revoked.is_cancelled());
    }
}
