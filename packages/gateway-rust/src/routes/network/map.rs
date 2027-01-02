//! Only the Network page requests local container information.
mod ssh;

use super::{NetworkRoutes, bounded, response};
use crate::services::network_inventory::{LocalNetworkSnapshot, topology};
use axum::{
    http::{HeaderValue, header},
    response::Response,
};
use serde_json::{Value, json};

impl NetworkRoutes {
    pub(super) async fn map_response(
        &self,
        owner: &str,
        snapshot: LocalNetworkSnapshot,
    ) -> Response {
        let inventory = match self.inventory.inventory().await {
            Ok(value) => value,
            Err(error) => return response(503, json!({"error":error})),
        };
        let scan = match self.machines.discoveries(owner).await {
            Ok(view) => Some(view),
            Err(error) => return response(500, json!({"error":error})),
        };
        let user = owner.to_owned();
        let now = (self.clock)();
        // This optional source is private to the map. A missing store must
        // never hide the gateway and other available inventory.
        let mut checks = self
            .auth
            .worker()
            .run_read(move |db| ssh::recent(db, &user, now))
            .await
            .unwrap_or_default();
        checks.retain(|check| {
            check["host"]
                .as_str()
                .is_some_and(|host| !snapshot.local_addresses.iter().any(|ip| ip == host))
        });
        let mut view = topology(snapshot, inventory, scan, self.machines.nodes(owner));
        if !checks.is_empty() {
            view["sshChecks"] = Value::Array(checks);
        }
        let mut reply = bounded(200, view);
        reply.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, no-store"),
        );
        reply
    }
}
