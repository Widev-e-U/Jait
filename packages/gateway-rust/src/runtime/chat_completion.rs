//! Completion notifications for finished chat turns.
//!
//! The reference (`routes/chat.ts`, after the `done` event) publishes one notification per
//! completed turn: it stores only the identity and read state (`ChatNotificationsService`),
//! sends the full notification to every client of the user as `notification`, and pushes it
//! to the user's phones. A cancelled or failed turn, a goal-loop turn and a chat with queued
//! messages still waiting get none. The read state then backs the `root:/chat-notifications`
//! snapshot and `notification.read` on the socket.
//!
//! A best-effort model summary supplies the body and its expanded Android version.
use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::ws::WsHub;
use crate::{
    db::worker::DatabaseWorker,
    execution::process_runner::ProcessCancellation,
    routes::chat::ChatNotificationModel,
    services::{
        chat_loops::{ChatLoop, read_chat_loop},
        chat_notification::{NotificationOptions, generate_chat_notification_detail},
        jait_llm::call_jait_llm_completion,
        mobile_push::MobilePushService,
    },
};

/// A chat turn that finished without error or cancellation.
pub(crate) struct CompletedChatTurn {
    pub owner: String,
    pub session: String,
    pub task: String,
    pub content: String,
    pub model: Option<ResolvedJaitLlmConfig>,
    pub profile_selected: bool,
    pub loop_at_start: Option<ChatLoop>,
    pub cancellation: ProcessCancellation,
}

/// Called once per completed chat turn. The future settles once the notification decision
/// and its stored state are committed; delivery to phones continues on its own task.
pub(crate) type CompletionSink =
    Arc<dyn Fn(CompletedChatTurn) -> BoxFuture<'static, ()> + Send + Sync>;

/// The reference's `chatNotificationLink`.
pub(crate) fn chat_notification_link(session: &str, project: Option<&str>) -> String {
    let mut params = url::form_urlencoded::Serializer::new(String::new());
    params.append_pair("sessionId", session);
    if let Some(project) = project.filter(|id| !id.is_empty()) {
        params.append_pair("projectId", project);
    }
    format!("/chat?{}", params.finish())
}

/// Build the notification for a completed turn unless current chat state suppresses it.
fn prepare(
    db: &Connection,
    owner: &str,
    session_id: &str,
    loop_at_start: Option<&ChatLoop>,
) -> rusqlite::Result<Option<Value>> {
    let Some(session) =
        crate::services::sessions::SessionService::new(db).get(session_id, Some(owner))?
    else {
        return Ok(None);
    };
    if session.status.as_deref() == Some("deleted") {
        return Ok(None);
    }
    // A goal-loop turn reports through the loop, not as an ordinary completion.
    if read_chat_loop(session.metadata.as_deref()).is_some_and(|current| {
        loop_at_start
            .is_none_or(|start| start.id != current.id || start.revision != current.revision)
    }) {
        return Ok(None);
    }
    let state = crate::services::json_state::SessionStateService::new(db);
    let queue = state.get(
        session_id,
        Some(&[crate::routes::chat_queue::QUEUE_KEY.to_owned()]),
    )?;
    if !crate::routes::chat_queue::parse(queue.get(crate::routes::chat_queue::QUEUE_KEY)).is_empty()
    {
        return Ok(None);
    }
    let replace_id = format!("chat-complete:{session_id}");
    let id = format!("{replace_id}:{}", uuid::Uuid::new_v4());
    Ok(Some(json!({
        "id": id,
        "replaceId": replace_id,
        "kind": "completion",
        "sessionId": session_id,
        "link": chat_notification_link(session_id, session.project_id.as_deref()),
        "title": "Response ready",
        "body": "",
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
            let CompletedChatTurn {
                owner,
                session,
                task,
                content,
                model,
                profile_selected,
                loop_at_start,
                cancellation,
            } = turn;
            if cancellation.is_cancelled()
                || loop_at_start
                    .as_ref()
                    .is_some_and(|state| state.status == "running")
            {
                return;
            }
            let lookup = (owner.clone(), session.clone());
            let Ok(Ok(Some((mut notification, summarize)))) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| {
                    let Some(notification) =
                        prepare(db, &lookup.0, &lookup.1, loop_at_start.as_ref())?
                    else {
                        return Ok(None);
                    };
                    // As in the TypeScript gateway, only saved agents' direct
                    // chats use a model to produce the completion summary.
                    let summarize = profile_selected
                        && super::team_chat_mount::with_service(db, |service| {
                            service.is_direct_profile_chat(&lookup.0, &lookup.1)
                        })
                        .unwrap_or(false);
                    Ok(Some((notification, summarize)))
                }),
            )
            .await
            else {
                return;
            };
            let preview = notification_preview(&content);
            notification["body"] = json!(if preview.is_empty() {
                "New reply in chat."
            } else {
                &preview
            });
            if summarize && let Some(model) = model {
                let model = &model;
                let session_id = &session;
                let detail = tokio::select! {
                    biased;
                    _ = cancellation.wait_cancelled() => return,
                    detail = generate_chat_notification_detail(&options, |request| async move {
                        match model {
                            ChatNotificationModel::Provider(complete) => {
                                complete(request, completion_cancel).await
                            }
                            ChatNotificationModel::Jait(model) => {
                                let messages = request.messages.into_iter().map(|message| {
                                    json!({
                                        "role": message.role,
                                        "content": String::from_utf16_lossy(&message.content.0),
                                    })
                                }).collect();
                                call_jait_llm_completion(
                                    model,
                                    messages,
                                    Some(request.max_tokens.into()),
                                    Some(request.temperature),
                                    session_id,
                                    &completion_cancel,
                                ).await
                            }
                        }
                    }) => detail,
                };
                if let Some(detail) = detail {
                    notification["title"] = json!(String::from_utf16_lossy(&detail.title.0));
                    notification["body"] = json!("");
                    notification["expandedBody"] = json!(detail.expanded_body);
                }
            }
            let store_owner = owner.clone();
            let store_cancel = cancellation.clone();
            let state = json!({
                "id": notification["id"],
                "sessionId": session,
                "replaceId": notification["replaceId"],
                "read": false,
            });
            let Ok(Ok(true)) = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| {
                    if store_cancel.is_cancelled() {
                        return Ok(false);
                    }
                    let session_id = state["sessionId"].as_str().unwrap_or_default();
                    let current = crate::services::sessions::SessionService::new(db)
                        .get(session_id, Some(&store_owner))?;
                    if current.is_none_or(|session| session.status.as_deref() == Some("deleted")) {
                        return Ok(false);
                    }
                    let session_state = crate::services::json_state::SessionStateService::new(db);
                    crate::services::chat_notifications::ChatNotificationsService::new(Some(
                        session_state,
                    ))
                    .set(&store_owner, &state)?;
                    Ok(true)
                }),
            )
            .await
            else {
                return;
            };
            if cancellation.is_cancelled() {
                return;
            }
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

/// A goal-loop notification (`routes/chat.ts:3094` `notifyLoopAttention`).
///
/// The reference sends no completion notification for a goal-loop turn; it sends one of these
/// instead, so the owner learns that the loop stopped, paused on its budget or needs an answer.
/// It reuses the completion `replaceId`, so it replaces that session's last notification.
pub(crate) struct LoopAttention {
    pub owner: String,
    pub session: String,
    pub title: String,
    pub body: String,
}

pub(crate) type LoopAttentionSink = Arc<dyn Fn(LoopAttention) + Send + Sync>;

/// `notificationPreview` from `packages/shared/src/notifications.ts` (line 132).
///
/// Fenced code collapses to ` [code] `, links keep their text, tags and markdown marks go,
/// whitespace collapses, the text is trimmed and the first 200 UTF-16 units are kept.
pub(crate) fn notification_preview(value: &str) -> String {
    static RULES: std::sync::OnceLock<[regex::Regex; 5]> = std::sync::OnceLock::new();
    let rules = RULES.get_or_init(|| {
        [
            regex::Regex::new(r"```[\s\S]*?```").unwrap(),
            regex::Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap(),
            regex::Regex::new(r"<[^>]*>").unwrap(),
            regex::Regex::new(r"[#*_`~]").unwrap(),
            regex::Regex::new(r"\s+").unwrap(),
        ]
    });
    let mut text = rules[0].replace_all(value, " [code] ").into_owned();
    text = rules[1].replace_all(&text, "$1").into_owned();
    text = rules[2].replace_all(&text, "").into_owned();
    text = rules[3].replace_all(&text, "").into_owned();
    text = rules[4].replace_all(&text, " ").into_owned();
    let text = crate::text::js_trim(&text);
    let mut preview = String::new();
    let mut units = 0;
    for character in text.chars() {
        let width = character.len_utf16();
        if units + width > 200 {
            break;
        }
        preview.push(character);
        units += width;
    }
    preview
}

/// Deliver a goal-loop notification the way `publishChatNotification` does: store the read
/// state, publish it to the owner's clients and push it to their phones, all best effort.
pub(crate) fn loop_attention_sink(
    database: DatabaseWorker,
    hub: Arc<Mutex<Option<Arc<WsHub>>>>,
    push: Option<Arc<MobilePushService>>,
) -> LoopAttentionSink {
    Arc::new(move |attention: LoopAttention| {
        let database = database.clone();
        let hub = hub.clone();
        let push = push.clone();
        tokio::spawn(async move {
            let preview = notification_preview(&attention.body);
            // `notificationPreview(body) || "Open the chat to review."`
            let body = if preview.is_empty() {
                "Open the chat to review.".to_owned()
            } else {
                preview
            };
            let owner = attention.owner;
            let session = attention.session;
            let id = format!("chat-loop:{session}:{}", uuid::Uuid::new_v4());
            let replace_id = format!("chat-complete:{session}");
            let state = json!({
                "id": id.clone(),
                "sessionId": session.clone(),
                "replaceId": replace_id.clone(),
                "read": false,
            });
            let store_owner = owner.clone();
            // `notifyLoopAttention` resolves the session first: no live session, no
            // notification. The read state is stored before the broadcast, as in
            // `publishChatNotification`.
            let project = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                database.run(move |db| {
                    let session_id = state["sessionId"].as_str().unwrap_or_default();
                    let current = crate::services::sessions::SessionService::new(db)
                        .get(session_id, Some(&store_owner))?;
                    let Some(current) = current else {
                        return Ok(None);
                    };
                    if current.status.as_deref() == Some("deleted") {
                        return Ok(None);
                    }
                    let session_state = crate::services::json_state::SessionStateService::new(db);
                    crate::services::chat_notifications::ChatNotificationsService::new(Some(
                        session_state,
                    ))
                    .set(&store_owner, &state)?;
                    Ok(Some(current.project_id))
                }),
            )
            .await;
            let project = match project {
                Ok(Ok(Some(project))) => project,
                _ => return,
            };
            let notification = json!({
                "id": id,
                "replaceId": replace_id,
                "kind": "attention",
                "sessionId": session,
                "title": attention.title,
                "body": body,
                "link": chat_notification_link(&session, project.as_deref()),
            });
            if let Some(hub) = hub.lock().ok().and_then(|slot| slot.clone()) {
                hub.broadcast_to_user_session(
                    &owner,
                    &session,
                    "notification",
                    notification.clone(),
                );
            }
            if let (Some(push), Value::Object(notification)) = (push, notification) {
                tokio::spawn(async move {
                    let _ = push.send_chat_completed(&owner, &notification).await;
                });
            }
        });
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
