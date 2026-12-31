//! Read-only project browsing through the same trusted-folder channel as web chat.
//! The generic node filesystem protocol does not carry a terminal folder grant.
use super::{ProjectRoutes, Res, fail, response, source_denied};
use crate::{
    providers::paired_mcp::{is_absolute_any_os, path_within_root},
    runtime::chat_settings::terminal_node::TerminalProject,
    services::sessions::SessionRecord,
    surfaces::{
        filesystem::{FileSystemError, FileSystemResult},
        registry::{SurfaceRef, SurfaceStartInput, SurfaceState},
        remote_filesystem::{RemoteFileSystemSurface, RemoteFsTransport},
    },
    ws::{FilesystemRequestError, ProviderDispatchCheck, WsHub},
};
use axum::response::Response;
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) type HubSlot = Weak<Mutex<Option<Arc<WsHub>>>>;

pub(super) struct Folder {
    pub(super) project: Arc<TerminalProject>,
    hub: Weak<WsHub>,
}

fn error(code: &'static str) -> FileSystemError {
    FileSystemError {
        details: json!({"code":code}),
    }
}

fn failure(error: FileSystemError) -> Response {
    match error.details["code"].as_str() {
        Some("INVALID_PATH") => fail(400, "INVALID_PATH", "Path is outside the project root"),
        Some("NODE_OFFLINE") => fail(503, "NODE_OFFLINE", "The paired device is unavailable"),
        Some("NODE_TIMEOUT") => fail(504, "NODE_TIMEOUT", "The paired device timed out"),
        Some("FILESYSTEM_ACCESS_DENIED") => fail(
            403,
            "FILESYSTEM_ACCESS_DENIED",
            "File access is not available on this device",
        ),
        Some("FOLDER_ACCESS_REQUIRED") => fail(
            403,
            "FOLDER_ACCESS_REQUIRED",
            "Check folder access on the paired device",
        ),
        Some("FILE_TOO_LARGE") => fail(413, "FILE_TOO_LARGE", "The file is too large to preview"),
        Some("NODE_BUSY") => fail(503, "NODE_BUSY", "The paired device is busy"),
        Some("SOURCE_RESTRICTED") => source_denied(),
        _ => fail(
            502,
            "REMOTE_FILE_ERROR",
            "Could not read the file or folder on the paired device",
        ),
    }
}

fn remote_error(error_kind: FilesystemRequestError) -> FileSystemError {
    use FilesystemRequestError::*;
    error(match error_kind {
        Unavailable | Disconnected => "NODE_OFFLINE",
        Timeout(_) => "NODE_TIMEOUT",
        Permission => "FILESYSTEM_ACCESS_DENIED",
        SourcePolicy(_) => "SOURCE_RESTRICTED",
        Busy => "NODE_BUSY",
        Remote(message) if message.contains("trusted folder") => "FOLDER_ACCESS_REQUIRED",
        Remote(_) => "REMOTE_FILE_ERROR",
    })
}

pub(super) fn changed() -> Response {
    fail(
        403,
        "PROJECT_BINDING_CHANGED",
        "The project folder or device changed",
    )
}

impl Folder {
    pub(super) async fn verify(
        state: &ProjectRoutes,
        owner: &str,
        session: &SessionRecord,
        node: &str,
    ) -> Res<Arc<Self>> {
        let project = TerminalProject::new(&state.auth, owner, node, session)
            .map_err(|_| Box::new(changed()))?;
        let hub = state
            .node_hub
            .upgrade()
            .and_then(|slot| slot.lock().ok()?.as_ref().map(Arc::downgrade))
            .ok_or_else(|| Box::new(failure(error("NODE_OFFLINE"))))?;
        let folder = Arc::new(Self { project, hub });
        // Do this before stopping any working surface. Even a connected node can
        // have lost this particular grant when a one-time terminal chat ended.
        let stat = folder
            .request(node, "stat", json!({"path":folder.project.root}))
            .await
            .map_err(|err| Box::new(failure(err)))?;
        if stat["isDirectory"] != true {
            return Err(Box::new(fail(
                400,
                "NOT_A_DIRECTORY",
                "The project root is not a directory",
            )));
        }
        Ok(folder)
    }

    pub(super) fn start(
        self: Arc<Self>,
        state: &ProjectRoutes,
        id: &str,
        input: SurfaceStartInput,
    ) -> bool {
        let registry = &state.surfaces;
        let owner = self.project.owner.clone();
        let surface = Arc::new(RemoteFileSystemSurface::new(id, self));
        if surface.start_remote(input).is_err() {
            return false;
        }
        // Each surface has a different owner and grant. Publish it atomically.
        let Some(token) = registry.reserve_owner(id, &owner) else {
            return false;
        };
        let registered = registry.register_reserved_instance(id, &token, surface);
        registry.finish_reservation(id, &token, !registered) && registered
    }

    async fn execute(&self, node: &str, operation: &str, input: Value) -> FileSystemResult<Value> {
        let tool = match operation {
            "stat" => "file.stat",
            "list" => "file.list",
            "read" => "file.read",
            _ => return Err(error("FILESYSTEM_ACCESS_DENIED")),
        };
        let project = &self.project;
        if project.node != node {
            return Err(error("FILESYSTEM_ACCESS_DENIED"));
        }
        let path = scoped_path(
            &project.root,
            input["path"]
                .as_str()
                .ok_or_else(|| error("INVALID_PATH"))?,
        )?;
        let hub = self.hub.upgrade().ok_or_else(|| error("NODE_OFFLINE"))?;
        let client = hub
            .web_terminal_client(&project.owner, node)
            .await
            .ok_or_else(|| error("NODE_OFFLINE"))?;
        let check = hub
            .review_device(&project.owner, node, tool, project.dispatch_check(tool))
            .await
            .ok_or_else(|| error("FILESYSTEM_ACCESS_DENIED"))?;
        if !hub.supports_terminal_chat(node, &client) {
            return Err(error("NODE_OFFLINE"));
        }
        // A trusted-folder grant bounds the path. Only the device can
        // resolve the actual source, and its reply carries no file identity.
        let source_blocked = Arc::new(AtomicBool::new(false));
        let check: ProviderDispatchCheck = {
            let project = project.clone();
            let source_blocked = source_blocked.clone();
            Arc::new(move || {
                let (check, project, source_blocked) =
                    (check.clone(), project.clone(), source_blocked.clone());
                Box::pin(async move {
                    if !check().await {
                        return false;
                    }
                    let allowed = project.permits_unverified_source_reads().await;
                    if !allowed {
                        source_blocked.store(true, Ordering::Relaxed);
                    }
                    allowed
                })
            })
        };
        let mut reply = hub
            .request_terminal_chat_tool(
                &project.owner,
                node,
                tool,
                json!({"path":path}),
                &project.session,
                &project.root,
                check,
            )
            .await
            .map_err(|kind| {
                if source_blocked.load(Ordering::Relaxed) {
                    error("SOURCE_RESTRICTED")
                } else {
                    remote_error(kind)
                }
            })?;
        if reply["ok"] != true || reply.get("data").is_none() {
            return Err(error("REMOTE_FILE_ERROR"));
        }
        let data = reply["data"].take();
        match operation {
            "list" => directory_entries(data),
            "stat" if data["isDirectory"].is_boolean() && data["size"].is_u64() => Ok(json!({
                "exists":true, "isDirectory":data["isDirectory"], "isFile":data["isDirectory"] == false,
                "size":data["size"], "modified":data["modified"].as_str(),
            })),
            "read"
                if data["content"]
                    .as_str()
                    .is_some_and(|s| s.len() > 2 * 1024 * 1024) =>
            {
                Err(error("FILE_TOO_LARGE"))
            }
            "read" if data["content"].is_string() => Ok(data),
            _ => Err(error("REMOTE_FILE_ERROR")),
        }
    }
}

impl RemoteFsTransport for Folder {
    fn request<'a>(
        &'a self,
        node: &'a str,
        operation: &'a str,
        input: Value,
    ) -> BoxFuture<'a, FileSystemResult<Value>> {
        Box::pin(async move {
            tokio::time::timeout(
                Duration::from_secs(15),
                self.execute(node, operation, input),
            )
            .await
            .map_err(|_| error("NODE_TIMEOUT"))?
        })
    }
}

// Use the device's path syntax. The terminal performs the canonical check.
fn scoped_path(root: &str, path: &str) -> FileSystemResult<String> {
    let candidate = if path.is_empty() || path == "." {
        root.to_owned()
    } else if is_absolute_any_os(path) {
        path.to_owned()
    } else {
        format!("{}/{}", root.trim_end_matches(['/', '\\']), path)
    };
    if candidate.len() > 4096
        || path.split(['/', '\\']).any(|segment| segment == "..")
        || !path_within_root(&candidate, root)
    {
        return Err(error("INVALID_PATH"));
    }
    Ok(candidate)
}

fn directory_entries(data: Value) -> FileSystemResult<Value> {
    let mut names = Vec::new();
    for entry in data.as_array().ok_or_else(|| error("REMOTE_FILE_ERROR"))? {
        // Ignore the absolute path reported by the device. Only one direct
        // child name is valid in a directory listing.
        let name = entry["name"]
            .as_str()
            .filter(|s| {
                !matches!(*s, "" | "." | "..")
                    && !s.contains(['/', '\\'])
                    && !s.chars().any(char::is_control)
            })
            .ok_or_else(|| error("REMOTE_FILE_ERROR"))?;
        names.push(match entry["type"].as_str() {
            Some("dir") => format!("{name}/"),
            Some("file") => name.to_owned(),
            _ => return Err(error("REMOTE_FILE_ERROR")),
        });
    }
    names.sort();
    Ok(json!(names))
}

pub(super) async fn dispatch(
    state: &ProjectRoutes,
    uid: &str,
    surface: SurfaceRef,
    route: &str,
    method: &str,
    query: &HashMap<String, String>,
) -> Response {
    let missing = || fail(404, "NO_PROJECT", "No filesystem surface is running");
    let current = || {
        surface.state() == SurfaceState::Running
            && state
                .surfaces
                .surface_with_owner(surface.id())
                .is_some_and(|(active, owner)| {
                    owner.as_deref() == Some(uid) && Arc::ptr_eq(&active, &surface)
                })
    };
    let Some(files) =
        (surface.as_ref() as &dyn std::any::Any).downcast_ref::<RemoteFileSystemSurface>()
    else {
        return missing();
    };
    if !current() {
        return missing();
    }
    let path = query.get("path").map(String::as_str).unwrap_or_default();
    let result = match (route, method) {
        ("list", "GET") => files.list(path).await.map(|entries| {
            let path = if path.is_empty() {
                files.remote_snapshot().metadata["projectRoot"].clone()
            } else {
                json!(path)
            };
            json!({"path":path, "entries":entries})
        }),
        ("stat", "GET") => files.stat_file(path).await.map(|mut stat| {
            stat["path"] = json!(path);
            stat
        }),
        ("read", "GET") if query.get("format").is_none_or(|format| format == "text") => {
            if path.is_empty() {
                return fail(400, "VALIDATION_ERROR", "path is required");
            }
            files
                .read(path)
                .await
                .map(|content| json!({"path":path,"size":content.len(),"content":content}))
        }
        _ => {
            return fail(
                403,
                "REMOTE_READ_ONLY",
                "Only folder listings, file details and text previews are available on this device",
            );
        }
    };
    if !current() {
        return missing();
    }
    match result {
        Ok(value) => response(200, value),
        Err(error) => failure(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn paired_source_denials_hide_the_reason_and_preserve_other_errors() {
        use crate::security::project_source_restrictions::{RESTRICTED, UNVERIFIED};
        use FilesystemRequestError::*;

        let denied = "Project source is restricted or could not be verified";
        for (kind, status, code, message) in [
            (SourcePolicy(RESTRICTED), 403, "SOURCE_RESTRICTED", denied),
            (SourcePolicy(UNVERIFIED), 403, "SOURCE_RESTRICTED", denied),
            (
                Permission,
                403,
                "FILESYSTEM_ACCESS_DENIED",
                "File access is not available on this device",
            ),
            (
                Remote("private device detail".into()),
                502,
                "REMOTE_FILE_ERROR",
                "Could not read the file or folder on the paired device",
            ),
        ] {
            let response = failure(remote_error(kind));
            assert_eq!(response.status().as_u16(), status);
            let body = axum::body::to_bytes(response.into_body(), 1024)
                .await
                .unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
                json!({"error": code, "message": message})
            );
        }
    }

    #[test]
    fn resolves_paths_in_the_nodes_namespace() {
        for (root, path, expected) in [
            ("/repo", "", "/repo"),
            ("/repo", "docs/note.txt", "/repo/docs/note.txt"),
            ("/", "note.txt", "/note.txt"),
            (
                r"C:\Work\evn",
                "docs/note.txt",
                r"C:\Work\evn/docs/note.txt",
            ),
            (
                r"C:\Work\evn",
                "c:/work/evn/note.txt",
                "c:/work/evn/note.txt",
            ),
        ] {
            assert_eq!(scoped_path(root, path).unwrap(), expected);
        }
        for (root, path) in [
            ("/repo", "/repo-other/file"),
            ("/repo", "../other"),
            ("/repo", r"dir\..\other"),
            ("/repo", "/repo/note\n.txt"),
            ("/repo", "C:/repo"),
            (r"C:\Work", "D:/Work/readme"),
        ] {
            assert!(scoped_path(root, path).is_err());
        }
    }

    #[test]
    fn refuses_unsafe_directory_entries_and_ignores_device_supplied_paths() {
        assert_eq!(
            directory_entries(json!([{"name":"docs","path":"/other","type":"dir"}])).unwrap(),
            json!(["docs/"])
        );
        for name in [
            "",
            ".",
            "..",
            "/outside",
            "child/file",
            r"child\file",
            "child\n",
        ] {
            assert!(directory_entries(json!([{"name":name,"type":"file"}])).is_err());
        }
        assert!(directory_entries(json!([{"name":"note","type":"unknown"}])).is_err());
    }
}
