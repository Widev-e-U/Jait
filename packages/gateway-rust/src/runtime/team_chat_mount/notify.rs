use super::*;
use crate::runtime::chat_completion::UserNotificationSink;
use crate::{
    db::worker::DatabaseWorker,
    routes::{repositories::RepositoryEventSink, threads},
    services::{
        notification_delivery,
        team_handoff_authority::{PersonaBinding, ThreadHandoff},
    },
};
use sha2::{Digest, Sha256};

fn identity(agent: &Value) -> Value {
    let mut notification = json!({});
    if let Some(id) = agent["id"].as_str() {
        let id = id
            .split(|c: char| c.is_ascii_control())
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !id.trim().is_empty() {
            notification["agentId"] = json!(id.trim());
        }
    }
    for (field, key) in [
        ("name", "agentName"),
        ("role", "agentRole"),
        ("avatar", "agentAvatar"),
    ] {
        let Some(label) = agent[field].as_str() else {
            continue;
        };
        let label = label.replace(|c: char| c.is_ascii_control(), " ");
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if !label.is_empty() {
            let label = if label.encode_utf16().count() > 64 {
                format!(
                    "{}…",
                    String::from_utf16_lossy(&label.encode_utf16().take(63).collect::<Vec<_>>())
                )
            } else {
                label
            };
            notification[key] = json!(label);
        }
    }

    notification
}

pub(crate) fn definition() -> Value {
    use crate::services::team_chat::THREAD_NOTIFICATION_RULE;
    json!({
        "name": "user.notify",
        "description": format!("{THREAD_NOTIFICATION_RULE} This interrupts the user on their devices and posts in your direct chat. Assume they know nothing about your current work. If they cannot tell what happened and why it matters without opening the thread, rewrite before sending. Reply normally in direct chat. Use user.ask when you need an answer."),
        "parameters": {
            "type": "object",
            "properties": {
                "title": {"type": "string", "maxLength": 100, "description": "Optional fallback title when the agent has no display name."},
                "message": {"type": "string", "maxLength": 800, "description": "Use 1–3 short sentences in everyday language, safe for a lock screen. Name the task, explain what changed for the user and say what they need to do, if anything. Leave jargon, IDs, file paths and test logs in the linked thread. Example: 'Your backup stopped because the disk is full. Free up space so the next backup can run.'"},
                "completion": {"type": "boolean", "description": "Mark this as the final result of a running agent thread. Retries within the same run reuse the same message in the agent's direct chat instead of duplicating it."}
            },
            "required": ["message"]
        },
        "tier": "core", "category": "gateway", "source": "builtin", "risk": "low", "defaultConsentLevel": "none"
    })
}

#[derive(Clone)]
pub(crate) struct Publisher {
    pub db: DatabaseWorker,
    pub chat_events: std::sync::Arc<crate::runtime::chat_events::EventBus>,
    pub events: RepositoryEventSink,
    pub send: UserNotificationSink,
}
#[derive(Clone)]
pub(crate) struct Bound {
    publisher: Publisher,
    binding: Option<PersonaBinding>,
    grant: Option<ThreadHandoff>,
}
impl Publisher {
    pub fn bind(self, binding: Option<PersonaBinding>, grant: Option<ThreadHandoff>) -> Bound {
        Bound {
            publisher: self,
            binding,
            grant,
        }
    }
}
struct Delivery {
    reply: Option<(String, crate::runtime::chat_events::Frame)>,
    result: Value,
    update: Option<Value>,
    notification: Option<Value>,
}
fn failure(message: &str) -> Value {
    json!({"ok":false,"message":message})
}
fn response_data(id: &str, session: &str, message: &str) -> Value {
    let encoded = crate::services::primary_link::encode_uri_component(session);
    json!({"ok":true,"message":message,"data":{"id":id,"destinationLinks":[{"href":format!("/chat?sessionId={encoded}"),"label":"Open the agent's chat"}]}})
}
const REQUIRED: &str =
    "A saved agent's chat or thread is required. Reply in this chat to update the user.";
const FAILED: &str = "Could not post to the agent's direct chat.";
impl Bound {
    pub async fn execute(
        self,
        input: Value,
        ctx: crate::security::consent_executor::ToolExecutionContext,
    ) -> Value {
        let title = input["title"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        let body = input["message"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if body.is_empty()
            || body.encode_utf16().count() > 800
            || title.encode_utf16().count() > 100
        {
            return failure(
                "Provide a message up to 800 characters and an optional title up to 100 characters.",
            );
        }
        if ctx.user_id.is_empty() || ctx.session_id.is_empty() {
            return failure(REQUIRED);
        }
        let Some(binding) = self.binding else {
            return failure(REQUIRED);
        };
        let owner = ctx.user_id.clone();
        let chat_events = self.publisher.chat_events;
        let result = self
            .publisher
            .db
            .run(move |db| {
                let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
                if ctx.cancellation.is_cancelled()
                    || !binding.current(&tx, &ctx.user_id, &ctx.session_id, self.grant.as_ref())?
                    || self
                        .grant
                        .as_ref()
                        .and_then(|g| g.allowed_tools.as_ref())
                        .is_some_and(|tools| !tools.iter().any(|t| t == "user.notify"))
                {
                    return Ok(None);
                }
                let mut delivery = publish(
                    &tx,
                    &binding,
                    &ctx,
                    title,
                    body,
                    input["completion"] == true,
                )?;
                if delivery.is_some() && !ctx.cancellation.is_cancelled() {
                    tx.commit()?;
                    // Publish on the database worker so later frames cannot overtake the commit.
                    if let Some((session, frame)) = delivery.as_mut().and_then(|d| d.reply.take()) {
                        let _ = chat_events.publish_serialized(&session, frame.log_id, frame.data);
                    }
                } else {
                    return Ok(None);
                }
                Ok(delivery)
            })
            .await;
        let delivery = match result {
            Ok(Some(d)) => d,
            Ok(None) => return failure(REQUIRED),
            Err(_) => return failure(FAILED),
        };
        if let Some(update) = delivery.update {
            (self.publisher.events)(&owner, "chat.updated", update);
        }
        if let Some(notice) = delivery.notification {
            (self.publisher.send)(&owner, notice);
        }
        delivery.result
    }
}

// Serialize the message and receipt together. A retried action must never
// replace the original content, even after an inbox entry expires.
fn publish(
    tx: &Transaction<'_>,
    binding: &PersonaBinding,
    ctx: &crate::security::consent_executor::ToolExecutionContext,
    title: String,
    body: String,
    completion: bool,
) -> Result<Option<Delivery>, auth::Error> {
    let owner = &ctx.user_id;
    let Some(agent) = threads::select_persona_agent(tx, &binding.agent, owner)? else {
        return Ok(None);
    };
    let mut notice = identity(&agent);
    let header = notice["agentName"].as_str().unwrap_or(&title).to_owned();
    if header.is_empty() {
        return Ok(Some(Delivery {
            reply: None,
            result: failure("Provide a title when the agent has no display name."),
            update: None,
            notification: None,
        }));
    }
    let key = Sha256::digest(json!([ctx.session_id, ctx.action_id]).to_string());
    let mut id = format!("user-notification:{key:x}");
    let sessions = SessionService::new(tx);
    if binding.thread {
        let running:bool=tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE user_id=?1 AND id=?2 AND status='running')",
            params![owner,binding.delivery],|r|r.get(0),
        )?;
        if !running {
            return Ok(None);
        }
        if completion && let Some(start) = threads::run_started_at(tx, &binding.delivery)? {
            id = format!("thread-complete:{}:{start}", binding.delivery);
        }
    } else {
        let Some(session) = sessions
            .get(&ctx.session_id, Some(owner))?
            .filter(|s| s.status.as_deref() != Some("deleted"))
        else {
            return Ok(None);
        };
        if profile_for_session(tx, owner, &session.id).is_none_or(|p| p.id != binding.agent) {
            return Ok(None);
        }
        let mut store = SqlStore(tx);
        let sessions = SqlSessions(tx);
        let directory = SqlDirectory(tx);
        let mut writer = SqlDirectory(tx);
        if TeamChatService::new(&mut store, &sessions, &directory, &mut writer)
            .is_direct_profile_chat(owner, &session.id)
        {
            return Ok(Some(Delivery {
                reply: None,
                result: response_data(
                    &id,
                    &session.id,
                    "The agent's direct chat is this conversation. Reply here to update the user.",
                ),
                update: None,
                notification: None,
            }));
        }
    }
    let mid = format!("thread-briefing:{id}");
    let previous: Option<(String, String)> = tx
        .query_row(
            "SELECT session_id,content FROM messages WHERE id=?1",
            [&mid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let mut reply = None;
    let (session, content, update) = if let Some((session, content)) = previous {
        if sessions.get(&session, Some(owner))?.is_none() {
            return Ok(None);
        }
        (session, content, None)
    } else {
        let Some(session) = profile_chat_in(tx, owner, &binding.agent)? else {
            return Ok(None);
        };
        let mut persona = json!({});
        for field in ["id", "name", "avatar", "role", "providerId", "model"] {
            if let Some(value) = agent.get(field) {
                persona[field] = value.clone();
            }
        }
        if binding.thread {
            persona["sourceThreadId"] = json!(binding.delivery);
        }
        tx.execute("INSERT INTO messages(id,session_id,role,content,persona,created_at) VALUES(?1,?2,'assistant',?3,?4,?5)",params![mid,session.id,body,persona.to_string(),chrono_now()])?;
        let frame = crate::runtime::chat_store::record_invited_reply(
            tx,
            owner,
            &session.id,
            &mid,
            &body,
            &persona,
        )?;
        reply = Some((session.id.clone(), frame));
        sessions.touch(&session.id)?;
        let update = json!({"session":sessions.get(&session.id,Some(owner))?,"projectId":session.project_id,"transcriptUpdated":true});
        (session.id, body, Some(update))
    };
    let link = format!(
        "/chat?sessionId={}",
        crate::services::primary_link::encode_uri_component(&session)
    );
    notice["id"] = json!(id);
    notice["title"] = json!(header);
    notice["body"] = json!(content);
    notice["includeToast"] = json!(true);
    notice["synchronized"] = json!(true);
    notice["link"] = json!(link);
    let published = notification_delivery::publish(tx, owner, &id, &notice)?;
    let message = if published {
        "Message posted and notification queued."
    } else {
        "Message was already posted and its notification queued."
    };
    Ok(Some(Delivery {
        reply,
        result: response_data(&id, &session, message),
        update,
        notification: published.then_some(notice),
    }))
}
