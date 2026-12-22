//! Private profile-chat briefings and explicit saved-agent notifications.
//! Persistence precedes publication of the transcript and any inbox receipt.
use super::super::{chrono_now, profile_chat_in_transaction, with_service};
use super::{TeamTools, failed};
use crate::{
    routes::{chat::ChatRoutes, threads},
    security::consent_executor::ToolExecutionContext,
    services::{
        agent_control::AgentControlService,
        notification_delivery,
        sessions::{SessionRecord, SessionService},
        team_chat::THREAD_NOTIFICATION_RULE,
        team_handoff_authority,
    },
    text::js_trim,
};
use rusqlite::{Connection, OptionalExtension, Result, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Weak;

const REQUIRED: &str =
    "A saved agent's chat or thread is required. Reply in this chat to update the user.";
const UNAVAILABLE: &str = "Could not post to the agent's direct chat.";
const INVALID: &str =
    "Provide a message up to 800 characters and an optional title up to 100 characters.";

pub(crate) fn definition() -> Value {
    let description = format!(
        "{THREAD_NOTIFICATION_RULE} This interrupts the user on their devices and posts in your direct chat. \
         Assume they know nothing about your current work. If they cannot tell what happened and why it matters without opening the thread, rewrite before sending. \
         Reply normally in direct chat. Use user.ask when you need an answer."
    );
    json!({"name":"user.notify","tier":"core","category":"gateway","source":"builtin","risk":"low","defaultConsentLevel":"none",
    "description":description,
    "parameters":{"type":"object","required":["message"],"additionalProperties":false,"properties":{
        "title":{"type":"string","maxLength":100,"description":"Optional fallback title when the agent has no display name."},
        "message":{"type":"string","minLength":1,"maxLength":800,"description":"Use 1–3 short sentences in everyday language, safe for a lock screen. Name the task, explain what changed for the user and say what they need to do, if anything. Leave jargon, IDs, file paths and test logs in the linked thread. Example: 'Your backup stopped because the disk is full. Free up space so the next backup can run.'"},
        "completion":{"type":"boolean","description":"Mark this as the final result of a running agent thread. Retries within the same run reuse the same message in the agent's direct chat."}
    }}})
}

#[derive(Default)]
struct Delivery {
    result: Value,
    notification: Option<Value>,
    reply: Option<ProfileChatReply>,
}

fn error(message: &str) -> Delivery {
    Delivery {
        result: failed(message),
        ..Delivery::default()
    }
}

fn success(message: &str, id: &str, link: &str) -> Value {
    json!({"ok":true,"message":message,"data":{"id":id,"destinationLinks":[{"href":link,"label":"Open the agent's chat"}]}})
}

fn link(session: &str) -> String {
    crate::runtime::chat_completion::chat_notification_link(session, None)
}

fn deliver(db: &Connection, input: &Value, ctx: &ToolExecutionContext) -> Result<Delivery> {
    let owner = ctx.user_id.as_str();
    if ctx.cancellation.is_cancelled()
        || owner.is_empty()
        || ctx.session_id.is_empty()
        || ctx.action_id.is_empty()
    {
        return Ok(error(REQUIRED));
    }
    let body = js_trim(input["message"].as_str().unwrap_or_default());
    let title = js_trim(input["title"].as_str().unwrap_or_default());
    if body.is_empty()
        || body.encode_utf16().count() > 800
        || title.encode_utf16().count() > 100
        || !input.as_object().is_some_and(|o| {
            o.iter().all(|(k, v)| match k.as_str() {
                "title" | "message" => v.is_string(),
                "completion" => v.is_boolean(),
                _ => false,
            })
        })
    {
        return Ok(error(INVALID));
    }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let sessions = SessionService::new(&tx);
    let Some(source) = sessions
        .get(&ctx.session_id, Some(owner))?
        .filter(|s| s.status.as_deref() == Some("active"))
    else {
        return Ok(error(REQUIRED));
    };
    let mut statement=tx.prepare("SELECT id,persona_agent_id,status FROM agent_threads WHERE user_id=?1 AND session_id=?2 LIMIT 2")?;
    let threads = statement
        .query_map(params![owner, source.id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>>>()?;
    drop(statement);
    let key = hex::encode(Sha256::digest(
        json!([source.id, ctx.action_id]).to_string(),
    ));
    let mut id = format!("user-notification:{key}");
    let [(thread, Some(agent_id), status)] = threads.as_slice() else {
        if threads.is_empty()
            && with_service(&tx, |service| {
                service.is_direct_profile_chat(owner, &source.id)
            })?
        {
            return Ok(Delivery {
                result: success(
                    "The agent's direct chat is this conversation. Reply here to update the user.",
                    &id,
                    &link(&source.id),
                ),
                ..Delivery::default()
            });
        }
        return Ok(error(REQUIRED));
    };
    if AgentControlService::new(&tx, &String::new).is_halted(owner)?
        || team_handoff_authority::for_thread(&tx, owner, thread)?.is_some_and(|g| {
            g.allowed_tools
                .is_some_and(|allowed| !allowed.iter().any(|t| t == "user.notify"))
        })
    {
        return Ok(error(UNAVAILABLE));
    }
    let Some(agent) = threads::select_persona_agent(&tx, agent_id, owner)? else {
        return Ok(error(REQUIRED));
    };
    if agent["paused"] == true
        || agent.get("allowedTools").is_some_and(|value| {
            !value
                .as_array()
                .is_some_and(|tools| tools.is_empty() || tools.iter().any(|t| t == "user.notify"))
        })
    {
        return Ok(error(UNAVAILABLE));
    }
    let mut notification = json!({"includeToast":true,"synchronized":true});
    threads::set_notification_agent(&mut notification, &agent);
    let header = notification["agentName"]
        .as_str()
        .unwrap_or(title)
        .to_owned();
    if header.is_empty() {
        return Ok(error("Provide a title when the agent has no display name."));
    }
    if input["completion"] == true
        && status == "running"
        && let Some(start) = threads::run_started_at(&tx, thread)?
    {
        id = format!("thread-complete:{thread}:{start}");
    }
    let message_id = format!("thread-briefing:{id}");
    let previous = tx
        .query_row(
            "SELECT session_id,content,persona FROM messages WHERE id=?1",
            [&message_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            },
        )
        .optional()?;
    let mut reply = None;
    let (session, content) = if let Some((session, content, persona)) = previous {
        let Some(session) = sessions
            .get(&session, Some(owner))?
            .filter(|s| s.status.as_deref() == Some("active"))
        else {
            return Ok(error(UNAVAILABLE));
        };
        let Some(persona) = persona.and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
            return Ok(error(UNAVAILABLE));
        };
        if persona["id"] != *agent_id || persona["sourceThreadId"] != *thread {
            return Ok(error(UNAVAILABLE));
        }
        (session, content)
    } else {
        let Some(stored) =
            store_private_profile_reply(&tx, &source, &agent, thread, &message_id, body)?
        else {
            return Ok(error(UNAVAILABLE));
        };
        if session.id == source.id
            || session.shared_with_project
            || !session
                .metadata
                .as_deref()
                .and_then(|m| serde_json::from_str::<Value>(m).ok())
                .is_some_and(|m| {
                    m["chatPersonaAgentId"] == *agent_id && m.get("teamWork").is_none()
                })
            || tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE session_id=?1)",
                [&session.id],
                |r| r.get::<_, bool>(0),
            )?
        {
            return Ok(error(UNAVAILABLE));
        }
        let mut persona = json!({"sourceThreadId":thread});
        for key in ["id", "name", "avatar", "role", "providerId", "model"] {
            if let Some(value) = agent.get(key) {
                persona[key] = value.clone()
            }
        }
        let created_at = chrono_now();
        tx.execute("INSERT INTO messages(id,session_id,role,content,persona,created_at) VALUES(?1,?2,'assistant',?3,?4,?5)",
            params![message_id, session.id, body, persona.to_string(), created_at])?;
        crate::runtime::chat_projection::register_briefing(&tx, &session.id, &message_id)?;
        sessions.touch(&session.id)?;
        let Some(session) = sessions.get(&session.id, Some(owner))? else {
            return Ok(error(UNAVAILABLE));
        };
        reply = Some((
            session.clone(),
            json!({"type":"invited_reply","id":message_id,"content":body,"persona":persona,"createdAt":created_at}),
        ));
        (session, body.to_owned())
    };
    if session.shared_with_project || session.id == source.id {
        return Ok(error(UNAVAILABLE));
    }
    let link = link(&session.id);
    notification["id"] = json!(id);
    notification["title"] = json!(header);
    notification["body"] = json!(content);
    notification["link"] = json!(link);
    let published = notification_delivery::publish(&tx, owner, &id, &notification)?;
    if ctx.cancellation.is_cancelled() {
        return Ok(error("Cancelled"));
    }
    tx.commit()?;
    let message = if published {
        "Message posted and notification queued."
    } else {
        "Message was already posted and its notification queued."
    };
    Ok(Delivery {
        result: success(message, &id, &link),
        notification: published.then_some(notification),
        reply,
    })
}

pub(crate) struct ProfileChatReply {
    session: SessionRecord,
    event: Value,
}

/// Store a briefing from an authorized thread inside the caller's transaction.
/// The destination must be the current saved agent's private direct chat.
pub(crate) fn store_private_profile_reply(
    tx: &Connection,
    source: &SessionRecord,
    agent: &Value,
    thread: &str,
    message_id: &str,
    body: &str,
) -> Result<Option<ProfileChatReply>> {
    let (Some(owner), Some(agent_id)) = (source.user_id.as_deref(), agent["id"].as_str()) else {
        return Ok(None);
    };
    if owner.is_empty() || agent["userId"].as_str() != Some(owner) {
        return Ok(None);
    }
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1)",
        [message_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    let Some(session) = profile_chat_in_transaction(tx, owner, agent_id, None)? else {
        return Ok(None);
    };
    if session.id == source.id
        || session.shared_with_project
        || !session
            .metadata
            .as_deref()
            .and_then(|m| serde_json::from_str::<Value>(m).ok())
            .is_some_and(|m| m["chatPersonaAgentId"] == agent_id && m.get("teamWork").is_none())
        || tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE session_id=?1)",
            [&session.id],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(None);
    }
    let mut persona = json!({"sourceThreadId":thread});
    for key in ["id", "name", "avatar", "role", "providerId", "model"] {
        if let Some(value) = agent.get(key) {
            persona[key] = value.clone();
        }
    }
    tx.execute(
        "INSERT INTO messages(id,session_id,role,content,persona,created_at) VALUES(?1,?2,'assistant',?3,?4,?5)",
        params![message_id, session.id, body, persona.to_string(), chrono_now()],
    )?;
    crate::runtime::chat_projection::register_briefing(tx, &session.id, message_id)?;
    let sessions = SessionService::new(tx);
    sessions.touch(&session.id)?;
    let Some(session) = sessions.get(&session.id, Some(owner))? else {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    };
    Ok(Some(ProfileChatReply {
        session,
        event: json!({"type":"invited_reply","id":message_id,"content":body,"persona":persona}),
    }))
}

impl ProfileChatReply {
    pub(crate) fn publish(self, chat: &ChatRoutes) {
        let Some(owner) = self.session.user_id.as_deref() else {
            return;
        };
        chat.events
            .publish_invited_reply(&self.session.id, owner, self.event.to_string());
        if let Some(send) = &chat.session_events {
            send(
                owner,
                &self.session.id,
                "chat.updated",
                json!({"session":self.session,"projectId":self.session.project_id,"transcriptUpdated":true}),
            );
        }
    }
}

impl Delivery {
    fn publish(self, chat: &ChatRoutes, owner: &str) -> Value {
        if let Some(reply) = self.reply {
            reply.publish(chat);
        }
        if let (Some(notification), Some(send)) = (self.notification, &chat.user_notification) {
            send(owner, notification);
        }
        self.result
    }
}

impl TeamTools {
    pub(crate) async fn notify(&self, input: Value, ctx: &ToolExecutionContext) -> Value {
        let Some(chat) = self.chat.get().and_then(Weak::upgrade) else {
            return failed(UNAVAILABLE);
        };
        let context = ctx.clone();
        match self
            .db
            .run(move |db| Ok(deliver(db, &input, &context)?))
            .await
        {
            Ok(delivery) => {
                let _guard = self.gateway.enter();
                delivery.publish(&chat, &ctx.user_id)
            }
            Err(_) => failed(UNAVAILABLE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{fixture, solo};
    use super::*;

    fn worker() -> (Connection, ToolExecutionContext) {
        let (db, ctx) = fixture();
        solo(&db);
        db.execute("UPDATE persona_agents SET data=json_set(data,'$.allowedTools',json('[]')) WHERE id='solo'",[]).unwrap();
        db.execute("INSERT INTO agent_threads(id,user_id,session_id,persona_agent_id,title,provider_id,status,created_at,updated_at) VALUES('t','owner',?1,'solo','Thread','jait','running','now','now')",[&ctx.session_id]).unwrap();
        db.execute("INSERT INTO agent_thread_activities(id,thread_id,kind,summary,payload,created_at) VALUES('a','t','message','first',json_object('role','user'),'start')",[]).unwrap();
        (db, ctx)
    }

    #[test]
    fn owner_only_completion_and_retry_share_message_and_read_receipt() {
        let (db, mut ctx) = worker();
        let first = deliver(
            &db,
            &json!({"message":"  The draft is ready.  ","completion":true}),
            &ctx,
        )
        .unwrap();
        let id = "thread-complete:t:start";
        assert_eq!(first.result["data"]["id"], id, "{}", first.result);
        let ProfileChatReply {
            session,
            event: reply,
        } = first.reply.unwrap();
        assert_ne!(session.id, ctx.session_id);
        assert_eq!(reply["persona"]["sourceThreadId"], "t");
        assert_eq!(reply["content"], "The draft is ready.");
        let notification = first.notification.unwrap();
        assert_eq!(notification["title"], "Solo");
        assert_eq!(notification["body"], reply["content"]);
        assert_eq!(notification["link"], link(&session.id));
        assert_eq!(
            notification_delivery::visible(&db, "owner").unwrap().len(),
            1
        );
        assert!(
            notification_delivery::visible(&db, "other")
                .unwrap()
                .is_empty()
        );
        assert!(notification_delivery::read(&db, "owner", id).unwrap());
        ctx.action_id = "retry".into();
        let duplicate =
            deliver(&db, &json!({"message":"Changed","completion":true}), &ctx).unwrap();
        assert_eq!(duplicate.result["data"], first.result["data"]);
        assert!(duplicate.reply.is_none() && duplicate.notification.is_none());
        assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE session_id=?1 AND content='The draft is ready.'",[&session.id],|r|r.get::<_,i64>(0)).unwrap(),1);
        ctx.session_id = session.id;
        let here = deliver(&db, &json!({"message":"Here"}), &ctx).unwrap();
        assert_eq!(here.result["ok"], true);
        assert!(here.reply.is_none() && here.notification.is_none());
    }

    #[test]
    fn only_a_direct_profile_chat_gets_the_current_conversation_link() {
        let (db, mut ctx) = fixture();
        solo(&db);
        let work = json!({"teamWork": {
            "roomId": "room",
            "agentId": "solo",
            "deliveryId": "legacy-delivery",
            "messageId": "original-message"
        }});
        db.execute(
            "UPDATE sessions SET metadata=?1 WHERE id=?2",
            params![work.to_string(), &ctx.session_id],
        )
        .unwrap();
        assert!(
            with_service(&db, |service| {
                service
                    .profile_for_session("owner", &ctx.session_id)
                    .is_some()
            })
            .unwrap()
        );
        let input = json!({"message": "The report is ready."});
        let unlinked = deliver(&db, &input, &ctx).unwrap();
        assert_eq!(unlinked.result, error(REQUIRED).result);
        assert!(unlinked.reply.is_none() && unlinked.notification.is_none());

        let direct = profile_chat_in_transaction(&db, "owner", "solo", None)
            .unwrap()
            .unwrap();
        ctx.session_id = direct.id;
        let current = deliver(&db, &input, &ctx).unwrap();
        assert_eq!(current.result["ok"], true);
        assert_eq!(
            current.result["data"]["destinationLinks"][0]["href"],
            link(&ctx.session_id)
        );
        assert!(current.reply.is_none() && current.notification.is_none());
        assert!(
            notification_delivery::visible(&db, "owner")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn retry_queues_the_receipt_for_a_previously_saved_reply() {
        let (db, ctx) = worker();
        let session = profile_chat_in_transaction(&db, "owner", "solo", None)
            .unwrap()
            .unwrap();
        let id = "thread-complete:t:start";
        let message = format!("thread-briefing:{id}");
        db.execute(
            "INSERT INTO messages(id,session_id,role,content,persona,created_at)
             VALUES(?1,?2,'assistant','Saved reply',?3,'now')",
            params![
                message,
                session.id,
                json!({"id":"solo","sourceThreadId":"t"}).to_string()
            ],
        )
        .unwrap();

        let input = json!({"message":"Retry body","completion":true});
        let first = deliver(&db, &input, &ctx).unwrap();
        assert_eq!(first.result["data"]["id"], id);
        assert!(first.reply.is_none());
        assert_eq!(first.notification.unwrap()["body"], "Saved reply");
        let next = deliver(&db, &input, &ctx).unwrap();
        assert_eq!(next.result["data"], first.result["data"]);
        assert!(next.reply.is_none() && next.notification.is_none());
        assert_eq!(
            notification_delivery::visible(&db, "owner").unwrap().len(),
            1
        );
        assert!(
            notification_delivery::visible(&db, "other")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn user_notification_respects_inherited_handoff_tool_scope() {
        let (db, ctx) = worker();
        db.execute_batch(
            "INSERT INTO team_room_messages (id, room_id, client_key, data)
             VALUES ('first-handoff','room','first','{}'), ('second-handoff','room','second','{}');
             INSERT INTO team_room_deliveries (id, room_id, message_id, agent_id, session_id, status)
             VALUES ('first-handoff','room','first-handoff','solo','t','completed'),
                    ('second-handoff','room','second-handoff','solo','t','running');",
        )
        .unwrap();
        let earlier = team_handoff_authority::ThreadHandoff::relay(
            false,
            Some(vec!["file.read".to_owned()]),
            &ctx.session_id,
            None,
        );
        earlier
            .store(&db, "owner", "room", "first-handoff")
            .unwrap();
        let later = team_handoff_authority::ThreadHandoff::relay(
            false,
            Some(vec!["user.notify".to_owned()]),
            &ctx.session_id,
            None,
        );
        later.store(&db, "owner", "room", "second-handoff").unwrap();

        let result = deliver(&db, &json!({"message":"Local fixture"}), &ctx).unwrap();
        assert_eq!(result.result["ok"], false);
        assert_eq!(result.result["message"], UNAVAILABLE);
        assert!(result.reply.is_none() && result.notification.is_none());
        assert!(
            notification_delivery::visible(&db, "owner")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM sessions", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn user_notification_checks_owner_and_rolls_back_rejected_message() {
        let (db, mut ctx) = worker();
        let input = json!({"message":"Update"});
        ctx.user_id = "other".into();
        assert_eq!(deliver(&db, &input, &ctx).unwrap().result["ok"], false);
        ctx.user_id = "owner".into();
        assert_eq!(
            deliver(&db, &json!({"message":"😃".repeat(401)}), &ctx)
                .unwrap()
                .result["ok"],
            false
        );
        db.execute_batch("CREATE TRIGGER reject_briefing BEFORE INSERT ON messages BEGIN SELECT RAISE(FAIL,'fixture'); END").unwrap();
        assert!(deliver(&db, &input, &ctx).is_err());
        assert!(
            notification_delivery::visible(&db, "owner")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        ctx.cancellation.cancel();
        assert_eq!(deliver(&db, &input, &ctx).unwrap().result["ok"], false);
    }
}
