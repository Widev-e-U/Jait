//! Read-only requests to a paired node's live filesystem registration.
use super::{DeliveryScope, PairedNodeSocket, ProviderDispatchCheck, WsHub, envelope};
use crate::execution::process_runner::ProcessCancellation;
use crate::services::email::outlook::attachments::MAX_BYTES as OUTLOOK_ATTACHMENT_LIMIT;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::sync::oneshot;
use uuid::Uuid;

pub(super) const MAX_ATTACHMENT_READS: usize = 8;
const ATTACHMENT_CHUNK_BYTES: usize = 4 * 1024 * 1024;
const ATTACHMENT_TIMEOUT: Duration = Duration::from_secs(60);
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PENDING_READS: usize = 128;
const MAX_PENDING_READS_PER_NODE: usize = 8;

#[derive(Debug)]
pub enum FilesystemRequestError {
    Unavailable,
    Permission,
    SourcePolicy(&'static str),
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
            Self::SourcePolicy(reason) => reason.into(),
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
    GitCommand,
    ProjectBinaryChunk,
}

impl FilesystemRead {
    fn response_type(self) -> &'static str {
        match self {
            Self::Roots => "fs.roots-response",
            Self::Browse => "fs.browse-response",
            Self::ProjectBinaryChunk | Self::Exists | Self::GitInventory | Self::GitCommand => {
                "fs.op-response"
            }
        }
    }

    fn timeout(self) -> FilesystemRequestError {
        FilesystemRequestError::Timeout(match self {
            Self::Roots => "Roots request timed out",
            Self::Browse => "Browse request timed out",
            Self::Exists => "Filesystem existence request timed out",
            Self::GitInventory => "Git inventory request timed out",
            Self::GitCommand => "Git command request timed out",
            Self::ProjectBinaryChunk => "Project attachment read timed out",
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
            Self::GitCommand => {
                let result = &payload["result"];
                if result["exitCode"]
                    .as_i64()
                    .filter(|code| *code != 0)
                    .is_some()
                {
                    let message = result["stderr"]
                        .as_str()
                        .map(str::trim)
                        .filter(|stderr| !stderr.is_empty())
                        .unwrap_or("Unable to read repository details");
                    return Err(FilesystemRequestError::Remote(message.to_owned()));
                }
                match result["stdout"].as_str() {
                    Some(stdout) => json!(
                        stdout
                            .strip_suffix("\r\n")
                            .or_else(|| stdout.strip_suffix('\n'))
                            .unwrap_or(stdout)
                    ),
                    None => {
                        return Err(FilesystemRequestError::Remote(
                            "Invalid Git command response".into(),
                        ));
                    }
                }
            }
            Self::ProjectBinaryChunk => payload["result"].clone(),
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
    authorize: Option<ProviderDispatchCheck>,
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
        self.request_paired_filesystem_read(
            user,
            node,
            FilesystemRead::GitInventory,
            "fs.op-request",
            json!({"op": "git-inventory", "path": path}),
        )
        .await
    }

    /// Runs one fixed git command string on a legacy device through its
    /// `git` op. Callers must only pass constant, read-only argument strings
    /// for a path they have already scoped to the owner's project record.
    pub(crate) async fn request_filesystem_git_command(
        &self,
        user: &str,
        node: &str,
        cwd: &str,
        args: &str,
    ) -> Result<String, FilesystemRequestError> {
        self.request_paired_filesystem_read(
            user,
            node,
            FilesystemRead::GitCommand,
            "fs.op-request",
            json!({"op": "git", "cwd": cwd, "args": args}),
        )
        .await?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| FilesystemRequestError::Remote("Invalid Git command response".into()))
    }

    /// Chunked attachment reads are tied to the first live socket. A reconnect
    /// or capability change invalidates the transfer, even at a chunk boundary.
    pub(crate) async fn read_project_attachment(
        &self,
        user: &str,
        node: &str,
        project_root: &str,
        path: &str,
        cancellation: &ProcessCancellation,
        authorize: &ProviderDispatchCheck,
    ) -> Result<Vec<u8>, FilesystemRequestError> {
        tokio::select! {
            biased;
            _ = cancellation.wait_cancelled() => Err(FilesystemRequestError::Remote("Email operation cancelled".into())),
            result = tokio::time::timeout(ATTACHMENT_TIMEOUT, async {
                let _permit = self.attachment_reads.try_acquire().map_err(|_| FilesystemRequestError::Busy)?;
                let mut socket = None;
                let mut attachment = ProjectAttachment::default();
                loop {
                    let reply = self.request_paired_filesystem_read_on_socket(
                        user,
                        node,
                        FilesystemRead::ProjectBinaryChunk,
                        "fs.op-request",
                        json!({
                            "op": "readProjectBinaryChunk", "projectRoot": project_root, "path": path,
                            "offset": attachment.bytes.len(), "revision": attachment.revision(),
                        }),
                        &mut socket,
                        Some(authorize),
                    ).await?;
                    if attachment.append(reply)? {
                        return Ok(attachment.bytes);
                    }
                }
            }) => result.map_err(|_| FilesystemRequestError::Timeout("Project attachment read timed out"))?,
        }
    }

    async fn request_paired_filesystem_read(
        &self,
        user: &str,
        node: &str,
        kind: FilesystemRead,
        message_type: &str,
        payload: Value,
    ) -> Result<Value, FilesystemRequestError> {
        self.request_paired_filesystem_read_on_socket(
            user,
            node,
            kind,
            message_type,
            payload,
            &mut None,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn request_paired_filesystem_read_on_socket(
        &self,
        user: &str,
        node: &str,
        kind: FilesystemRead,
        message_type: &str,
        mut payload: Value,
        pinned: &mut Option<PairedNodeSocket>,
        authorize: Option<&ProviderDispatchCheck>,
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
                if let Some(expected) = pinned.as_ref() {
                    if expected.client_id != client_id || expected.generation != generation {
                        return Err(FilesystemRequestError::Disconnected);
                    }
                } else {
                    *pinned = Some(socket.clone());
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
                        authorize: authorize.cloned(),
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

    /// Check persisted ownership, the capability grant and owner rules on each send and reply.
    pub(super) async fn check_filesystem_socket(
        &self,
        client_id: &str,
        request_id: Uuid,
    ) -> Option<FilesystemRead> {
        let (socket, kind, authorize) = {
            let inner = self.inner.lock().expect("hub state");
            let pending = inner.filesystem_reads.get(&request_id)?;
            if pending.socket.client_id != client_id {
                return None;
            }
            (
                pending.socket.clone(),
                pending.kind,
                pending.authorize.clone(),
            )
        };
        if self.current_node(client_id).await != Some(true) {
            self.finish_filesystem_read(request_id, Err(FilesystemRequestError::Disconnected));
            return None;
        }
        match self
            .filesystem_target(&socket.user_id, &socket.node_id)
            .await
        {
            Ok(target) if target == client_id => {
                if let Some(authorize) = authorize
                    && !authorize().await
                {
                    self.finish_filesystem_read(
                        request_id,
                        Err(FilesystemRequestError::Permission),
                    );
                    return None;
                }
                let inner = self.inner.lock().expect("hub state");
                (inner.filesystem_reads.contains_key(&request_id)
                    && self.paired_socket_current(&inner, &socket))
                .then_some(kind)
            }
            Err(
                error @ (FilesystemRequestError::Permission
                | FilesystemRequestError::SourcePolicy(_)),
            ) => {
                self.finish_filesystem_read(request_id, Err(error));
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

#[derive(Default)]
struct ProjectAttachment {
    bytes: Vec<u8>,
    info: Option<(usize, String)>,
}

impl ProjectAttachment {
    fn revision(&self) -> Option<&str> {
        self.info.as_ref().map(|(_, revision)| revision.as_str())
    }

    fn append(&mut self, data: Value) -> Result<bool, FilesystemRequestError> {
        let invalid =
            || FilesystemRequestError::Remote("Invalid project attachment chunk response.".into());
        let offset = self.bytes.len();
        let size = data["size"]
            .as_u64()
            .filter(|&size| size <= OUTLOOK_ATTACHMENT_LIMIT as u64)
            .ok_or_else(invalid)? as usize;
        let revision = data["revision"]
            .as_str()
            .filter(|value| {
                !value.is_empty()
                    && value.len() <= 160
                    && value.bytes().all(|byte| byte.is_ascii_graphic())
            })
            .ok_or_else(invalid)?;
        if data["offset"].as_u64() != Some(offset as u64)
            || (offset != 0 && size <= offset)
            || self
                .info
                .as_ref()
                .is_some_and(|(previous_size, previous_revision)| {
                    *previous_size != size || previous_revision != revision
                })
        {
            return Err(invalid());
        }
        let bytes_expected = (size - offset).min(ATTACHMENT_CHUNK_BYTES);
        let encoded = data["content"]
            .as_str()
            .filter(|content| content.len() == bytes_expected.div_ceil(3) * 4)
            .ok_or_else(invalid)?;
        if self.info.is_none() {
            self.info = Some((size, revision.to_owned()));
            self.bytes.reserve_exact(size);
        }
        STANDARD
            .decode_vec(encoded, &mut self.bytes)
            .map_err(|_| invalid())?;
        if self.bytes.len() != offset + bytes_expected {
            return Err(invalid());
        }
        Ok(self.bytes.len() == size)
    }
}
