//! Remote terminals have the same owner reservation as local ones. Keep
//! pending instances private until the device acknowledges the shell.
use super::{SurfaceRef, SurfaceRegistry, TerminalHandle, TerminalRoutes, auth, json, uuidv7};
use crate::{
    surfaces::{
        registry::{Surface, SurfaceSnapshot, SurfaceStartInput, SurfaceState},
        remote_terminal::{RemoteTerminalSurface, RemoteTerminalSurfaceOptions},
    },
    ws::{FilesystemRequestError, WsHub},
};
use axum::response::Response;
use std::sync::Arc;

struct Starting {
    registry: SurfaceRegistry,
    reservation: Arc<()>,
    surface: Arc<RemoteTerminalSurface>,
    committed: bool,
}

impl Drop for Starting {
    fn drop(&mut self) {
        if !self.committed {
            self.registry
                .finish_reservation(self.surface.id(), &self.reservation, true);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let surface = self.surface.clone();
                runtime.spawn(async move {
                    let _ = surface.stop(Some("startup interrupted".into())).await;
                });
            }
        }
    }
}

pub(super) fn remote(surface: &SurfaceRef) -> Option<Arc<RemoteTerminalSurface>> {
    let erased: Arc<dyn std::any::Any + Send + Sync> = surface.clone();
    erased.downcast::<RemoteTerminalSurface>().ok()
}

impl TerminalRoutes {
    pub(crate) fn device_auth(&self) -> crate::routes::auth::AuthState {
        self.auth.clone()
    }

    pub(crate) fn paired_handle(
        &self,
        owner: &str,
        session: &str,
        root: &std::path::Path,
        node: Option<&str>,
        id: &str,
    ) -> Option<Arc<dyn TerminalHandle>> {
        let super::Lookup::Found(surface) = self.lookup_for(owner, id) else {
            return None;
        };
        let terminal = remote(&surface)?;
        let snapshot = surface.snapshot().ok()?;
        if snapshot.session_id != session
            || node.is_some_and(|v| v != terminal.node_id())
            || snapshot.metadata["cwd"].as_str().map(std::path::Path::new) != Some(root)
        {
            return None;
        }
        Some(terminal)
    }

    /// Interactive HTTP and WS operations use a checked remote connection.
    /// A local tool's preferred terminal ID cannot redirect it to a device.
    pub(super) fn interactive_handle(
        &self,
        surface: &SurfaceRef,
    ) -> Option<Arc<dyn TerminalHandle>> {
        if let Some(terminal) = remote(surface) {
            return Some(terminal);
        }
        self.control.handle_for_surface(surface)
    }

    pub(crate) async fn start_paired(
        &self,
        hub: &Arc<WsHub>,
        owner: &str,
        input: SurfaceStartInput,
        options: RemoteTerminalSurfaceOptions,
        authority: Option<crate::ws::ProviderDispatchCheck>,
    ) -> Result<SurfaceSnapshot, Response> {
        let id = format!("term-{}", uuidv7());
        let node = input.node_id.as_deref().unwrap_or_default();
        let unavailable = || {
            auth::response(
                503,
                json!({"error":"REMOTE_NODE_UNAVAILABLE","details":"Remote terminal is unavailable"}),
            )
        };
        let surface=hub.paired_terminal(owner,node,&id,options,authority).await.map_err(|error|match error{
            FilesystemRequestError::Permission=>auth::response(403,json!({"error":"PERMISSION_DENIED","details":"Node terminal permission denied"})),
            FilesystemRequestError::Unavailable=>auth::response(404,json!({"error":"Node not found"})),
            _=>unavailable(),
        })?;
        let reservation = self
            .registry
            .reserve_owner(&id, owner)
            .ok_or_else(unavailable)?;
        let mut start = Starting {
            registry: self.registry.clone(),
            reservation,
            surface: surface.clone(),
            committed: false,
        };
        if !self
            .registry
            .register_reserved_instance(&id, &start.reservation, surface.clone())
        {
            return Err(unavailable());
        }
        surface.start(input).await.map_err(|_| unavailable())?;
        let snapshot = surface.snapshot().map_err(|_| unavailable())?;
        if snapshot.state != SurfaceState::Running
            || !self
                .registry
                .finish_reservation(&id, &start.reservation, false)
        {
            return Err(unavailable());
        }
        start.committed = true;
        Ok(snapshot)
    }
}

/// A reload can omit the transient device field. Never launch a local PTY
/// just because the filesystem view has not reconnected yet.
pub(super) fn session_device(
    db: &rusqlite::Connection,
    owner: &str,
    session: &str,
) -> rusqlite::Result<Option<(String, Option<String>)>> {
    use crate::services::{projects::ProjectService, sessions::SessionService};
    use rusqlite::OptionalExtension;
    let Some(row) = SessionService::new(db).get(session, Some(owner))? else {
        let owned = db
            .query_row(
                "SELECT 1 FROM agent_threads WHERE id=? AND user_id=?",
                [session, owner],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        return Ok(owned.then(|| (String::new(), None)));
    };
    if row.user_id.as_deref() != Some(owner) {
        return Ok(None);
    }
    let mut next = row.project_id.filter(|id| !id.is_empty());
    let mut visited = std::collections::HashSet::new();
    let mut node = String::new();
    let mut root = row.project_path;
    while let Some(id) = next {
        if visited.len() >= 64 || !visited.insert(id.clone()) {
            return Ok(None);
        }
        let Some(project) = ProjectService::new(db).get(&id, Some(owner))? else {
            return Ok(None);
        };
        if root.is_none() {
            root = project.root_path;
        }
        if let Some(device) = project.node_id.filter(|v| !v.is_empty() && v != "gateway") {
            if !node.is_empty() && node != device {
                return Ok(None);
            }
            node = device;
        }
        next = project.parent_id.filter(|id| !id.is_empty());
    }
    Ok(Some((node, root)))
}
