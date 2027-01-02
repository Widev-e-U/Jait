//! Native HTTP routes and lifecycle services for Matrix Messenger, presence,
//! Teams bridge status, and Teams re-authentication (`packages/gateway/src/routes/messenger.ts`).
mod assistant;
mod attachment;
mod bridge_status;
mod collage;
mod reactions;
mod room_state;
mod teams_host;
mod teams_invites;
pub(crate) mod teams_login;
mod teams_passkey;
mod teams_token;
mod typing;
#[cfg(test)]
mod whatsapp_tests;

use room_state::RoomArtworkState;
use teams_invites::{JoinResult, TeamsInvites};
use typing::RoomTyping;

use super::auth::{AuthState, Authenticated, ParsedBody};
use crate::{
    contracts::{bounded_json::Utf16Text, lenient_base64::decode_lenient_base64},
    execution::process_runner::ProcessCancellation,
    services::messenger_history::{MatrixBackupHttpClient, MessengerHistory, NoCancellation},
    services::messenger_matrix_runtime::{
        CryptoBackend, EncryptedRoomEvent, NativeBackupCrypto, NativeHistoryMachines,
        NativeMatrixCryptoStore, decrypt_messenger_event, encrypt_media,
    },
    services::messenger_service::{
        MessageAttachment, PresenceEntry, encode_uri_component, matrix_display_presence,
        matrix_presence_entries, matrix_relation_hidden, matrix_reply_target,
        matrix_thread_root_id, messenger_homeserver, now_ms, route_validation,
    },
    text::{js_trim, js_whitespace},
    ws::WsHub,
};
use axum::{
    Json, Router,
    body::Body,
    extract::{RawQuery, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use base64::Engine as _;
use futures_util::StreamExt;
use image::{DynamicImage, ImageDecoder, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Mutex as AsyncMutex, Notify, Semaphore},
    task::JoinHandle,
};

const MAX_TIMELINE_EVENTS: usize = 10_000;
const PEER_PRESENCE_TTL: Duration = Duration::from_secs(30);
const INCOMING_MAX_AGE_MS: i64 = 10 * 60_000;
pub(crate) const MAX_MEDIA_BYTES: usize = 20 * 1024 * 1024;
const MAX_NOTIFICATION_PIXELS: u32 = 16_000_000;
const MAX_NOTIFICATION_JPEG_BYTES: usize = 256 * 1024;
static NOTIFICATION_ARTWORK_SLOTS: Semaphore = Semaphore::const_new(2);
const BRIDGE_CACHE_TTL: Duration = Duration::from_secs(45);
const MESSENGER_CHANGED: &str = "messenger.changed";
const TEAMS_REAUTH_CHANGED: &str = "messenger.teams-reauth.changed";

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LoadedEvent {
    id: String,
    sender: String,
    body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    formatted_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thread_root_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_target: Option<String>,
    timestamp: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_type: Option<String>,
    #[serde(default)]
    was_encrypted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replaces: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    replacement_fallback_body: Option<String>,
    #[serde(default)]
    encrypted_relation: bool,
    #[serde(default)]
    hidden_relation: bool,
    #[serde(default)]
    edited: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reaction: Option<ruma::events::reaction::ReactionEventContent>,
    #[serde(default)]
    avatar_mxc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notification_image: Option<NotificationImage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attachment: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending_encrypted: Option<Value>,
}

impl LoadedEvent {
    fn is_timeline_message(&self) -> bool {
        match self.event_type.as_deref() {
            Some("m.room.message" | "m.room.encrypted") => !self.hidden_relation,
            Some(_) => false,
            None => {
                self.message_type.is_some()
                    || !self.body.is_empty()
                    || self.notification_image.is_some()
            }
        }
    }

    fn unable_to_decrypt(&self) -> bool {
        self.event_type.as_deref() == Some("m.room.encrypted")
    }

    fn encrypted(&self) -> bool {
        self.was_encrypted || self.unable_to_decrypt()
    }

    fn visible_body<'a>(&self, content: &'a Self) -> &'a str {
        if self.unable_to_decrypt() {
            "Unable to decrypt this message. Restore encrypted history keys for the gateway device."
        } else {
            &content.body
        }
    }

    fn sender_name(&self, room: &LoadedRoom) -> String {
        let fallback = if self.sender.is_empty() {
            "Unknown"
        } else {
            &self.sender
        };
        let name = room
            .artwork
            .member_display_name(&self.sender)
            .unwrap_or(fallback);
        let mut length = 0;
        name.chars()
            .take_while(|character| {
                length += character.len_utf16();
                length <= 512
            })
            .collect()
    }

    fn project_message(
        &self,
        content: &Self,
        edited: bool,
        user_id: &str,
        room: &LoadedRoom,
        relations: &reactions::MessageRelations<'_>,
    ) -> ProjectedMessage {
        let mut message = json!({
            "id": self.id,
            "sender": self.sender_name(room),
            "body": self.visible_body(content),
            "timestamp": self.timestamp,
            "own": self.sender == user_id,
            "encrypted": self.encrypted(),
            "unableToDecrypt": self.unable_to_decrypt(),
            "pending": false,
            "failed": false,
            "edited": edited,
            "reactions": relations.reactions.get(&self.id),
            "readBy": [],
        });
        if !self.sender.is_empty() {
            message["senderId"] = json!(self.sender);
        }
        if let Some(avatar) = room.artwork.member_avatar(&self.sender).flatten() {
            message["senderAvatarUrl"] = json!(avatar);
        }
        if let Some(formatted_body) = content
            .formatted_body
            .as_deref()
            .filter(|_| !self.unable_to_decrypt())
        {
            message["formattedBody"] = json!(formatted_body);
        }
        if let Some(thread_root_id) = &self.thread_root_id {
            message["threadRootId"] = json!(thread_root_id);
        }
        let reply_to = self.reply_target.as_deref().and_then(|target| {
            let (original, content) = relations.replies.get(target)?;
            Some(ReplyPreview {
                id: target.to_owned(),
                sender: original.sender_name(room),
                body: Utf16Text(content.encode_utf16().take(300).collect()),
            })
        });
        if let Some(attachment) = &self.attachment {
            message["attachment"] = attachment.clone();
        }
        ProjectedMessage { message, reply_to }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectedMessage {
    #[serde(flatten)]
    message: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_to: Option<ReplyPreview>,
}

#[derive(Serialize)]
struct ReplyPreview {
    id: String,
    sender: String,
    body: Utf16Text,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct NotificationImage {
    url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    file: Option<Value>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum HistoryCursor {
    Previous(String),
    Exhausted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct LoadedRoom {
    id: String,
    // Older caches store an explicit room name here without the corresponding state event.
    name: String,
    joined: bool,
    #[serde(default)]
    invited: bool,
    #[serde(default)]
    encrypted: Option<bool>,
    #[serde(default, alias = "unread")]
    marked_unread: Option<bool>,
    #[serde(default)]
    hidden: Option<bool>,
    #[serde(default)]
    avatar_mxc: Option<String>,
    #[serde(default)]
    read_state: RoomReadState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<HistoryCursor>,
    #[serde(default)]
    artwork: RoomArtworkState,
    #[serde(skip)]
    typing: Option<RoomTyping>,
    #[serde(default)]
    events: Vec<LoadedEvent>,
    #[serde(default, skip_serializing_if = "HashSet::is_empty")]
    redacted_event_ids: HashSet<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct RoomReadState {
    marker: i64,
    own_receipts: HashMap<String, i64>,
}

impl RoomReadState {
    fn position(&self) -> i64 {
        self.own_receipts
            .values()
            .copied()
            .max()
            .unwrap_or_default()
            .max(self.marker)
    }
}

type ReplyTargets<'a> = HashMap<&'a str, (&'a LoadedEvent, &'a str)>;

impl LoadedRoom {
    fn typing_names(&self, now: tokio::time::Instant) -> Vec<Utf16Text> {
        self.typing
            .iter()
            .filter(|typing| typing.expires > now)
            .flat_map(|typing| typing.users.iter())
            .take(5)
            .map(|user| {
                let name = self
                    .artwork
                    .member_display_name(user)
                    .filter(|name| !name.is_empty())
                    .unwrap_or(user);
                Utf16Text(name.encode_utf16().take(120).collect())
            })
            .collect()
    }

    fn apply_typing(&mut self, updates: Vec<Vec<String>>, now: tokio::time::Instant) -> bool {
        if !self.joined {
            return self.typing.take().is_some();
        }
        let whatsapp = self.artwork.is_whatsapp_bridge();
        let mut changed = false;
        for users in updates {
            changed |= RoomTyping::update(&mut self.typing, users, whatsapp, now);
        }
        changed
    }

    fn establish_read_baseline(&mut self) {
        if self.read_state.position() == 0 {
            self.read_state.marker = self.events.last().map_or(0, |event| event.timestamp);
        }
    }

    fn establish_live_read_baseline(&mut self, now: i64) {
        if self.read_state.marker == 0 && !self.events.is_empty() {
            let cutoff = now - INCOMING_MAX_AGE_MS;
            self.read_state.marker = self
                .events
                .iter()
                .map(|event| event.timestamp)
                .filter(|timestamp| *timestamp < cutoff)
                .fold(1, i64::max);
        }
    }

    fn unread_count(&self, user_id: &str) -> usize {
        let position = self.read_state.position();
        let position = if position == 0 {
            self.events.last().map_or(0, |event| event.timestamp)
        } else {
            position
        };
        let position = self
            .events
            .iter()
            .filter(|event| {
                event.sender == user_id
                    && matches!(
                        event.event_type.as_deref(),
                        Some("m.room.message" | "m.sticker")
                    )
            })
            .map(|event| event.timestamp)
            .fold(position, i64::max);
        self.events
            .iter()
            .filter(|event| {
                event.timestamp > position
                    && !event.sender.is_empty()
                    && event.sender != user_id
                    && matches!(
                        event.event_type.as_deref(),
                        Some("m.room.message" | "m.sticker" | "m.room.encrypted")
                    )
                    && event.replaces.is_none()
                    && !event.encrypted_relation
                    && !self.redacted_event_ids.contains(&event.id)
            })
            .count()
    }

    fn has_history_cursor(&self) -> bool {
        matches!(self.history, Some(HistoryCursor::Previous(_)))
    }

    fn timeline_message_count(&self) -> usize {
        self.messages()
            .filter(|(event, _, _)| event.is_timeline_message())
            .count()
    }

    fn latest_message_timestamp(&self) -> i64 {
        self.events
            .iter()
            .filter(|event| event.replaces.is_none() && event.is_timeline_message())
            .map(|event| event.timestamp)
            .max()
            .unwrap_or_default()
    }

    fn notification_event(&self, event_id: &str) -> Option<&LoadedEvent> {
        if !self.joined || self.hidden == Some(true) || self.redacted_event_ids.contains(event_id) {
            return None;
        }
        self.events
            .iter()
            .find(|event| event.id == event_id && event.replaces.is_none())
    }

    fn reply_targets(&self) -> ReplyTargets<'_> {
        let requested: HashSet<_> = self
            .events
            .iter()
            .filter_map(|event| event.reply_target.as_deref())
            .collect();
        if requested.is_empty() {
            return HashMap::new();
        }
        self.active_events_with_edits()
            .filter(|(event, _)| requested.contains(event.id.as_str()))
            .map(|(event, edit)| {
                let body = if let Some(edit) = edit {
                    &edit.body
                } else if event.replaces.is_some() {
                    event
                        .replacement_fallback_body
                        .as_deref()
                        .unwrap_or_default()
                } else {
                    &event.body
                };
                (event.id.as_str(), (event, body))
            })
            .collect()
    }

    fn messages(&self) -> impl Iterator<Item = (&LoadedEvent, &LoadedEvent, bool)> {
        self.active_events_with_edits()
            .filter(|(event, _)| event.replaces.is_none())
            .map(|(event, edit)| (event, edit.unwrap_or(event), event.edited || edit.is_some()))
    }

    fn active_events_with_edits(
        &self,
    ) -> impl Iterator<Item = (&LoadedEvent, Option<&LoadedEvent>)> {
        let mut edits = HashMap::<(&str, &str), &LoadedEvent>::new();
        for event in &self.events {
            if let Some(target) = event.replaces.as_deref()
                && !event.sender.is_empty()
                && !self.redacted_event_ids.contains(&event.id)
            {
                let selected = edits
                    .entry((target, event.sender.as_str()))
                    .or_insert(event);
                if event.timestamp >= selected.timestamp {
                    *selected = event;
                }
            }
        }
        self.events
            .iter()
            .filter(|event| !self.redacted_event_ids.contains(&event.id))
            .map(move |event| {
                let replacement = edits
                    .get(&(event.id.as_str(), event.sender.as_str()))
                    .copied();
                (event, replacement)
            })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SyncReadiness {
    #[default]
    AwaitingSync,
    Ready,
    Interrupted,
}

// Owner commands keep their turn across network waits. Sync only needs the
// shared state lock, which protects room checks and the device store.
#[derive(Debug, Default)]
struct CommandLock {
    turn: Arc<AsyncMutex<()>>,
    state: Arc<AsyncMutex<()>>,
}

struct CommandGuard {
    _turn: tokio::sync::OwnedMutexGuard<()>,
    state: tokio::sync::OwnedMutexGuard<()>,
}

impl CommandLock {
    async fn lock_owned(&self) -> CommandGuard {
        let turn = self.turn.clone().lock_owned().await;
        let state = self.state.clone().lock_owned().await;
        CommandGuard { _turn: turn, state }
    }
}

impl CommandGuard {
    async fn during_send<T>(self, send: impl Future<Output = T>) -> (Self, T) {
        let Self { _turn, state } = self;
        let lock = Arc::clone(tokio::sync::OwnedMutexGuard::mutex(&state));
        drop(state);
        let result = send.await;
        let state = lock.lock_owned().await;
        (Self { _turn, state }, result)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedSession {
    #[serde(skip, default = "uuid::Uuid::new_v4")]
    generation: uuid::Uuid,
    #[serde(skip)]
    command_lock: Arc<CommandLock>,
    #[serde(skip)]
    membership_revision: u64,
    #[serde(skip)]
    sync_readiness: SyncReadiness,
    #[serde(skip)]
    retried_events: HashSet<(String, String)>,
    #[serde(skip)]
    teams_invites: TeamsInvites,
    owner_id: String,
    homeserver: String,
    user_id: String,
    device_id: String,
    access_token: String,
    #[serde(default)]
    assistant_access: bool,
    #[serde(default)]
    next_batch: Option<String>,
    #[serde(default)]
    invite_state_synced: bool,
    #[serde(default)]
    keys_restored: bool,
    #[serde(default)]
    presence_state: String,
    #[serde(default)]
    presence_keep: bool,
    #[serde(default)]
    presence_pings: u64,
    #[serde(skip)]
    peer_presence: HashMap<String, PresenceEntry>,
    #[serde(skip)]
    peer_presence_probes: HashMap<String, Instant>,
    #[serde(default)]
    sync_ticks: u64,
    #[serde(default)]
    rooms: Vec<LoadedRoom>,
    #[serde(default)]
    direct_rooms: HashMap<String, String>,
}

struct SyncCursor<'a> {
    owner: &'a str,
    generation: uuid::Uuid,
    since: &'a str,
    full_state: bool,
}

#[derive(Default)]
struct SyncUpdate {
    retry_keys: bool,
    next_batch: Option<String>,
    rooms: Vec<LoadedRoom>,
    typing: HashMap<String, Vec<Vec<String>>>,
    peer_presence: HashMap<String, PresenceEntry>,
    departed_rooms: HashSet<String>,
    teams_invites: TeamsInvites,
    direct_rooms: Option<HashMap<String, String>>,
}

#[derive(Serialize)]
struct MessengerSnapshot {
    #[serde(flatten)]
    summary: Value,
    rooms: Vec<ProjectedRoom>,
    typing: Vec<Utf16Text>,
    messages: Vec<ProjectedMessage>,
}

#[derive(Serialize)]
struct ProjectedRoom {
    #[serde(flatten)]
    summary: Value,
    name: Utf16Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    topic: Option<Utf16Text>,
    service: Utf16Text,
    network: Utf16Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    peer: Option<ProjectedPeer>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    typing: Vec<Utf16Text>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectedPeer {
    user_id: String,
    name: Utf16Text,
    #[serde(skip_serializing_if = "Option::is_none")]
    avatar_url: Option<String>,
    presence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_active_ago: Option<f64>,
}

#[derive(Serialize)]
struct SnapshotResponse {
    snapshot: MessengerSnapshot,
}

fn messenger_snapshot(
    session: Option<&PersistedSession>,
    selected_room: Option<&str>,
) -> MessengerSnapshot {
    let mut rooms = Vec::new();
    let mut messages = Vec::new();
    let mut typing = Vec::new();
    let now = tokio::time::Instant::now();
    let mut has_earlier = false;
    let mut history_limited = false;
    if let Some(session) = session {
        for room in &session.rooms {
            let is_selected = Some(room.id.as_str()) == selected_room;
            if is_selected && room.has_history_cursor() {
                history_limited = room.events.len() >= MAX_TIMELINE_EVENTS;
                has_earlier = !history_limited;
            }
            let (service, network) = room.artwork.bridge_labels();
            let bridged = !service.0.iter().copied().eq("Matrix".encode_utf16());
            let mut latest = None;
            let reply_targets = is_selected.then(|| room.message_relations(&session.user_id));
            for (event, content, edited) in room
                .messages()
                .filter(|(event, _, _)| event.is_timeline_message())
            {
                latest = Some((event, event.visible_body(content)));
                if let Some(reply_targets) = &reply_targets {
                    let mut message = event.project_message(
                        content,
                        edited,
                        &session.user_id,
                        room,
                        reply_targets,
                    );
                    if !event.sender.is_empty()
                        && event.sender != session.user_id
                        && let Some(presence) = matrix_display_presence(
                            session.peer_presence.get(&event.sender),
                            bridged,
                        )
                    {
                        message.message["senderPresence"] = json!(presence);
                    }
                    messages.push(message);
                }
            }
            let timestamp = latest.map_or(0, |(event, _)| event.timestamp);
            let mut summary = json!({
                "id": room.id,
                "unread": room.unread_count(&session.user_id),
                "markedUnread": room.marked_unread.unwrap_or_default(),
                "hidden": room.hidden.unwrap_or_default(),
                "membership": if room.joined { "join" } else if room.invited { "invite" } else { "leave" },
                "encrypted": room.encrypted.unwrap_or_else(|| room.events.iter().any(LoadedEvent::encrypted)),
                "timestamp": timestamp,
                "preview": latest.map_or(
                    if room.invited { "Invitation" } else { "No messages yet" },
                    |(_, body)| body,
                ),
            });
            if let Some((event, _)) = latest {
                summary["latestEventId"] = json!(event.id);
                if let Some(attachment) = &event.attachment {
                    let name: String = attachment["name"]
                        .as_str()
                        .unwrap_or_default()
                        .split(js_whitespace)
                        .filter(|word| !word.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                        .chars()
                        .take(500)
                        .collect();
                    summary["latestAttachment"] = json!({
                        "name": name,
                        "image": attachment["image"] == true
                            && attachment["size"].as_f64().is_none_or(|size| size <= MAX_MEDIA_BYTES as f64),
                    });
                }
                summary["latestSender"] = json!(event.sender_name(room));
                if !event.sender.is_empty() {
                    summary["latestSenderId"] = json!(event.sender);
                }
                if let Some(avatar) = room.artwork.member_avatar(&event.sender).flatten() {
                    summary["latestSenderAvatarUrl"] = json!(avatar);
                }
            }
            let counterpart = session.direct_rooms.get(&room.id).map(String::as_str);
            if let Some(avatar) =
                room.artwork
                    .room_avatar(room.avatar_mxc.as_deref(), &session.user_id, counterpart)
            {
                summary["avatarUrl"] = json!(avatar);
            }
            let peer = room.artwork.peer(&session.user_id, counterpart);
            let name = room
                .artwork
                .room_name(&room.id, &room.name, &session.user_id, peer);
            let topic = room.artwork.room_topic();
            let contains_status_text = |text: &Utf16Text, pattern: &str| {
                String::from_utf16_lossy(&text.0)
                    .to_ascii_lowercase()
                    .contains(pattern)
            };
            if contains_status_text(&name, "status broadcast")
                || topic.as_ref().is_some_and(|topic| {
                    contains_status_text(topic, "status updates from your contacts")
                })
            {
                summary["status"] = json!(true);
                summary["kind"] = json!("status");
            }
            let peer = peer.map(|peer| {
                let cached = session.peer_presence.get(&peer.id);
                let name = peer.name();
                ProjectedPeer {
                    user_id: peer.id.clone(),
                    name: Utf16Text(name.encode_utf16().take(512).collect()),
                    avatar_url: peer.avatar.clone(),
                    presence: matrix_display_presence(cached, bridged)
                        .unwrap_or("unknown")
                        .to_owned(),
                    last_active_ago: cached.and_then(|entry| entry.last_active_ago),
                }
            });
            let room_typing = room.typing_names(now);
            if is_selected {
                typing.clone_from(&room_typing);
            }
            rooms.push((
                timestamp,
                ProjectedRoom {
                    summary,
                    name,
                    topic,
                    service,
                    network,
                    peer,
                    typing: room_typing,
                },
            ));
        }
        rooms.sort_by_key(|(timestamp, _)| std::cmp::Reverse(*timestamp));
    }
    let (status, error) = match session.map(|session| session.sync_readiness) {
        None => ("disconnected", None),
        Some(SyncReadiness::AwaitingSync) => ("reconnecting", None),
        Some(SyncReadiness::Ready) => ("ready", None),
        Some(SyncReadiness::Interrupted) => (
            "reconnecting",
            Some("Matrix connection interrupted. The gateway is retrying."),
        ),
    };
    let summary = json!({
        "status": status,
        "error": error,
        "session": session.map(|session| json!({
            "homeserver": session.homeserver,
            "userId": session.user_id,
            "deviceId": session.device_id,
        })),
        "selectedRoomId": selected_room,
        "hasEarlier": has_earlier,
        "historyLimited": history_limited,
        "notifications": false,
        "assistantAccess": session.is_some_and(|session| session.assistant_access),
    });
    MessengerSnapshot {
        summary,
        rooms: rooms.into_iter().map(|(_, room)| room).collect(),
        typing,
        messages,
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TeamsReauthState {
    pub phase: String,
    pub message: String,
    pub live_view_url: Option<String>,
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar_connected: Option<bool>,
    pub polls: u64,
}

impl TeamsReauthState {
    fn running(&self) -> bool {
        matches!(
            self.phase.as_str(),
            "starting" | "waiting_login" | "applying" | "calendar"
        )
    }
    fn idle() -> Self {
        Self {
            phase: "idle".into(),
            message: String::new(),
            live_view_url: None,
            started_at: None,
            calendar_connected: None,
            polls: 0,
        }
    }
}

struct TeamsReauthEntry {
    id: uuid::Uuid,
    tenant: Option<(String, String)>,
    state: TeamsReauthState,
    cancel: ProcessCancellation,
    task: Option<JoinHandle<()>>,
}

struct BridgeCache {
    bridges: Vec<Value>,
    fetched_at: Instant,
}

struct RoomMemberDevice {
    user_id: String,
    device_id: String,
    curve_key: String,
    signed_keys: Value,
}

struct MissingSession {
    room: String,
    session: String,
    sender: String,
    bridge_bot: Option<String>,
    sender_key: Option<String>,
}

fn pending_sessions(rooms: &[LoadedRoom], delta: Option<&SyncUpdate>) -> Vec<MissingSession> {
    // Cached events can outlive a membership change or predate the first
    // bridge record. Use the same state as this sync's timeline.
    let updates: HashMap<_, _> = delta
        .into_iter()
        .flat_map(|d| &d.rooms)
        .map(|r| (r.id.as_str(), r))
        .collect();
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    for room in rooms.iter().filter(|room| room.joined) {
        let update = updates.get(room.id.as_str()).copied();
        if delta.is_some_and(|d| d.departed_rooms.contains(&room.id))
            || update.is_some_and(|r| !r.joined)
        {
            continue;
        }
        let artwork = update
            .map(|r| &r.artwork)
            .filter(|a| a.has_member_or_bridge_state())
            .unwrap_or(&room.artwork);
        for event in room.events.iter().rev() {
            let Some(raw) = &event.pending_encrypted else {
                continue;
            };
            if room.redacted_event_ids.contains(&event.id)
                || update.is_some_and(|r| r.redacted_event_ids.contains(&event.id))
            {
                continue;
            }
            let content = &raw["content"];
            if content["algorithm"] != "m.megolm.v1.aes-sha2" {
                continue;
            }
            let Some(session) = content["session_id"].as_str() else {
                continue;
            };
            let key = (room.id.as_str(), session);
            if seen.contains(&key) {
                continue;
            }
            let bridge_bot = artwork.whatsapp_key_owner(&event.sender);
            let sender_key = content["sender_key"].as_str();
            if sender_key.is_none() && (bridge_bot.is_none() || content.get("sender_key").is_some())
            {
                continue;
            }
            seen.insert(key);
            pending.push(MissingSession {
                room: room.id.clone(),
                session: session.to_owned(),
                sender: event.sender.clone(),
                bridge_bot: bridge_bot.map(str::to_owned),
                sender_key: sender_key.map(str::to_owned),
            });
        }
    }
    pending
}

pub struct NativeMessengerService {
    state_dir: PathBuf,
    sessions: Mutex<HashMap<String, PersistedSession>>,
    reauth: Mutex<HashMap<String, TeamsReauthEntry>>,
    bridge_cache: Mutex<Option<BridgeCache>>,
    bridge_probe: AsyncMutex<()>,
    bridge_removal: AsyncMutex<()>,
    refresh_bridge_status: Notify,
    typing_updated: Notify,
    ws_hub: Weak<Mutex<Option<Arc<WsHub>>>>,
    http: reqwest::Client,
}

impl NativeMessengerService {
    fn agent_room(session: &PersistedSession, user: &str, account: &str, room: &str) -> bool {
        session.owner_id == user
            && session.user_id == account
            && session.assistant_access
            && session.sync_readiness == SyncReadiness::Ready
            && session
                .rooms
                .iter()
                .any(|r| r.id == room && r.joined && !r.hidden.unwrap_or_default())
    }

    /// Check only membership when admitting a responsibility. Do not construct
    /// a timeline until the source actually needs the authorized messages.
    pub(crate) fn agent_room_allowed(&self, user: &str, account: &str, room: &str) -> bool {
        self.sessions.lock().is_ok_and(|sessions| {
            sessions
                .get(user)
                .is_some_and(|s| Self::agent_room(s, user, account, room))
        })
    }

    pub(crate) fn agent_snapshot(&self, user: &str, account: &str, room: &str) -> Option<Value> {
        let sessions = self.sessions.lock().ok()?;
        let session = sessions.get(user)?;
        if !Self::agent_room(session, user, account, room) {
            return None;
        }
        serde_json::to_value(messenger_snapshot(Some(session), Some(room))).ok()
    }

    pub fn new(state_dir: PathBuf, ws_hub: Weak<Mutex<Option<Arc<WsHub>>>>) -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(15))
            .build()
            .expect("messenger http client");
        Self {
            state_dir,
            sessions: Mutex::new(HashMap::new()),
            reauth: Mutex::new(HashMap::new()),
            bridge_cache: Mutex::new(None),
            bridge_probe: AsyncMutex::new(()),
            bridge_removal: AsyncMutex::new(()),
            refresh_bridge_status: Notify::new(),
            typing_updated: Notify::new(),
            ws_hub,
            http,
        }
    }

    fn ws_hub(&self) -> Option<Arc<WsHub>> {
        self.ws_hub.upgrade()?.lock().ok()?.clone()
    }

    fn notify_owner(&self, owner: &str, kind: &str) {
        if let Some(hub) = self.ws_hub() {
            hub.broadcast_user_event(
                owner,
                json!({"type": kind, "sessionId": "", "timestamp": now_iso(), "payload": {}}),
            );
        }
    }

    fn sessions_dir(&self) -> PathBuf {
        self.state_dir.join("messenger")
    }

    fn session_file(&self, owner_id: &str) -> PathBuf {
        let safe: String = owner_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.sessions_dir().join(format!("{safe}.json"))
    }

    fn crypto_store_dir(&self, owner_id: &str) -> PathBuf {
        let safe: String = owner_id
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        self.state_dir.join("messenger-crypto").join(safe)
    }

    fn open_crypto_store(
        &self,
        owner_id: &str,
        device_id: &str,
    ) -> Result<NativeMatrixCryptoStore, String> {
        NativeMatrixCryptoStore::open(self.crypto_store_dir(owner_id), Some(device_id))
            .map_err(|_| "Matrix crypto store unavailable".to_string())
    }

    async fn joined_room_members(
        &self,
        homeserver: &str,
        token: &str,
        room_id: &str,
        own_user_id: &str,
    ) -> Result<serde_json::Map<String, Value>, ()> {
        #[derive(Deserialize)]
        struct Members {
            joined: serde_json::Map<String, Value>,
        }

        let members_url = format!(
            "{homeserver}/_matrix/client/v3/rooms/{}/joined_members",
            encode_uri_component(room_id)
        );
        let response = self
            .http
            .get(&members_url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let Members { joined } = response.json().await.map_err(|_| ())?;
        if !joined.get(own_user_id).is_some_and(Value::is_object) {
            return Err(());
        }
        Ok(joined)
    }

    /// Devices returned for joined members, excluding our own device.
    async fn room_member_devices(
        &self,
        homeserver: &str,
        token: &str,
        room_id: &str,
        own_user_id: &str,
        device_id: &str,
    ) -> Result<Vec<RoomMemberDevice>, ()> {
        let joined = self
            .joined_room_members(homeserver, token, room_id, own_user_id)
            .await?;
        let mut query_devices = serde_json::Map::new();
        for member in joined.keys() {
            query_devices.insert(member.clone(), json!([]));
        }
        let response = self
            .http
            .post(format!("{homeserver}/_matrix/client/v3/keys/query"))
            .bearer_auth(token)
            .json(&json!({"device_keys": query_devices}))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let body: Value = response.json().await.map_err(|_| ())?;
        if body
            .get("failures")
            .and_then(Value::as_object)
            .is_some_and(|failures| !failures.is_empty())
        {
            return Err(());
        }
        let device_keys = body
            .get("device_keys")
            .and_then(Value::as_object)
            .ok_or(())?;
        let mut devices = Vec::new();
        for (user_id, user_devices) in device_keys {
            if !joined.contains_key(user_id) {
                continue;
            }
            let Some(user_devices) = user_devices.as_object() else {
                continue;
            };
            for (device, device_key) in user_devices {
                if user_id == own_user_id && device == device_id {
                    continue;
                }
                let curve_key = format!("curve25519:{device}");
                let Some(curve) = device_key["keys"][curve_key.as_str()].as_str() else {
                    continue;
                };
                devices.push(RoomMemberDevice {
                    user_id: user_id.clone(),
                    device_id: device.clone(),
                    curve_key: curve.to_owned(),
                    signed_keys: device_key.clone(),
                });
            }
        }
        devices.sort_by(|left, right| {
            (&left.user_id, &left.device_id).cmp(&(&right.user_id, &right.device_id))
        });
        Ok(devices)
    }

    async fn device_curve_key(
        &self,
        homeserver: &str,
        token: &str,
        user_id: &str,
        device_id: &str,
    ) -> Result<String, ()> {
        let response = self
            .http
            .post(format!("{homeserver}/_matrix/client/v3/keys/query"))
            .bearer_auth(token)
            .json(&json!({"device_keys": {user_id: [device_id]}}))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let body: Value = response.json().await.map_err(|_| ())?;
        let curve_key = format!("curve25519:{device_id}");
        body.get("device_keys")
            .and_then(|devices| devices.get(user_id))
            .and_then(|devices| devices.get(device_id))
            .and_then(|device| device.get("keys"))
            .and_then(|keys| keys.get(curve_key.as_str()))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(())
    }

    /// Shares the room's current outbound Megolm session key with every
    /// joined member device (except this device) over Olm-encrypted
    /// `m.room_key` to-device messages, mirroring the TypeScript SDK crypto
    /// machine's share-before-send step. No-ops when the session was already
    /// shared with the same device set. Any homeserver failure aborts the
    /// encrypted send rather than publishing a key nobody else can decrypt.
    async fn share_room_key_with_members(
        &self,
        homeserver: &str,
        token: &str,
        room_id: &str,
        session_owner: &str,
        device_id: &str,
        own_user_id: &str,
    ) -> Result<(), ()> {
        let devices = self
            .room_member_devices(homeserver, token, room_id, own_user_id, device_id)
            .await?;
        let fingerprint: Vec<String> = devices
            .iter()
            .map(|device| {
                let ed_key_id = format!("ed25519:{}", device.device_id);
                json!([
                    device.user_id,
                    device.device_id,
                    device.curve_key,
                    device.signed_keys["keys"][ed_key_id.as_str()],
                ])
                .to_string()
            })
            .collect();
        let mut store = self
            .open_crypto_store(session_owner, device_id)
            .map_err(|_| ())?;
        if !store
            .room_key_share_pending(room_id, &fingerprint)
            .map_err(|_| ())?
        {
            return Ok(());
        }
        if devices.is_empty() {
            store
                .mark_room_key_shared(room_id, &fingerprint)
                .map_err(|_| ())?;
            return Ok(());
        }
        let mut claim_keys = serde_json::Map::new();
        for device in &devices {
            let user_keys = claim_keys
                .entry(device.user_id.clone())
                .or_insert_with(|| json!({}));
            user_keys[device.device_id.as_str()] = json!("signed_curve25519");
        }
        let response = self
            .http
            .post(format!("{homeserver}/_matrix/client/v3/keys/claim"))
            .bearer_auth(token)
            .json(&json!({"one_time_keys": claim_keys}))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let body: Value = response.json().await.map_err(|_| ())?;
        if body
            .get("failures")
            .and_then(Value::as_object)
            .is_some_and(|failures| !failures.is_empty())
        {
            return Err(());
        }
        let content = store.room_key_to_device_content(room_id).map_err(|_| ())?;
        let mut messages = serde_json::Map::new();
        for device in &devices {
            let delivery = store
                .matrix_key_delivery(
                    own_user_id,
                    &device.user_id,
                    &device.device_id,
                    &device.signed_keys,
                    &body,
                    &content,
                )
                .ok_or(())?;
            let targets = messages
                .entry(device.user_id.clone())
                .or_insert_with(|| json!({}));
            targets[&device.device_id] = delivery;
        }
        store.save_delivery_sessions().map_err(|_| ())?;
        let response = self
            .http
            .put(format!(
                "{homeserver}/_matrix/client/v3/sendToDevice/m.room.encrypted/{}",
                uuid::Uuid::new_v4()
            ))
            .bearer_auth(token)
            .json(&json!({"messages": messages}))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        store
            .mark_room_key_shared(room_id, &fingerprint)
            .map_err(|_| ())?;
        Ok(())
    }

    /// Answers one decrypted `m.room_key_request` when we hold the session:
    /// encrypts the room key to the requesting device and sends it over.
    /// Every failure is a silent skip (best-effort forwarding, like the SDK).
    async fn answer_room_key_request(
        &self,
        homeserver: &str,
        token: &str,
        sender_user: &str,
        request: &Value,
        store: &mut NativeMatrixCryptoStore,
    ) -> Result<(), ()> {
        if request["action"] != "request"
            || request["requested_algorithm"] != "m.megolm.v1.aes-sha2"
        {
            return Err(());
        }
        let room_id = request["room_id"].as_str().ok_or(())?;
        let session_id = request["session_id"].as_str().ok_or(())?;
        let device_id = request["requesting_device_id"].as_str().ok_or(())?;
        let content = store
            .room_key_response_content(room_id, session_id)
            .map_err(|_| ())?
            .ok_or(())?;
        let peer_key = self
            .device_curve_key(homeserver, token, sender_user, device_id)
            .await?;
        let plaintext = serde_json::to_string(&content).map_err(|_| ())?;
        let ciphertext = store
            .encrypt_olm_for_device(&peer_key, &plaintext)
            .map_err(|_| ())?;
        let sender_key = content["sender_key"].as_str().ok_or(())?;
        let response = self
            .http
            .put(format!(
                "{homeserver}/_matrix/client/v3/sendToDevice/m.room_key/{}",
                uuid::Uuid::new_v4()
            ))
            .bearer_auth(token)
            .json(&json!({"messages": {sender_user: {device_id: {
                "type": "m.room_key",
                "content": {"ciphertext": ciphertext, "sender_key": sender_key},
            }}}}))
            .send()
            .await
            .map_err(|_| ())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(())
        }
    }

    fn session_updated(&self, session: &PersistedSession) {
        self.save_session(session);
        self.notify_owner(&session.owner_id, MESSENGER_CHANGED);
    }

    fn save_session(&self, session: &PersistedSession) {
        let dir = self.sessions_dir();
        if std::fs::create_dir_all(&dir).is_ok()
            && let Ok(bytes) = serde_json::to_vec_pretty(session)
        {
            let path = self.session_file(&session.owner_id);
            let _ = std::fs::write(&path, bytes);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            }
        }
    }

    fn delete_session_file(&self, owner_id: &str) {
        let _ = std::fs::remove_file(self.session_file(owner_id));
    }

    /// Restore persisted owner sessions from disk (startup hook for `messengerConnection`).
    pub fn restore_persisted(&self) -> usize {
        let dir = self.sessions_dir();
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return 0;
        };
        let mut restored = 0usize;
        let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            if let Ok(bytes) = std::fs::read(&path)
                && let Ok(mut session) = serde_json::from_slice::<PersistedSession>(&bytes)
                && messenger_homeserver(&session.homeserver).is_ok()
            {
                if session.rooms.iter().any(|room| room.invited) {
                    // Recover pending invite state before starting fresh Teams joins.
                    session.invite_state_synced = false;
                }
                guard.entry(session.owner_id.clone()).or_insert(session);
                restored += 1;
            }
        }
        restored
    }

    fn probe_selected_peer(self: &Arc<Self>, owner_id: &str, room_id: &str) -> Option<()> {
        let (generation, homeserver, access_token, peer_id, requested_at) = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get_mut(owner_id)?;
            if session.sync_readiness != SyncReadiness::Ready {
                return None;
            }
            let room = session.rooms.iter().find(|room| room.id == room_id)?;
            let service = room.artwork.bridge_labels().0;
            if !service.0.iter().copied().eq("Matrix".encode_utf16()) {
                return None;
            }
            let counterpart = session.direct_rooms.get(room_id).map(String::as_str);
            let peer = room.artwork.peer(&session.user_id, counterpart)?;
            if !route_validation::valid_matrix_user_id(&peer.id) {
                return None;
            }
            let cached = session.peer_presence.get(&peer.id);
            let requested_at = Instant::now();
            if cached
                .is_some_and(|entry| now_ms() - entry.at < PEER_PRESENCE_TTL.as_millis() as f64)
                || session
                    .peer_presence_probes
                    .get(&peer.id)
                    .is_some_and(|last| requested_at.duration_since(*last) < PEER_PRESENCE_TTL)
            {
                return None;
            }
            session
                .peer_presence_probes
                .retain(|_, last| requested_at.duration_since(*last) < PEER_PRESENCE_TTL);
            session
                .peer_presence_probes
                .insert(peer.id.clone(), requested_at);
            (
                session.generation,
                session.homeserver.clone(),
                session.access_token.clone(),
                peer.id.clone(),
                requested_at,
            )
        };
        let service = self.clone();
        let owner_id = owner_id.to_owned();
        tokio::spawn(async move {
            let payload = service
                .fetch_peer_presence(&homeserver, &access_token, &peer_id)
                .await;
            let presence = payload["presence"]
                .as_str()
                .filter(|value| matches!(*value, "online" | "unavailable" | "offline"))
                .unwrap_or("unknown");
            let last_active_ago = payload["last_active_ago"]
                .as_f64()
                .filter(|value| *value >= 0.0);
            let changed = {
                let mut sessions = service.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let Some(session) = sessions.get_mut(&owner_id).filter(|session| {
                    // A newer sync update removes this probe's marker.
                    session.generation == generation
                        && session.peer_presence_probes.get(&peer_id) == Some(&requested_at)
                }) else {
                    return;
                };
                let previous = session.peer_presence.insert(
                    peer_id,
                    PresenceEntry {
                        presence: presence.to_owned(),
                        at: now_ms(),
                        last_active_ago,
                    },
                );
                previous.is_none_or(|entry| {
                    entry.presence != presence || entry.last_active_ago != last_active_ago
                })
            };
            if changed {
                service.notify_owner(&owner_id, MESSENGER_CHANGED);
            }
        });
        Some(())
    }

    async fn fetch_peer_presence(&self, homeserver: &str, token: &str, peer_id: &str) -> Value {
        let url = format!(
            "{homeserver}/_matrix/client/v3/presence/{}/status",
            encode_uri_component(peer_id)
        );
        self.fetch_small_matrix_event(url, token).await
    }

    async fn fetch_small_matrix_event(&self, url: String, token: &str) -> Value {
        let Ok(response) = self
            .http
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
        else {
            return Value::Null;
        };
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let Ok(chunk) = chunk else { return Value::Null };
            if bytes.len().saturating_add(chunk.len()) > 64 * 1024 {
                return Value::Null;
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).unwrap_or_default()
    }

    // Older cache files omitted the original ciphertext. Fetch only events
    // already visible in joined rooms, at most four per tick and once per run.
    async fn missing_ciphertext(
        &self,
        session: &str,
        generation: uuid::Uuid,
        homeserver: &str,
        token: &str,
    ) -> Vec<(String, String, Value)> {
        let missing = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(s) = guard.get(session).filter(|s| s.generation == generation) else {
                return vec![];
            };
            s.rooms
                .iter()
                .filter(|r| r.joined && r.id.starts_with('!'))
                .flat_map(|r| {
                    r.events
                        .iter()
                        .rev()
                        .filter(|e| {
                            e.unable_to_decrypt()
                                && e.pending_encrypted.is_none()
                                && e.id.starts_with('$')
                                && !r.redacted_event_ids.contains(&e.id)
                        })
                        .map(|e| (r.id.clone(), e.id.clone()))
                })
                .filter(|pair| !s.retried_events.contains(pair))
                .take(4)
                .collect::<Vec<_>>()
        };
        futures_util::stream::iter(missing)
            .map(|(room, id)| async move {
                let url = format!(
                    "{homeserver}/_matrix/client/v3/rooms/{}/event/{}",
                    encode_uri_component(&room),
                    encode_uri_component(&id)
                );
                let raw = tokio::time::timeout(
                    Duration::from_secs(3),
                    self.fetch_small_matrix_event(url, token),
                )
                .await
                .unwrap_or_default();
                (room, id, raw)
            })
            .buffer_unordered(4)
            .collect()
            .await
    }

    /// Background sync tick for `messengerConnection`.
    pub async fn sync_all_once(&self) {
        let snapshot: Vec<_> = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .values()
                .map(|s| {
                    (
                        s.owner_id.clone(),
                        s.generation,
                        s.membership_revision,
                        s.sync_ticks,
                        s.command_lock.state.clone(),
                        s.homeserver.clone(),
                        s.access_token.clone(),
                        s.user_id.clone(),
                        s.device_id.clone(),
                        // Recover the publisher of cached bridge state once without losing the sync token.
                        s.sync_readiness != SyncReadiness::Ready
                            && s.rooms
                                .iter()
                                .any(|room| room.joined && room.artwork.needs_bridge_state()),
                        // Older snapshots need full state to recover invites and encryption.
                        s.next_batch.clone().filter(|_| {
                            s.invite_state_synced
                                && s.rooms
                                    .iter()
                                    .all(|room| !room.joined || room.encrypted.is_some())
                        }),
                    )
                })
                .collect()
        };
        for (
            owner_id,
            generation,
            membership_revision,
            sync_ticks,
            command_lock,
            homeserver,
            access_token,
            user_id,
            device_id,
            full_state,
            since,
        ) in snapshot
        {
            let matches_snapshot = |s: &PersistedSession| {
                s.generation == generation
                    && s.membership_revision == membership_revision
                    && s.sync_ticks == sync_ticks
            };
            let current = || {
                self.sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&owner_id)
                    .is_some_and(matches_snapshot)
            };
            let cursor = since.as_deref().map(|since| SyncCursor {
                owner: &owner_id,
                generation,
                since,
                full_state,
            });
            // Wait for earlier commands, but let leave and logout proceed during the GET.
            {
                let _command = command_lock.lock().await;
                if !current() {
                    continue;
                }
            }
            let response = self
                .fetch_sync_body(&homeserver, &access_token, cursor.as_ref())
                .await;
            // Sync and sends persist the same device and room ratchets. Only open
            // the store after checking the response still belongs to this snapshot.
            let _command = command_lock.lock().await;
            if !current() {
                continue;
            }
            let mut crypto = None;
            let update = match response {
                Ok(body) => {
                    crypto = self.open_crypto_store(&owner_id, &device_id).ok();
                    self.process_sync(
                        &homeserver,
                        &access_token,
                        &user_id,
                        crypto.as_mut(),
                        cursor,
                        body,
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            if let Ok(delta) = &update
                && let Some(store) = crypto.as_mut()
            {
                let pending = {
                    let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                    guard
                        .get(&owner_id)
                        .filter(|s| matches_snapshot(s))
                        .map(|s| pending_sessions(&s.rooms, Some(delta)))
                        .unwrap_or_default()
                };
                // Bound recovery work so a slow server cannot hold up sends.
                let _ = tokio::time::timeout(
                    Duration::from_secs(2),
                    self.request_missing_keys(&homeserver, &access_token, &user_id, store, pending),
                )
                .await;
            }
            drop(_command);
            let recovered = if update.is_ok() && crypto.is_some() {
                self.missing_ciphertext(&owner_id, generation, &homeserver, &access_token)
                    .await
            } else {
                Vec::new()
            };
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(session) = guard.get_mut(&owner_id).filter(|s| matches_snapshot(s)) else {
                continue;
            };
            let Ok(mut update) = update else {
                if session.sync_readiness != SyncReadiness::Interrupted {
                    for room in &mut session.rooms {
                        room.typing = None;
                    }
                    self.typing_updated.notify_one();
                    session.sync_readiness = SyncReadiness::Interrupted;
                    self.notify_owner(&owner_id, MESSENGER_CHANGED);
                }
                continue;
            };
            let became_ready = session.sync_readiness != SyncReadiness::Ready;
            session.sync_readiness = SyncReadiness::Ready;
            if let Some(next_batch) = update.next_batch {
                session.next_batch = Some(next_batch);
            }
            session.invite_state_synced = true;
            let baselined = session.sync_ticks > 0;
            let mut changed = merge_rooms(&mut session.rooms, update.rooms, baselined);
            for (room_id, id, raw) in recovered {
                session.retried_events.insert((room_id.clone(), id.clone()));
                if raw["type"] == "m.room.encrypted"
                    && raw["room_id"] == room_id
                    && raw["event_id"] == id
                    && raw["content"]["ciphertext"].is_string()
                    && let Some(room) = session.rooms.iter_mut().find(|r| {
                        r.id == room_id && r.joined && !r.redacted_event_ids.contains(&id)
                    })
                    && let Some(event) = room.events.iter_mut().find(|e| {
                        e.id == id && e.unable_to_decrypt() && e.pending_encrypted.is_none()
                    })
                    && raw["sender"] == event.sender
                {
                    event.pending_encrypted = Some(raw);
                    update.retry_keys = true;
                }
            }
            for (sender, presence) in update.peer_presence {
                session.peer_presence_probes.remove(&sender);
                changed |= session.peer_presence.get(&sender).is_none_or(|old| {
                    old.presence != presence.presence
                        || old.last_active_ago != presence.last_active_ago
                });
                session.peer_presence.insert(sender, presence);
            }
            let now = tokio::time::Instant::now();
            let reschedule_typing = !update.typing.is_empty();
            for room in &mut session.rooms {
                if (room.joined || room.invited) && update.departed_rooms.contains(&room.id) {
                    room.joined = false;
                    room.invited = false;
                    changed = true;
                }
                changed |=
                    room.apply_typing(update.typing.remove(&room.id).unwrap_or_default(), now);
            }
            // Apply departures first. Keys can arrive on their own or with
            // membership changes, and restored sessions need one initial retry.
            if (became_ready || update.retry_keys)
                && let Some(store) = crypto.as_ref()
            {
                changed |= retry_cached_messages(&mut session.rooms, store);
            }
            if reschedule_typing {
                self.typing_updated.notify_one();
            }
            session
                .teams_invites
                .update(update.teams_invites, |room_id| {
                    session
                        .rooms
                        .iter()
                        .any(|room| room.id == room_id && room.invited)
                });
            if let Some(direct_rooms) = update.direct_rooms
                && session.direct_rooms != direct_rooms
            {
                session.direct_rooms = direct_rooms;
                changed = true;
            }
            session.sync_ticks = session.sync_ticks.saturating_add(1);
            self.save_session(session);
            if changed || became_ready {
                self.notify_owner(&owner_id, MESSENGER_CHANGED);
            }
        }
    }

    /// Background presence keepalive tick for `messengerPresence`.
    pub async fn refresh_presence_once(&self) {
        let targets: Vec<(String, String, String, String, String)> = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .values()
                .filter(|s| s.presence_keep && !s.presence_state.is_empty())
                .map(|s| {
                    (
                        s.owner_id.clone(),
                        s.homeserver.clone(),
                        s.access_token.clone(),
                        s.user_id.clone(),
                        s.presence_state.clone(),
                    )
                })
                .collect()
        };
        for (owner_id, homeserver, access_token, user_id, state) in targets {
            let url = format!(
                "{homeserver}/_matrix/client/v3/presence/{}/status",
                encode_uri_component(&user_id)
            );
            let res = self
                .http
                .put(&url)
                .bearer_auth(&access_token)
                .json(&json!({ "presence": state }))
                .send()
                .await;
            if res.is_ok_and(|r| r.status().is_success()) {
                let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(session) = guard.get_mut(&owner_id) {
                    session.presence_pings = session.presence_pings.saturating_add(1);
                }
            }
        }
    }

    /// Background lifecycle runner for `messengerConnection`.
    pub async fn run_connection_loop(self: Arc<Self>, stop: ProcessCancellation) {
        self.restore_persisted();
        let interval_ms = std::env::var("JAIT_MESSENGER_SYNC_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&ms| ms >= 50)
            .unwrap_or(30_000);
        tokio::select! {
            _ = stop.wait_cancelled() => {},
            _ = self.run_teams_invites() => {},
            _ = self.run_typing_expiry() => {},
            _ = async {
                loop {
                    self.sync_all_once().await;
                    tokio::time::sleep(Duration::from_millis(interval_ms)).await;
                }
            } => {},
        }
    }

    async fn run_typing_expiry(&self) {
        loop {
            let next_expiry = {
                let now = tokio::time::Instant::now();
                let mut next_expiry: Option<tokio::time::Instant> = None;
                let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                for session in sessions.values_mut() {
                    let mut changed = false;
                    for room in &mut session.rooms {
                        match room.typing.as_ref().map(|typing| typing.expires) {
                            Some(expiry) if expiry <= now => {
                                room.typing = None;
                                changed = true;
                            }
                            Some(expiry) => {
                                next_expiry =
                                    Some(next_expiry.map_or(expiry, |next| next.min(expiry)));
                            }
                            None => {}
                        }
                    }
                    if changed {
                        self.notify_owner(&session.owner_id, MESSENGER_CHANGED);
                    }
                }
                next_expiry
            };
            if let Some(expiry) = next_expiry {
                tokio::select! {
                    _ = tokio::time::sleep_until(expiry) => {},
                    _ = self.typing_updated.notified() => {},
                }
            } else {
                self.typing_updated.notified().await;
            }
        }
    }

    async fn run_teams_invites(&self) {
        loop {
            tokio::time::sleep(teams_invites::JOIN_INTERVAL).await;
            let owners: Vec<String> = self
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .filter(|session| session.teams_invites.due().is_some())
                .map(|session| session.owner_id.clone())
                .collect();
            futures_util::future::join_all(
                owners.iter().map(|owner| self.join_teams_invite(owner)),
            )
            .await;
        }
    }

    async fn join_teams_invite(&self, owner: &str) -> Option<()> {
        let (generation, _command) = self.lock_command(owner).await.ok()?;
        let (room_id, url, token) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get(owner).filter(|s| s.generation == generation)?;
            let room_id = session.teams_invites.due()?.to_owned();
            let url = format!(
                "{}/_matrix/client/v3/join/{}",
                session.homeserver,
                encode_uri_component(&room_id)
            );
            (room_id, url, session.access_token.clone())
        };
        let result =
            JoinResult::from_response(self.request_membership_action(url, &token).await).await;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(owner)
            .filter(|s| s.generation == generation)?;
        if matches!(result, JoinResult::Joined) {
            session.membership_revision += 1;
        }
        session.teams_invites.record(&room_id, result);
        Some(())
    }

    /// Background lifecycle runner for `messengerPresence`.
    pub async fn run_presence_loop(self: Arc<Self>, stop: ProcessCancellation) {
        let interval_ms = std::env::var("JAIT_MESSENGER_PRESENCE_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&ms| ms >= 50)
            .unwrap_or(60_000);
        loop {
            tokio::select! {
                _ = stop.wait_cancelled() => break,
                _ = tokio::time::sleep(Duration::from_millis(interval_ms)) => {
                    if stop.is_cancelled() {
                        break;
                    }
                    self.refresh_presence_once().await;
                }
            }
        }
    }

    /// Stop all active `teamsReauthFlowPoll` tasks on gateway shutdown.
    pub fn stop_all_reauth(&self) {
        let mut guard = self.reauth.lock().unwrap_or_else(|e| e.into_inner());
        for entry in guard.values_mut() {
            entry.cancel.cancel();
            if let Some(task) = entry.task.take() {
                task.abort();
            }
        }
        guard.clear();
    }

    // An incremental /sync usually omits the bridge and membership state.
    // Only reuse it for the same owner, connection and joined room.
    fn cached_bridge_state(
        &self,
        cursor: &SyncCursor<'_>,
        room_id: &str,
        bridge_update: bool,
    ) -> Option<RoomArtworkState> {
        if cursor.full_state {
            return None;
        }
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get(cursor.owner)
            .filter(|s| s.generation == cursor.generation)?;
        let room = session
            .rooms
            .iter()
            .find(|room| room.joined && room.id == room_id)?;
        (bridge_update || room.artwork.is_whatsapp_bridge()).then(|| room.artwork.clone())
    }

    async fn fetch_sync(
        &self,
        homeserver: &str,
        access_token: &str,
        user_id: &str,
        crypto: Option<&mut NativeMatrixCryptoStore>,
        cursor: Option<SyncCursor<'_>>,
    ) -> Result<SyncUpdate, String> {
        let body = self
            .fetch_sync_body(homeserver, access_token, cursor.as_ref())
            .await?;
        self.process_sync(homeserver, access_token, user_id, crypto, cursor, body)
            .await
    }

    async fn fetch_sync_body(
        &self,
        homeserver: &str,
        access_token: &str,
        cursor: Option<&SyncCursor<'_>>,
    ) -> Result<Value, String> {
        let mut url = format!("{homeserver}/_matrix/client/v3/sync?timeout=0");
        if let Some(cursor) = cursor {
            url.push_str("&since=");
            url.push_str(&encode_uri_component(cursor.since));
            if cursor.full_state {
                url.push_str("&full_state=true");
            }
        }
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .send()
            .await
            .map_err(|_| "Matrix sync failed".to_owned())?;
        if !resp.status().is_success() {
            return Err("Matrix sync returned error".into());
        }
        resp.json()
            .await
            .map_err(|_| "Invalid Matrix sync payload".to_owned())
    }

    async fn process_sync(
        &self,
        homeserver: &str,
        access_token: &str,
        user_id: &str,
        mut crypto: Option<&mut NativeMatrixCryptoStore>,
        cursor: Option<SyncCursor<'_>>,
        body: Value,
    ) -> Result<SyncUpdate, String> {
        let next_batch = body
            .get("next_batch")
            .and_then(Value::as_str)
            .map(str::to_owned);
        // Publish device and one-time keys once per pool refill so peers can
        // claim a one-time key instead of falling back to our identity key.
        // Upload failure never fails sync; the next sync retries.
        if let Some(store) = crypto.as_deref_mut()
            && store.one_time_keys_need_upload()
            && let Ok(upload_body) = store.device_keys_upload_body(user_id)
        {
            let uploaded = self
                .http
                .post(format!("{homeserver}/_matrix/client/v3/keys/upload"))
                .bearer_auth(access_token)
                .json(&upload_body)
                .send()
                .await
                .map(|response| response.status().is_success())
                .unwrap_or(false);
            if uploaded {
                let _ = store.mark_one_time_keys_uploaded();
            }
        }
        // Room keys shared by peers arrive as Olm-encrypted to-device events
        // in the same sync; import them before decrypting the timeline so
        // their events clear immediately. A bad message never fails sync.
        let mut retry_keys = false;
        let mut key_request_jobs: Vec<(String, Value)> = Vec::new();
        if let Some(store) = crypto.as_deref_mut()
            && let Some(events) = body.pointer("/to_device/events").and_then(Value::as_array)
        {
            for event in events {
                match event["type"].as_str() {
                    Some("m.room.encrypted") => {
                        retry_keys |= store.receive_matrix_room_key(user_id, event).is_some();
                    }
                    Some("m.room_key") => {
                        let (Some(sender_key), Some(ciphertext)) = (
                            event.pointer("/content/sender_key").and_then(Value::as_str),
                            event.pointer("/content/ciphertext").and_then(Value::as_str),
                        ) else {
                            continue;
                        };
                        retry_keys |= store
                            .decrypt_room_key_to_device(sender_key, ciphertext)
                            .is_ok();
                    }
                    Some("m.room_key_request") => {
                        let (Some(sender_key), Some(ciphertext), Some(sender)) = (
                            event.pointer("/content/sender_key").and_then(Value::as_str),
                            event.pointer("/content/ciphertext").and_then(Value::as_str),
                            event.get("sender").and_then(Value::as_str),
                        ) else {
                            continue;
                        };
                        if let Ok(content) = store.decrypt_to_device_content(sender_key, ciphertext)
                        {
                            // A request body claiming a different sender
                            // than the authenticated Olm envelope sender is
                            // ignored, matching the SDK crypto machine; the
                            // answer is encrypted to the queried device key
                            // for the envelope sender in any case.
                            let claimed_matches = content
                                .get("sender_key")
                                .and_then(Value::as_str)
                                .is_none_or(|claimed| claimed == sender_key);
                            if claimed_matches {
                                key_request_jobs.push((sender.to_owned(), content));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        for (sender_user, request) in &key_request_jobs {
            if let Some(store) = crypto.as_deref_mut() {
                let _ = self
                    .answer_room_key_request(homeserver, access_token, sender_user, request, store)
                    .await;
            }
        }
        let invites = body.pointer("/rooms/invite").and_then(Value::as_object);
        let departed = body.pointer("/rooms/leave").and_then(Value::as_object);
        let mut rooms = Vec::new();
        let mut typing = HashMap::new();
        let mut teams_invites = TeamsInvites::default();
        for (joined, room_path, state_path) in [
            (true, "/rooms/join", "/state/events"),
            (false, "/rooms/invite", "/invite_state/events"),
        ] {
            let Some(room_map) = body.pointer(room_path).and_then(Value::as_object) else {
                continue;
            };
            for (room_id, room_val) in room_map {
                if departed.is_some_and(|rooms| rooms.contains_key(room_id))
                    || (joined && invites.is_some_and(|rooms| rooms.contains_key(room_id)))
                {
                    continue;
                }
                let state_events = room_val.pointer(state_path).and_then(Value::as_array);
                if !joined
                    && state_events
                        .is_some_and(|events| teams_invites::from_teams_bot(user_id, events))
                {
                    teams_invites.enqueue(room_id.clone());
                }
                let room_avatar = state_events
                    .into_iter()
                    .flatten()
                    .rev()
                    .filter(|event| event["type"] == "m.room.avatar")
                    .find_map(|event| event.pointer("/content/url").and_then(Value::as_str))
                    .map(str::to_owned);
                let joined_timeline = joined
                    .then(|| {
                        room_val
                            .pointer("/timeline/events")
                            .and_then(Value::as_array)
                    })
                    .flatten();
                let mut artwork = RoomArtworkState::from_sync_room(room_val, joined);
                let bridge_update = artwork.is_whatsapp_bridge();
                let state_update = artwork.has_member_or_bridge_state();
                let encrypted_timeline = joined_timeline
                    .is_some_and(|events| events.iter().any(|e| e["type"] == "m.room.encrypted"));
                if joined
                    && (state_update || encrypted_timeline)
                    && let Some(cursor) = &cursor
                    && let Some(mut cached) =
                        self.cached_bridge_state(cursor, room_id, bridge_update)
                {
                    let changed = cached.merge(artwork);
                    retry_keys |= changed && state_update;
                    artwork = cached;
                }
                retry_keys |= joined && bridge_update;
                let decrypted_timeline = decrypt_room_events(
                    crypto
                        .as_deref()
                        .map(|store| RoomCrypto {
                            store,
                            artwork: &artwork,
                        })
                        .as_ref(),
                    room_id,
                    joined_timeline.into_iter().flatten().cloned(),
                );
                let (mut events, redacted_event_ids) =
                    parse_timeline_events(decrypted_timeline.iter(), room_avatar.as_deref());
                events.retain(|event| !redacted_event_ids.contains(&event.id));
                if events.len() > MAX_TIMELINE_EVENTS {
                    events.drain(..events.len() - MAX_TIMELINE_EVENTS);
                }
                let encrypted = state_events
                    .into_iter()
                    .chain(joined_timeline)
                    .flatten()
                    .any(|event| {
                        matches!(
                            event["type"].as_str(),
                            Some("m.room.encryption" | "m.room.encrypted")
                        )
                    });
                if joined {
                    let updates = typing::from_sync_room(room_val, user_id);
                    if !updates.is_empty() {
                        typing.insert(room_id.clone(), updates);
                    }
                }
                rooms.push(LoadedRoom {
                    id: room_id.clone(),
                    name: room_id.clone(),
                    joined,
                    invited: !joined,
                    encrypted: (joined || encrypted).then_some(encrypted),
                    marked_unread: room_account_data_flag(room_val, "m.marked_unread", "unread"),
                    hidden: room_account_data_flag(room_val, "net.jait.hidden", "hidden"),
                    avatar_mxc: room_avatar,
                    read_state: RoomReadState {
                        own_receipts: own_room_receipts(room_val, user_id),
                        ..RoomReadState::default()
                    },
                    history: joined
                        .then(|| {
                            room_val
                                .pointer("/timeline/prev_batch")
                                .and_then(Value::as_str)
                        })
                        .flatten()
                        .filter(|cursor| !cursor.is_empty())
                        .map(|cursor| HistoryCursor::Previous(cursor.to_owned())),
                    artwork,
                    typing: None,
                    events,
                    redacted_event_ids,
                });
            }
        }
        let departed_rooms = departed
            .into_iter()
            .flat_map(|rooms| rooms.keys().cloned())
            .collect();
        if let Some(store) = crypto {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                self.request_missing_keys(
                    homeserver,
                    access_token,
                    user_id,
                    store,
                    pending_sessions(&rooms, None),
                ),
            )
            .await;
        }
        Ok(SyncUpdate {
            retry_keys,
            next_batch,
            rooms,
            typing,
            peer_presence: matrix_presence_entries(&body["presence"]).collect(),
            departed_rooms,
            teams_invites,
            direct_rooms: sync_direct_rooms(&body),
        })
    }

    async fn request_missing_keys(
        &self,
        homeserver: &str,
        access_token: &str,
        user_id: &str,
        store: &mut NativeMatrixCryptoStore,
        pending: Vec<MissingSession>,
    ) {
        let Some(own_device) = store.device_id() else {
            return;
        };
        let mut remaining = 8;
        let mut by_room = HashMap::new();
        for MissingSession {
            room,
            session,
            sender,
            bridge_bot,
            sender_key,
        } in pending
        {
            let needed = match &bridge_bot {
                Some(bot) => store.needs_bridge_key_request(&room, &session, bot),
                None => !store
                    .pending_key_requests(&room, std::slice::from_ref(&session))
                    .is_empty(),
            };
            if !needed {
                continue;
            }
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            if !by_room.contains_key(&room) {
                let devices = self
                    .room_member_devices(homeserver, access_token, &room, user_id, &own_device)
                    .await;
                by_room.insert(room.clone(), devices);
            }
            let Ok(devices) = &by_room[&room] else {
                continue;
            };
            // A bridge contact generally has no devices. A missing deprecated
            // sender_key is unambiguous only for a single joined bot device.
            // A real Matrix device in the same room can still own its own key.
            let direct = bridge_bot.is_some()
                && sender_key.as_ref().is_some_and(|key| {
                    devices
                        .iter()
                        .any(|d| d.user_id == sender && d.curve_key == *key)
                });
            let (owner, sender_key) = if let Some(bot) = &bridge_bot
                && !direct
            {
                let mut candidates = devices.iter().filter(|device| {
                    device.user_id == *bot
                        && sender_key
                            .as_ref()
                            .is_none_or(|key| *key == device.curve_key)
                });
                let Some(device) = candidates.next() else {
                    continue;
                };
                if candidates.next().is_some() {
                    continue;
                }
                (bot, &device.curve_key)
            } else if let Some(key) = &sender_key {
                if direct
                    && store
                        .pending_key_requests(&room, std::slice::from_ref(&session))
                        .is_empty()
                {
                    continue;
                }
                (&sender, key)
            } else {
                continue;
            };
            let request = json!({
                "action":"request", "request_id":uuid::Uuid::new_v4().to_string(),
                "requesting_device_id":own_device,
                "body":{"algorithm":"m.megolm.v1.aes-sha2", "room_id":room,
                    "session_id":session, "sender_key":sender_key}
            });
            let mut messages = serde_json::Map::new();
            for device in devices {
                if device.user_id != user_id
                    && (device.user_id != *owner
                        || (bridge_bot.is_some() && device.curve_key != *sender_key))
                {
                    continue;
                }
                let targets = messages
                    .entry(device.user_id.clone())
                    .or_insert_with(|| json!({}));
                targets[&device.device_id] = request.clone();
            }
            if messages.is_empty() {
                continue;
            }
            let sent = self
                .http
                .put(format!(
                    "{homeserver}/_matrix/client/v3/sendToDevice/m.room_key_request/{}",
                    uuid::Uuid::new_v4()
                ))
                .bearer_auth(access_token)
                .json(&json!({"messages":messages}))
                .send()
                .await
                .is_ok_and(|response| response.status().is_success());
            if sent {
                let _ = store.mark_key_requested(&room, &session, owner, sender_key);
            }
        }
    }

    async fn lock_command(&self, owner: &str) -> Result<(uuid::Uuid, CommandGuard), ()> {
        let (generation, command_lock) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get(owner).ok_or(())?;
            (session.generation, session.command_lock.clone())
        };
        Ok((generation, command_lock.lock_owned().await))
    }

    async fn open_direct_room(&self, owner: &str, target_user: &str) -> Result<String, ()> {
        let (generation, _command) = self.lock_command(owner).await?;
        self.open_direct_room_locked(owner, target_user, |session| {
            session.generation == generation
        })
        .await
    }

    async fn open_direct_room_locked(
        &self,
        owner: &str,
        target_user: &str,
        authorized: impl Fn(&PersistedSession) -> bool,
    ) -> Result<String, ()> {
        let (endpoint, access_token) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get(owner)
                .filter(|session| authorized(session))
                .ok_or(())?;
            if let Some(room) = session
                .rooms
                .iter()
                .find(|room| room.joined && room.artwork.is_joined_pair_with(target_user))
            {
                return Ok(room.id.clone());
            }
            (
                format!("{}/_matrix/client/v3/createRoom", session.homeserver),
                session.access_token.clone(),
            )
        };
        let response = self
            .http
            .post(endpoint)
            .bearer_auth(access_token)
            .json(&json!({
                "is_direct": true,
                "invite": [target_user],
                "preset": "trusted_private_chat",
                "initial_state": [{
                    "type": "m.room.encryption",
                    "state_key": "",
                    "content": {"algorithm": "m.megolm.v1.aes-sha2"}
                }]
            }))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let payload: Value = response.json().await.map_err(|_| ())?;
        let room_id = payload["room_id"]
            .as_str()
            .filter(|id| is_valid_room_id(id))
            .ok_or(())?;
        let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        sessions
            .get(owner)
            .filter(|session| authorized(session))
            .ok_or(())?;
        Ok(room_id.to_owned())
    }

    async fn change_room_membership(
        &self,
        owner: &str,
        room_id: &str,
        action: &str,
    ) -> Result<(), ()> {
        let (generation, _command) = self.lock_command(owner).await?;
        let (base, token, needs_leave) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get(owner)
                .filter(|session| session.generation == generation)
                .ok_or(())?;
            let needs_leave = if action == "remove" {
                let room = session
                    .rooms
                    .iter()
                    .find(|room| room.id == room_id)
                    .ok_or(())?;
                room.joined || room.invited
            } else {
                action == "leave"
            };
            (
                format!("{}/_matrix/client/v3", session.homeserver),
                session.access_token.clone(),
                needs_leave,
            )
        };
        let encoded_room = encode_uri_component(room_id);
        let room_endpoint = format!("{base}/rooms/{encoded_room}");
        if needs_leave {
            self.post_membership_action(format!("{room_endpoint}/leave"), &token)
                .await?;
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get_mut(owner)
                .filter(|session| session.generation == generation)
                .ok_or(())?;
            // A response fetched before Matrix accepted leave cannot restore membership.
            session.membership_revision += 1;
            session.teams_invites.retain(|queued| queued != room_id);
            if action == "leave" {
                session.rooms.retain(|room| room.id != room_id);
                self.session_updated(session);
                return Ok(());
            }
            if let Some(room) = session.rooms.iter_mut().find(|room| room.id == room_id) {
                room.joined = false;
                room.invited = false;
                room.typing = None;
            }
            self.session_updated(session);
        }
        let endpoint = if action == "join" {
            format!("{base}/join/{encoded_room}")
        } else {
            format!("{room_endpoint}/forget")
        };
        self.post_membership_action(endpoint, &token).await?;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(owner)
            .filter(|session| session.generation == generation)
            .ok_or(())?;
        session.membership_revision += 1;
        if action == "join" {
            session.teams_invites.mark_joined(room_id);
        }
        if action == "remove" {
            session.rooms.retain(|room| room.id != room_id);
            self.session_updated(session);
        }
        // Joining becomes visible through the next Matrix sync.
        Ok(())
    }

    async fn post_membership_action(&self, url: String, token: &str) -> Result<(), ()> {
        let response = self
            .request_membership_action(url, token)
            .await
            .map_err(|_| ())?;
        response.status().is_success().then_some(()).ok_or(())
    }

    async fn request_membership_action(
        &self,
        url: String,
        token: &str,
    ) -> Result<reqwest::Response, reqwest::Error> {
        self.http
            .post(url)
            .bearer_auth(token)
            .json(&json!({}))
            .send()
            .await
    }

    async fn send_attachment(
        &self,
        owner: &str,
        input: &Value,
        bytes: Vec<u8>,
    ) -> Result<String, ()> {
        let room_id = input["roomId"].as_str().ok_or(())?;
        let filename = input["name"].as_str().ok_or(())?;
        let mime = input["mime"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or("application/octet-stream");
        let caption = input["caption"]
            .as_str()
            .map(js_trim)
            .filter(|caption| !caption.is_empty())
            .unwrap_or(filename);
        let size = bytes.len();
        let (generation, _command) = self.lock_command(owner).await?;
        let (homeserver, token, session_owner, device_id, own_user_id, encrypted) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get(owner).ok_or(())?;
            let (_, encrypted) = writable_room(session, generation, room_id).ok_or(())?;
            (
                session.homeserver.clone(),
                session.access_token.clone(),
                session.owner_id.clone(),
                session.device_id.clone(),
                session.user_id.clone(),
                encrypted,
            )
        };
        let still_writable = || {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get(owner).ok_or(())?;
            let (_, current_encryption) = writable_room(session, generation, room_id).ok_or(())?;
            (current_encryption == encrypted).then_some(()).ok_or(())
        };
        let (upload_bytes, encrypted_file) = if encrypted {
            // The local joined flag can be stale. Do not upload even encrypted bytes
            // until the homeserver confirms the sender. Key sharing fetches a new
            // roster after upload, so a change in membership cannot reuse this one.
            self.joined_room_members(&homeserver, &token, room_id, &own_user_id)
                .await?;
            still_writable()?;
            let media = encrypt_media(&bytes).map_err(|_| ())?;
            (media.ciphertext, Some(media.file))
        } else {
            (bytes, None)
        };
        let upload_mime = if encrypted {
            "application/octet-stream"
        } else {
            mime
        };
        let mut upload_url =
            url::Url::parse(&format!("{homeserver}/_matrix/media/v3/upload")).map_err(|_| ())?;
        if !encrypted {
            upload_url
                .query_pairs_mut()
                .append_pair("filename", filename);
        }
        let response = self
            .http
            .post(upload_url)
            .header(header::CONTENT_TYPE, upload_mime)
            .bearer_auth(&token)
            .timeout(Duration::from_secs(60))
            .body(upload_bytes)
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let upload: Value = response.json().await.map_err(|_| ())?;
        let media = upload["content_uri"]
            .as_str()
            .filter(|uri| uri.len() <= 2048 && mxc_location(uri).is_some())
            .ok_or(())?;
        // The uploaded bytes and room event must use the same encryption state.
        still_writable()?;
        let msgtype = if matrix_image_mime(mime) {
            "m.image"
        } else {
            "m.file"
        };
        let mut content = json!({
            "msgtype": msgtype, "body": caption, "filename": filename, "url": media,
            "info": {"mimetype": mime, "size": size},
        });
        if let Some(mut file) = encrypted_file {
            file["url"] = json!(media);
            content["file"] = file;
            if let Some(object) = content.as_object_mut() {
                object.remove("url");
            }
        }
        if input["viewOnce"] == true {
            content["com.beeper.view_once"] = json!(true);
        }
        if encrypted {
            self.share_room_key_with_members(
                &homeserver,
                &token,
                room_id,
                &session_owner,
                &device_id,
                &own_user_id,
            )
            .await?;
            still_writable()?;
        }
        let (send_type, send_content) = if encrypted {
            let mut store = self
                .open_crypto_store(&session_owner, &device_id)
                .map_err(|_| ())?;
            encrypt_room_send(&mut store, room_id, "m.room.message", &content, &device_id)
                .map_err(|_| ())?
        } else {
            ("m.room.message".to_string(), content.clone())
        };
        let response = self
            .http
            .put(format!(
                "{homeserver}/_matrix/client/v3/rooms/{}/send/{}/{}",
                encode_uri_component(room_id),
                encode_uri_component(&send_type),
                uuid::Uuid::new_v4()
            ))
            .bearer_auth(&token)
            .json(&send_content)
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let sent: Value = response.json().await.map_err(|_| ())?;
        let event_id = sent["event_id"]
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or(())?;
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions.get_mut(owner).ok_or(())?;
        let index = writable_room(session, generation, room_id).ok_or(())?.0;
        let room = &mut session.rooms[index];
        if !room.redacted_event_ids.contains(event_id)
            && !room.events.iter().any(|event| event.id == event_id)
        {
            let mut event = json!({
                "type": "m.room.message", "event_id": event_id, "sender": session.user_id,
                "origin_server_ts": chrono::Utc::now().timestamp_millis(), "content": content,
            });
            if encrypted {
                event["unsigned"] = json!({"jaitEncrypted": true});
            }
            room.events
                .extend(parse_timeline_events([&event], room.avatar_mxc.as_deref()).0);
            self.session_updated(session);
        }
        Ok(event_id.to_owned())
    }

    async fn set_room_hidden(&self, owner: &str, room_id: &str, hidden: bool) -> Result<(), ()> {
        let (generation, _command) = self.lock_command(owner).await?;
        let (url, token) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get(owner)
                .filter(|session| session.generation == generation)
                .ok_or(())?;
            if !session.rooms.iter().any(|room| room.id == room_id) {
                return Err(());
            }
            (
                format!(
                    "{}/_matrix/client/v3/user/{}/rooms/{}/account_data/net.jait.hidden",
                    session.homeserver,
                    encode_uri_component(&session.user_id),
                    encode_uri_component(room_id)
                ),
                session.access_token.clone(),
            )
        };
        let response = self
            .http
            .put(url)
            .bearer_auth(token)
            .json(&json!({"hidden": hidden}))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(owner)
            .filter(|session| session.generation == generation)
            .ok_or(())?;
        let room = session
            .rooms
            .iter_mut()
            .find(|room| room.id == room_id)
            .ok_or(())?;
        room.hidden = Some(hidden);
        self.session_updated(session);
        Ok(())
    }

    async fn set_room_read_state(
        &self,
        owner: &str,
        room_id: &str,
        unread: bool,
        requested_event: Option<&str>,
    ) -> Result<(), ()> {
        let (generation, _command) = self.lock_command(owner).await?;
        let (matrix_room, account_data, token, advance_to, read_timestamp) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get(owner)
                .filter(|s| s.generation == generation)
                .ok_or(())?;
            let room = session
                .rooms
                .iter()
                .find(|room| room.id == room_id && room.joined)
                .ok_or(())?;
            let (advance_to, read_timestamp) = if unread {
                (None, None)
            } else {
                let requested = match requested_event {
                    Some(id) => Some(
                        room.events
                            .iter()
                            .position(|event| event.id == id)
                            .ok_or(())?,
                    ),
                    None => room.events.len().checked_sub(1),
                };
                let confirmed = room
                    .events
                    .iter()
                    .rposition(|event| room.read_state.own_receipts.contains_key(&event.id));
                let advance_to = requested
                    .filter(|index| Some(*index) > confirmed)
                    .map(|index| room.events[index].id.clone());
                let timestamp = match (requested_event, requested) {
                    (Some(_), Some(index)) => room.events[index].timestamp,
                    _ => chrono::Utc::now().timestamp_millis(),
                };
                (advance_to, Some(timestamp))
            };
            let room_id = encode_uri_component(room_id);
            (
                format!("{}/_matrix/client/v3/rooms/{room_id}", session.homeserver),
                format!(
                    "{}/_matrix/client/v3/user/{}/rooms/{room_id}/account_data/m.marked_unread",
                    session.homeserver,
                    encode_uri_component(&session.user_id),
                ),
                session.access_token.clone(),
                advance_to,
                read_timestamp,
            )
        };
        if let Some(event_id) = &advance_to {
            let response = self
                .http
                .post(format!("{matrix_room}/read_markers"))
                .bearer_auth(&token)
                .json(&json!({"m.fully_read": event_id, "m.read": event_id}))
                .send()
                .await
                .map_err(|_| ())?;
            if !response.status().is_success() {
                return Err(());
            }
        }
        if let Some(read_timestamp) = read_timestamp {
            let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions
                .get_mut(owner)
                .filter(|s| s.generation == generation)
                .ok_or(())?;
            let room = session
                .rooms
                .iter_mut()
                .find(|room| room.id == room_id && room.joined)
                .ok_or(())?;
            room.read_state.marker = room.read_state.marker.max(read_timestamp);
            if let Some(event_id) = advance_to {
                room.read_state
                    .own_receipts
                    .insert(event_id, chrono::Utc::now().timestamp_millis());
            }
            // Preserve the read marker if the separate account-data write fails.
            self.save_session(session);
        }
        let response = self
            .http
            .put(account_data)
            .bearer_auth(token)
            .json(&json!({"unread": unread}))
            .send()
            .await
            .map_err(|_| ())?;
        if !response.status().is_success() {
            return Err(());
        }
        let mut sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
        let session = sessions
            .get_mut(owner)
            .filter(|s| s.generation == generation)
            .ok_or(())?;
        let room = session
            .rooms
            .iter_mut()
            .find(|room| room.id == room_id && room.joined)
            .ok_or(())?;
        room.marked_unread = Some(unread);
        self.session_updated(session);
        Ok(())
    }

    async fn load_earlier(
        &self,
        owner: &str,
        room_id: &str,
        authorized: impl Fn(&PersistedSession) -> bool,
    ) -> Result<(), ()> {
        let (generation, membership_revision, endpoint, access_token, count, device_id) = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = guard
                .get(owner)
                .filter(|session| {
                    session.sync_readiness == SyncReadiness::Ready && authorized(session)
                })
                .ok_or(())?;
            let room = session
                .rooms
                .iter()
                .find(|room| room.id == room_id && room.joined)
                .ok_or(())?;
            (
                session.generation,
                session.membership_revision,
                format!(
                    "{}/_matrix/client/v3/rooms/{}/messages",
                    session.homeserver,
                    encode_uri_component(room_id)
                ),
                session.access_token.clone(),
                room.timeline_message_count(),
                session.device_id.clone(),
            )
        };
        let crypto = self.open_crypto_store(owner, &device_id).ok();
        let mut expected_cursor: Option<String> = None;
        for _ in 0..5 {
            let (cursor, limit) = {
                let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
                let session = guard
                    .get(owner)
                    .filter(|session| {
                        session.generation == generation
                            && session.membership_revision == membership_revision
                            && authorized(session)
                    })
                    .ok_or(())?;
                let room = session
                    .rooms
                    .iter()
                    .find(|room| room.id == room_id && room.joined)
                    .ok_or(())?;
                let Some(HistoryCursor::Previous(cursor)) = &room.history else {
                    return Ok(());
                };
                let limit = MAX_TIMELINE_EVENTS
                    .saturating_sub(room.events.len())
                    .min(100);
                if limit == 0
                    || expected_cursor
                        .as_ref()
                        .is_some_and(|expected| expected != cursor)
                {
                    return Ok(());
                }
                (cursor.clone(), limit)
            };
            let url = format!(
                "{endpoint}?from={}&dir=b&limit={limit}",
                encode_uri_component(&cursor)
            );
            let data: Value = self
                .http
                .get(url)
                .bearer_auth(&access_token)
                .send()
                .await
                .map_err(|_| ())?
                .error_for_status()
                .map_err(|_| ())?
                .json()
                .await
                .map_err(|_| ())?;
            let chunk = data
                .get("chunk")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            let next = data
                .get("end")
                .and_then(Value::as_str)
                .filter(|end| !end.is_empty() && *end != cursor)
                .filter(|_| !chunk.is_empty());
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = guard
                .get_mut(owner)
                .filter(|session| {
                    session.generation == generation
                        && session.membership_revision == membership_revision
                        && authorized(session)
                })
                .ok_or(())?;
            let room = session
                .rooms
                .iter_mut()
                .find(|room| room.id == room_id && room.joined)
                .ok_or(())?;
            if !matches!(&room.history, Some(HistoryCursor::Previous(current)) if *current == cursor)
            {
                return Ok(());
            }
            let limit = limit.min(MAX_TIMELINE_EVENTS.saturating_sub(room.events.len()));
            if limit == 0 {
                return Ok(());
            }
            let decrypted = decrypt_room_events(
                crypto
                    .as_ref()
                    .map(|store| RoomCrypto {
                        store,
                        artwork: &room.artwork,
                    })
                    .as_ref(),
                room_id,
                chunk[..limit.min(chunk.len())].iter().rev().cloned(),
            );
            let (mut older, redactions) =
                parse_timeline_events(decrypted.iter(), room.avatar_mxc.as_deref());
            room.redacted_event_ids.extend(redactions);
            room.events
                .retain(|event| !room.redacted_event_ids.contains(&event.id));
            let mut ids = room
                .events
                .iter()
                .map(|event| event.id.clone())
                .collect::<HashSet<_>>();
            older.retain(|event| {
                !room.redacted_event_ids.contains(&event.id) && ids.insert(event.id.clone())
            });
            older.append(&mut room.events);
            room.events = older;
            room.history = Some(next.map_or(HistoryCursor::Exhausted, |next| {
                HistoryCursor::Previous(next.to_owned())
            }));
            let visible = room.timeline_message_count();
            self.save_session(session);
            if visible > count || next.is_none() {
                break;
            }
            expected_cursor = next.map(str::to_owned);
        }
        Ok(())
    }

    async fn fetch_mxc(&self, owner_id: &str, mxc_url: &str) -> Result<Vec<u8>, String> {
        let (homeserver, access_token) = {
            let guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(session) = guard.get(owner_id) else {
                return Err("Not connected".into());
            };
            (session.homeserver.clone(), session.access_token.clone())
        };
        self.fetch_mxc_with_session(&homeserver, &access_token, mxc_url, Duration::from_secs(15))
            .await
    }

    async fn fetch_mxc_with_session(
        &self,
        homeserver: &str,
        access_token: &str,
        mxc_url: &str,
        timeout: Duration,
    ) -> Result<Vec<u8>, String> {
        let (server, media_id) =
            mxc_location(mxc_url).ok_or_else(|| "Invalid mxc URL".to_owned())?;
        let url = format!(
            "{homeserver}/_matrix/media/v3/download/{}/{}",
            encode_uri_component(server),
            encode_uri_component(media_id)
        );
        let resp = self
            .http
            .get(&url)
            .bearer_auth(access_token)
            .timeout(timeout)
            .send()
            .await
            .map_err(|_| "Failed to fetch Matrix media".to_owned())?;
        if !resp.status().is_success() {
            return Err("Matrix media unavailable".into());
        }
        let mut bytes = Vec::new();
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| "Failed reading media stream".to_owned())?;
            if bytes.len().saturating_add(chunk.len()) > MAX_MEDIA_BYTES {
                return Err("Media exceeds size limit".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }

    async fn fetch_notification_jpeg(
        &self,
        homeserver: &str,
        access_token: &str,
        media: (&str, Option<Value>),
        timeout: Duration,
        side: u32,
    ) -> Option<Vec<u8>> {
        tokio::time::timeout(timeout, async {
            let slot = NOTIFICATION_ARTWORK_SLOTS.acquire().await.ok()?;
            let (mxc_url, file) = media;
            let mut bytes = self
                .fetch_mxc_with_session(homeserver, access_token, mxc_url, timeout)
                .await
                .ok()?;
            tokio::task::spawn_blocking(move || {
                // Keep the slot until the decoder exits, including when a request times out.
                let _slot = slot;
                if let Some(file) = file {
                    attachment::decrypt_attachment(&mut bytes, &file)?;
                }
                render_notification_jpeg(&bytes, side)
            })
            .await
            .ok()?
        })
        .await
        .ok()?
    }

    fn can_serve_notification(
        &self,
        owner_id: &str,
        generation: uuid::Uuid,
        room_id: &str,
        event_id: &str,
    ) -> bool {
        self.sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(owner_id)
            .is_some_and(|session| {
                session.generation == generation
                    && session.rooms.iter().any(|room| {
                        room.id == room_id && room.notification_event(event_id).is_some()
                    })
            })
    }

    async fn matrix_avatar_url(
        &self,
        homeserver: &str,
        access_token: &str,
        path: &str,
        timeout: Duration,
    ) -> Option<String> {
        let response = self
            .http
            .get(format!("{homeserver}{path}"))
            .bearer_auth(access_token)
            .timeout(timeout)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.ok()?;
            if bytes.len().saturating_add(chunk.len()) > 64 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let profile: Value = serde_json::from_slice(&bytes).ok()?;
        profile.get("avatar_url")?.as_str().map(str::to_owned)
    }

    /// Refresh the status for connected clients and after a Teams reauthentication applies.
    pub async fn run_bridge_status_probe(self: Arc<Self>, stop: ProcessCancellation) {
        let period = std::env::var("JAIT_MESSENGER_BRIDGE_STATUS_INTERVAL_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|&ms| ms >= 50)
            .map(Duration::from_millis)
            .unwrap_or(Duration::from_secs(60));
        let configured =
            std::env::var("JAIT_TEAMS_STATUS_CMD").is_ok_and(|cmd| !js_trim(&cmd).is_empty());
        let start = tokio::time::Instant::now() + period;
        let mut ticks = tokio::time::interval_at(start, period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last_status = None;
        loop {
            let force = tokio::select! {
                biased;
                _ = stop.wait_cancelled() => break,
                _ = self.refresh_bridge_status.notified() => true,
                _ = ticks.tick(), if configured => {
                    if !self.ws_hub().is_some_and(|hub| !hub.live_surfaces(None).is_empty()) {
                        continue;
                    }
                    false
                }
            };
            let status = tokio::select! {
                biased;
                _ = stop.wait_cancelled() => break,
                status = self.probe_bridge_statuses(force) => status,
            };
            let fingerprint: Vec<_> = status
                .into_iter()
                .map(|mut bridge| {
                    if let Some(fields) = bridge.as_object_mut() {
                        fields.remove("checkedAt");
                    }
                    bridge
                })
                .collect();
            if last_status.as_ref() == Some(&fingerprint) {
                continue;
            }
            last_status = Some(fingerprint);
            if let Some(hub) = self.ws_hub() {
                hub.broadcast_messenger_bridge_status_changed();
            }
        }
    }

    async fn probe_bridge_statuses(&self, force: bool) -> Vec<Value> {
        let requested_at = Instant::now();
        let _probe = self.bridge_probe.lock().await;
        {
            let guard = self.bridge_cache.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.as_ref()
                && (cached.fetched_at >= requested_at
                    || (!force && cached.fetched_at.elapsed() < BRIDGE_CACHE_TTL))
            {
                return cached.bridges.clone();
            }
        }
        // Project the known status fields before either caching or broadcasting.
        // A probe cannot supply the platform, timestamp, or reauthentication command.
        let status = match std::env::var("JAIT_TEAMS_STATUS_CMD") {
            Ok(cmd) if !js_trim(&cmd).is_empty() => match teams_host::probe(js_trim(&cmd)).await {
                Ok(stdout) => bridge_status::from_probe(&stdout),
                Err(()) => bridge_status::fallback("error", "Teams bridge status probe failed."),
            },
            _ => bridge_status::fallback("unknown", "No Teams bridge probe configured."),
        };
        let bridges = vec![status];
        let mut guard = self.bridge_cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(BridgeCache {
            bridges: bridges.clone(),
            fetched_at: Instant::now(),
        });
        bridges
    }
}

fn sync_direct_rooms(body: &Value) -> Option<HashMap<String, String>> {
    let content = body
        .pointer("/account_data/events")?
        .as_array()?
        .iter()
        .rev()
        .filter(|event| event["type"] == "m.direct")
        .filter_map(|event| event.get("content"))
        .find(|content| content.is_object() || content.is_array())?;
    Some(
        content
            .as_object()
            .into_iter()
            .flatten()
            .flat_map(|(user, rooms)| {
                rooms
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|room| room.as_str().map(|room| (room.to_owned(), user.clone())))
            })
            .collect(),
    )
}

fn parse_timeline_events<'a>(
    timeline: impl IntoIterator<Item = &'a Value>,
    room_avatar: Option<&str>,
) -> (Vec<LoadedEvent>, HashSet<String>) {
    let mut events = Vec::new();
    let mut redacted_event_ids = HashSet::new();
    for ev in timeline {
        if let Some(target) = redaction_target(ev).filter(|id| !id.is_empty()) {
            redacted_event_ids.insert(target.to_owned());
        }
        if ev["type"] == "m.room.redaction" {
            continue;
        }
        let id = ev
            .get("event_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if id.is_empty() {
            continue;
        }
        let sender = ev
            .get("sender")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let relation = &ev["content"]["m.relates_to"];
        let is_replacement = relation["rel_type"] == "m.replace";
        let thread_root_id = matrix_thread_root_id(relation);
        let reply_target = matrix_reply_target(relation, thread_root_id).map(str::to_owned);
        let thread_root_id = thread_root_id.map(str::to_owned);
        let (body_text, replaces) = if is_replacement {
            let Some(target) = ev
                .pointer("/content/m.relates_to/event_id")
                .and_then(Value::as_str)
                .filter(|target| !target.is_empty())
            else {
                continue;
            };
            let Some(body) = ev
                .pointer("/content/m.new_content/body")
                .and_then(Value::as_str)
                .filter(|_| ev["type"] == "m.room.message")
            else {
                continue;
            };
            (body, Some(target.to_owned()))
        } else {
            (
                ev.pointer("/content/body")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                None,
            )
        };
        let content = if is_replacement {
            &ev["content"]["m.new_content"]
        } else {
            &ev["content"]
        };
        let formatted_body = (ev["type"] == "m.room.message"
            && content["format"] == "org.matrix.custom.html")
            .then(|| content["formatted_body"].as_str().map(str::to_owned))
            .flatten();
        let message_type = (ev["type"] == "m.room.message")
            .then(|| {
                ev.pointer("/content/msgtype")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .flatten();
        let ts = ev
            .get("origin_server_ts")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let notification_image = notification_image_reference(ev);
        let avatar_mxc = ev
            .pointer("/content/avatar_url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("mxc://"))
            .map(str::to_owned)
            .or_else(|| room_avatar.map(str::to_owned));
        events.push(LoadedEvent {
            id,
            sender,
            body: body_text.to_owned(),
            formatted_body,
            thread_root_id,
            reply_target,
            timestamp: ts,
            event_type: ev.get("type").and_then(Value::as_str).map(str::to_owned),
            was_encrypted: ev["unsigned"]["jaitEncrypted"] == true,
            message_type,
            replacement_fallback_body: replaces.as_ref().and_then(|_| {
                ev.pointer("/content/body")
                    .filter(|body| !body.is_null())
                    .map(crate::services::messenger_service::js_string)
            }),
            replaces,
            encrypted_relation: ev["type"] == "m.room.encrypted"
                && ev
                    .pointer("/content/m.relates_to/rel_type")
                    .and_then(Value::as_str)
                    .is_some_and(|relation| !relation.is_empty()),
            hidden_relation: matrix_relation_hidden(relation),
            edited: false,
            reaction: (ev["type"] == "m.reaction" && relation["rel_type"] == "m.annotation")
                .then(|| {
                    ruma::events::reaction::ReactionEventContent::deserialize(&ev["content"]).ok()
                })
                .flatten(),
            avatar_mxc,
            notification_image,
            attachment: message_attachment(ev),
            pending_encrypted: (ev["type"] == "m.room.encrypted").then(|| ev.clone()),
        });
    }
    (events, redacted_event_ids)
}

fn room_account_data_flag(room: &Value, event_type: &str, key: &str) -> Option<bool> {
    room.pointer("/account_data/events")?
        .as_array()?
        .iter()
        .rev()
        .find(|event| event["type"] == event_type)
        .map(|event| event["content"][key].as_bool().unwrap_or_default())
}

fn own_room_receipts(room: &Value, user_id: &str) -> HashMap<String, i64> {
    let mut receipts = HashMap::new();
    for event in room
        .pointer("/ephemeral/events")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if event["type"] != "m.receipt" {
            continue;
        }
        if let Some(content) = event["content"].as_object() {
            for (event_id, types) in content {
                if let Some(receipt) = types
                    .get("m.read")
                    .and_then(|users| users.get(user_id))
                    .filter(|receipt| receipt.is_object())
                {
                    receipts.insert(event_id.clone(), receipt["ts"].as_i64().unwrap_or_default());
                }
            }
        }
    }
    receipts
}

fn merge_rooms(existing: &mut Vec<LoadedRoom>, incoming: Vec<LoadedRoom>, baselined: bool) -> bool {
    let mut changed = false;
    let now = chrono::Utc::now().timestamp_millis();
    for mut room in incoming {
        if let Some(cur) = existing.iter_mut().find(|r| r.id == room.id) {
            if room.avatar_mxc.is_some() && room.avatar_mxc != cur.avatar_mxc {
                cur.avatar_mxc = room.avatar_mxc;
                changed = true;
            }
            if cur.joined != room.joined || cur.invited != room.invited {
                cur.joined = room.joined;
                cur.invited = room.invited;
                changed = true;
            }
            if room.marked_unread.is_some() && room.marked_unread != cur.marked_unread {
                cur.marked_unread = room.marked_unread;
                changed = true;
            }
            if room.hidden.is_some() && room.hidden != cur.hidden {
                cur.hidden = room.hidden;
                changed = true;
            }
            let encrypted = cur.encrypted.max(room.encrypted);
            changed |= cur.encrypted != encrypted;
            cur.encrypted = encrypted;
            if cur.history.is_none() && room.history.is_some() {
                cur.history = room.history;
                changed = true;
            }
            changed |= cur.artwork.merge(room.artwork);
            for (event_id, timestamp) in room.read_state.own_receipts {
                changed |=
                    cur.read_state.own_receipts.insert(event_id, timestamp) != Some(timestamp);
            }
            let had_history = !cur.events.is_empty();
            // Migrate old cached rooms using the prior timeline before merging fresh events.
            if had_history {
                cur.establish_read_baseline();
            }
            let previous_redaction_count = cur.redacted_event_ids.len();
            cur.redacted_event_ids.extend(room.redacted_event_ids);
            changed |= cur.redacted_event_ids.len() != previous_redaction_count;
            cur.events
                .retain(|event| !cur.redacted_event_ids.contains(&event.id));
            for ev in room.events {
                if cur.redacted_event_ids.contains(&ev.id) {
                    continue;
                }
                if let Some(current) = cur.events.iter_mut().find(|e| e.id == ev.id) {
                    // A replay can arrive with the key. Replace every field at
                    // once, including the body, sender metadata and relations.
                    if current.unable_to_decrypt() != ev.unable_to_decrypt() {
                        if current.unable_to_decrypt()
                            && ev.was_encrypted
                            && current.sender == ev.sender
                        {
                            *current = ev;
                            changed = true;
                        }
                        continue;
                    }
                    if ev.was_encrypted && !current.was_encrypted {
                        current.was_encrypted = true;
                        changed = true;
                    }
                    if current.reaction.is_none() && ev.reaction.is_some() {
                        current.reaction = ev.reaction;
                        changed = true;
                    }
                    if current.notification_image != ev.notification_image {
                        current.notification_image = ev.notification_image;
                        changed = true;
                    }
                    if current.attachment != ev.attachment {
                        current.attachment = ev.attachment;
                        changed = true;
                    }
                    if current.event_type != ev.event_type {
                        current.event_type = ev.event_type;
                        changed = true;
                    }
                    if current.encrypted_relation != ev.encrypted_relation {
                        current.encrypted_relation = ev.encrypted_relation;
                        changed = true;
                    }
                    if current.pending_encrypted != ev.pending_encrypted {
                        current.pending_encrypted = ev.pending_encrypted;
                        changed = true;
                    }
                    if current.hidden_relation != ev.hidden_relation {
                        current.hidden_relation = ev.hidden_relation;
                        changed = true;
                    }
                    if current.message_type != ev.message_type {
                        current.message_type = ev.message_type;
                        changed = true;
                    }
                    if current.replacement_fallback_body != ev.replacement_fallback_body {
                        current.replacement_fallback_body = ev.replacement_fallback_body;
                        changed = true;
                    }
                    if ev.replaces.is_some()
                        && (current.replaces != ev.replaces
                            || current.timestamp != ev.timestamp
                            || current.body != ev.body)
                    {
                        current.replaces = ev.replaces;
                        current.timestamp = ev.timestamp;
                        current.body = ev.body;
                        changed = true;
                    }
                } else {
                    cur.events.push(ev);
                    changed = true;
                }
            }
            if cur.events.len() > MAX_TIMELINE_EVENTS {
                cur.events.drain(..cur.events.len() - MAX_TIMELINE_EVENTS);
            }
            if baselined && !had_history {
                cur.establish_live_read_baseline(now);
            } else {
                cur.establish_read_baseline();
            }
        } else {
            if baselined {
                room.establish_live_read_baseline(now);
            } else {
                room.establish_read_baseline();
            }
            existing.push(room);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_snapshot_requires_a_ready_joined_room_on_the_same_owned_account() {
        let service = NativeMessengerService::new(PathBuf::new(), Weak::new());
        let mut session: PersistedSession = serde_json::from_value(json!({
            "owner_id": "owner", "homeserver": "https://example.invalid",
            "user_id": "matrix", "device_id": "fixture", "access_token": "fixture-secret",
            "assistant_access": true,
            "rooms": [{"id":"room","name":"Fixture","joined":true}]
        }))
        .unwrap();
        session.sync_readiness = SyncReadiness::Ready;
        let put = |session: &PersistedSession| {
            service
                .sessions
                .lock()
                .unwrap()
                .insert("owner".to_owned(), session.clone());
        };
        put(&session);
        assert!(service.agent_room_allowed("owner", "matrix", "room"));
        let data = service.agent_snapshot("owner", "matrix", "room").unwrap();
        assert!(!data.to_string().contains("fixture-secret"));
        for (user, account, room) in [
            ("foreign", "matrix", "room"),
            ("owner", "other", "room"),
            ("owner", "matrix", "unrelated"),
        ] {
            assert!(!service.agent_room_allowed(user, account, room));
            assert!(service.agent_snapshot(user, account, room).is_none());
        }
        for change in 0..6 {
            let mut changed = session.clone();
            match change {
                0 => changed.owner_id = "reassigned".into(),
                1 => changed.assistant_access = false,
                2 => changed.sync_readiness = SyncReadiness::AwaitingSync,
                3 => changed.rooms[0].hidden = Some(true),
                4 => changed.rooms[0].joined = false,
                _ => changed.sync_readiness = SyncReadiness::Interrupted,
            }
            put(&changed);
            assert!(!service.agent_room_allowed("owner", "matrix", "room"));
            assert!(service.agent_snapshot("owner", "matrix", "room").is_none());
        }
    }

    #[test]
    fn sync_decrypts_room_key_to_device_and_timeline_event() {
        let sender_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut sender = NativeMatrixCryptoStore::open(&sender_dir, Some("SENDERDEV")).unwrap();
        // The sender shares the current session before encryption advances it.
        let room_key_content = sender.room_key_to_device_content("!room:local").unwrap();
        let encrypted = sender
            .encrypt_room_event(
                "!room:local",
                "m.room.message",
                &json!({"msgtype": "m.text", "body": "secret hello"}),
                "SENDERDEV",
            )
            .unwrap();
        assert_eq!(room_key_content["session_id"], encrypted["session_id"]);
        let sender_pub = sender.device_curve25519_key().unwrap();

        let state_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let service = NativeMessengerService::new(state_dir.clone(), Weak::new());
        let mut recipient = service.open_crypto_store("owner", "TEST").unwrap();
        let recipient_pub = recipient.device_curve25519_key().unwrap();
        let ciphertext = sender
            .encrypt_olm_for_device(&recipient_pub, &room_key_content.to_string())
            .unwrap();
        let sync_body = json!({
            "next_batch": "t1",
            "to_device": {"events": [{
                "type": "m.room_key",
                "sender": "@bob:example.org",
                "content": {"ciphertext": ciphertext, "sender_key": sender_pub},
            }]},
            "rooms": {"join": {"!room:local": {
                "timeline": {
                    "events": [{
                        "type": "m.room.encrypted",
                        "event_id": "$secret",
                        "sender": "@bob:example.org",
                        "origin_server_ts": 7,
                        "content": encrypted,
                    }],
                    "prev_batch": "b1",
                },
                "state": {"events": []},
            }}},
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let update = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let homeserver = format!("http://{}", listener.local_addr().unwrap());
            let router = axum::Router::new().route(
                "/_matrix/client/v3/sync",
                axum::routing::get(move || {
                    let body = sync_body.clone();
                    async move { axum::Json(body) }
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let update = service
                .fetch_sync(
                    &homeserver,
                    "fixture",
                    "@me:local",
                    Some(&mut recipient),
                    None,
                )
                .await;
            server.abort();
            update
        });
        let update = update.unwrap();
        assert!(update.retry_keys);
        let mut cached = update.rooms.clone();
        let pending = json!({"type":"m.room.encrypted","event_id":"$late","sender":"@bob:example.org",
            "origin_server_ts":6,"content":encrypted});
        cached[0].events = parse_timeline_events([&pending], None).0;
        assert!(retry_cached_messages(&mut cached, &recipient));
        assert_eq!(cached[0].events[0].body, "secret hello");
        assert!(!retry_cached_messages(&mut cached, &recipient));
        std::fs::remove_dir_all(&sender_dir).unwrap();
        std::fs::remove_dir_all(&state_dir).unwrap();
        assert_eq!(update.rooms.len(), 1);
        assert_eq!(update.rooms[0].events.len(), 1);
        assert_eq!(update.rooms[0].events[0].body, "secret hello");
    }

    #[test]
    fn sync_uploads_signed_one_time_keys_once() {
        let uploads = Arc::new(Mutex::new(Vec::<Value>::new()));
        let upload_slot = uploads.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (state_dir, bodies) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let homeserver = format!("http://{}", listener.local_addr().unwrap());
            let router = axum::Router::new()
                .route(
                    "/_matrix/client/v3/sync",
                    axum::routing::get(|| async {
                        axum::Json(json!({"next_batch": "t", "rooms": {"join": {}}}))
                    }),
                )
                .route(
                    "/_matrix/client/v3/keys/upload",
                    axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                        let slot = upload_slot.clone();
                        async move {
                            slot.lock().unwrap().push(body);
                            axum::Json(json!({"one_time_key_counts": {"curve25519": 50}}))
                        }
                    }),
                );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let state_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            let service = NativeMessengerService::new(state_dir.clone(), Weak::new());
            let mut store = service.open_crypto_store("owner", "TEST").unwrap();
            for _ in 0..2 {
                service
                    .fetch_sync(&homeserver, "fixture", "@me:local", Some(&mut store), None)
                    .await
                    .unwrap();
            }
            server.abort();
            (state_dir, uploads.lock().unwrap().clone())
        });
        std::fs::remove_dir_all(&state_dir).unwrap();

        assert_eq!(bodies.len(), 1);
        let body = &bodies[0];
        assert_eq!(body["device_keys"]["user_id"], "@me:local");
        assert_eq!(body["device_keys"]["device_id"], "TEST");
        assert!(body["device_keys"]["signatures"]["@me:local"]["ed25519:TEST"].is_string());
        let one_time_keys = body["one_time_keys"].as_object().unwrap();
        assert_eq!(one_time_keys.len(), 50);
        let first = one_time_keys.values().next().unwrap();
        assert!(first["key"].as_str().is_some_and(|k| !k.is_empty()));
        assert!(first["signatures"]["@me:local"]["ed25519:TEST"].is_string());
    }

    #[test]
    fn sync_requests_missing_room_key_once() {
        use aws_lc_rs::agreement;
        fn x25519_pub(seed: &[u8; 32]) -> String {
            let private =
                agreement::PrivateKey::from_private_key(&agreement::X25519, seed).unwrap();
            base64::engine::general_purpose::STANDARD_NO_PAD
                .encode(private.compute_public_key().unwrap().as_ref())
        }
        let bob_seed = [5u8; 32];
        let bob_pub = x25519_pub(&bob_seed);
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let request_slot = requests.clone();
        let bob_pub_for_query = bob_pub.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (state_dir, captured) = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let homeserver = format!("http://{}", listener.local_addr().unwrap());
            let router = axum::Router::new()
                .route(
                    "/_matrix/client/v3/sync",
                    axum::routing::get(|| async {
                        axum::Json(json!({
                            "next_batch": "t",
                            "rooms": {"join": {"!room:local": {
                                "timeline": {"events": [{
                                    "type": "m.room.encrypted",
                                    "event_id": "$unknown",
                                    "sender": "@bob:example.org",
                                    "origin_server_ts": 7,
                                    "content": {
                                        "algorithm": "m.megolm.v1.aes-sha2",
                                        "ciphertext": "AAAA",
                                        "session_id": "unknown-session",
                                        "sender_key": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                                    },
                                }], "prev_batch": "b1"},
                                "state": {"events": []},
                            }}},
                        }))
                    }),
                )
                .route(
                    "/_matrix/client/v3/keys/upload",
                    axum::routing::post(|| async { axum::Json(json!({})) }),
                )
                .route(
                    "/_matrix/client/v3/rooms/{room}/joined_members",
                    axum::routing::get(|| async {
                        axum::Json(json!({"joined": {"@me:local": {}, "@bob:example.org": {}}}))
                    }),
                )
                .route(
                    "/_matrix/client/v3/keys/query",
                    axum::routing::post(move || {
                        let bob_curve = bob_pub_for_query.clone();
                        async move {
                            axum::Json(json!({
                                "device_keys": {
                                    "@me:local": {"TEST": {"keys": {
                                        "curve25519:TEST": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                                    }}},
                                    "@bob:example.org": {"BOBDEV": {"keys": {
                                        "curve25519:BOBDEV": bob_curve,
                                        "ed25519:BOBDEV": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                                    }}}
                                },
                                "failures": {}
                            }))
                        }
                    }),
                )
                .route(
                    "/_matrix/client/v3/sendToDevice/m.room_key_request/{txn}",
                    axum::routing::put(move |axum::Json(body): axum::Json<Value>| {
                        let slot = request_slot.clone();
                        async move {
                            slot.lock().unwrap().push(body);
                            axum::Json(json!({}))
                        }
                    }),
                );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let state_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            let service = NativeMessengerService::new(state_dir.clone(), Weak::new());
            let mut store = service.open_crypto_store("owner", "TEST").unwrap();
            for _ in 0..2 {
                service
                    .fetch_sync(&homeserver, "fixture", "@me:local", Some(&mut store), None)
                    .await
                    .unwrap();
            }
            server.abort();
            (state_dir, requests.lock().unwrap().clone())
        });
        std::fs::remove_dir_all(&state_dir).unwrap();

        assert_eq!(captured.len(), 1);
        let message = &captured[0]["messages"]["@bob:example.org"]["BOBDEV"];
        assert_eq!(message["action"], "request");
        assert!(message["request_id"].is_string());
        assert_eq!(message["requesting_device_id"], "TEST");
        assert_eq!(message["body"]["algorithm"], "m.megolm.v1.aes-sha2");
        assert_eq!(message["body"]["room_id"], "!room:local");
        assert_eq!(message["body"]["session_id"], "unknown-session");
        assert_eq!(
            message["body"]["sender_key"],
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        );
    }

    #[test]
    fn sync_answers_room_key_request_with_known_session() {
        // Bob (sender store) prompts: recipient already holds Bob's session
        // via history import, so sync must answer the request with that key.
        let sender_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut sender = NativeMatrixCryptoStore::open(&sender_dir, Some("BOBDEV")).unwrap();
        let encrypted = sender
            .encrypt_room_event(
                "!room:local",
                "m.room.message",
                &json!({"msgtype": "m.text", "body": "hi"}),
                "BOBDEV",
            )
            .unwrap();
        let session_key = sender.outbound_session_key("!room:local").unwrap();
        let session_id = encrypted["session_id"].as_str().unwrap().to_owned();
        let sender_pub = sender.device_curve25519_key().unwrap();
        // Recover Bob's identity seed indirectly: encrypt_olm_for_device on
        // the sender store uses it, and the test decrypts with the peer
        // (recipient) seeds instead. Bob's curve pub is all the mock needs.
        let state_dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let service = NativeMessengerService::new(state_dir.clone(), Weak::new());
        let mut recipient = service.open_crypto_store("owner", "TEST").unwrap();
        recipient
            .import_inbound_session("!room:local", &session_key)
            .unwrap();
        let recipient_pub = recipient.device_curve25519_key().unwrap();
        let request_content = json!({
            "action": "request",
            "requesting_device_id": "BOBDEV",
            "requested_algorithm": "m.megolm.v1.aes-sha2",
            "room_id": "!room:local",
            "session_id": session_id,
        });
        let request_ciphertext = sender
            .encrypt_olm_for_device(&recipient_pub, &request_content.to_string())
            .unwrap();
        // A second request whose body claims a different sender than the
        // authenticated Olm envelope must be ignored (no answer sent).
        let forged_request = json!({
            "action": "request",
            "requesting_device_id": "BOBDEV",
            "requested_algorithm": "m.megolm.v1.aes-sha2",
            "room_id": "!room:local",
            "session_id": session_id,
            "sender_key": recipient_pub,
        });
        let forged_ciphertext = sender
            .encrypt_olm_for_device(&recipient_pub, &forged_request.to_string())
            .unwrap();
        let sender_pub_for_query = sender_pub.clone();
        let answers = Arc::new(Mutex::new(Vec::<Value>::new()));
        let answer_slot = answers.clone();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let captured = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let homeserver = format!("http://{}", listener.local_addr().unwrap());
            let router = axum::Router::new()
                .route(
                    "/_matrix/client/v3/sync",
                    axum::routing::get(move || {
                        let ciphertext = request_ciphertext.clone();
                        let forged = forged_ciphertext.clone();
                        let sender_key = sender_pub.clone();
                        async move {
                            axum::Json(json!({
                                "next_batch": "t",
                                "to_device": {"events": [
                                {
                                    "type": "m.room_key_request",
                                    "sender": "@bob:example.org",
                                    "content": {"ciphertext": ciphertext, "sender_key": sender_key.clone()},
                                },
                                {
                                    "type": "m.room_key_request",
                                    "sender": "@bob:example.org",
                                    "content": {"ciphertext": forged, "sender_key": sender_key},
                                }]},
                                "rooms": {"join": {}},
                            }))
                        }
                    }),
                )
                .route(
                    "/_matrix/client/v3/keys/upload",
                    axum::routing::post(|| async { axum::Json(json!({})) }),
                )
                .route(
                    "/_matrix/client/v3/keys/query",
                    axum::routing::post(move || {
                        let bob_curve = sender_pub_for_query.clone();
                        async move {
                            axum::Json(json!({
                                "device_keys": {"@bob:example.org": {"BOBDEV": {"keys": {
                                    "curve25519:BOBDEV": bob_curve,
                                    "ed25519:BOBDEV": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
                                }}}},
                                "failures": {}
                            }))
                        }
                    }),
                )
                .route(
                    "/_matrix/client/v3/sendToDevice/m.room_key/{txn}",
                    axum::routing::put(move |axum::Json(body): axum::Json<Value>| {
                        let slot = answer_slot.clone();
                        async move {
                            slot.lock().unwrap().push(body);
                            axum::Json(json!({}))
                        }
                    }),
                );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let update = service
                .fetch_sync(&homeserver, "fixture", "@me:local", Some(&mut recipient), None)
                .await;
            server.abort();
            update.unwrap();
            answers.lock().unwrap().clone()
        });
        std::fs::remove_dir_all(&sender_dir).unwrap();
        std::fs::remove_dir_all(&state_dir).unwrap();

        // Exactly one answer: the forged-sender request was ignored.
        assert_eq!(captured.len(), 1);
        let message = &captured[0]["messages"]["@bob:example.org"]["BOBDEV"];
        assert_eq!(message["type"], "m.room_key");
        let content = &message["content"];
        let plaintext = sender
            .decrypt_to_device_content(
                content["sender_key"].as_str().unwrap(),
                content["ciphertext"].as_str().unwrap(),
            )
            .unwrap();
        assert_eq!(plaintext["room_id"], "!room:local");
        assert_eq!(plaintext["session_id"], session_id);
        assert_eq!(plaintext["session_key"], session_key);
    }

    #[tokio::test]
    async fn waiting_send_allows_sync_without_losing_its_turn() {
        let lock = CommandLock::default();
        let sending = lock.lock_owned().await;
        assert!(lock.state.try_lock().is_err());
        let release = Notify::new();
        let mut wait = Box::pin(sending.during_send(release.notified()));
        assert!(futures_util::poll!(&mut wait).is_pending());
        let sync = lock.state.try_lock().expect("sync can record a redaction");
        let mut next = Box::pin(lock.lock_owned());
        assert!(futures_util::poll!(&mut next).is_pending());
        release.notify_one();
        assert!(futures_util::poll!(&mut wait).is_pending());
        drop(sync);
        let (confirmed, ()) = wait.await;
        assert!(lock.state.try_lock().is_err());
        assert!(futures_util::poll!(&mut next).is_pending());
        drop(confirmed);

        let mut cancelled = Box::pin(next.await.during_send(std::future::pending::<()>()));
        assert!(futures_util::poll!(&mut cancelled).is_pending());
        assert!(lock.turn.try_lock().is_err());
        drop(cancelled);
        assert!(lock.turn.try_lock().is_ok());
        assert!(lock.state.try_lock().is_ok());
    }

    #[test]
    fn late_acknowledgement_needs_the_same_joined_room_and_live_edit_target() {
        let session: PersistedSession = serde_json::from_value(json!({
            "owner_id":"owner","homeserver":"https://example.invalid","user_id":"@me:local",
            "device_id":"TEST","access_token":"fixture",
            "rooms":[{"id":"!room:local","name":"Room","joined":true,"encrypted":false,
                "events":[{"id":"$old","sender":"@me:local","body":"before","timestamp":1,
                    "message_type":"m.text"}]}]
        }))
        .unwrap();
        let allowed = |s: &mut PersistedSession, event, replaces| {
            confirmed_message_room(
                s,
                session.generation,
                0,
                "!room:local",
                false,
                event,
                replaces,
            )
            .is_some()
        };
        let mut current = session.clone();
        assert!(allowed(&mut current, "$ack", None));
        assert!(allowed(&mut current, "$ack", Some("$old")));
        assert!(!allowed(&mut current, "$old", None));
        assert!(!allowed(&mut current, "$ack", Some("$missing")));
        let changes: [fn(&mut PersistedSession); 6] = [
            |s| s.generation = uuid::Uuid::new_v4(),
            |s| s.membership_revision += 1,
            |s| s.rooms[0].joined = false,
            |s| s.rooms[0].encrypted = Some(true),
            |s| s.rooms[0].encrypted = None,
            |s| {
                s.rooms[0].redacted_event_ids.insert("$ack".into());
            },
        ];
        for change in changes {
            let mut changed = session.clone();
            change(&mut changed);
            assert!(!allowed(&mut changed, "$ack", None));
            assert!(!allowed(&mut changed, "$ack", Some("$old")));
        }
        let mut other = session.clone();
        other.rooms[0].events[0].sender = "@other:local".into();
        assert!(!allowed(&mut other, "$ack", Some("$old")));
        current.rooms[0].redacted_event_ids.insert("$old".into());
        assert!(!allowed(&mut current, "$ack", Some("$old")));
        assert!(allowed(&mut current, "$ack", None));
    }

    #[tokio::test]
    async fn stale_sync_cannot_open_device_store_or_advance_session() {
        let changes: [fn(&mut PersistedSession); 3] = [
            |s| s.generation = uuid::Uuid::new_v4(),
            |s| s.membership_revision += 1,
            |s| s.sync_ticks += 1,
        ];
        for change in changes {
            let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            let service = NativeMessengerService::new(dir.clone(), Weak::new());
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let homeserver = format!("http://{}", listener.local_addr().unwrap());
            let requested = Arc::new(Notify::new());
            let release = Arc::new(Notify::new());
            let router = Router::new().route(
                "/_matrix/client/v3/sync",
                get({
                    let requested = requested.clone();
                    let release = release.clone();
                    move || {
                        let release = release.clone();
                        requested.notify_one();
                        async move {
                            release.notified().await;
                            Json(json!({
                                "next_batch":"stale",
                                "rooms":{"join":{"!left:local":{"timeline":{"events":[]}}}}
                            }))
                        }
                    }
                }),
            );
            let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
            let session: PersistedSession = serde_json::from_value(json!({
                "owner_id":"owner","homeserver":homeserver,"user_id":"@me:local","device_id":"TEST",
                "access_token":"fixture","next_batch":"current","invite_state_synced":true
            }))
            .unwrap();
            service
                .sessions
                .lock()
                .unwrap()
                .insert("owner".into(), session);
            let intervene = async {
                requested.notified().await;
                let (_, _command) = service.lock_command("owner").await.unwrap();
                let mut sessions = service.sessions.lock().unwrap();
                let session = sessions.get_mut("owner").unwrap();
                change(session);
                release.notify_one();
                session.sync_ticks
            };
            let (_, expected_ticks) = tokio::time::timeout(Duration::from_secs(5), async {
                tokio::join!(service.sync_all_once(), intervene)
            })
            .await
            .expect("commands must run during a pending sync");
            server.abort();
            let sessions = service.sessions.lock().unwrap();
            let session = &sessions["owner"];
            assert_eq!(session.next_batch.as_deref(), Some("current"));
            assert_eq!(session.sync_ticks, expected_ticks);
            assert!(session.rooms.is_empty());
            assert!(!service.crypto_store_dir("owner").exists());
            assert!(!service.session_file("owner").exists());
        }
    }

    #[tokio::test]
    async fn sync_recovers_old_cache_ciphertext_without_reconnecting() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let service = NativeMessengerService::new(dir.clone(), Weak::new());
        let mut store = service.open_crypto_store("owner", "TEST").unwrap();
        let content = store
            .encrypt_room_event(
                "!room:local",
                "m.room.message",
                &json!({"body":"recovered","msgtype":"m.text"}),
                "TEST",
            )
            .unwrap();
        let raw = json!({"event_id":"$old","type":"m.room.encrypted","sender":"@me:local",
            "room_id":"!room:local","origin_server_ts":123,"content":content});
        let mut events = parse_timeline_events([&raw], None).0;
        events[0].pending_encrypted = None;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let router = axum::Router::new()
            .route(
                "/_matrix/client/v3/sync",
                axum::routing::get(|| async { axum::Json(json!({"next_batch":"next"})) }),
            )
            .route(
                "/_matrix/client/v3/rooms/{room}/event/{id}",
                axum::routing::get(move || {
                    let raw = raw.clone();
                    async move { axum::Json(raw) }
                }),
            );
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let session: PersistedSession = serde_json::from_value(json!({
            "owner_id":"owner","homeserver":homeserver,"user_id":"@me:local","device_id":"TEST",
            "access_token":"fixture","rooms":[{"id":"!room:local","name":"Room","joined":true,"events":events}]
        })).unwrap();
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session);
        service.sync_all_once().await;
        server.abort();
        let guard = service.sessions.lock().unwrap();
        let session = &guard["owner"];
        assert_eq!(session.rooms[0].events[0].body, "recovered");
        assert_eq!(session.next_batch.as_deref(), Some("next"));
        assert!(!session.assistant_access);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pending_encrypted_events_retry_after_restore() {
        let encrypted = json!({
            "type": "m.room.encrypted",
            "event_id": "$pending",
            "sender": "@peer:localhost",
            "origin_server_ts": 42,
            "content": {
                "algorithm": "m.megolm.v1.aes-sha2",
                "ciphertext": "ciphertext",
                "session_id": "session",
                "sender_key": "sender-key",
            },
        });
        let (mut events, _) = parse_timeline_events([&encrypted], None);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type.as_deref(), Some("m.room.encrypted"));
        assert!(events[0].pending_encrypted.is_some());

        let saved = serde_json::to_vec(&events).unwrap();
        events = serde_json::from_slice(&saved).unwrap();
        assert_eq!(events[0].pending_encrypted.as_ref(), Some(&encrypted));
        let failing = |_: &str, _: &Value| None;
        assert!(!retry_pending_decrypts(
            "!room:localhost",
            &mut events,
            &failing
        ));
        assert!(events[0].pending_encrypted.is_some());

        let clear = json!({
            "type": "m.room.message",
            "event_id": "$pending",
            "sender": "@peer:localhost",
            "origin_server_ts": 42,
            "content": {"msgtype": "m.text", "body": "restored hello"},
        });
        let decrypt = |_: &str, _: &Value| Some(clear.clone());
        assert!(retry_pending_decrypts(
            "!room:localhost",
            &mut events,
            &decrypt
        ));
        assert_eq!(events[0].event_type.as_deref(), Some("m.room.message"));
        assert_eq!(events[0].body, "restored hello");
        assert!(events[0].pending_encrypted.is_none());
    }

    #[tokio::test]
    async fn history_discards_an_in_flight_page_after_membership_changes() {
        let requested = Arc::new(Notify::new());
        let respond = Arc::new(Notify::new());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let homeserver = format!("http://{}", listener.local_addr().unwrap());
        let room_id = "!room:local";
        let server = {
            let requested = requested.clone();
            let respond = respond.clone();
            let messages_path = "/_matrix/client/v3/rooms/{room}/messages";
            let app = axum::Router::new().route(
                messages_path,
                axum::routing::get(move || async move {
                    requested.notify_one();
                    respond.notified().await;
                    axum::Json(json!({
                        "chunk": [{
                            "event_id": "$stale", "type": "m.room.message", "sender": "@alice:local",
                            "origin_server_ts": 1, "content": {"msgtype": "m.text", "body": "Old page"}
                        }],
                        "end": "next"
                    }))
                }),
            );
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() })
        };
        let state_dir =
            std::env::temp_dir().join(format!("matrix-history-{}", uuid::Uuid::new_v4()));
        let service = NativeMessengerService::new(state_dir, Weak::new());
        let mut session: PersistedSession = serde_json::from_value(json!({
            "owner_id": "owner", "homeserver": homeserver, "user_id": "@owner:local",
            "device_id": "TEST", "access_token": "fixture",
            "rooms": [{"id": room_id, "name": "Room", "joined": true, "history": {"Previous": "same"}}]
        }))
        .unwrap();
        session.sync_readiness = SyncReadiness::Ready;
        service
            .sessions
            .lock()
            .unwrap()
            .insert("owner".into(), session);

        let change_membership = async {
            requested.notified().await;
            // A rejoin can make the room visible again with the same cursor.
            service
                .sessions
                .lock()
                .unwrap()
                .get_mut("owner")
                .unwrap()
                .membership_revision += 1;
            respond.notify_one();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(
                service.load_earlier("owner", room_id, |_| true),
                change_membership
            )
        })
        .await
        .expect("history request and fixture reply");
        server.abort();
        let persisted = service.session_file("owner").exists();
        if persisted {
            std::fs::remove_dir_all(&service.state_dir).unwrap();
        }
        assert_eq!(result, Err(()));
        let sessions = service.sessions.lock().unwrap();
        let room = &sessions["owner"].rooms[0];
        assert!(room.events.is_empty());
        assert!(matches!(&room.history, Some(HistoryCursor::Previous(cursor)) if cursor == "same"));
        assert!(!persisted);
    }

    #[test]
    fn sync_refreshes_the_reply_fallback_of_an_older_cached_edit() {
        let room: LoadedRoom = serde_json::from_value(json!({
            "id": "!room:local",
            "name": "Room",
            "joined": true,
            "events": [
                {"id": "$original", "sender": "@alice:local", "body": "Original", "timestamp": 1},
                {"id": "$edit", "sender": "@alice:local", "body": "Edited", "timestamp": 2,
                 "event_type": "m.room.message", "replaces": "$original", "hidden_relation": true},
                {"id": "$reply", "sender": "@bob:local", "body": "Reply", "timestamp": 3,
                 "reply_target": "$edit"}
            ]
        }))
        .unwrap();
        assert_eq!(room.reply_targets()["$edit"].1, "");

        let mut update = room.clone();
        update.events.retain(|event| event.id == "$edit");
        update.events[0].replacement_fallback_body = Some("* Edited".into());
        let mut cache = vec![room];
        assert!(merge_rooms(&mut cache, vec![update.clone()], true));
        assert!(!merge_rooms(&mut cache, vec![update], true));

        let persisted = serde_json::to_value(&cache[0]).unwrap();
        let loaded: LoadedRoom = serde_json::from_value(persisted).unwrap();
        assert_eq!(loaded.reply_targets()["$edit"].1, "* Edited");
        let messages: Vec<_> = loaded
            .messages()
            .map(|(event, body, _)| (event.id.as_str(), body.body.as_str()))
            .collect();
        assert_eq!(messages, [("$original", "Edited"), ("$reply", "Reply")]);
    }
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn is_valid_room_id(value: &str) -> bool {
    value.starts_with('!') && (3..=512).contains(&value.len())
}

fn is_valid_matrix_user_id(value: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^@[^:\s]+:[^\s]+$").expect("matrix user regex"))
        .is_match(value)
        && value.len() <= 512
}

fn is_valid_teams_email(value: &str) -> bool {
    value.len() <= 254
        && !value.to_ascii_lowercase().contains("#ext#")
        && value.contains('@')
        && !value.chars().any(char::is_whitespace)
}

fn query_param(raw: &str, key: &str) -> Option<String> {
    url::form_urlencoded::parse(raw.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn no_store_json(status: u16, body: impl Serialize) -> Response {
    let status = StatusCode::from_u16(status).expect("fixed status");
    let mut res = (status, Json(body)).into_response();
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
}

#[derive(Clone)]
pub struct MessengerRoutes {
    pub auth: AuthState,
    pub service: Arc<NativeMessengerService>,
    pub vault: Option<crate::services::user_secrets::UserSecretService>,
    pub calendar: Option<Arc<crate::services::calendar::CalendarService>>,
    pub(crate) sign_in: Option<Arc<crate::routes::browser_profiles::BrowserProfileState>>,
    pub(crate) calendar_callback: Arc<OnceLock<String>>,
}

impl AsRef<AuthState> for MessengerRoutes {
    fn as_ref(&self) -> &AuthState {
        &self.auth
    }
}

impl MessengerRoutes {
    pub fn router(self) -> Router {
        Router::new()
            .route(
                "/api/messenger",
                get(get_snapshot).post(connect).delete(disconnect),
            )
            .route(
                "/api/messenger/bridge-status",
                get(get_bridge_status).post(post_bridge_status),
            )
            .route(
                "/api/messenger/presence",
                get(get_presence).put(put_presence),
            )
            .route(
                "/api/messenger/bridge-reauth/teams",
                get(get_teams_reauth)
                    .post(start_teams_reauth)
                    .delete(cancel_teams_reauth),
            )
            .route(
                "/api/messenger/bridge-reauth/teams/passkey",
                post(teams_reauth_passkey),
            )
            .route(
                "/api/messenger/bridge-accounts/teams",
                delete(delete_teams_account),
            )
            .route("/api/messenger/search", get(search_messages))
            .route("/api/messenger/keys", post(restore_keys))
            .route(
                "/api/messenger/notification-avatar",
                post(notification_avatar),
            )
            .route(
                "/api/messenger/notification-image",
                post(notification_image),
            )
            .route("/api/messenger/media", post(download_media))
            .route("/api/messenger/command", post(run_command))
            .with_state(self)
    }
}

async fn get_snapshot(
    State(state): State<MessengerRoutes>,
    RawQuery(raw): RawQuery,
    Authenticated(user): Authenticated,
) -> Response {
    let room_id = raw.as_deref().and_then(|q| query_param(q, "roomId"));
    if let Some(ref rid) = room_id
        && !is_valid_room_id(rid)
    {
        return no_store_json(400, json!({"error": "Invalid room ID."}));
    }
    let snapshot = {
        let guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        messenger_snapshot(guard.get(&user.id), room_id.as_deref())
    };
    if let Some(room_id) = room_id.as_deref() {
        let _ = state.service.probe_selected_peer(&user.id, room_id);
    }
    no_store_json(200, SnapshotResponse { snapshot })
}

async fn connect(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody,
) -> Response {
    let Some(obj) = body.as_object() else {
        return no_store_json(
            400,
            json!({"error": "A valid homeserver and Matrix credentials are required."}),
        );
    };
    let allowed = ["homeserver", "username", "password", "accessToken"];
    if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
        return no_store_json(
            400,
            json!({"error": "A valid homeserver and Matrix credentials are required."}),
        );
    }
    let Some(raw_hs) = obj.get("homeserver").and_then(Value::as_str) else {
        return no_store_json(
            400,
            json!({"error": "A valid homeserver and Matrix credentials are required."}),
        );
    };
    let Ok(homeserver) = messenger_homeserver(raw_hs) else {
        return no_store_json(
            400,
            json!({"error": "A valid homeserver and Matrix credentials are required."}),
        );
    };
    let access_token = obj
        .get("accessToken")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .map(str::to_owned);
    let username = obj
        .get("username")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let password = obj
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if access_token.is_none() && (username.is_empty() || password.is_empty()) {
        return no_store_json(
            400,
            json!({"error": "A valid homeserver and Matrix credentials are required."}),
        );
    }

    let (token, matrix_user_id, device_id) = if let Some(tok) = access_token {
        let whoami_url = format!("{homeserver}/_matrix/client/v3/account/whoami");
        let resp = match state
            .service
            .http
            .get(&whoami_url)
            .bearer_auth(&tok)
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => {
                return no_store_json(
                    400,
                    json!({"error": "Matrix sign-in failed. Check credentials and homeserver availability."}),
                );
            }
        };
        let Ok(payload) = resp.json::<Value>().await else {
            return no_store_json(
                400,
                json!({"error": "Matrix sign-in failed. Check credentials and homeserver availability."}),
            );
        };
        let uid = payload
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if uid.is_empty() {
            return no_store_json(
                400,
                json!({"error": "Matrix sign-in failed. Check credentials and homeserver availability."}),
            );
        }
        let did = payload
            .get("device_id")
            .and_then(Value::as_str)
            .unwrap_or("JAITGATEWAY")
            .to_owned();
        (tok, uid, did)
    } else {
        let login_url = format!("{homeserver}/_matrix/client/v3/login");
        let resp = match state
            .service
            .http
            .post(&login_url)
            .json(&json!({
                "type": "m.login.password",
                "identifier": { "type": "m.id.user", "user": username },
                "password": password,
                "initial_device_display_name": "Jait Gateway"
            }))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => {
                return no_store_json(
                    400,
                    json!({"error": "Matrix sign-in failed. Check credentials and homeserver availability."}),
                );
            }
        };
        let Ok(payload) = resp.json::<Value>().await else {
            return no_store_json(
                400,
                json!({"error": "Matrix sign-in failed. Check credentials and homeserver availability."}),
            );
        };
        let tok = payload
            .get("access_token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let uid = payload
            .get("user_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let did = payload
            .get("device_id")
            .and_then(Value::as_str)
            .unwrap_or("JAITGATEWAY")
            .to_owned();
        if tok.is_empty() || uid.is_empty() {
            return no_store_json(
                400,
                json!({"error": "Matrix sign-in failed. Check credentials and homeserver availability."}),
            );
        }
        (tok, uid, did)
    };

    let mut crypto = state.service.open_crypto_store(&user.id, &device_id).ok();
    let update = state
        .service
        .fetch_sync(&homeserver, &token, &matrix_user_id, crypto.as_mut(), None)
        .await;
    let sync_ticks = u64::from(update.is_ok());
    let mut update = update.unwrap_or_default();
    let now = tokio::time::Instant::now();
    for room in &mut update.rooms {
        room.establish_read_baseline();
        room.apply_typing(update.typing.remove(&room.id).unwrap_or_default(), now);
    }

    let session = PersistedSession {
        generation: uuid::Uuid::new_v4(),
        command_lock: Default::default(),
        membership_revision: 0,
        retried_events: HashSet::new(),
        sync_readiness: if sync_ticks > 0 {
            SyncReadiness::Ready
        } else {
            SyncReadiness::Interrupted
        },
        teams_invites: update.teams_invites,
        owner_id: user.id.clone(),
        homeserver,
        user_id: matrix_user_id,
        device_id,
        access_token: token,
        assistant_access: false,
        next_batch: update.next_batch,
        invite_state_synced: sync_ticks > 0,
        keys_restored: false,
        presence_state: "online".into(),
        presence_keep: false,
        presence_pings: 0,
        peer_presence: update.peer_presence,
        peer_presence_probes: HashMap::new(),
        sync_ticks,
        rooms: update.rooms,
        direct_rooms: update.direct_rooms.unwrap_or_default(),
    };
    let snapshot = messenger_snapshot(Some(&session), None);
    {
        let mut guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.service.session_updated(&session);
        guard.insert(user.id.clone(), session);
        state.service.typing_updated.notify_one();
    }
    no_store_json(200, SnapshotResponse { snapshot })
}

async fn disconnect(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
) -> Response {
    let removed = {
        let mut guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let removed = guard.remove(&user.id);
        state.service.delete_session_file(&user.id);
        state.service.notify_owner(&user.id, MESSENGER_CHANGED);
        removed
    };
    if let Some(session) = removed {
        let logout_url = format!("{}/_matrix/client/v3/logout", session.homeserver);
        let _ = state
            .service
            .http
            .post(&logout_url)
            .bearer_auth(&session.access_token)
            .json(&json!({}))
            .send()
            .await;
    }
    no_store_json(
        200,
        SnapshotResponse {
            snapshot: messenger_snapshot(None, None),
        },
    )
}

async fn get_bridge_status(
    State(state): State<MessengerRoutes>,
    RawQuery(raw): RawQuery,
    _: Authenticated,
) -> Response {
    let force = raw
        .as_deref()
        .and_then(|q| query_param(q, "refresh"))
        .is_some_and(|v| v == "1" || v == "true");
    let bridges = state.service.probe_bridge_statuses(force).await;
    no_store_json(200, json!({ "bridges": bridges }))
}

async fn post_bridge_status(State(state): State<MessengerRoutes>, _: Authenticated) -> Response {
    let bridges = state.service.probe_bridge_statuses(true).await;
    no_store_json(200, json!({ "bridges": bridges }))
}

async fn get_presence(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
) -> Response {
    let guard = state
        .service
        .sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let payload = match guard.get(&user.id) {
        Some(s) => json!({
            "connected": true,
            "state": if s.presence_state.is_empty() { "online" } else { s.presence_state.as_str() },
            "keep": s.presence_keep,
            "pings": s.presence_pings,
        }),
        None => json!({
            "connected": false,
            "state": "offline",
            "keep": false,
            "pings": 0,
        }),
    };
    no_store_json(200, payload)
}

async fn put_presence(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody,
) -> Response {
    let Some(obj) = body.as_object() else {
        return no_store_json(400, json!({"error": "Invalid presence."}));
    };
    if obj.keys().any(|k| k != "state" && k != "keep") {
        return no_store_json(400, json!({"error": "Invalid presence."}));
    }
    let Some(next_state) = obj
        .get("state")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "online" | "unavailable" | "offline"))
    else {
        return no_store_json(400, json!({"error": "Invalid presence."}));
    };
    let keep = match obj.get("keep") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return no_store_json(400, json!({"error": "Invalid presence."})),
    };
    let target = {
        let guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.get(&user.id).map(|s| {
            (
                s.generation,
                s.homeserver.clone(),
                s.access_token.clone(),
                s.user_id.clone(),
            )
        })
    };
    let Some((generation, homeserver, access_token, matrix_user_id)) = target else {
        return no_store_json(
            400,
            json!({"error": "Could not update presence. Connect Matrix first."}),
        );
    };
    let url = format!(
        "{homeserver}/_matrix/client/v3/presence/{}/status",
        encode_uri_component(&matrix_user_id)
    );
    let ok = state
        .service
        .http
        .put(&url)
        .bearer_auth(&access_token)
        .json(&json!({ "presence": next_state }))
        .send()
        .await
        .is_ok_and(|r| r.status().is_success());
    if !ok {
        return no_store_json(
            400,
            json!({"error": "Could not update presence. Connect Matrix first."}),
        );
    }
    let pings = {
        let mut guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(session) = guard
            .get_mut(&user.id)
            .filter(|s| s.generation == generation)
        {
            session.presence_state = next_state.to_owned();
            session.presence_keep = keep;
            session.presence_pings = session.presence_pings.saturating_add(1);
            state.service.session_updated(session);
            session.presence_pings
        } else {
            0
        }
    };
    no_store_json(
        200,
        json!({
            "connected": true,
            "state": next_state,
            "keep": keep,
            "pings": pings,
        }),
    )
}

async fn get_teams_reauth(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
) -> Response {
    let guard = state
        .service
        .reauth
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let current = guard
        .get(&user.id)
        .map(|entry| entry.state.clone())
        .unwrap_or_else(TeamsReauthState::idle);
    no_store_json(200, serde_json::to_value(current).unwrap())
}

async fn start_teams_reauth(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    body: Body,
) -> Response {
    let raw_bytes = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => b,
        Err(_) => return no_store_json(400, json!({"error": "Invalid Teams login request."})),
    };
    let mut tenant = None;
    let mut hint = None;
    if !raw_bytes.is_empty() {
        let Ok(val) = serde_json::from_slice::<Value>(&raw_bytes) else {
            return no_store_json(400, json!({"error": "Invalid Teams login request."}));
        };
        if !val.is_null() {
            let Some(obj) = val.as_object() else {
                return no_store_json(400, json!({"error": "Invalid Teams login request."}));
            };
            let allowed = ["signInEmail", "accountId", "tenantId"];
            if obj.keys().any(|k| !allowed.contains(&k.as_str())) {
                return no_store_json(400, json!({"error": "Invalid Teams login request."}));
            }
            if let Some(email) = obj.get("signInEmail")
                && !email.as_str().is_some_and(is_valid_teams_email)
            {
                return no_store_json(400, json!({"error": "Invalid Teams login request."}));
            }
            hint = obj
                .get("signInEmail")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let has_account = obj.contains_key("accountId");
            let has_tenant = obj.contains_key("tenantId");
            if has_account != has_tenant {
                return no_store_json(400, json!({"error": "Invalid Teams login request."}));
            }
            if has_account {
                static TEN: OnceLock<Regex> = OnceLock::new();
                let account = obj["accountId"]
                    .as_str()
                    .filter(|s| teams_host::valid_login_id(s));
                let organization = obj["tenantId"].as_str().filter(|s| {
                    TEN.get_or_init(|| {
                        Regex::new(
                            r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$",
                        )
                        .expect("tenant regex")
                    })
                    .is_match(s)
                });
                let (Some(account), Some(organization)) = (account, organization) else {
                    return no_store_json(400, json!({"error": "Invalid Teams login request."}));
                };
                tenant = Some((account.to_owned(), organization.to_owned()));
            }
        }
    }

    let state = teams_login::start(&state, user.id, tenant, hint).await;
    no_store_json(200, json!(state))
}

async fn teams_reauth_passkey(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    body: Body,
) -> Response {
    let raw_bytes = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => b,
        Err(_) => return no_store_json(400, json!({"error": "Invalid Teams sign-in."})),
    };
    let Some(input) = teams_passkey::parse(&raw_bytes) else {
        return no_store_json(400, json!({"error": "Invalid Teams sign-in."}));
    };
    let started_at = input.started_at.as_str();
    let reference_id = input.reference_id;
    let active = {
        let guard = state
            .service
            .reauth
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.get(&user.id).is_some_and(|entry| {
            entry.state.phase == "waiting_login"
                && entry.state.started_at.as_deref() == Some(started_at)
        })
    };
    if !active {
        return no_store_json(200, json!({"status": "closed"}));
    }
    if let Some(ref_id) = reference_id {
        let Some(vault) = state.vault.clone() else {
            return no_store_json(200, json!({"status": "missing"}));
        };
        let uid = user.id.clone();
        let valid_email = state
            .auth
            .with_database(move |db| {
                let kind = "microsoft-passkey-reference";
                let records = vault.list(db, Some(&uid), Some(kind))?;
                let Some(record) = records.into_iter().find(|item| item.id == ref_id) else {
                    return Ok(false);
                };
                let value = vault
                    .get_value(db, Some(&uid), kind, &record.key)
                    .map_err(|e| e.to_string())?;
                Ok(value.as_deref().is_some_and(is_valid_teams_email))
            })
            .await
            .unwrap_or(false);
        if !valid_email {
            return no_store_json(200, json!({"status": "missing"}));
        }
        let still_active = {
            let guard = state
                .service
                .reauth
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            guard.get(&user.id).is_some_and(|entry| {
                entry.state.phase == "waiting_login"
                    && entry.state.started_at.as_deref() == Some(started_at)
            })
        };
        if !still_active {
            return no_store_json(200, json!({"status": "closed"}));
        }
    }
    no_store_json(200, json!({"status": "unavailable"}))
}

async fn cancel_teams_reauth(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
) -> Response {
    {
        let mut guard = state
            .service
            .reauth
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.remove(&user.id) {
            entry.cancel.cancel();
            if let Some(task) = entry.task {
                task.abort();
            }
            state.service.notify_owner(&user.id, TEAMS_REAUTH_CHANGED);
        }
    }
    no_store_json(200, serde_json::to_value(TeamsReauthState::idle()).unwrap())
}

async fn delete_teams_account(
    State(state): State<MessengerRoutes>,
    RawQuery(raw): RawQuery,
    _: Authenticated,
) -> Response {
    let Some(account_id) = teams_host::account_id(raw.as_deref()) else {
        return no_store_json(400, json!({"error":"Invalid account ID."}));
    };
    let Ok(_removal) = state.service.bridge_removal.try_lock() else {
        return no_store_json(
            409,
            json!({"error":"A Teams account removal is already in progress."}),
        );
    };
    if let Err(message) = teams_host::remove(&account_id).await {
        return no_store_json(502, json!({"error":message}));
    }
    state.service.refresh_bridge_status.notify_one();
    let bridges = state.service.probe_bridge_statuses(true).await;
    no_store_json(200, json!({ "bridges": bridges }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageSearchHit {
    room_id: String,
    room_name: Utf16Text,
    message: ProjectedMessage,
}

#[derive(Serialize)]
struct MessageSearchResponse {
    results: Vec<MessageSearchHit>,
}

async fn search_messages(
    State(state): State<MessengerRoutes>,
    RawQuery(raw): RawQuery,
    Authenticated(user): Authenticated,
) -> Response {
    let mut params = url::form_urlencoded::parse(raw.as_deref().unwrap_or_default().as_bytes());
    let Some((key, query)) = params.next() else {
        return no_store_json(400, json!({"error": "Search text is required."}));
    };
    let query = js_trim(&query);
    if key != "query"
        || params.next().is_some()
        || !(1..=200).contains(&query.encode_utf16().count())
    {
        return no_store_json(400, json!({"error": "Search text is required."}));
    }
    let direct_results = {
        let guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.get(&user.id).map(|session| {
            let needle = query.to_lowercase();
            let mut rooms: Vec<_> = session.rooms.iter().filter(|room| room.joined).collect();
            rooms.sort_by_cached_key(|room| std::cmp::Reverse(room.latest_message_timestamp()));
            let mut hits = Vec::new();
            for room in rooms.into_iter().take(50) {
                for (event, content, edited) in room.messages() {
                    if event.is_timeline_message()
                        && event.event_type.as_deref() != Some("m.room.encrypted")
                        && content.body.to_lowercase().contains(&needle)
                    {
                        hits.push((room, event, content, edited));
                    }
                }
            }
            hits.sort_by_key(|(_, event, _, _)| std::cmp::Reverse(event.timestamp));
            let mut room_replies = HashMap::new();
            hits.into_iter()
                .take(50)
                .map(|(room, event, content, edited)| {
                    let reply_targets = room_replies
                        .entry(room.id.as_str())
                        .or_insert_with(|| room.message_relations(&session.user_id));
                    MessageSearchHit {
                        room_id: room.id.clone(),
                        room_name: room.artwork.room_name(
                            &room.id,
                            &room.name,
                            &session.user_id,
                            room.artwork.peer(
                                &session.user_id,
                                session.direct_rooms.get(&room.id).map(String::as_str),
                            ),
                        ),
                        message: event.project_message(
                            content,
                            edited,
                            &session.user_id,
                            room,
                            reply_targets,
                        ),
                    }
                })
                .collect::<Vec<_>>()
        })
    };
    no_store_json(
        200,
        MessageSearchResponse {
            results: direct_results.unwrap_or_default(),
        },
    )
}

// Check the original object because the parsed value keeps only the last key.
fn unique_recovery_key(text: &str) -> bool {
    #[derive(Deserialize)]
    struct RestoreFields {
        #[serde(rename = "recoveryKey")]
        _key: Option<serde::de::IgnoredAny>,
    }
    serde_json::from_str::<RestoreFields>(text).is_ok()
}

async fn restore_keys(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    headers: axum::http::HeaderMap,
    body: Body,
) -> Response {
    let body = match super::auth::parse_body_for_method_with_json_object_check(
        &axum::http::Method::POST,
        body,
        &headers,
        Some(unique_recovery_key),
    )
    .await
    {
        Ok(value) => value,
        Err(mut response) => {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            return *response;
        }
    };
    let Some(obj) = body.as_object() else {
        return no_store_json(
            400,
            json!({"error": "A Matrix backup recovery key is required."}),
        );
    };
    if obj.len() != 1
        || !obj
            .get("recoveryKey")
            .and_then(Value::as_str)
            .is_some_and(|k| !k.is_empty() && k.len() <= 200)
    {
        return no_store_json(
            400,
            json!({"error": "A Matrix backup recovery key is required."}),
        );
    }
    let Ok((current, _command)) = state.service.lock_command(&user.id).await else {
        return no_store_json(
            400,
            json!({"error":"Could not restore encrypted history. Check the recovery key and server backup."}),
        );
    };
    let target = {
        let guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .get(&user.id)
            .filter(|s| s.generation == current)
            .map(|s| {
                (
                    s.generation,
                    s.user_id.clone(),
                    s.homeserver.clone(),
                    s.access_token.clone(),
                    s.device_id.clone(),
                )
            })
    };
    let Some((generation, matrix_user, homeserver, access_token, device_id)) = target else {
        return no_store_json(
            400,
            json!({"error": "Could not restore encrypted history. Check the recovery key and server backup."}),
        );
    };
    let failure = || {
        no_store_json(
            400,
            json!({"error": "Could not restore encrypted history. Check the recovery key and server backup."}),
        )
    };
    let Ok(client) = MatrixBackupHttpClient::new(
        &homeserver,
        &access_token,
        5 * 1024 * 1024,
        std::time::Duration::from_secs(10),
    ) else {
        return failure();
    };
    let Ok(store) = state.service.open_crypto_store(&user.id, &device_id) else {
        return failure();
    };
    let machines = NativeHistoryMachines::new(store);
    let Ok(mut history) = MessengerHistory::create(&machines, &matrix_user, &device_id, None).await
    else {
        return failure();
    };
    let Ok(exported) = history
        .restore(
            &client,
            &NativeBackupCrypto,
            obj["recoveryKey"].as_str().unwrap_or_default(),
            &NoCancellation,
        )
        .await
    else {
        return failure();
    };
    if machines.import_from_json(&exported).is_err() {
        return failure();
    }
    {
        let mut guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(session) = guard
            .get_mut(&user.id)
            .filter(|s| s.generation == generation)
        {
            let decrypt = |room_id: &str, raw: &Value| machines.decrypt_event(room_id, raw).ok();
            for room in &mut session.rooms {
                retry_pending_decrypts(&room.id, &mut room.events, &decrypt);
            }
            session.keys_restored = true;
            state.service.session_updated(session);
        }
    }
    no_store_json(200, json!({ "ok": true }))
}

fn redaction_target(event: &Value) -> Option<&str> {
    if event["type"] == "m.room.redaction" {
        return event
            .get("redacts")
            .filter(|value| !value.is_null())
            .or_else(|| event.pointer("/content/redacts"))
            .and_then(Value::as_str);
    }
    let reason = event.pointer("/unsigned/redacted_because")?;
    if !match reason {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|number| number != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    } {
        return None;
    }
    event.get("event_id")?.as_str()
}

/// Joined rooms that can accept an outbound event, together with whether the
/// room is end-to-end encrypted.
fn writable_room(
    session: &PersistedSession,
    generation: uuid::Uuid,
    room_id: &str,
) -> Option<(usize, bool)> {
    if session.generation != generation {
        return None;
    }
    session
        .rooms
        .iter()
        .position(|room| room.id == room_id && room.joined && room.encrypted.is_some())
        .map(|index| (index, session.rooms[index].encrypted == Some(true)))
}

// Acknowledgement can arrive after a sync removed a room, an event or its
// original. Return the remote event ID to the sender, but never cache it here.
fn confirmed_message_room<'a>(
    session: &'a mut PersistedSession,
    generation: uuid::Uuid,
    membership_revision: u64,
    room_id: &str,
    encrypted: bool,
    event_id: &str,
    replaces: Option<&str>,
) -> Option<&'a mut LoadedRoom> {
    let (index, current_encryption) = writable_room(session, generation, room_id)?;
    if session.membership_revision != membership_revision || current_encryption != encrypted {
        return None;
    }
    let room = &mut session.rooms[index];
    if room.redacted_event_ids.contains(event_id)
        || room.events.iter().any(|event| event.id == event_id)
    {
        return None;
    }
    if let Some(target) = replaces
        && (room.redacted_event_ids.contains(target)
            || !room.events.iter().any(|event| {
                event.id == target
                    && event.sender == session.user_id
                    && event.replaces.is_none()
                    && matches!(event.message_type.as_deref(), Some("m.text" | "m.notice"))
            }))
    {
        return None;
    }
    Some(room)
}

fn encrypt_room_send(
    store: &mut NativeMatrixCryptoStore,
    room_id: &str,
    event_type: &str,
    content: &Value,
    device_id: &str,
) -> Result<(String, Value), String> {
    store
        .encrypt_room_event(room_id, event_type, content, device_id)
        .map(|encrypted| ("m.room.encrypted".to_string(), encrypted))
}

/// Retries events that stayed encrypted when first loaded. TypeScript keeps
/// the raw encrypted event and re-decrypts it after a history restore; the
/// retained `pending_encrypted` payload plays that role here.
fn retry_cached_messages(rooms: &mut [LoadedRoom], store: &NativeMatrixCryptoStore) -> bool {
    let mut changed = false;
    for room in rooms.iter_mut().filter(|room| room.joined) {
        let backend = RoomCrypto {
            store,
            artwork: &room.artwork,
        };
        changed |= retry_pending_decrypts(&room.id, &mut room.events, &|id, raw| {
            Some(decrypt_messenger_event(
                Some(&backend),
                None,
                id,
                raw.clone(),
            ))
        });
    }
    changed
}

fn retry_pending_decrypts(
    room_id: &str,
    events: &mut [LoadedEvent],
    decrypt: &dyn Fn(&str, &Value) -> Option<Value>,
) -> bool {
    let mut changed = false;
    for event in events.iter_mut() {
        let Some(raw) = event.pending_encrypted.clone() else {
            continue;
        };
        let Some(clear) = decrypt(room_id, &raw) else {
            continue;
        };
        if clear["type"] == "m.room.encrypted" {
            continue;
        }
        let (mut parsed, _) = parse_timeline_events(std::slice::from_ref(&clear), None);
        if let Some(mut parsed) = parsed.pop()
            && parsed.id == event.id
            && parsed.sender == event.sender
        {
            parsed.was_encrypted = true;
            *event = parsed;
            changed = true;
        }
    }
    changed
}

struct RoomCrypto<'a> {
    store: &'a NativeMatrixCryptoStore,
    artwork: &'a RoomArtworkState,
}

impl CryptoBackend for RoomCrypto<'_> {
    fn decrypt_room_event(
        &self,
        event: &EncryptedRoomEvent,
        room_id: &str,
    ) -> Result<Value, String> {
        let bot = event.event()["sender"]
            .as_str()
            .and_then(|sender| self.artwork.whatsapp_key_owner(sender));
        self.store
            .decrypt_room_event_with_bridge(event, room_id, bot)
    }
}

fn decrypt_room_events(
    backend: Option<&impl CryptoBackend>,
    room_id: &str,
    events: impl IntoIterator<Item = Value>,
) -> Vec<Value> {
    let backend = backend.map(|store| store as &dyn CryptoBackend);
    events
        .into_iter()
        .map(|event| decrypt_messenger_event(backend, None, room_id, event))
        .collect()
}

fn mxc_location(url: &str) -> Option<(&str, &str)> {
    url.strip_prefix("mxc://")?
        .split_once('/')
        .filter(|(server, media)| {
            !server.is_empty()
                && !media.is_empty()
                && !server.contains("..")
                && !media.contains("..")
                && !media.contains('/')
                && !media.contains('\\')
        })
}

fn matrix_image_mime(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/webp" | "image/gif"
    )
}

fn message_attachment(event: &Value) -> Option<Value> {
    let content = event.get("content")?;
    if event["type"] != "m.room.message" {
        return None;
    }
    let file = content.get("file").filter(|value| !value.is_null());
    let url = file
        .and_then(|data| data.get("url"))
        .filter(|value| !value.is_null())
        .or_else(|| content.get("url"))?
        .as_str()?;
    if !url.starts_with("mxc://") {
        return None;
    }
    let mime = content
        .pointer("/info/mimetype")
        .and_then(Value::as_str)
        .unwrap_or("application/octet-stream");
    serde_json::to_value(MessageAttachment {
        url: url.to_owned(),
        name: content["filename"]
            .as_str()
            .or_else(|| content["body"].as_str())
            .unwrap_or("Attachment")
            .to_owned(),
        mime: mime.to_owned(),
        image: content["msgtype"] == "m.image" && matrix_image_mime(mime),
        size: content
            .pointer("/info/size")
            .and_then(Value::as_f64)
            .filter(|size| *size >= 0.0),
        file: file.cloned(),
    })
    .ok()
}

fn notification_image_reference(event: &Value) -> Option<NotificationImage> {
    if event.get("type")?.as_str()? != "m.room.message" {
        return None;
    }
    let content = event.get("content")?;
    if content
        .pointer("/m.relates_to/rel_type")
        .and_then(Value::as_str)
        .is_some_and(|relation| !matches!(relation, "" | "m.thread"))
        || content.get("msgtype")?.as_str()? != "m.image"
        || !matches!(
            content.pointer("/info/mimetype")?.as_str()?,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        )
        || content
            .pointer("/info/size")
            .and_then(Value::as_f64)
            .is_some_and(|size| size > MAX_MEDIA_BYTES as f64)
    {
        return None;
    }
    let file = content.get("file").filter(|value| !value.is_null());
    let url = file
        .and_then(|data| data.get("url"))
        .filter(|value| !value.is_null())
        .or_else(|| content.get("url"))?
        .as_str()?;
    url.starts_with("mxc://").then(|| NotificationImage {
        url: url.to_owned(),
        file: file.cloned(),
    })
}

fn render_notification_jpeg(input: &[u8], side: u32) -> Option<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(input))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_NOTIFICATION_PIXELS);
    limits.max_image_height = Some(MAX_NOTIFICATION_PIXELS);
    limits.max_alloc = Some(128_000_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > u64::from(MAX_NOTIFICATION_PIXELS) {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    if image.width() > side || image.height() > side {
        image = image.thumbnail(side, side);
    }
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 65)
        .encode_image(&image.to_rgb8())
        .ok()?;
    (jpeg.len() <= MAX_NOTIFICATION_JPEG_BYTES).then_some(jpeg)
}

fn notification_jpeg(bytes: Vec<u8>) -> Response {
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "image/jpeg"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bytes,
    )
        .into_response()
}

struct NotificationAvatarLookup<'a> {
    service: &'a NativeMessengerService,
    homeserver: &'a str,
    token: &'a str,
    deadline: Instant,
    attempted: Mutex<HashSet<String>>,
}

impl NotificationAvatarLookup<'_> {
    fn remaining(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    async fn try_avatar(&self, url: Option<&str>, timeout_ms: u64) -> Option<Vec<u8>> {
        let url = url.filter(|url| url.starts_with("mxc://"))?;
        let timeout = self.remaining().min(Duration::from_millis(timeout_ms));
        if timeout.is_zero() || !self.attempted.lock().ok()?.insert(url.to_owned()) {
            return None;
        }
        self.service
            .fetch_notification_jpeg(self.homeserver, self.token, (url, None), timeout, 192)
            .await
    }

    async fn profile_avatar(&self, path: &str, timeout_ms: u64) -> Option<Vec<u8>> {
        let timeout = self.remaining().min(Duration::from_millis(timeout_ms));
        if timeout.is_zero() {
            return None;
        }
        let url = self
            .service
            .matrix_avatar_url(self.homeserver, self.token, path, timeout)
            .await?;
        self.try_avatar(Some(&url), 2500).await
    }

    async fn compose(&self, mut photos: Vec<Vec<u8>>) -> Option<Vec<u8>> {
        match photos.len() {
            0 | 1 => photos.pop(),
            _ => tokio::time::timeout(self.remaining(), async {
                let slot = NOTIFICATION_ARTWORK_SLOTS.acquire().await.ok()?;
                tokio::task::spawn_blocking(move || {
                    let _slot = slot;
                    collage::compose_room_avatar(photos)
                })
                .await
                .ok()?
            })
            .await
            .ok()?,
        }
    }
}

async fn notification_avatar(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody,
) -> Response {
    let Some(obj) = body.as_object() else {
        return no_store_json(400, json!({"error": "Invalid avatar reference."}));
    };
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "roomId" | "eventId" | "kind"))
    {
        return no_store_json(400, json!({"error": "Invalid avatar reference."}));
    }
    let Some(room_id) = obj
        .get("roomId")
        .and_then(Value::as_str)
        .filter(|s| is_valid_room_id(s))
    else {
        return no_store_json(400, json!({"error": "Invalid avatar reference."}));
    };
    let Some(event_id) = obj
        .get("eventId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 512)
    else {
        return no_store_json(400, json!({"error": "Invalid avatar reference."}));
    };
    let room_avatar = match obj.get("kind") {
        None => false,
        Some(kind) if kind.as_str() == Some("room") => true,
        Some(_) => return no_store_json(400, json!({"error": "Invalid avatar reference."})),
    };
    let reference = {
        let sessions = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        sessions.get(&user.id).and_then(|session| {
            let room = session.rooms.iter().find(|r| r.id == room_id)?;
            let event = room.notification_event(event_id)?;
            let counterpart = session.direct_rooms.get(room_id).map(String::as_str);
            let cached = if room_avatar {
                room.artwork
                    .room_avatar(room.avatar_mxc.as_deref(), &session.user_id, counterpart)
            } else {
                room.artwork
                    .member_avatar(&event.sender)
                    .unwrap_or(event.avatar_mxc.as_deref())
            };
            let members = if room_avatar {
                room.artwork
                    .teams_group_members(&session.user_id, counterpart)
            } else {
                Vec::new()
            };
            Some((
                session.homeserver.clone(),
                session.access_token.clone(),
                session.generation,
                cached.map(str::to_owned),
                event.sender.clone(),
                members,
            ))
        })
    };
    let unavailable = || no_store_json(404, json!({"error": "Avatar unavailable."}));
    let Some((homeserver, token, generation, cached, sender, members)) = reference else {
        return unavailable();
    };
    let lookup = NotificationAvatarLookup {
        service: &state.service,
        homeserver: &homeserver,
        token: &token,
        deadline: Instant::now() + Duration::from_secs(4),
        attempted: Mutex::new(HashSet::new()),
    };
    let mut avatar = lookup.try_avatar(cached.as_deref(), 2500).await;
    if avatar.is_none() && !members.is_empty() {
        let lookup = &lookup;
        let photos = futures_util::future::join_all(members.into_iter().map(|member| async move {
            if let Some(photo) = lookup.try_avatar(member.avatar.as_deref(), 1400).await {
                return Some(photo);
            }
            if !is_valid_matrix_user_id(&member.id) {
                return None;
            }
            let sender = encode_uri_component(&member.id);
            lookup
                .profile_avatar(
                    &format!("/_matrix/client/v3/profile/{sender}/avatar_url"),
                    1000,
                )
                .await
        }))
        .await
        .into_iter()
        .flatten()
        .collect();
        avatar = lookup.compose(photos).await;
    }
    if avatar.is_none() && !room_avatar && is_valid_matrix_user_id(&sender) {
        let sender = encode_uri_component(&sender);
        let room = encode_uri_component(room_id);
        for path in [
            format!("/_matrix/client/v3/rooms/{room}/state/m.room.member/{sender}"),
            format!("/_matrix/client/v3/profile/{sender}/avatar_url"),
        ] {
            if let Some(bytes) = lookup.profile_avatar(&path, 1500).await {
                avatar = Some(bytes);
                break;
            }
        }
    }
    let Some(bytes) = avatar else {
        return unavailable();
    };
    if !state
        .service
        .can_serve_notification(&user.id, generation, room_id, event_id)
    {
        return unavailable();
    }
    notification_jpeg(bytes)
}

async fn notification_image(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody,
) -> Response {
    let Some(obj) = body.as_object() else {
        return no_store_json(400, json!({"error": "Invalid image reference."}));
    };
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "roomId" | "eventId"))
    {
        return no_store_json(400, json!({"error": "Invalid image reference."}));
    }
    let Some(room_id) = obj
        .get("roomId")
        .and_then(Value::as_str)
        .filter(|s| is_valid_room_id(s))
    else {
        return no_store_json(400, json!({"error": "Invalid image reference."}));
    };
    let Some(event_id) = obj
        .get("eventId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 512)
    else {
        return no_store_json(400, json!({"error": "Invalid image reference."}));
    };
    let reference = {
        let sessions = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        sessions.get(&user.id).and_then(|session| {
            let event = session
                .rooms
                .iter()
                .find(|r| r.id == room_id)?
                .notification_event(event_id)?;
            let image = event.notification_image.clone()?;
            Some((
                session.homeserver.clone(),
                session.access_token.clone(),
                session.generation,
                image,
            ))
        })
    };
    let unavailable = || no_store_json(404, json!({"error": "Image unavailable."}));
    let Some((homeserver, token, generation, image)) = reference else {
        return unavailable();
    };
    let Some(bytes) = state
        .service
        .fetch_notification_jpeg(
            &homeserver,
            &token,
            (&image.url, image.file),
            Duration::from_secs(30),
            384,
        )
        .await
    else {
        return unavailable();
    };
    if !state
        .service
        .can_serve_notification(&user.id, generation, room_id, event_id)
    {
        return unavailable();
    }
    notification_jpeg(bytes)
}

async fn download_media(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody,
) -> Response {
    let Some(obj) = body.as_object() else {
        return no_store_json(400, json!({"error": "Invalid Matrix attachment."}));
    };
    if obj.keys().any(|k| !matches!(k.as_str(), "url" | "file")) {
        return no_store_json(400, json!({"error": "Invalid Matrix attachment."}));
    }
    let Some(url) = obj
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| u.starts_with("mxc://") && u.len() <= 2048)
    else {
        return no_store_json(400, json!({"error": "Invalid Matrix attachment."}));
    };
    let file = obj.get("file");
    if file.is_some_and(|file| !file.is_object()) {
        return no_store_json(400, json!({"error": "Invalid Matrix attachment."}));
    }
    let media = match (state.service.fetch_mxc(&user.id, url).await, file.cloned()) {
        (Ok(mut bytes), Some(file)) => tokio::task::spawn_blocking(move || {
            attachment::decrypt_attachment(&mut bytes, &file)?;
            Some(bytes)
        })
        .await
        .ok()
        .flatten(),
        (Ok(bytes), None) => Some(bytes),
        (Err(_), _) => None,
    };
    match media {
        Some(bytes) => no_store_json(
            200,
            json!({ "data": base64::engine::general_purpose::STANDARD.encode(bytes) }),
        ),
        None => no_store_json(
            400,
            json!({"error": "Could not load or decrypt Matrix attachment."}),
        ),
    }
}

async fn run_command(
    State(state): State<MessengerRoutes>,
    Authenticated(user): Authenticated,
    ParsedBody(body): ParsedBody<{ route_validation::COMMAND_BODY_LIMIT }>,
) -> Response {
    let Some(obj) = body.as_object() else {
        return no_store_json(400, json!({"error": "Invalid Messenger action."}));
    };
    let Some(action) = obj.get("action").and_then(Value::as_str) else {
        return no_store_json(400, json!({"error": "Invalid Messenger action."}));
    };
    match action {
        "assistantAccess" => {
            let Some(enabled) = obj.get("enabled").and_then(Value::as_bool) else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let mut guard = state
                .service
                .sessions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(session) = guard.get_mut(&user.id) else {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            };
            session.assistant_access = enabled;
            state.service.session_updated(session);
            no_store_json(200, json!({ "ok": true, "assistantAccess": enabled }))
        }
        "send" | "edit" => {
            let Some(room_id) = obj
                .get("roomId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_room_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let Some(text) = obj
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 10_000)
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let replaces = if action == "edit" {
                let Some(event_id) = obj
                    .get("eventId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.is_empty() && id.len() <= 512)
                else {
                    return no_store_json(400, json!({"error": "Invalid Messenger action."}));
                };
                Some(event_id)
            } else {
                None
            };
            let Ok((generation, command)) = state.service.lock_command(&user.id).await else {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            };
            let target = {
                let guard = state
                    .service
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                guard
                    .get(&user.id)
                    .filter(|s| s.generation == generation)
                    .and_then(|session| {
                        let room = session.rooms.iter().find(|room| {
                            room.id == room_id && room.joined && room.encrypted.is_some()
                        })?;
                        let message_type = if let Some(original_id) = replaces {
                            let original = room.events.iter().find(|event| {
                                event.id == original_id
                                    && event.replaces.is_none()
                                    && event.sender == session.user_id
                                    && !room.redacted_event_ids.contains(original_id)
                            })?;
                            original
                                .message_type
                                .as_deref()
                                .filter(|kind| matches!(*kind, "m.text" | "m.notice"))?
                        } else {
                            "m.text"
                        };
                        Some((
                            session.membership_revision,
                            session.homeserver.clone(),
                            session.access_token.clone(),
                            session.user_id.clone(),
                            message_type.to_owned(),
                            room.encrypted == Some(true),
                            session.owner_id.clone(),
                            session.device_id.clone(),
                        ))
                    })
            };
            let Some((
                membership_revision,
                homeserver,
                access_token,
                matrix_user,
                message_type,
                encrypted,
                session_owner,
                device_id,
            )) = target
            else {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            };
            let txn = uuid::Uuid::new_v4().to_string();
            let content = if let Some(original_id) = replaces {
                json!({
                    "msgtype": message_type,
                    "body": format!("* {text}"),
                    "m.new_content": { "msgtype": message_type, "body": text },
                    "m.relates_to": { "rel_type": "m.replace", "event_id": original_id },
                })
            } else {
                json!({"msgtype": message_type, "body": text})
            };
            let (send_type, send_content) = if encrypted {
                if state
                    .service
                    .share_room_key_with_members(
                        &homeserver,
                        &access_token,
                        room_id,
                        &session_owner,
                        &device_id,
                        &matrix_user,
                    )
                    .await
                    .is_err()
                {
                    return no_store_json(
                        400,
                        json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                    );
                }
                let Ok(mut store) = state.service.open_crypto_store(&session_owner, &device_id)
                else {
                    return no_store_json(
                        400,
                        json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                    );
                };
                let Ok(sent) =
                    encrypt_room_send(&mut store, room_id, "m.room.message", &content, &device_id)
                else {
                    return no_store_json(
                        400,
                        json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                    );
                };
                sent
            } else {
                ("m.room.message".to_string(), content.clone())
            };
            let url = format!(
                "{homeserver}/_matrix/client/v3/rooms/{}/send/{}/{}",
                encode_uri_component(room_id),
                encode_uri_component(&send_type),
                encode_uri_component(&txn)
            );
            let request = state
                .service
                .http
                .put(&url)
                .bearer_auth(&access_token)
                .json(&send_content);
            let (_command, payload) = command
                .during_send(async {
                    let response = request.send().await.ok()?;
                    if !response.status().is_success() {
                        return None;
                    }
                    Some(response.json::<Value>().await.unwrap_or(Value::Null))
                })
                .await;
            let Some(payload) = payload else {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            };
            let event_id = payload
                .get("event_id")
                .and_then(Value::as_str)
                .unwrap_or(&txn)
                .to_owned();
            {
                let mut guard = state
                    .service
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Some(session) = guard.get_mut(&user.id)
                    && let Some(room) = confirmed_message_room(
                        session,
                        generation,
                        membership_revision,
                        room_id,
                        encrypted,
                        &event_id,
                        replaces,
                    )
                {
                    room.events.push(LoadedEvent {
                        id: event_id.clone(),
                        sender: matrix_user,
                        body: text.to_owned(),
                        formatted_body: None,
                        thread_root_id: None,
                        reply_target: None,
                        timestamp: chrono::Utc::now().timestamp_millis(),
                        event_type: Some("m.room.message".to_owned()),
                        was_encrypted: encrypted,
                        message_type: Some(message_type),
                        replaces: replaces.map(str::to_owned),
                        replacement_fallback_body: replaces.map(|_| format!("* {text}")),
                        encrypted_relation: false,
                        hidden_relation: replaces.is_some(),
                        edited: false,
                        reaction: None,
                        avatar_mxc: room.avatar_mxc.clone(),
                        notification_image: None,
                        attachment: None,
                        pending_encrypted: None,
                    });
                    state.service.session_updated(session);
                }
            }
            no_store_json(200, json!({ "ok": true, "eventId": event_id }))
        }
        "react" => {
            let Ok(command) = route_validation::validate_command(&body) else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let (Some(room), Some(target), Some(key)) = (
                command["roomId"].as_str(),
                command["eventId"].as_str(),
                command["key"].as_str(),
            ) else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            match state
                .service
                .toggle_reaction(&user.id, room, target, key)
                .await
            {
                Ok(Some(id)) => no_store_json(200, json!({"ok":true, "eventId":id})),
                Ok(None) => no_store_json(200, json!({"ok":true})),
                Err(()) => no_store_json(
                    400,
                    json!({"error":"Matrix request failed. Check the connection and conversation before retrying."}),
                ),
            }
        }
        "open" => {
            let Some(target_user) = obj
                .get("userId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_matrix_user_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            match state.service.open_direct_room(&user.id, target_user).await {
                Ok(room_id) => {
                    state.service.notify_owner(&user.id, MESSENGER_CHANGED);
                    no_store_json(200, json!({"ok": true, "roomId": room_id}))
                }
                Err(()) => no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                ),
            }
        }
        "earlier" => {
            let Some(room_id) = obj
                .get("roomId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_room_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            match state
                .service
                .load_earlier(&user.id, room_id, |_| true)
                .await
            {
                Ok(()) => {
                    state.service.notify_owner(&user.id, MESSENGER_CHANGED);
                    no_store_json(200, json!({"ok": true}))
                }
                Err(()) => no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                ),
            }
        }
        "hide" | "unhide" => {
            let Some(room_id) = obj
                .get("roomId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_room_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            match state
                .service
                .set_room_hidden(&user.id, room_id, action == "hide")
                .await
            {
                Ok(()) => no_store_json(200, json!({"ok": true})),
                Err(()) => no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                ),
            }
        }
        "read" | "unread" => {
            let Some(room_id) = obj
                .get("roomId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_room_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let requested_event = match obj.get("eventId") {
                None => None,
                Some(Value::String(event))
                    if action == "read"
                        && !event.is_empty()
                        && event.encode_utf16().count() <= 512 =>
                {
                    Some(event.as_str())
                }
                _ => return no_store_json(400, json!({"error": "Invalid Messenger action."})),
            };
            match state
                .service
                .set_room_read_state(&user.id, room_id, action == "unread", requested_event)
                .await
            {
                Ok(()) => no_store_json(200, json!({"ok": true})),
                Err(()) => no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                ),
            }
        }
        "join" | "leave" | "remove" => {
            let Some(room_id) = obj
                .get("roomId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_room_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            match state
                .service
                .change_room_membership(&user.id, room_id, action)
                .await
            {
                Ok(()) => no_store_json(200, json!({"ok": true})),
                Err(()) => no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                ),
            }
        }
        "attachment" => {
            let Ok(command) = route_validation::validate_command(&body) else {
                return no_store_json(400, json!({"error": route_validation::INVALID_ACTION}));
            };
            let data = decode_lenient_base64(command["data"].as_str().unwrap_or_default());
            if data.len() > MAX_MEDIA_BYTES {
                return no_store_json(400, json!({"error": route_validation::COMMAND_FAILED}));
            }
            match state
                .service
                .send_attachment(&user.id, &command, data)
                .await
            {
                Ok(event_id) => no_store_json(200, json!({"ok": true, "eventId": event_id})),
                Err(()) => no_store_json(400, json!({"error": route_validation::COMMAND_FAILED})),
            }
        }
        _ => no_store_json(400, json!({"error": "Invalid Messenger action."})),
    }
}
