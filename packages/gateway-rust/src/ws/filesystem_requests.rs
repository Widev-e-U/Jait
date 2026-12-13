//! Read-only requests to a paired node's live filesystem registration.
use super::{DeliveryScope, PairedNodeSocket, WsHub, envelope};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::oneshot;
use uuid::Uuid;

const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PENDING_READS: usize = 128;
const MAX_PENDING_READS_PER_NODE: usize = 8;

pub enum FilesystemRequestError {
    Unavailable,
    Permission,
    Busy,
    Disconnected,
    Timeout(&'static str),
    Remote(String),
}

impl FilesystemRequestError {
    pub(crate) fn message(self, node: &str) -> String {
        match self {
            Self::Unavailable => "Remote filesystem node is unavailable".into(),
            Self::Permission => format!("permission_denied: node {node} not granted filesystem"),
            Self::Busy => "Remote filesystem is busy".into(),
            Self::Disconnected => format!("Node {node} is not connected"),
            Self::Timeout(message) => message.into(),
            Self::Remote(message) => message,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FilesystemRead {
    Roots,
    Browse,
    Exists,
    GitInventory,
    LegacyGitInventory,
}

impl FilesystemRead {
    fn response_type(self) -> &'static str {
        match self {
            Self::Roots => "fs.roots-response",
            Self::Browse => "fs.browse-response",
            Self::Exists | Self::GitInventory | Self::LegacyGitInventory => "fs.op-response",
        }
    }

    fn timeout(self) -> FilesystemRequestError {
        FilesystemRequestError::Timeout(match self {
            Self::Roots => "Roots request timed out",
            Self::Browse => "Browse request timed out",
            Self::Exists => "Filesystem existence request timed out",
            Self::GitInventory | Self::LegacyGitInventory => "Git inventory request timed out",
        })
    }

    fn result(self, payload: &Value) -> Result<Value, FilesystemRequestError> {
        if let Some(error) = payload["error"].as_str().filter(|error| !error.is_empty()) {
            return Err(FilesystemRequestError::Remote(error.to_owned()));
        }
        Ok(match self {
            Self::Exists => match payload.get("result").and_then(Value::as_bool) {
                Some(exists) => Value::Bool(exists),
                None => {
                    return Err(FilesystemRequestError::Remote(
                        "Invalid exists response".into(),
                    ));
                }
            },
            Self::GitInventory => {
                let result = &payload["result"];
                if result["branches"].is_array() && result["worktrees"].is_array() {
                    result.clone()
                } else if let (Some(root), Some(refs), Some(listing)) = (
                    result["root"].as_str(),
                    result["refs"].as_str(),
                    result["listing"].as_str(),
                ) {
                    crate::routes::git::parse_inventory(root, refs, listing)
                } else {
                    return Err(FilesystemRequestError::Remote(
                        "Invalid Git inventory response".into(),
                    ));
                }
            }
            Self::LegacyGitInventory => {
                let result = &payload["result"];
                if result["exitCode"].as_i64().is_some_and(|code| code != 0) {
                    return Err(FilesystemRequestError::Remote(
                        result["stderr"]
                            .as_str()
                            .map(str::trim)
                            .filter(|error| !error.is_empty())
                            .unwrap_or("Unable to read repository details")
                            .to_owned(),
                    ));
                }
                Value::String(
                    result["stdout"]
                        .as_str()
                        .ok_or_else(|| {
                            FilesystemRequestError::Remote("Invalid Git command response".into())
                        })?
                        .to_owned(),
                )
            }
            Self::Roots => json!(payload["roots"].as_array().cloned().unwrap_or_default()),
            Self::Browse => json!({
                "path": payload["path"].as_str().unwrap_or_default(),
                "parent": payload["parent"].as_str(),
                "entries": payload["entries"].as_array().cloned().unwrap_or_default(),
            }),
        })
    }
}

pub(super) struct PendingFilesystemRead {
    pub(super) socket: PairedNodeSocket,
    pub(super) reply: oneshot::Sender<Result<Value, FilesystemRequestError>>,
    kind: FilesystemRead,
}

struct FilesystemReadGuard<'a> {
    hub: &'a WsHub,
    request_id: Uuid,
}

impl Drop for FilesystemReadGuard<'_> {
    fn drop(&mut self) {
        let mut inner = self.hub.inner.lock().expect("hub state");
        inner.filesystem_reads.remove(&self.request_id);
    }
}

impl WsHub {
    async fn filesystem_target(
        &self,
        user: &str,
        node: &str,
    ) -> Result<String, FilesystemRequestError> {
        self.config
            .nodes
            .as_ref()
            .ok_or(FilesystemRequestError::Unavailable)?
            .filesystem_target(user.to_owned(), node.to_owned())
            .await
    }

    pub(crate) async fn request_filesystem_read(
        &self,
        user: &str,
        node: &str,
        path: Option<Value>,
    ) -> Result<Value, FilesystemRequestError> {
        match path {
            Some(path) => {
                self.request_paired_filesystem_read(
                    user,
                    node,
                    FilesystemRead::Browse,
                    "fs.browse-request",
                    json!({"path": path}),
                )
                .await
            }
            None => {
                self.request_paired_filesystem_read(
                    user,
                    node,
                    FilesystemRead::Roots,
                    "fs.roots-request",
                    json!({}),
                )
                .await
            }
        }
    }

    pub(crate) async fn request_filesystem_exists(
        &self,
        user: &str,
        node: &str,
        path: &str,
    ) -> Result<bool, FilesystemRequestError> {
        self.request_paired_filesystem_read(
            user,
            node,
            FilesystemRead::Exists,
            "fs.op-request",
            json!({"op": "exists", "path": path}),
        )
        .await?
        .as_bool()
        .ok_or_else(|| FilesystemRequestError::Remote("Invalid exists response".into()))
    }

    pub(crate) async fn request_filesystem_git_inventory(
        &self,
        user: &str,
        node: &str,
        path: &str,
    ) -> Result<Value, FilesystemRequestError> {
        match self
            .request_paired_filesystem_read(
                user,
                node,
                FilesystemRead::GitInventory,
                "fs.op-request",
                json!({"op": "git-inventory", "path": path}),
            )
            .await
        {
            // Older TypeScript device clients report this exact error for the native operation.
            // Keep the owner, grant and socket checks for every fixed read-only command.
            Err(FilesystemRequestError::Remote(message))
                if message == "Unsupported fs op: git-inventory" => {}
            result => return result,
        }
        let read = |command| {
            self.request_paired_filesystem_read(
                user,
                node,
                FilesystemRead::LegacyGitInventory,
                "fs.op-request",
                json!({"op": "git", "cwd": path, "args": command}),
            )
        };
        let (local, remote, listing, root) = tokio::try_join!(
            read("branch --list --no-color --no-abbrev -v"),
            read("branch --remotes --no-color --no-abbrev -v"),
            read("worktree list --porcelain -z"),
            read("rev-parse --show-toplevel"),
        )?;
        let stdout = |result: Value| match result {
            Value::String(output) => Ok(output),
            _ => Err(FilesystemRequestError::Remote(
                "Invalid Git command response".into(),
            )),
        };
        Ok(crate::routes::git::parse_legacy_inventory(
            &stdout(root)?,
            &stdout(local)?,
            &stdout(remote)?,
            &stdout(listing)?,
        ))
    }

    async fn request_paired_filesystem_read(
        &self,
        user: &str,
        node: &str,
        kind: FilesystemRead,
        message_type: &str,
        mut payload: Value,
    ) -> Result<Value, FilesystemRequestError> {
        let request_id = Uuid::new_v4();
        payload["requestId"] = json!(request_id.to_string());
        let frame = envelope(message_type, Some(""), payload);
        tokio::time::timeout(READ_TIMEOUT, async {
            let client_id = self.filesystem_target(user, node).await?;
            let (reply, result) = oneshot::channel();
            let _guard = {
                let mut inner = self.inner.lock().expect("hub state");
                let generation = inner
                    .clients
                    .get(&client_id)
                    .ok_or(FilesystemRequestError::Unavailable)?
                    .generation;
                let socket = PairedNodeSocket {
                    user_id: user.to_owned(),
                    node_id: node.to_owned(),
                    client_id: client_id.clone(),
                    generation,
                };
                if !self.paired_socket_current(&inner, &socket) {
                    return Err(FilesystemRequestError::Unavailable);
                }
                if inner.filesystem_reads.len() >= MAX_PENDING_READS
                    || inner
                        .filesystem_reads
                        .values()
                        .filter(|read| read.socket.node_id == node)
                        .take(MAX_PENDING_READS_PER_NODE)
                        .count()
                        == MAX_PENDING_READS_PER_NODE
                {
                    return Err(FilesystemRequestError::Busy);
                }
                if !Self::enqueue_client(
                    &mut inner,
                    &client_id,
                    frame,
                    DeliveryScope::FilesystemRead {
                        request_id,
                        generation,
                    },
                ) {
                    return Err(FilesystemRequestError::Unavailable);
                }
                inner.filesystem_reads.insert(
                    request_id,
                    PendingFilesystemRead {
                        socket,
                        reply,
                        kind,
                    },
                );
                FilesystemReadGuard {
                    hub: self,
                    request_id,
                }
            };
            result
                .await
                .map_err(|_| FilesystemRequestError::Disconnected)?
        })
        .await
        .map_err(|_| kind.timeout())?
    }

    /// Check persisted ownership and the capability grant on each send and reply.
    pub(super) async fn check_filesystem_socket(
        &self,
        client_id: &str,
        request_id: Uuid,
    ) -> Option<FilesystemRead> {
        let (socket, kind) = {
            let inner = self.inner.lock().expect("hub state");
            let pending = inner.filesystem_reads.get(&request_id)?;
            if pending.socket.client_id != client_id {
                return None;
            }
            (pending.socket.clone(), pending.kind)
        };
        match self
            .filesystem_target(&socket.user_id, &socket.node_id)
            .await
        {
            Ok(target)
                if target == client_id && self.current_node(client_id).await == Some(true) =>
            {
                let inner = self.inner.lock().expect("hub state");
                (inner.filesystem_reads.contains_key(&request_id)
                    && self.paired_socket_current(&inner, &socket))
                .then_some(kind)
            }
            Err(FilesystemRequestError::Permission) => {
                self.finish_filesystem_read(request_id, Err(FilesystemRequestError::Permission));
                None
            }
            _ => {
                self.finish_filesystem_read(request_id, Err(FilesystemRequestError::Disconnected));
                None
            }
        }
    }

    fn finish_filesystem_read(
        &self,
        request_id: Uuid,
        result: Result<Value, FilesystemRequestError>,
    ) {
        let mut inner = self.inner.lock().expect("hub state");
        if let Some(pending) = inner.filesystem_reads.remove(&request_id) {
            let result = if self.paired_socket_current(&inner, &pending.socket) {
                result
            } else {
                Err(FilesystemRequestError::Disconnected)
            };
            let _ = pending.reply.send(result);
        }
    }

    pub(super) async fn receive_filesystem_read(
        &self,
        client_id: &str,
        response_type: &str,
        payload: &Value,
    ) {
        let Some(request_id) = payload["requestId"]
            .as_str()
            .and_then(|id| Uuid::parse_str(id).ok())
        else {
            return;
        };
        if let Some(kind) = self.check_filesystem_socket(client_id, request_id).await
            && kind.response_type() == response_type
        {
            self.finish_filesystem_read(request_id, kind.result(payload));
        }
    }
}
