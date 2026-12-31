//! An owner notification is a persisted profile-chat message. Both the chat
//! briefing and the inbox receipt commit before any WebSocket or push event.
use super::super::{chrono_now, existing_profile_chat, with_service};
use super::{TeamTools, failed};
use crate::{
    routes::{chat::ChatRoutes, threads},
    security::consent_executor::ToolExecutionContext,
    services::{
        agent_control::AgentControlService,
        notification_delivery,
        sessions::{SessionRecord, SessionService},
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
    json!({"name":"user.notify","tier":"core","category":"gateway","source":"builtin","risk":"low","defaultConsentLevel":"none",
    "description":format!("{} This interrupts the user on their devices and posts in your direct chat. Assume they know nothing about your current work. If they cannot tell what happened and why it matters without opening the thread, rewrite before sending. Reply normally in direct chat. Use user.ask when you need an answer.", crate::services::team_chat::thread_notification_rule()),
    "parameters":{"type":"object","required":["message"],"additionalProperties":false,"properties":{
        "title":{"type":"string","maxLength":100,"description":"Optional fallback title when the agent has no display name."},
        "message":{"type":"string","minLength":1,"maxLength":800,"description":"Write one short, lock-screen-safe sentence about the result or blocker. Add a second only if the user needs to act. Skip greetings and apologies. Keep IDs, paths and logs in the thread."},
        "completion":{"type":"boolean","description":"Mark this as the final result of a running agent thread. Retries within the same run reuse the same message in the agent's direct chat instead of duplicating it."}
    }}})
}

#[derive(Default)]
struct Delivery {
    result: Value,
    notification: Option<Value>,
    reply: Option<(SessionRecord, Value)>,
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

// Check the binding on retries too. A message's original stored persona
// does not prove that the destination still belongs to the same agent.
fn private_chat(
    tx: &Transaction<'_>,
    session: &SessionRecord,
    source: &SessionRecord,
    agent_id: &str,
) -> Result<bool> {
    Ok(session.id != source.id
        && !session.shared_with_project
        && session
            .metadata
            .as_deref()
            .and_then(|data| serde_json::from_str::<Value>(data).ok())
            .is_some_and(|m| m["chatPersonaAgentId"] == agent_id && m.get("teamWork").is_none())
        && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_threads WHERE session_id=?1)",
            [&session.id],
            |r| r.get::<_, bool>(0),
        )?)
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
        if persona["id"] != *agent_id
            || persona["sourceThreadId"] != *thread
            || !private_chat(&tx, &session, &source, agent_id)?
        {
            return Ok(error(UNAVAILABLE));
        }
        (session, content)
    } else {
        let Some(session) = existing_profile_chat(&tx, owner, agent_id)? else {
            // No direct conversation exists. Keep the notification on the worker.
            let encoded: String = url::form_urlencoded::byte_serialize(thread.as_bytes()).collect();
            let href = format!("/threads?threadId={encoded}");
            notification["id"] = json!(id);
            notification["threadId"] = json!(thread);
            notification["title"] = json!(header);
            notification["body"] = json!(body);
            notification["link"] = json!(href);
            let published = notification_delivery::publish(&tx, owner, &id, &notification)?;
            if ctx.cancellation.is_cancelled() {
                return Ok(error("Cancelled"));
            }
            tx.commit()?;
            return Ok(Delivery {
                result: json!({"ok":true,"message":if published {"Thread notification queued."} else {"Thread notification already queued."},
                    "data":{"id":id,"destinationLinks":[{"href":href,"label":"Open thread"}]}}),
                notification: published.then_some(notification),
                reply: None,
            });
        };
        if !private_chat(&tx, &session, &source, agent_id)? {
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

impl Delivery {
    fn publish(self, chat: &ChatRoutes, owner: &str) -> Value {
        if let Some((session, reply)) = self.reply {
            chat.events
                .publish_invited_reply(&session.id, owner, reply.to_string());
            if let Some(send) = &chat.session_events {
                send(
                    owner,
                    &session.id,
                    "chat.updated",
                    json!({"session":session,"projectId":session.project_id,"transcriptUpdated":true}),
                );
            }
        }
        if let (Some(notification), Some(send)) = (self.notification, &chat.thread_completion) {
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
        let (db, ctx) = worker_without_chat();
        super::super::super::profile_chat(&db, "owner", "solo")
            .unwrap()
            .unwrap();
        (db, ctx)
    }

    #[test]
    fn notification_without_chat_stays_on_thread() {
        let (db, ctx) = worker_without_chat();
        let item = deliver(&db, &json!({"message":"Ready"}), &ctx).unwrap();
        assert_eq!(item.notification.unwrap()["link"], "/threads?threadId=t");
        assert!(item.reply.is_none());
        assert_eq!(
            db.query_row("SELECT count(*) FROM sessions", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    fn worker_without_chat() -> (Connection, ToolExecutionContext) {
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
        let (session, reply) = first.reply.unwrap();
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
            2
        );
        ctx.cancellation.cancel();
        assert_eq!(deliver(&db, &input, &ctx).unwrap().result["ok"], false);
    }
    #[cfg_attr(
        not(feature = "reference-tests"),
        ignore = "manual TypeScript comparison"
    )]
    #[test]
    fn notification_text_results_and_private_delivery_match_the_live_tool() {
        let output=std::process::Command::new("node").current_dir(env!("CARGO_MANIFEST_DIR"))
            .args(["--import","tsx","--input-type=module","-e",r###"import {createUserNotifyTool, threadCompletionNotificationId} from '../gateway/src/tools/user-notify-tool.ts';
import {notificationAgentContext} from '../shared/src/notifications.ts';
const published=[];
let delivery;
const tool=createUserNotifyTool({
    destination:()=>({link:'/threads?threadId=t',threadId:'t',completionId:threadCompletionNotificationId('t','start'),agent:{id:'solo',name:'Solo',avatar:'Nova'}}),
    deliverToChat:(u,a,id,content)=>delivery??={sessionId:'target',content},
    publish:(_,n)=>{if (published.length) return false;published.push(n);return true;}
});
const context={userId:'owner',sessionId:'run',actionId:'action',projectRoot:'/'};
const replies=[];
for (const opts of [{message:'\uFEFF The draft is ready.  ',completion:true},{message:'Changed',completion:true},{message:' '},{message:'😃'.repeat(401)},{title:'a'.repeat(101),message:'done'}]){
    replies.push(await tool.execute(opts,context));
}
const identities=[{}, {id:'  agent:\u0000'+'a'.repeat(120)+'  ', name:'\uFEFF Mia\n\t Baker ',role:'  \u0085  ',avatar:'星'},
 {id:'a\u007fb', name:'n'.repeat(64),role:'r'.repeat(65),avatar:false},{id:'\uFEFF\t',name:'\u0000',role:'👋'.repeat(31)+'abc'}];
const labels=identities.map(agent=>({agent,expected:notificationAgentContext(agent)}));
console.log(JSON.stringify({labels,replies,published,description:tool.description,parameters:tool.parameters.properties}));"###])
            .output().expect("TypeScript notification reference");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        let card = definition();
        assert_eq!(card["description"], expected["description"]);
        // Rust intentionally gives shorter lock-screen guidance than the retired tool.
        assert_eq!(
            card["parameters"]["properties"]["message"]["description"],
            "Write one short, lock-screen-safe sentence about the result or blocker. Add a second only if the user needs to act. Skip greetings and apologies. Keep IDs, paths and logs in the thread."
        );
        for key in ["title", "completion"] {
            assert_eq!(
                card["parameters"]["properties"][key]["description"],
                expected["parameters"][key]["description"]
            );
        }
        let (db, ctx) = worker();
        let mut published = vec![];
        let mut replies = vec![];
        for input in [
            json!({"message":"\u{feff} The draft is ready.  ","completion":true}),
            json!({"message":"Changed","completion":true}),
            json!({"message":" "}),
            json!({"message":"😃".repeat(401)}),
            json!({"title":"a".repeat(101),"message":"done"}),
        ] {
            let item = deliver(&db, &input, &ctx).unwrap();
            let mut result = item.result;
            if result["ok"] == true {
                let link = &mut result["data"]["destinationLinks"][0]["href"];
                let session = link
                    .as_str()
                    .unwrap()
                    .strip_prefix("/chat?sessionId=")
                    .unwrap();
                assert_ne!(session, ctx.session_id);
                assert!(
                    SessionService::new(&db)
                        .get(session, Some("owner"))
                        .unwrap()
                        .is_some()
                );
                assert!(
                    SessionService::new(&db)
                        .get(session, Some("other"))
                        .unwrap()
                        .is_none()
                );
                if let Some(mut notice) = item.notification {
                    assert_eq!(&notice["link"], &*link);
                    notice["link"] = json!("/chat?sessionId=target");
                    published.push(notice);
                }
                *link = json!("/chat?sessionId=target");
            }
            replies.push(result);
        }
        assert_eq!(json!(replies), expected["replies"]);
        assert_eq!(json!(published), expected["published"]);
        for case in expected["labels"].as_array().unwrap() {
            let mut context = json!({});
            threads::set_notification_agent(&mut context, &case["agent"]);
            assert_eq!(context, case["expected"]);
        }
    }

    #[test]
    fn retries_require_the_current_scope_and_the_same_private_recipient() {
        for edit in [
            "UPDATE persona_agents SET data=json_set(data,'$.allowedTools',json('[\"file.read\"]')) WHERE id='solo'",
            "UPDATE persona_agents SET data=json_set(data,'$.paused',json('true')) WHERE id='solo'",
            "UPDATE sessions SET metadata=json_object('chatPersonaAgentId','worker') WHERE id=(SELECT session_id FROM messages WHERE id LIKE 'thread-briefing:%')",
            "UPDATE sessions SET metadata=json_set(metadata,'$.teamWork',json('{}')) WHERE id=(SELECT session_id FROM messages WHERE id LIKE 'thread-briefing:%')",
        ] {
            let (db, ctx) = worker();
            let first = deliver(
                &db,
                &json!({"message":"Owner only","completion":true}),
                &ctx,
            )
            .unwrap();
            let id = first.notification.unwrap()["id"]
                .as_str()
                .unwrap()
                .to_owned();
            assert!(notification_delivery::read(&db, "owner", &id).unwrap());
            assert_eq!(db.execute(edit, []).unwrap(), 1);
            let retry =
                deliver(&db, &json!({"message":"Changed","completion":true}), &ctx).unwrap();
            assert_eq!(retry.result["ok"], false, "{edit}");
            assert!(retry.notification.is_none() && retry.reply.is_none());
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM messages WHERE id LIKE 'thread-briefing:%'",
                    [],
                    |r| r.get::<_, i64>(0)
                )
                .unwrap(),
                1
            );
        }
    }
}
