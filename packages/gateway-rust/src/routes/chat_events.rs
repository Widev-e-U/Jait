//! Decoupled per-session event subscription at `/events` and `/stream`.
//!
//! The POST chat response is a one-shot consumer: it exists only while that
//! request is open. A browser tab needs to attach, detach and re-attach to a
//! session independently of any POST, so this module owns the long-lived
//! subscription, `Last-Event-ID` resume, and heartbeats.
//!
//! Ordering contract: subscribe to the live bus first, then replay durable
//! rows, then drop live frames already covered by replay (`log_id <= last`).
//! An event committed during the gap is therefore delivered exactly once.
use super::auth;
use super::chat::{ChatRoutes, owned_session};
use super::sessions::Query;
use crate::runtime::chat_events::{Frame, Message, client_stream_frame};
use axum::{
    body::Body,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Uri, header},
    response::{IntoResponse, Response},
};
use futures_util::{Stream, StreamExt};
use rusqlite::Connection;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
};
use tokio::sync::broadcast;
use tokio::time::{Duration, Interval, MissedTickBehavior};

/// Durable replay ceiling per connection. A tab that fell further behind than
/// this is told to reload rather than being fed an unbounded burst.
const MAX_REPLAY_ROWS: usize = 512;
/// Heartbeat keeps intermediaries from closing an idle subscription and lets a
/// client distinguish "no events" from "connection lost".
const HEARTBEAT: Duration = Duration::from_secs(15);
/// Only durable UI stream frames are replayed; model history has a separate format.
const EVENT_TYPE: &str = "rust.chat.stream";

fn parse_last_event_id(headers: &HeaderMap) -> Option<i64> {
    headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<i64>().ok())
        .filter(|value| *value >= 0)
}

fn current_log_id(db: &Connection, session: &str) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT COALESCE(MAX(log_id), 0) FROM session_events WHERE session_id = ?1",
        [session],
        |row| row.get(0),
    )
}

/// Replay committed frames after `after`, in log order, bounded by rows and
/// bytes. Stored payloads are UI frames, separate from model history.
struct Replay {
    frames: Vec<Frame>,
    complete: bool,
}

fn replay(
    db: &Connection,
    session: &str,
    after: i64,
    max_bytes: usize,
) -> rusqlite::Result<Replay> {
    // A cursor from another session or a reset database cannot safely resume:
    // accepting it would silently discard all live frames until IDs catch up.
    if after > current_log_id(db, session)? {
        return Ok(Replay {
            frames: Vec::new(),
            complete: false,
        });
    }
    let mut statement = db.prepare(
        "SELECT log_id, payload FROM session_events \
         WHERE session_id = ?1 AND type = ?2 AND log_id > ?3 \
         ORDER BY log_id ASC LIMIT ?4",
    )?;
    let rows = statement.query_map(
        rusqlite::params![session, EVENT_TYPE, after, (MAX_REPLAY_ROWS + 1) as i64],
        |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
    )?;
    let mut frames = Vec::new();
    let mut bytes = 0usize;
    let mut complete = true;
    for row in rows {
        if frames.len() == MAX_REPLAY_ROWS {
            complete = false;
            break;
        }
        let (log_id, payload) = row?;
        let event: Value = match serde_json::from_str(&payload) {
            Ok(event) => event,
            Err(_) => {
                complete = false;
                break;
            }
        };
        if !event.is_object() || !event.get("type").is_some_and(Value::is_string) {
            complete = false;
            break;
        }
        // A malformed approval must not advance the cursor. Explicit null args are valid.
        let required: &[&str] = match event["type"].as_str() {
            Some("tool.approval-required") => &["requestId", "tool"],
            Some("approval_required") => &["request_id", "call_id", "tool"],
            _ => &[],
        };
        if !required.is_empty()
            && (required.iter().any(|&key| {
                event[key]
                    .as_str()
                    .is_none_or(|value| value.trim().is_empty())
            }) || event.get("args").is_none())
        {
            complete = false;
            break;
        }
        let mut event = client_stream_frame(&event).unwrap_or(event);
        // The UI avoids repeating turn-end effects for historical frames.
        if let Some(object) = event.as_object_mut() {
            object.insert("replay".into(), Value::Bool(true));
        }
        let data = match serde_json::to_string(&event) {
            Ok(data) => data,
            Err(_) => {
                complete = false;
                break;
            }
        };
        bytes += data.len() + 32;
        if bytes > max_bytes {
            complete = false;
            break;
        }
        frames.push(Frame { log_id, data });
    }
    Ok(Replay { frames, complete })
}

// Authority is checked on the database worker at replay and before each
// emitted item. Errors fail closed. The check is the delivery authorization
// point; bytes already yielded to the HTTP stack cannot be recalled.
fn is_owner(db: &Connection, session: &str, owner: &str) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2 AND status='active')",
        rusqlite::params![session, owner],
        |row| row.get(0),
    )
}

fn authorized_stream<S>(
    stream: S,
    auth: auth::AuthState,
    session: String,
    owner: String,
) -> impl Stream<Item = Result<String, Infallible>> + Send
where
    S: Stream<Item = Result<String, Infallible>> + Send + Unpin + 'static,
{
    let mut access = tokio::time::interval(Duration::from_secs(1));
    access.set_missed_tick_behavior(MissedTickBehavior::Delay);
    futures_util::stream::unfold(
        (stream, auth, session, owner, access),
        |(mut stream, auth, session, owner, mut access)| async move {
            loop {
                tokio::select! {
                    item = stream.next() => {
                        let item = item?;
                        let query_session = session.clone();
                        let query_owner = owner.clone();
                        let authorized = auth
                            .with_read_database(move |db| Ok(is_owner(db, &query_session, &query_owner)?))
                            .await
                            .unwrap_or(false);
                        if !authorized {
                            return None;
                        }
                        return Some((item, (stream, auth, session, owner, access)));
                    }
                    _ = access.tick() => {
                        let query_session = session.clone();
                        let query_owner = owner.clone();
                        let authorized = auth
                            .with_read_database(move |db| Ok(is_owner(db, &query_session, &query_owner)?))
                            .await
                            .unwrap_or(false);
                        if !authorized {
                            return None;
                        }
                    }
                }
            }
        },
    )
}

/// Adapt the broadcast receiver (which only exposes `async recv`) into a stream
/// that terminates on `Closed` and surfaces `Lagged` without consuming the
/// receiver, so the subscription can react to lag in `poll_next`.
fn frames_stream(
    receiver: broadcast::Receiver<Message>,
) -> impl Stream<Item = Result<Message, broadcast::error::RecvError>> {
    futures_util::stream::unfold(receiver, |mut receiver| async move {
        match receiver.recv().await {
            Ok(frame) => Some((Ok(frame), receiver)),
            Err(broadcast::error::RecvError::Lagged(n)) => {
                Some((Err(broadcast::error::RecvError::Lagged(n)), receiver))
            }
            Err(broadcast::error::RecvError::Closed) => None,
        }
    })
}

/// Render one durable frame. The trajectory view wraps the stored event in an envelope that
/// carries the log id and replay flag; the plain event stream sends the event itself.
fn durable_text(trajectory: bool, log_id: i64, data: &str, replay: bool) -> String {
    if !trajectory {
        return format!("id: {log_id}\ndata: {data}\n\n");
    }
    let mut payload: Value = serde_json::from_str(data).unwrap_or_else(|_| json!({}));
    if let Some(object) = payload.as_object_mut() {
        object.remove("replay");
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64);
    let envelope = json!({"type":"trajectory_event","log_id":log_id,"ts":ts,"replay":replay,"payload":payload});
    format!("id: {log_id}\ndata: {envelope}\n\n")
}

struct SessionEventStream {
    active: Option<Box<dyn Fn() -> bool + Send>>,
    receiver: Pin<Box<dyn Stream<Item = Result<Message, broadcast::error::RecvError>> + Send>>,
    heartbeat: Interval,
    owner: String,
    queued: VecDeque<String>,
    last: i64,
    bytes: usize,
    max_bytes: usize,
    done: bool,
    trajectory: bool,
}

impl SessionEventStream {
    /// Charge one frame against the connection budget. Exceeding it ends the
    /// subscription with `replay_required` so the client reloads from history
    /// instead of silently missing the tail.
    fn charge(&mut self, frame: String) -> Option<String> {
        self.bytes = self.bytes.saturating_add(frame.len());
        if self.bytes > self.max_bytes {
            self.done = true;
            self.queued.clear();
            return Some("data: {\"type\":\"replay_required\"}\n\n".to_owned());
        }
        Some(frame)
    }
}

impl Stream for SessionEventStream {
    type Item = Result<String, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if self.done && self.queued.is_empty() {
                return Poll::Ready(None);
            }
            if let Some(frame) = self.queued.pop_front() {
                if let Some(frame) = self.charge(frame) {
                    return Poll::Ready(Some(Ok(frame)));
                }
                return Poll::Ready(None);
            }
            if self.done {
                return Poll::Ready(None);
            }
            match self.receiver.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(Message::Durable(Frame { log_id, data })))) => {
                    // Already covered by replay for this connection.
                    if log_id <= self.last {
                        continue;
                    }
                    self.last = log_id;
                    let frame = durable_text(self.trajectory, log_id, &data, false);
                    if let Some(frame) = self.charge(frame) {
                        return Poll::Ready(Some(Ok(frame)));
                    }
                    return Poll::Ready(None);
                }
                Poll::Ready(Some(Ok(
                    Message::Failure { owner, data } | Message::InvitedReply { owner, data },
                ))) => {
                    if owner != self.owner {
                        continue;
                    }
                    let frame = format!("data: {data}\n\n");
                    if let Some(frame) = self.charge(frame) {
                        return Poll::Ready(Some(Ok(frame)));
                    }
                    return Poll::Ready(None);
                }
                // The subscriber fell behind the bounded queue. Serving a gap
                // would corrupt the resumed sequence, so the connection ends
                // and the client reloads history.
                Poll::Ready(Some(Err(broadcast::error::RecvError::Lagged(_)))) => {
                    self.done = true;
                    return Poll::Ready(Some(Ok(
                        "data: {\"type\":\"replay_required\"}\n\n".to_owned()
                    )));
                }
                Poll::Ready(Some(Err(broadcast::error::RecvError::Closed))) | Poll::Ready(None) => {
                    return Poll::Ready(None);
                }
                Poll::Pending => match self.heartbeat.poll_tick(cx) {
                    Poll::Ready(_) => {
                        let streaming = self.active.as_ref().is_some_and(|probe| probe());
                        let frame = format!(
                            "data: {}\n\n",
                            json!({"type":"heartbeat","streaming":streaming})
                        );
                        if let Some(frame) = self.charge(frame) {
                            return Poll::Ready(Some(Ok(frame)));
                        }
                        return Poll::Ready(None);
                    }
                    Poll::Pending => return Poll::Pending,
                },
            }
        }
    }
}

pub async fn stream(
    State(state): State<ChatRoutes>,
    Path(session_id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let resume = parse_last_event_id(&headers);
    serve(state, session_id, &headers, false, resume).await
}

/// Project only conversational events; unrecognized or malformed frames are never forwarded.
fn shared_event(data: &str) -> Option<String> {
    let event: Value = serde_json::from_str(data).ok()?;
    let kind = event.get("type")?.as_str()?;
    let value = match kind {
        "token" | "request" => {
            if kind == "request"
                && !matches!(event.get("systemNotice"), None | Some(Value::Bool(false)))
            {
                return None;
            }
            let content = event.get("content")?.as_str()?;
            let mut value = json!({"type":kind,"content":content});
            if kind == "request"
                && let Some(author) = event
                    .get("authorUserId")
                    .and_then(Value::as_str)
                    .filter(|v| !v.is_empty())
            {
                value["authorUserId"] = json!(author);
            }
            value
        }
        "done" => json!({"type":"done"}),
        _ => return None,
    };
    Some(format!("data: {value}\n\n"))
}

struct SharedStream {
    state: ChatRoutes,
    receiver: broadcast::Receiver<Message>,
    session: String,
    reader: String,
    owner: String,
    snapshot: Option<String>,
    last: i64,
    bytes: usize,
    ticks: usize,
    timer: Interval,
}

/// Read-only shared stream. The subscription precedes the snapshot and the
/// snapshot's durable cursor suppresses duplicate buffered frames.
pub async fn shared_stream(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    headers: HeaderMap,
) -> Response {
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    let owner = match state.shared_owner(&user.id, &session).await {
        Ok(Some(owner)) => owner,
        Ok(None) => return auth::response(404, json!({"error":"SESSION_NOT_FOUND"})),
        Err(_) => return auth::internal_error(),
    };
    let (receiver, _) = match state.events.subscribe(&session, &owner) {
        Ok(result) => result,
        Err(_) => return auth::response(503, json!({"error":"STREAM_CAPACITY_UNAVAILABLE"})),
    };
    let snapshot = match state.shared_snapshot(&owner, &user.id, &session).await {
        Ok(Some(value)) if value.is_null() => {
            return auth::response(404, json!({"error":"SESSION_NOT_FOUND"}));
        }
        Ok(Some(value)) => value,
        Ok(None) => return auth::response(503, json!({"error":"CHAT_SNAPSHOT_BUSY"})),
        Err(_) => return auth::internal_error(),
    };
    let Some(last) = snapshot.get("seq").and_then(Value::as_i64) else {
        return auth::internal_error();
    };
    let Some(messages) = snapshot.get("messages").and_then(Value::as_array) else {
        return auth::internal_error();
    };
    let messages: Vec<Value> = messages
        .iter()
        .filter_map(|message| {
            if !matches!(
                message.get("role").and_then(Value::as_str),
                Some("user" | "assistant")
            ) || message.get("systemNotice").and_then(Value::as_bool) == Some(true)
            {
                return None;
            }
            let mut filtered = serde_json::Map::new();
            for key in ["id", "role", "content", "authorUserId"] {
                if let Some(value) = message.get(key) {
                    filtered.insert(key.to_owned(), value.clone());
                }
            }
            Some(Value::Object(filtered))
        })
        .collect();
    let frame = format!(
        "data: {}\n\n",
        json!({"type":"snapshot","messages":messages,"streaming":snapshot["streaming"]})
    );
    if frame.len() > state.limits.stream_bytes {
        return auth::internal_error();
    }
    let mut timer = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(1),
        Duration::from_secs(1),
    );
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let stream = SharedStream {
        state,
        receiver,
        session,
        reader: user.id,
        owner,
        snapshot: Some(frame),
        last,
        bytes: 0,
        ticks: 0,
        timer,
    };
    let body = futures_util::stream::unfold(stream, |mut stream| async move {
        loop {
            let frame = if let Some(snapshot) = stream.snapshot.take() {
                Some(snapshot)
            } else {
                tokio::select! {
                    _ = stream.timer.tick() => {
                        stream.ticks += 1;
                        (stream.ticks % 15 == 0).then(|| ": keepalive\n\n".to_owned())
                    }
                    event = stream.receiver.recv() => match event {
                        Ok(Message::Durable(frame)) if frame.log_id > stream.last => {
                            stream.last = frame.log_id;
                            shared_event(&frame.data)
                        }
                        Ok(_) => None,
                        Err(_) => return None,
                    }
                }
            };
            // Check on every event and timer tick, including an idle connection.
            if !matches!(stream.state.shared_owner(&stream.reader, &stream.session).await, Ok(Some(ref owner)) if owner == &stream.owner)
            {
                return None;
            }
            if let Some(frame) = frame {
                stream.bytes = stream.bytes.saturating_add(frame.len());
                if stream.bytes > stream.state.limits.stream_bytes {
                    return None;
                }
                return Some((Ok::<_, Infallible>(frame), stream));
            }
        }
    });
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (
                header::CACHE_CONTROL,
                "private, no-store, no-cache, no-transform",
            ),
            (header::CONTENT_ENCODING, "identity"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Body::from_stream(body),
    )
        .into_response()
}

/// Browser owner stream: snapshot first, then conversational live events.
/// The subscribe precedes the snapshot and the durable cursor suppresses
/// events already represented by the snapshot.
fn parse_ui_limit(raw: Option<&str>) -> usize {
    const DEFAULT: usize = 5;
    const MAX: usize = 100;
    let Some(value) = raw else {
        return DEFAULT;
    };
    let value = value.trim().trim_start_matches('+');
    let digits: String = value.chars().take_while(|c| c.is_ascii_digit()).collect();
    match digits.parse::<usize>() {
        Ok(0) | Err(_) => DEFAULT,
        Ok(parsed) => parsed.min(MAX),
    }
}

fn owner_event_frame(data: &str) -> Option<(String, bool)> {
    let event: Value = serde_json::from_str(data).ok()?;
    if !event.is_object() {
        return None;
    }
    let terminal = matches!(
        event.get("type").and_then(Value::as_str),
        Some("done") | Some("error")
    );
    Some((format!("data: {data}\n\n"), terminal))
}

pub async fn owner_stream(
    State(state): State<ChatRoutes>,
    Path(session): Path<String>,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let mut response = owner_stream_response(state, session, headers, uri).await;
    if response.status().is_client_error() || response.status().is_server_error() {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

async fn owner_stream_response(
    state: ChatRoutes,
    session: String,
    headers: HeaderMap,
    uri: Uri,
) -> Response {
    let query = Query::parse(uri.query().unwrap_or_default());
    let limit = parse_ui_limit(query.get("limit"));
    let user = match auth::require_user(&state.auth, &headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if crate::runtime::temporary_chat::is_temporary(&session) {
        use super::chat::temporary;
        let chat = match temporary::lookup(&state.temporary, &user.id, &session).await {
            Ok(chat) => chat,
            Err(error) => return *error,
        };
        let Some(mut snapshot) = chat.snapshot(limit, None) else {
            return temporary::missing();
        };
        let offset = snapshot["seq"].as_u64().unwrap_or_default() as usize;
        snapshot["type"] = json!("snapshot");
        return temporary::stream(chat, offset, Some(snapshot), true);
    }
    match owned_session(&state, &user.id, &session).await {
        Ok(_) => {}
        Err(error) => return *error,
    }
    let (receiver, _) = match state.events.subscribe(&session, &user.id) {
        Ok(result) => result,
        Err(_) => {
            return auth::response(503, json!({"error":"STREAM_CAPACITY_UNAVAILABLE"}));
        }
    };
    let snapshot = match state.owner_snapshot(&user.id, &session, limit).await {
        Ok(Some(value)) if value.is_null() => {
            drop(receiver);
            state.events.unsubscribe(&session);
            return auth::response(404, json!({"error":"SESSION_NOT_FOUND"}));
        }
        Ok(Some(value)) => value,
        Ok(None) => {
            drop(receiver);
            state.events.unsubscribe(&session);
            return auth::response(503, json!({"error":"CHAT_SNAPSHOT_BUSY"}));
        }
        Err(_) => {
            drop(receiver);
            state.events.unsubscribe(&session);
            return auth::internal_error();
        }
    };
    let mut queued = VecDeque::new();
    let after = snapshot["seq"]
        .as_i64()
        .expect("projected snapshot has a cursor");
    let mut snapshot_frame = json!({
        "type":"snapshot",
        "messages":snapshot.get("messages").cloned().unwrap_or(Value::Null),
        "streaming":snapshot.get("streaming").cloned().unwrap_or(Value::Bool(false)),
        "turnId":snapshot.get("turnId").cloned().unwrap_or(Value::Null),
        "seq":after,
        "total":snapshot.get("total").cloned().unwrap_or(Value::Null),
        "hasMore":snapshot.get("hasMore").cloned().unwrap_or(Value::Bool(false)),
        "limit":snapshot.get("limit").cloned().unwrap_or(json!(limit)),
    });
    if snapshot_frame["turnId"].is_null()
        && let Some(object) = snapshot_frame.as_object_mut()
    {
        object.remove("turnId");
    }
    queued.push_back(format!("data: {snapshot_frame}\n\n"));
    if !snapshot
        .get("streaming")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        queued.push_back(format!(
            "data: {}\n\n",
            json!({
                "type":"done",
                "session_id":session,
                "prompt_count":0,
                "remaining_prompts":Value::Null,
            })
        ));
    }
    let mut heartbeat =
        tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let stream = OwnerStream {
        receiver: Box::pin(frames_stream(receiver)),
        heartbeat,
        queued,
        last: after,
        bytes: 0,
        max_bytes: state.limits.stream_bytes,
        done: false,
    };
    let origin = headers
        .get(header::ORIGIN)
        .cloned()
        .unwrap_or_else(|| HeaderValue::from_static("*"));
    let mut response = (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache, no-transform"),
            (header::CONTENT_ENCODING, "identity"),
            (header::CONNECTION, "keep-alive"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Body::from_stream(authorized_stream(
            stream,
            state.auth.clone(),
            session,
            user.id,
        )),
    )
        .into_response();
    response.headers_mut().insert(
        HeaderName::from_static("access-control-allow-origin"),
        origin,
    );
    response.headers_mut().insert(
        HeaderName::from_static("access-control-allow-credentials"),
        HeaderValue::from_static("true"),
    );
    response
}

struct OwnerStream {
    receiver: Pin<Box<dyn Stream<Item = Result<Message, broadcast::error::RecvError>> + Send>>,
    heartbeat: Interval,
    queued: VecDeque<String>,
    last: i64,
    bytes: usize,
    max_bytes: usize,
    done: bool,
}

impl Stream for OwnerStream {
    type Item = Result<String, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        loop {
            if let Some(frame) = self.queued.pop_front() {
                self.bytes = self.bytes.saturating_add(frame.len());
                if self.bytes > self.max_bytes {
                    return Poll::Ready(None);
                }
                return Poll::Ready(Some(Ok(frame)));
            }
            if self.done {
                return Poll::Ready(None);
            }
            match self.receiver.poll_next_unpin(cx) {
                Poll::Ready(Some(Ok(message))) => {
                    let (log_id, data) = match message {
                        Message::Durable(frame) => (frame.log_id, frame.data),
                        Message::Failure { .. } | Message::InvitedReply { .. } => continue,
                    };
                    if log_id <= self.last {
                        continue;
                    }
                    self.last = log_id;
                    let Some((frame, terminal)) = owner_event_frame(&data) else {
                        continue;
                    };
                    if terminal {
                        self.done = true;
                    }
                    self.bytes = self.bytes.saturating_add(frame.len());
                    if self.bytes > self.max_bytes {
                        return Poll::Ready(None);
                    }
                    return Poll::Ready(Some(Ok(frame)));
                }
                Poll::Ready(Some(Err(broadcast::error::RecvError::Lagged(_)))) => {
                    self.queued
                        .push_back("data: {\"type\":\"replay_required\"}\n\n".to_owned());
                    self.done = true;
                }
                Poll::Ready(Some(Err(broadcast::error::RecvError::Closed))) | Poll::Ready(None) => {
                    return Poll::Ready(None);
                }
                Poll::Pending => match self.heartbeat.poll_tick(cx) {
                    Poll::Ready(_) => {
                        let frame = ": keepalive\n\n".to_owned();
                        self.bytes = self.bytes.saturating_add(frame.len());
                        if self.bytes > self.max_bytes {
                            return Poll::Ready(None);
                        }
                        return Poll::Ready(Some(Ok(frame)));
                    }
                    Poll::Pending => return Poll::Pending,
                },
            }
        }
    }
}

/// Persisted events after the browser's cursor, followed by live events in trajectory envelopes.
pub async fn trajectory(
    State(state): State<ChatRoutes>,
    Path(session_id): Path<String>,
    request: Request,
) -> Response {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    let query = Query::parse(request.uri().query().unwrap_or_default());
    let after = query
        .get("after")
        .and_then(|value| value.trim().parse::<f64>().ok())
        .filter(|value| (1.0..=MAX_SAFE_INTEGER).contains(value) && value.fract() == 0.0)
        .map_or(0, |value| value as i64);
    serve(state, session_id, request.headers(), true, Some(after)).await
}

async fn serve(
    state: ChatRoutes,
    session_id: String,
    headers: &HeaderMap,
    trajectory: bool,
    resume: Option<i64>,
) -> Response {
    let user = match auth::require_user(&state.auth, headers).await {
        Ok(user) => user,
        Err(error) => return *error,
    };
    if crate::runtime::temporary_chat::is_temporary(&session_id) {
        use super::chat::temporary;
        if trajectory {
            return temporary::missing();
        }
        let chat = match temporary::lookup(&state.temporary, &user.id, &session_id).await {
            Ok(chat) => chat,
            Err(error) => return *error,
        };
        let Some(snapshot) = chat.snapshot(0, None) else {
            return temporary::missing();
        };
        let current = snapshot["seq"].as_u64().unwrap_or_default() as usize;
        let offset = resume
            .and_then(|seq| usize::try_from(seq).ok())
            .filter(|&seq| seq <= current)
            .unwrap_or(current);
        return temporary::stream(chat, offset, None, false);
    }
    match owned_session(&state, &user.id, &session_id).await {
        Ok(_) => {}
        Err(error) => return *error,
    }
    // Subscribe before replay so nothing committed in between is lost.
    let (receiver, failure) = match state.events.subscribe(&session_id, &user.id) {
        Ok(result) => result,
        Err(_) => return auth::response(503, json!({"error":"STREAM_CAPACITY_UNAVAILABLE"})),
    };
    let limits = state.limits.clone();
    let session_key = session_id.clone();
    let auth_state = state.auth.clone();
    let bus = state.events.clone();
    let query = session_id.clone();
    let owner = user.id.clone();
    let replay_result = auth_state
        .with_database(move |db| {
            // Read authority and replay from one SQLite snapshot, including
            // when another connection transfers the session concurrently.
            let snapshot = db.unchecked_transaction()?;
            if !is_owner(&snapshot, &query, &owner)? {
                return Ok(None);
            }
            let start = match resume {
                Some(start) => start,
                // No resume token: start at the current end, exactly like the
                // seeded counter, so a fresh tab does not re-read history.
                None => current_log_id(&snapshot, &query)?,
            };
            let frames = replay(
                &snapshot,
                &query,
                start,
                crate::runtime::chat_store::MAX_STREAM_EVENT_BYTES + 128,
            )?;
            snapshot.commit()?;
            Ok(Some((start, frames)))
        })
        .await;
    let (start, frames) = match replay_result {
        Ok(Some(result)) => result,
        Ok(None) => {
            drop(receiver);
            bus.unsubscribe(&session_key);
            return auth::response(404, json!({"error":"SESSION_NOT_FOUND"}));
        }
        Err(_) => {
            drop(receiver);
            bus.unsubscribe(&session_key);
            return auth::internal_error();
        }
    };
    let mut queued = VecDeque::new();
    let mut last = start;
    for Frame { log_id, data } in frames.frames {
        last = log_id;
        queued.push_back(durable_text(trajectory, log_id, &data, true));
    }
    if !frames.complete {
        queued.push_back("data: {\"type\":\"replay_required\"}\n\n".to_owned());
    }
    if frames.complete
        && let Some(data) = failure
    {
        queued.push_back(format!("data: {data}\n\n"));
    }
    let mut heartbeat =
        tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
    heartbeat.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let stream = SessionEventStream {
        active: Some(state.streaming_probe(user.id.clone(), session_id.clone())),
        receiver: Box::pin(frames_stream(receiver)),
        heartbeat,
        owner: user.id.clone(),
        queued,
        last,
        bytes: 0,
        max_bytes: limits.stream_bytes,
        done: !frames.complete,
        trajectory,
    };
    (
        [
            (header::CONTENT_TYPE, "text/event-stream"),
            (header::CACHE_CONTROL, "no-cache, no-transform"),
            (header::CONTENT_ENCODING, "identity"),
            (header::HeaderName::from_static("x-accel-buffering"), "no"),
        ],
        Body::from_stream(authorized_stream(
            stream,
            state.auth.clone(),
            session_id,
            user.id,
        )),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_events_only_expose_conversational_fields() {
        let frame = shared_event(r#"{"type":"token","content":"hi","secret":"no"}"#).unwrap();
        let payload = frame
            .strip_prefix("data: ")
            .unwrap()
            .strip_suffix("\n\n")
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(payload).unwrap(),
            json!({"type":"token","content":"hi"})
        );
        assert!(
            shared_event(r#"{"type":"request","content":"hidden","systemNotice":true}"#).is_none()
        );
        for marker in [json!(true), json!("true"), json!(null), json!(0)] {
            let event = json!({"type":"request","content":"hidden","systemNotice":marker});
            assert!(shared_event(&event.to_string()).is_none());
        }
        assert!(
            shared_event(r#"{"type":"request","content":"visible","systemNotice":false}"#)
                .is_some()
        );
        assert!(shared_event(r#"{"type":"tool_result","content":"secret"}"#).is_none());
        assert!(shared_event(
            r#"{"type":"context_usage","composition":{"toolSources":[{"trace":{"messageId":"owner-only"}}],"checkpointSource":{"firstRetainedMessageId":"private-boundary"},"priorUserSource":{"messageId":"private-prior"}}}"#
        ).is_none());
        assert!(shared_event("invalid").is_none());
        assert_eq!(
            shared_event(r#"{"type":"done","secret":"no"}"#).unwrap(),
            "data: {\"type\":\"done\"}\n\n"
        );
    }

    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE session_events(session_id TEXT,log_id INTEGER,type TEXT,payload TEXT)",
        )
        .unwrap();
        db
    }
    fn append(db: &Connection, id: i64, payload: &str) {
        db.execute(
            "INSERT INTO session_events VALUES('session',?1,?2,?3)",
            rusqlite::params![id, EVENT_TYPE, payload],
        )
        .unwrap();
    }
    fn authority_database() -> auth::AuthState {
        let db = database();
        db.execute_batch("CREATE TABLE sessions(id TEXT, user_id TEXT, status TEXT); INSERT INTO sessions VALUES('session','owner','active')").unwrap();
        auth::AuthState::new(
            db,
            "test-secret-that-is-long-enough-for-authentication".into(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn transfer_revokes_queued_and_live_delivery() {
        let auth = authority_database();
        let (sender, receiver) = broadcast::channel(8);
        let heartbeat =
            tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
        let inner = SessionEventStream {
            active: None,
            receiver: Box::pin(frames_stream(receiver)),
            heartbeat,
            owner: "owner".into(),
            queued: VecDeque::from(["replay one".into(), "replay two".into()]),
            last: 2,
            bytes: 0,
            max_bytes: 4096,
            done: false,
            trajectory: false,
        };
        let stream = authorized_stream(inner, auth.clone(), "session".into(), "owner".into());
        futures_util::pin_mut!(stream);
        assert_eq!(stream.next().await.unwrap().unwrap(), "replay one");
        auth.with_database(|db| {
            db.execute(
                "UPDATE sessions SET user_id='new-owner' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        sender
            .send(Message::Durable(Frame {
                log_id: 3,
                data: "live".into(),
            }))
            .unwrap();
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn transfer_while_live_frame_waits_ends_subscription() {
        let auth = authority_database();
        let (sender, receiver) = broadcast::channel(8);
        let heartbeat =
            tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
        let inner = SessionEventStream {
            active: None,
            receiver: Box::pin(frames_stream(receiver)),
            heartbeat,
            owner: "owner".into(),
            queued: VecDeque::new(),
            last: 0,
            bytes: 0,
            max_bytes: 4096,
            done: false,
            trajectory: false,
        };
        let stream = authorized_stream(inner, auth.clone(), "session".into(), "owner".into());
        futures_util::pin_mut!(stream);
        assert!(futures_util::poll!(stream.next()).is_pending());
        auth.with_database(|db| {
            db.execute(
                "UPDATE sessions SET user_id='new-owner' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        sender
            .send(Message::Durable(Frame {
                log_id: 1,
                data: "secret".into(),
            }))
            .unwrap();
        assert!(stream.next().await.is_none());
    }

    #[tokio::test]
    async fn authority_check_rejects_transfer_and_inactive_session() {
        let auth = authority_database();
        assert!(
            auth.with_database(|db| Ok(is_owner(db, "session", "owner")?))
                .await
                .unwrap()
        );
        auth.with_database(|db| {
            db.execute(
                "UPDATE sessions SET user_id='new-owner' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !auth
                .with_database(|db| Ok(is_owner(db, "session", "owner")?))
                .await
                .unwrap()
        );
        assert!(
            auth.with_database(|db| Ok(is_owner(db, "session", "new-owner")?))
                .await
                .unwrap()
        );
        auth.with_database(|db| {
            db.execute(
                "UPDATE sessions SET status='archived' WHERE id='session'",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !auth
                .with_database(|db| Ok(is_owner(db, "session", "new-owner")?))
                .await
                .unwrap()
        );
    }

    #[test]
    fn replay_never_silently_skips_corrupt_or_oversize_events() {
        for invalid in ["{broken", r#"{"version":1}"#] {
            let db = database();
            append(&db, 1, invalid);
            append(&db, 2, r#"{"type":"token","content":"later"}"#);
            let result = replay(&db, "session", 0, 512 * 1024).unwrap();
            assert!(!result.complete);
            assert!(result.frames.is_empty());
        }
        let db = database();
        append(&db, 1, r#"{"type":"token","content":"large"}"#);
        let result = replay(&db, "session", 0, 2).unwrap();
        assert!(!result.complete);
        assert!(result.frames.is_empty());
    }
    #[test]
    fn future_cursor_requires_recovery_instead_of_dropping_live_events() {
        let db = database();
        append(&db, 1, r#"{"type":"token","content":"hello"}"#);
        let result = replay(&db, "session", 2, 512 * 1024).unwrap();
        assert!(!result.complete);
        assert!(result.frames.is_empty());
        assert!(replay(&db, "session", 1, 512 * 1024).unwrap().complete);
    }

    #[test]
    fn replay_returns_stream_frames_and_excludes_history() {
        let db = database();
        db.execute(
            "INSERT INTO session_events VALUES('session',1,'rust.chat.message',?1)",
            [r#"{"event":{"type":"user"}}"#],
        )
        .unwrap();
        append(&db, 2, r#"{"type":"token","content":"hello"}"#);
        let result = replay(&db, "session", 0, 512 * 1024).unwrap();
        assert!(result.complete);
        assert_eq!(result.frames.len(), 1);
        assert_eq!(result.frames[0].log_id, 2);
        let value: Value = serde_json::from_str(&result.frames[0].data).unwrap();
        assert_eq!(value["type"], "token");
        assert_eq!(value["content"], "hello");
        assert_eq!(value["replay"], true);
    }
    #[test]
    fn replay_row_ceiling_is_explicit_and_resumable_in_order() {
        let db = database();
        for id in 1..=(MAX_REPLAY_ROWS as i64 + 1) {
            append(&db, id, r#"{"type":"token","content":"hello"}"#);
        }
        let result = replay(&db, "session", 0, 512 * 1024).unwrap();
        assert!(!result.complete);
        assert_eq!(result.frames.len(), MAX_REPLAY_ROWS);
        let result = replay(&db, "session", MAX_REPLAY_ROWS as i64, 512 * 1024).unwrap();
        assert!(result.complete);
        assert_eq!(result.frames.len(), 1);
        assert_eq!(result.frames[0].log_id, MAX_REPLAY_ROWS as i64 + 1);
    }

    #[test]
    fn parse_ui_limit_matches_typescript_parseint() {
        assert_eq!(parse_ui_limit(Some("5abc")), 5);
        assert_eq!(parse_ui_limit(Some(" +7.9 ")), 7);
        assert_eq!(parse_ui_limit(Some("-5")), 5);
        assert_eq!(parse_ui_limit(Some("0")), 5);
        assert_eq!(parse_ui_limit(Some("999")), 100);
        assert_eq!(parse_ui_limit(None), 5);
    }

    #[test]
    fn owner_event_frame_forwards_all_events_and_closes_on_terminal_types() {
        let (frame, terminal) =
            owner_event_frame(r#"{"type":"tool_start","tool":"browser","secret":"owner-visible"}"#)
                .unwrap();
        assert_eq!(
            frame,
            "data: {\"type\":\"tool_start\",\"tool\":\"browser\",\"secret\":\"owner-visible\"}\n\n"
        );
        assert!(!terminal);
        assert!(owner_event_frame(r#"{"type":"done"}"#).unwrap().1);
        assert!(owner_event_frame(r#"{"type":"error"}"#).unwrap().1);
        assert!(owner_event_frame("not json").is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn repro_chat_reliability_events_heartbeat_includes_streaming_flag() {
        let (_sender, receiver) = broadcast::channel(8);
        let heartbeat =
            tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
        let mut stream = SessionEventStream {
            active: None,
            receiver: Box::pin(frames_stream(receiver)),
            heartbeat,
            owner: "owner".into(),
            queued: VecDeque::new(),
            last: 0,
            bytes: 0,
            max_bytes: 4096,
            done: false,
            trajectory: false,
        };
        tokio::time::advance(HEARTBEAT).await;
        let frame = stream.next().await.unwrap().unwrap();
        let payload: Value = serde_json::from_str(
            frame
                .strip_prefix("data: ")
                .unwrap()
                .strip_suffix("\n\n")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(payload["type"], "heartbeat");
        assert_eq!(
            payload["streaming"],
            json!(false),
            "SSE heartbeat must include boolean streaming flag: {payload}"
        );
    }

    #[tokio::test]
    async fn repro_chat_reliability_owner_stream_advances_cursor_and_deduplicates() {
        let (sender, receiver) = broadcast::channel(8);
        let heartbeat =
            tokio::time::interval_at(tokio::time::Instant::now() + HEARTBEAT, HEARTBEAT);
        let mut stream = OwnerStream {
            receiver: Box::pin(frames_stream(receiver)),
            heartbeat,
            queued: VecDeque::new(),
            last: 4,
            bytes: 0,
            max_bytes: 4096,
            done: false,
        };
        let dup = Message::Durable(Frame {
            log_id: 5,
            data: r#"{"type":"token","content":"once"}"#.into(),
        });
        sender.send(dup.clone()).unwrap();
        sender.send(dup).unwrap();
        sender
            .send(Message::Durable(Frame {
                log_id: 6,
                data: r#"{"type":"done"}"#.into(),
            }))
            .unwrap();
        let first = stream.next().await.unwrap().unwrap();
        assert!(first.contains("once"));
        let second = stream.next().await.unwrap().unwrap();
        assert!(
            second.contains(r#""type":"done""#),
            "OwnerStream must advance self.last and deduplicate repeated log_id 5, got: {second}"
        );
    }
}
