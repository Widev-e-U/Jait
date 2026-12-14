//! Native HTTP routes and lifecycle services for Matrix Messenger, presence,
//! Teams bridge status, and Teams re-authentication (`packages/gateway/src/routes/messenger.ts`).
mod assistant;
mod attachment;
mod collage;
mod room_state;
mod teams_invites;
mod typing;

use room_state::RoomArtworkState;
use teams_invites::{JoinResult, TeamsInvites};
use typing::RoomTyping;

use super::auth::{self, AuthState};
use crate::{
    contracts::{bounded_json::Utf16Text, lenient_base64::decode_lenient_base64},
    execution::process_runner::ProcessCancellation,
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
    http::{HeaderMap, HeaderValue, StatusCode, header},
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
    collections::{BTreeSet, HashMap, HashSet},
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
    #[serde(default)]
    reactions: Vec<String>,
    #[serde(default)]
    avatar_mxc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    notification_image: Option<NotificationImage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    attachment: Option<Value>,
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

    fn visible_body<'a>(&self, content: &'a Self) -> &'a str {
        if self.event_type.as_deref() == Some("m.room.encrypted") {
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
        reply_targets: &ReplyTargets<'_>,
    ) -> ProjectedMessage {
        let encrypted = self.event_type.as_deref() == Some("m.room.encrypted");
        let mut message = json!({
            "id": self.id,
            "sender": self.sender_name(room),
            "body": self.visible_body(content),
            "timestamp": self.timestamp,
            "own": self.sender == user_id,
            "encrypted": encrypted,
            "unableToDecrypt": encrypted,
            "pending": false,
            "failed": false,
            "edited": edited,
            "reactions": self.reactions.iter().collect::<BTreeSet<_>>().into_iter().map(|key| json!({
                "key": key, "count": 1, "own": true, "senders": [user_id],
            })).collect::<Vec<_>>(),
            "readBy": [],
        });
        if !self.sender.is_empty() {
            message["senderId"] = json!(self.sender);
        }
        if let Some(avatar) = room.artwork.member_avatar(&self.sender).flatten() {
            message["senderAvatarUrl"] = json!(avatar);
        }
        if let Some(formatted_body) = content.formatted_body.as_deref().filter(|_| !encrypted) {
            message["formattedBody"] = json!(formatted_body);
        }
        if let Some(thread_root_id) = &self.thread_root_id {
            message["threadRootId"] = json!(thread_root_id);
        }
        let reply_to = self.reply_target.as_deref().and_then(|target| {
            let (original, content) = reply_targets.get(target)?;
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

#[derive(Clone, Debug, Serialize, Deserialize)]
struct PersistedSession {
    #[serde(skip, default = "uuid::Uuid::new_v4")]
    generation: uuid::Uuid,
    #[serde(skip)]
    command_lock: Arc<AsyncMutex<()>>,
    #[serde(skip)]
    membership_revision: u64,
    #[serde(skip)]
    sync_readiness: SyncReadiness,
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

#[derive(Default)]
struct SyncUpdate {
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
            let reply_targets = is_selected.then(|| room.reply_targets());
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
                "encrypted": room.encrypted.unwrap_or_else(|| room.events.iter().any(|event| event.event_type.as_deref() == Some("m.room.encrypted"))),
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar_connected: Option<bool>,
    pub message: String,
    pub live_view_url: Option<String>,
    pub started_at: Option<String>,
    pub polls: u64,
}

impl TeamsReauthState {
    fn idle() -> Self {
        Self {
            phase: "idle".into(),
            calendar_connected: None,
            message: String::new(),
            live_view_url: None,
            started_at: None,
            polls: 0,
        }
    }
}

pub type TeamsCalendarStarter = Arc<
    dyn Fn(
            String,
        ) -> futures_util::future::BoxFuture<
            'static,
            Result<
                Option<crate::services::calendar::service::TeamsCalendarAuthorization>,
                crate::services::calendar::service::Error,
            >,
        > + Send
        + Sync,
>;

struct TeamsReauthEntry {
    id: uuid::Uuid,
    tenant: Option<(String, String)>,
    state: TeamsReauthState,
    task: Option<JoinHandle<()>>,
    calendar_cancel: Option<crate::services::calendar::service::TeamsCalendarCancel>,
}

struct BridgeCache {
    bridges: Vec<Value>,
    fetched_at: Instant,
}

pub struct NativeMessengerService {
    state_dir: PathBuf,
    sessions: Mutex<HashMap<String, PersistedSession>>,
    reauth: Mutex<HashMap<String, TeamsReauthEntry>>,
    teams_calendar_authorization: Mutex<Option<TeamsCalendarStarter>>,
    bridge_cache: Mutex<Option<BridgeCache>>,
    bridge_probe: AsyncMutex<()>,
    refresh_bridge_status: Notify,
    typing_updated: Notify,
    ws_hub: Weak<Mutex<Option<Arc<WsHub>>>>,
    http: reqwest::Client,
}

impl NativeMessengerService {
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
            teams_calendar_authorization: Mutex::new(None),
            bridge_cache: Mutex::new(None),
            bridge_probe: AsyncMutex::new(()),
            refresh_bridge_status: Notify::new(),
            typing_updated: Notify::new(),
            ws_hub,
            http,
        }
    }

    pub fn set_teams_calendar_authorization(&self, starter: TeamsCalendarStarter) {
        *self
            .teams_calendar_authorization
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(starter);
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
                        s.homeserver.clone(),
                        s.access_token.clone(),
                        s.user_id.clone(),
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
        for (owner_id, generation, membership_revision, homeserver, access_token, user_id, since) in
            snapshot
        {
            let update = self
                .fetch_sync(&homeserver, &access_token, &user_id, since.as_deref())
                .await;
            let mut guard = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(session) = guard.get_mut(&owner_id).filter(|session| {
                session.generation == generation
                    && session.membership_revision == membership_revision
            }) else {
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
            if let Some(cancel) = entry.calendar_cancel.take() {
                cancel.cancel();
            }
            if let Some(task) = entry.task.take() {
                task.abort();
            }
        }
        guard.clear();
    }

    async fn fetch_sync(
        &self,
        homeserver: &str,
        access_token: &str,
        user_id: &str,
        since: Option<&str>,
    ) -> Result<SyncUpdate, String> {
        let mut url = format!("{homeserver}/_matrix/client/v3/sync?timeout=0");
        if let Some(s) = since {
            url.push_str("&since=");
            url.push_str(&encode_uri_component(s));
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
        let body: Value = resp
            .json()
            .await
            .map_err(|_| "Invalid Matrix sync payload".to_owned())?;
        let next_batch = body
            .get("next_batch")
            .and_then(Value::as_str)
            .map(str::to_owned);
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
                let (mut events, redacted_event_ids) = parse_timeline_events(
                    joined_timeline.into_iter().flatten(),
                    room_avatar.as_deref(),
                );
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
                    artwork: RoomArtworkState::from_sync_room(room_val, joined),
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
        Ok(SyncUpdate {
            next_batch,
            rooms,
            typing,
            peer_presence: matrix_presence_entries(&body["presence"]).collect(),
            departed_rooms,
            teams_invites,
            direct_rooms: sync_direct_rooms(&body),
        })
    }

    async fn lock_command(
        &self,
        owner: &str,
    ) -> Result<(uuid::Uuid, tokio::sync::OwnedMutexGuard<()>), ()> {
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
        let (homeserver, token) = {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            let session = sessions.get(owner).ok_or(())?;
            plaintext_room(session, generation, room_id).ok_or(())?;
            (session.homeserver.clone(), session.access_token.clone())
        };
        let mut upload_url =
            url::Url::parse(&format!("{homeserver}/_matrix/media/v3/upload")).map_err(|_| ())?;
        upload_url
            .query_pairs_mut()
            .append_pair("filename", filename);
        let response = self
            .http
            .post(upload_url)
            .header(header::CONTENT_TYPE, mime)
            .bearer_auth(&token)
            .timeout(Duration::from_secs(60))
            .body(bytes)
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
        {
            let sessions = self.sessions.lock().unwrap_or_else(|e| e.into_inner());
            plaintext_room(sessions.get(owner).ok_or(())?, generation, room_id).ok_or(())?;
        }
        let msgtype = if matrix_image_mime(mime) {
            "m.image"
        } else {
            "m.file"
        };
        let mut content = json!({
            "msgtype": msgtype, "body": caption, "filename": filename, "url": media,
            "info": {"mimetype": mime, "size": size},
        });
        if input["viewOnce"] == true {
            content["com.beeper.view_once"] = json!(true);
        }
        let response = self
            .http
            .put(format!(
                "{homeserver}/_matrix/client/v3/rooms/{}/send/m.room.message/{}",
                encode_uri_component(room_id),
                uuid::Uuid::new_v4()
            ))
            .bearer_auth(&token)
            .json(&content)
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
        let index = plaintext_room(session, generation, room_id).ok_or(())?;
        let room = &mut session.rooms[index];
        if !room.redacted_event_ids.contains(event_id)
            && !room.events.iter().any(|event| event.id == event_id)
        {
            let event = json!({
                "type": "m.room.message", "event_id": event_id, "sender": session.user_id,
                "origin_server_ts": chrono::Utc::now().timestamp_millis(), "content": content,
            });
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
        let (generation, membership_revision, endpoint, access_token, count) = {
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
            )
        };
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
            let (mut older, redactions) = parse_timeline_events(
                chunk[..limit.min(chunk.len())].iter().rev(),
                room.avatar_mxc.as_deref(),
            );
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
            std::env::var("JAIT_TEAMS_STATUS_CMD").is_ok_and(|cmd| !cmd.trim().is_empty());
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
        let checked_at = now_iso();
        let status = match std::env::var("JAIT_TEAMS_STATUS_CMD") {
            Ok(cmd) if !cmd.trim().is_empty() => {
                let output = tokio::time::timeout(
                    Duration::from_secs(10),
                    tokio::process::Command::new("/bin/sh")
                        .args(["-c", cmd.trim()])
                        .stdin(std::process::Stdio::null())
                        .kill_on_drop(true)
                        .output(),
                )
                .await;
                match output {
                    Ok(Ok(out)) if out.status.success() => {
                        let parsed = serde_json::from_slice::<Value>(&out.stdout).ok();
                        if let Some(mut val) = parsed {
                            if val.is_object() {
                                if val.get("platform").is_none() {
                                    val["platform"] = json!("teams");
                                }
                                if val.get("label").is_none() {
                                    val["label"] = json!("Microsoft Teams");
                                }
                                if val.get("checkedAt").is_none() {
                                    val["checkedAt"] = json!(checked_at);
                                }
                                val
                            } else {
                                json!({
                                    "platform": "teams",
                                    "label": "Microsoft Teams",
                                    "state": "unknown",
                                    "checkedAt": checked_at,
                                    "detail": "Bridge probe returned non-object payload."
                                })
                            }
                        } else {
                            json!({
                                "platform": "teams",
                                "label": "Microsoft Teams",
                                "state": "error",
                                "checkedAt": checked_at,
                                "detail": "Bridge probe returned invalid JSON."
                            })
                        }
                    }
                    _ => json!({
                        "platform": "teams",
                        "label": "Microsoft Teams",
                        "state": "error",
                        "checkedAt": checked_at,
                        "detail": "Teams bridge status probe failed."
                    }),
                }
            }
            _ => json!({
                "platform": "teams",
                "label": "Microsoft Teams",
                "state": "unknown",
                "checkedAt": checked_at,
                "detail": "No Teams bridge probe configured."
            }),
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
            reactions: Vec::new(),
            avatar_mxc,
            notification_image,
            attachment: message_attachment(ev),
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
    pub user_secrets: Option<crate::services::user_secrets::UserSecretService>,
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
                post(open_teams_passkey),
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
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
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

async fn connect(State(state): State<MessengerRoutes>, headers: HeaderMap, body: Body) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body = match auth::parse_body(body, &headers).await {
        Ok(b) => b,
        Err(e) => return *e,
    };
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

    let update = state
        .service
        .fetch_sync(&homeserver, &token, &matrix_user_id, None)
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

async fn disconnect(State(state): State<MessengerRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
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
    headers: HeaderMap,
) -> Response {
    if let Err(e) = auth::require_user(&state.auth, &headers).await {
        return *e;
    }
    let force = raw
        .as_deref()
        .and_then(|q| query_param(q, "refresh"))
        .is_some_and(|v| v == "1" || v == "true");
    let bridges = state.service.probe_bridge_statuses(force).await;
    no_store_json(200, json!({ "bridges": bridges }))
}

async fn post_bridge_status(State(state): State<MessengerRoutes>, headers: HeaderMap) -> Response {
    if let Err(e) = auth::require_user(&state.auth, &headers).await {
        return *e;
    }
    let bridges = state.service.probe_bridge_statuses(true).await;
    no_store_json(200, json!({ "bridges": bridges }))
}

async fn get_presence(State(state): State<MessengerRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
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
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body = match auth::parse_body(body, &headers).await {
        Ok(b) => b,
        Err(e) => return *e,
    };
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

async fn get_teams_reauth(State(state): State<MessengerRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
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
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let raw_bytes = match axum::body::to_bytes(body, 64 * 1024).await {
        Ok(b) => b,
        Err(_) => return no_store_json(400, json!({"error": "Invalid Teams login request."})),
    };
    let mut tenant = None;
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
            let has_account = obj.contains_key("accountId");
            let has_tenant = obj.contains_key("tenantId");
            if has_account != has_tenant {
                return no_store_json(400, json!({"error": "Invalid Teams login request."}));
            }
            if has_account {
                static ACC: OnceLock<Regex> = OnceLock::new();
                static TEN: OnceLock<Regex> = OnceLock::new();
                let account = obj["accountId"].as_str().filter(|s| {
                    ACC.get_or_init(|| {
                        Regex::new(r"^8:orgid:[0-9a-fA-F-]{36}$").expect("acc regex")
                    })
                    .is_match(s)
                });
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

    let poll_ms = std::env::var("JAIT_TEAMS_REAUTH_POLL_INTERVAL_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|&ms| ms >= 20)
        .unwrap_or(2_500);
    let initial = TeamsReauthState {
        phase: "waiting_login".into(),
        calendar_connected: None,
        message: "Waiting for Microsoft Teams sign-in.".into(),
        live_view_url: std::env::var("JAIT_LIVE_VIEW_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .map(|p| format!("/noVNC/vnc_lite.html?path=api/live-view/{p}/websockify")),
        started_at: Some(now_iso()),
        polls: 0,
    };
    let mut guard = state
        .service
        .reauth
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = guard.get(&user.id)
        && matches!(
            entry.state.phase.as_str(),
            "starting" | "waiting_login" | "applying" | "calendar"
        )
    {
        let current = if entry.tenant == tenant {
            entry.state.clone()
        } else {
            TeamsReauthState {
                phase: "error".into(),
                calendar_connected: None,
                message: "Another Teams sign-in is already in progress.".into(),
                live_view_url: None,
                started_at: entry.state.started_at.clone(),
                polls: entry.state.polls,
            }
        };
        return no_store_json(200, serde_json::to_value(current).unwrap());
    }

    let svc = state.service.clone();
    let uid = user.id.clone();
    let is_guest_tenant = tenant.is_some();
    let id = uuid::Uuid::new_v4();
    let task = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(poll_ms));
        interval.tick().await;
        loop {
            interval.tick().await;
            let done_file = std::env::var("JAIT_TEAMS_REAUTH_SIGNAL_FILE").ok();
            let completed = done_file
                .as_deref()
                .is_some_and(|p| std::path::Path::new(p).is_file());
            let still_active = {
                let mut guard = svc.reauth.lock().unwrap_or_else(|e| e.into_inner());
                let Some(entry) = guard.get_mut(&uid).filter(|entry| entry.id == id) else {
                    break;
                };
                entry.state.polls = entry.state.polls.saturating_add(1);
                if !completed {
                    true
                } else {
                    entry.state.phase = "applying".into();
                    false
                }
            };
            if still_active {
                continue;
            }
            svc.refresh_bridge_status.notify_one();
            let starter = if !is_guest_tenant {
                svc.teams_calendar_authorization
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
            } else {
                None
            };
            let mut message = "Microsoft Teams sign-in applied.".to_owned();
            let mut calendar_connected = None;
            if let Some(start_calendar) = starter {
                match start_calendar(uid.clone()).await {
                    Ok(Some(authz)) => {
                        let registered = {
                            let mut guard = svc.reauth.lock().unwrap_or_else(|e| e.into_inner());
                            if let Some(entry) = guard.get_mut(&uid).filter(|entry| entry.id == id)
                            {
                                entry.state.phase = "calendar".into();
                                entry.state.message =
                                    "Allow read-only calendar access in Microsoft.".into();
                                entry.calendar_cancel = Some(authz.cancel);
                                true
                            } else {
                                authz.cancel.cancel();
                                false
                            }
                        };
                        if !registered {
                            break;
                        }
                        svc.notify_owner(&uid, TEAMS_REAUTH_CHANGED);
                        let connected = matches!(
                            tokio::time::timeout(Duration::from_secs(5 * 60), authz.result).await,
                            Ok(Ok(true))
                        );
                        calendar_connected = Some(connected);
                        message = if connected {
                            "Teams and Calendar are connected.".into()
                        } else {
                            "Teams is connected. Calendar access was not granted. Sign in again to retry."
                                .into()
                        };
                    }
                    Ok(None) => {
                        calendar_connected = Some(false);
                        message = "Teams is connected. To sync Calendar, configure Outlook OAuth in Email settings and sign in again.".into();
                    }
                    Err(_) => {
                        calendar_connected = Some(false);
                        message =
                            "Teams is connected. Calendar setup failed. Sign in again to retry."
                                .into();
                    }
                }
            }
            let mut guard = svc.reauth.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.get_mut(&uid).filter(|entry| entry.id == id) {
                if let Some(cancel) = entry.calendar_cancel.take() {
                    cancel.cancel();
                }
                entry.state.phase = "done".into();
                entry.state.calendar_connected = calendar_connected;
                entry.state.message = message;
                entry.state.live_view_url = None;
                svc.notify_owner(&uid, TEAMS_REAUTH_CHANGED);
            }
            break;
        }
    });
    guard.insert(
        user.id.clone(),
        TeamsReauthEntry {
            id,
            tenant,
            state: initial.clone(),
            task: Some(task),
            calendar_cancel: None,
        },
    );
    state.service.notify_owner(&user.id, TEAMS_REAUTH_CHANGED);
    no_store_json(200, serde_json::to_value(initial).unwrap())
}

async fn open_teams_passkey(
    State(state): State<MessengerRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let parsed = match auth::parse_body(body, &headers).await {
        Ok(val) => val,
        Err(_) => return no_store_json(400, json!({"error": "Invalid Teams sign-in."})),
    };
    let Some(obj) = parsed.as_object() else {
        return no_store_json(400, json!({"error": "Invalid Teams sign-in."}));
    };
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "startedAt" | "referenceId"))
    {
        return no_store_json(400, json!({"error": "Invalid Teams sign-in."}));
    }
    let Some(started_at) = obj
        .get("startedAt")
        .and_then(Value::as_str)
        .filter(|s| chrono::DateTime::parse_from_rfc3339(s).is_ok())
    else {
        return no_store_json(400, json!({"error": "Invalid Teams sign-in."}));
    };
    let reference_id = match obj.get("referenceId") {
        None => None,
        Some(Value::String(s))
            if s.len() == 36 && uuid::Uuid::try_parse_ascii(s.as_bytes()).is_ok() =>
        {
            Some(s.clone())
        }
        _ => return no_store_json(400, json!({"error": "Invalid Teams sign-in."})),
    };
    let active_match = {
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
    if !active_match {
        return no_store_json(200, json!({"status": "closed"}));
    }
    if let Some(ref_id) = reference_id {
        let Some(secrets) = state.user_secrets.clone() else {
            return no_store_json(200, json!({"status": "missing"}));
        };
        let owner = user.id.clone();
        let valid = state
            .auth
            .with_database(move |db| {
                let Some(item) = secrets
                    .list(db, Some(&owner), Some("microsoft-passkey-reference"))?
                    .into_iter()
                    .find(|item| item.id == ref_id)
                else {
                    return Ok(false);
                };
                let value = secrets.get_value(
                    db,
                    Some(&owner),
                    "microsoft-passkey-reference",
                    &item.key,
                )?;
                Ok(value.as_deref().is_some_and(is_valid_teams_email))
            })
            .await
            .unwrap_or(false);
        if !valid {
            return no_store_json(200, json!({"status": "missing"}));
        }
    }
    no_store_json(200, json!({"status": "unavailable"}))
}

async fn cancel_teams_reauth(State(state): State<MessengerRoutes>, headers: HeaderMap) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    {
        let mut guard = state
            .service
            .reauth
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(mut entry) = guard.remove(&user.id) {
            if let Some(cancel) = entry.calendar_cancel.take() {
                cancel.cancel();
            }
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
    headers: HeaderMap,
) -> Response {
    if let Err(e) = auth::require_user(&state.auth, &headers).await {
        return *e;
    }
    let Some(account_id) = raw
        .as_deref()
        .and_then(|q| query_param(q, "id"))
        .filter(|id| !id.is_empty() && id.len() <= 100)
    else {
        return no_store_json(400, json!({"error": "Invalid account ID."}));
    };
    if let Ok(cmd) = std::env::var("JAIT_TEAMS_REMOVE_ACCOUNT_CMD")
        && !cmd.trim().is_empty()
    {
        let out = tokio::time::timeout(
            Duration::from_secs(10),
            tokio::process::Command::new("/bin/sh")
                .args(["-c", cmd.trim()])
                .env("JAIT_TEAMS_ACCOUNT_ID", &account_id)
                .stdin(std::process::Stdio::null())
                .output(),
        )
        .await;
        if !matches!(out, Ok(Ok(res)) if res.status.success()) {
            return no_store_json(502, json!({"error": "Removing the account failed."}));
        }
    }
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
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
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
                        .or_insert_with(|| room.reply_targets());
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

async fn restore_keys(
    State(state): State<MessengerRoutes>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body = match auth::parse_body(body, &headers).await {
        Ok(b) => b,
        Err(e) => return *e,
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
    let target = {
        let guard = state
            .service
            .sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .get(&user.id)
            .map(|s| (s.generation, s.homeserver.clone(), s.access_token.clone()))
    };
    let Some((generation, homeserver, access_token)) = target else {
        return no_store_json(
            400,
            json!({"error": "Could not restore encrypted history. Check the recovery key and server backup."}),
        );
    };
    let url = format!("{homeserver}/_matrix/client/v3/room_keys/version");
    let ok = state
        .service
        .http
        .get(&url)
        .bearer_auth(&access_token)
        .send()
        .await
        .is_ok_and(|r| r.status().is_success());
    if !ok {
        return no_store_json(
            400,
            json!({"error": "Could not restore encrypted history. Check the recovery key and server backup."}),
        );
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

fn plaintext_room(
    session: &PersistedSession,
    generation: uuid::Uuid,
    room_id: &str,
) -> Option<usize> {
    if session.generation != generation {
        return None;
    }
    session
        .rooms
        .iter()
        .position(|room| room.id == room_id && room.joined && room.encrypted == Some(false))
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
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body = match auth::parse_body(body, &headers).await {
        Ok(b) => b,
        Err(e) => return *e,
    };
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
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body = match auth::parse_body(body, &headers).await {
        Ok(b) => b,
        Err(e) => return *e,
    };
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
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body = match auth::parse_body(body, &headers).await {
        Ok(b) => b,
        Err(e) => return *e,
    };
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
    headers: HeaderMap,
    body: Body,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(u) => u,
        Err(e) => return *e,
    };
    let body =
        match auth::parse_body_with_limit(body, &headers, route_validation::COMMAND_BODY_LIMIT)
            .await
        {
            Ok(b) => b,
            Err(e) => return *e,
        };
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
            let target = {
                let guard = state
                    .service
                    .sessions
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                guard.get(&user.id).and_then(|session| {
                    // This sender supports plaintext only. Require joined, unencrypted state.
                    let room = session.rooms.iter().find(|room| {
                        room.id == room_id && room.joined && room.encrypted == Some(false)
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
                        session.generation,
                        session.homeserver.clone(),
                        session.access_token.clone(),
                        session.user_id.clone(),
                        message_type.to_owned(),
                    ))
                })
            };
            let Some((generation, homeserver, access_token, matrix_user, message_type)) = target
            else {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            };
            let txn = uuid::Uuid::new_v4().to_string();
            let url = format!(
                "{homeserver}/_matrix/client/v3/rooms/{}/send/m.room.message/{}",
                encode_uri_component(room_id),
                encode_uri_component(&txn)
            );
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
            let resp = state
                .service
                .http
                .put(&url)
                .bearer_auth(&access_token)
                .json(&content)
                .send()
                .await;
            let Ok(res) = resp else {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            };
            if !res.status().is_success() {
                return no_store_json(
                    400,
                    json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
                );
            }
            let payload: Value = res.json().await.unwrap_or(Value::Null);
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
                if let Some(session) = guard
                    .get_mut(&user.id)
                    .filter(|s| s.generation == generation)
                {
                    if let Some(room) = session.rooms.iter_mut().find(|r| r.id == room_id)
                        && !room.redacted_event_ids.contains(&event_id)
                        && !room.events.iter().any(|event| event.id == event_id)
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
                            message_type: Some(message_type),
                            replaces: replaces.map(str::to_owned),
                            replacement_fallback_body: replaces.map(|_| format!("* {text}")),
                            encrypted_relation: false,
                            hidden_relation: replaces.is_some(),
                            edited: false,
                            reactions: Vec::new(),
                            avatar_mxc: room.avatar_mxc.clone(),
                            notification_image: None,
                            attachment: None,
                        });
                    }
                    state.service.session_updated(session);
                }
            }
            no_store_json(200, json!({ "ok": true, "eventId": event_id }))
        }
        "react" => {
            let Some(room_id) = obj
                .get("roomId")
                .and_then(Value::as_str)
                .filter(|s| is_valid_room_id(s))
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let Some(event_id) = obj
                .get("eventId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && s.len() <= 512)
            else {
                return no_store_json(400, json!({"error": "Invalid Messenger action."}));
            };
            let Some(key) = obj
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 64)
            else {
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
            if let Some(ev) = session
                .rooms
                .iter_mut()
                .find(|r| r.id == room_id)
                .and_then(|r| {
                    r.events
                        .iter_mut()
                        .find(|e| e.id == event_id && e.replaces.is_none())
                })
            {
                ev.reactions.push(key.to_owned());
                state.service.session_updated(session);
                return no_store_json(200, json!({ "ok": true }));
            }
            no_store_json(
                400,
                json!({"error": "Matrix request failed. Check the connection and conversation before retrying."}),
            )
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
