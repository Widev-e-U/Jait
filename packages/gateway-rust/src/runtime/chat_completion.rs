//! Completion notifications for finished chat turns.
//!
//! The reference (`routes/chat.ts`, after the `done` event) publishes one notification per
//! completed turn: it stores only the identity and read state (`ChatNotificationsService`),
//! sends the full notification to every client of the user as `notification`, and pushes it
//! to the user's phones. A cancelled or failed turn, a goal-loop turn and a chat with queued
//! messages still waiting get none. The read state then backs the `root:/chat-notifications`
//! snapshot and `notification.read` on the socket.
//!
//! The reference may ask the chat model for a one-line outcome summary first; this binary
//! uses the reference's deterministic fallback, the cleaned response preview.
use std::sync::{Arc, LazyLock, Mutex};

use futures_util::future::BoxFuture;
use regex::Regex;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::db::worker::DatabaseWorker;
use crate::services::mobile_push::MobilePushService;
use crate::ws::WsHub;

/// A chat turn that finished without error or cancellation.
pub(crate) struct CompletedChatTurn {
    pub owner: String,
    pub session: String,
    pub content: String,
}

/// Called once per completed chat turn. The future settles once the notification decision
/// and its stored state are committed; delivery to phones continues on its own task.
pub(crate) type CompletionSink =
    Arc<dyn Fn(CompletedChatTurn) -> BoxFuture<'static, ()> + Send + Sync>;

const FALLBACK_BODY: &str = "Agent response finished. Open chat to read it.";
const PREVIEW_UNITS: usize = 200;

/// The reference's `notificationPreview`: markdown reduced to one short line of text.
pub(crate) fn notification_preview(value: &str) -> String {
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"```[\s\S]*?```").unwrap());
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[#*_`~]").unwrap());
    static SPACE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let text = CODE.replace_all(value, " [code] ");
    let text = LINK.replace_all(&text, "$1");
    let text = TAG.replace_all(&text, "");
    let text = MARK.replace_all(&text, "");
    let text = SPACE.replace_all(&text, " ");
    // `String.prototype.slice(0, 200)` counts UTF-16 units; a pair is never split here.
    let mut units = 0;
    text.trim()
        .chars()
        .take_while(|ch| {
            units += ch.len_utf16();
            units <= PREVIEW_UNITS
        })
        .collect()
}

/// The reference's `chatNotificationLink`.
pub(crate) fn chat_notification_link(session: &str, project: Option<&str>) -> String {
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params.append_pair("sessionId", session);
    if let Some(project) = project.filter(|id| !id.is_empty()) {
        params.append_pair("projectId", project);
    }
    format!("/chat?{}", params.finish())
}

/// Build the notification for a completed turn and store its unread state, or `None`
/// when the chat gets no notification.
fn prepare(db: &Connection, turn: &CompletedChatTurn) -> rusqlite::Result<Option<Value>> {
    let Some(session) =
        crate::services::sessions::SessionService::new(db).get(&turn.session, Some(&turn.owner))?
    else {
        return Ok(None);
    };
    if session.status.as_deref() == Some("deleted") {
        return Ok(None);
    }
    // A goal-loop turn reports through the loop, not as an ordinary completion.
    if crate::services::chat_loops::read_chat_loop(session.metadata.as_deref())
        .is_some_and(|state| state.status == "running")
    {
        return Ok(None);
    }
    let state = crate::services::json_state::SessionStateService::new(db);
    let queue = state.get(
        &turn.session,
        Some(&[crate::routes::chat_queue::QUEUE_KEY.to_owned()]),
    )?;
    if !crate::routes::chat_queue::parse(queue.get(crate::routes::chat_queue::QUEUE_KEY)).is_empty()
    {
        return Ok(None);
    }
    let project = match session.project_id.as_deref() {
        Some(id) => crate::services::projects::ProjectService::new(db)
            .get(id, Some(&turn.owner))?
            .and_then(|project| project.title),
        None => None,
    };
    let title = match session.name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => format!("Response ready · {name}"),
        None => "Response ready".to_owned(),
    };
    let preview = notification_preview(&turn.content);
    let detail = if preview.is_empty() {
        FALLBACK_BODY.to_owned()
    } else {
        preview
    };
    let body = match project.filter(|title| !title.is_empty()) {
        Some(project) => format!("{project} · {detail}"),
        None => detail,
    };
    let replace_id = format!("chat-complete:{}", turn.session);
    let id = format!("{replace_id}:{}", uuid::Uuid::new_v4());
    crate::services::chat_notifications::ChatNotificationsService::new(Some(state)).set(
        &turn.owner,
        &json!({"id": id, "sessionId": turn.session, "replaceId": replace_id, "read": false}),
    )?;
    Ok(Some(json!({
        "id": id,
        "replaceId": replace_id,
        "kind": "completion",
        "sessionId": turn.session,
        "link": chat_notification_link(&turn.session, session.project_id.as_deref()),
        "title": title,
        "body": body,
        "level": "success",
        "includeToast": false,
    })))
}

/// The production sink: store the read state, tell the user's clients, push to their phones.
pub(crate) fn completion_sink(
    database: DatabaseWorker,
    hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    push: Option<Arc<MobilePushService>>,
) -> CompletionSink {
    Arc::new(move |turn: CompletedChatTurn| -> BoxFuture<'static, ()> {
        let database = database.clone();
        let hub = hub.clone();
        let push = push.clone();
        Box::pin(async move {
            let owner = turn.owner.clone();
            let session = turn.session.clone();
            // Bounded, so a stalled database cannot hold back the queue drain that follows.
            let Ok(Ok(Some(notification))) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| Ok(prepare(db, &turn)?)),
            )
            .await
            else {
                return;
            };
            let hub = hub.lock().ok().and_then(|slot| slot.clone());
            if let Some(hub) = hub {
                hub.broadcast_to_user_session(
                    &owner,
                    &session,
                    "notification",
                    notification.clone(),
                );
            }
            if let (Some(push), Value::Object(notification)) = (push, notification) {
                // Best effort, as in the reference.
                tokio::spawn(async move {
                    let _ = push.send_chat_completed(&owner, &notification).await;
                });
            }
        })
    })
}

pub(crate) type UserNotificationSink = Arc<dyn Fn(&str, Value) + Send + Sync>;

/// Deliver a persisted user notification to the owner's sockets and phones.
pub(crate) fn user_notification_sink(
    hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    push: Option<Arc<MobilePushService>>,
) -> UserNotificationSink {
    Arc::new(move |owner, notification| {
        if let Some(hub) = hub.lock().ok().and_then(|slot| slot.clone()) {
            hub.broadcast_user_event(
                owner,
                json!({
                    "type": "notification",
                    "sessionId": "",
                    "timestamp": crate::security::protocols::now_iso8601(),
                    "payload": notification,
                }),
            );
        }
        if let (Some(push), Value::Object(notification)) = (push.clone(), notification) {
            let owner = owner.to_owned();
            tokio::spawn(async move {
                let _ = push.send_chat_completed(&owner, &notification).await;
            });
        }
    })
}

/// Dismiss a read completion notification on the user's phones (`onChatNotificationRead`).
pub(crate) fn read_sink(push: Arc<MobilePushService>) -> Arc<dyn Fn(String, Value) + Send + Sync> {
    Arc::new(move |user: String, state: Value| {
        let push = push.clone();
        tokio::spawn(async move {
            let text = |key: &str| state[key].as_str().unwrap_or_default();
            let _ = push
                .send_chat_notification_read(
                    &user,
                    text("id"),
                    text("sessionId"),
                    text("replaceId"),
                )
                .await;
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_matches_the_reference_cleanup() {
        assert_eq!(
            notification_preview(
                "## Done\n\nSee [the file](a.rs) and ```rust\nfn x(){}\n``` **ok** <b>x</b>"
            ),
            "Done See the file and [code] ok x"
        );
        assert_eq!(notification_preview("   "), "");
        let long = "é".repeat(300);
        assert_eq!(notification_preview(&long).chars().count(), 200);
        // A pair that would cross the limit is left out rather than split.
        let emoji = format!("{}😀", "a".repeat(199));
        assert_eq!(notification_preview(&emoji), "a".repeat(199));
    }

    #[test]
    fn link_encodes_like_url_search_params() {
        assert_eq!(
            chat_notification_link("s 1&x", None),
            "/chat?sessionId=s+1%26x"
        );
        assert_eq!(
            chat_notification_link("s", Some("p")),
            "/chat?sessionId=s&projectId=p"
        );
        assert_eq!(chat_notification_link("s", Some("")), "/chat?sessionId=s");
    }
}
