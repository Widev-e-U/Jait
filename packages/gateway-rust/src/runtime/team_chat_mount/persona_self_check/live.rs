//! Run against the same settings, admission and cancellation state as interactive turns.
use super::{Dispatch, Snapshot, TITLE, decision::DecisionContext, snapshot, sweep::Sweep};
use crate::{
    routes::chat::ChatRoutes,
    runtime::chat_settings::SettingsChatFactory,
    security::http_auth::AuthUser,
    services::{
        jait_llm::JaitLlmConfig,
        jait_models::JaitBackend,
        repositories::RepositoryService,
        sessions::{CreateSession, SessionService},
        system_one::{Cancellation, HttpDecisionTransport, SystemOne},
        users::UserService,
    },
};
use rusqlite::{Connection, Result, params};
use serde_json::json;
use std::sync::Arc;

impl Snapshot {
    fn busy(&self, chat: &ChatRoutes) -> bool {
        chat.persona_active(&self.owner, &self.agent)
            || self.profile["chatSessionId"].as_str().is_some_and(|id| {
                chat.turn_active(id)
                    || chat
                        .consent
                        .as_ref()
                        .is_some_and(|c| !c.list_pending(Some(id)).is_empty())
            })
    }
    fn workspace(&self, db: &Connection) -> Result<Option<String>> {
        let repos = RepositoryService::new(db).list(Some(&self.owner))?;
        Ok(self.profile["repositoryIds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
            .find_map(|id| {
                repos
                    .iter()
                    .find(|r| r.id == id && r.user_id.as_deref() == Some(&self.owner))
                    .map(|r| r.local_path.clone())
            }))
    }
}

// A thread must not borrow the saved agent's direct (potentially full-access) chat.
pub(super) fn bind(
    db: &Connection,
    owner: &str,
    agent: &str,
    id: &str,
    root: Option<&str>,
) -> Result<()> {
    let existing:Option<String>=db.query_row("SELECT session_id FROM agent_threads WHERE user_id=?1 AND id=?2 AND persona_agent_id=?3 AND runtime_mode='supervised' AND working_directory IS ?4",params![owner,id,agent,root],|r|r.get(0))?;
    if let Some(session) = existing {
        if db.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1 AND user_id=?2 AND status='active' AND project_path IS ?3 AND json_extract(metadata,'$.selfCheckThreadId')=?4)",params![session,owner,root,id],|r|r.get::<_,bool>(0))? {return Ok(())}
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    let session = SessionService::new(db).create_with_runtime_mode(
        CreateSession {
            user_id: Some(owner.into()),
            name: Some(TITLE.into()),
            project_path: root.map(str::to_owned),
            metadata: Some(
                [("selfCheckThreadId".into(), json!(id))]
                    .into_iter()
                    .collect(),
            ),
            ..Default::default()
        },
        Some("supervised"),
    )?;
    if db.execute(
        "UPDATE agent_threads SET session_id=?1 WHERE id=?2 AND user_id=?3 AND session_id IS NULL",
        params![session.id, id, owner],
    )? != 1
    {
        return Err(rusqlite::Error::QueryReturnedNoRows);
    }
    Ok(())
}

pub(crate) async fn run(chat: Arc<ChatRoutes>, factory: Arc<SettingsChatFactory>, sweep: Sweep) {
    let Ok(transport) = HttpDecisionTransport::new(1 << 20) else {
        return;
    };
    let engine = Arc::new(SystemOne::new(Arc::new(transport)));
    sweep
        .run(chat.auth.worker(), move |owner, agent, signal| {
            check(
                chat.clone(),
                factory.clone(),
                engine.clone(),
                owner,
                agent,
                signal,
            )
        })
        .await;
}
async fn check(
    chat: Arc<ChatRoutes>,
    factory: Arc<SettingsChatFactory>,
    engine: Arc<SystemOne>,
    owner: String,
    agent: String,
    signal: Cancellation,
) {
    let db = chat.auth.worker();
    let Ok(Some((before, user, settings))) = db
        .run_mut(move |db| {
            let tx = db.transaction()?;
            let Some(before) = snapshot(
                &tx,
                &owner,
                &agent,
                false,
                chrono::Utc::now().timestamp_millis(),
            )?
            else {
                return Ok(None);
            };
            let users = UserService::new(&tx);
            let Some(user) = users.find_by_id(&owner)? else {
                return Ok(None);
            };
            let settings = users.get_settings(&owner)?;
            Ok(Some((
                before,
                AuthUser {
                    id: user.id,
                    username: user.username,
                },
                settings,
            )))
        })
        .await
    else {
        return;
    };
    if signal.is_aborted() || before.busy(&chat) {
        return;
    }
    let decision = DecisionContext {
        engine: &engine,
        keys: &settings.api_keys.into_iter().collect(),
        config: &JaitLlmConfig::from_environment(),
        backend: JaitBackend::parse(&settings.jait_backend),
    };
    let Ok(answer) = decision
        .decide(&before, &signal, |q| factory.ask_self_check(q))
        .await
    else {
        return;
    };
    if before.action(Some(&before), &answer).is_none() {
        return;
    }
    let guard = chat.clone();
    let stop = signal.clone();
    let Ok(Some(work)) = db
        .run_mut(move |db| {
            if stop.is_aborted() || before.busy(&guard) {
                return Ok(None);
            }
            let root = before.workspace(db)?;
            Ok(before.admit(
                db,
                &answer,
                false,
                chrono::Utc::now().timestamp_millis(),
                root.as_deref(),
            )?)
        })
        .await
    else {
        return;
    };
    let (id, message, delivery) = match work {
        Dispatch::Thread { id, message } => (id, message, None),
        Dispatch::Team {
            id,
            message,
            delivery,
        } => (id, message, Some(delivery)),
    };
    let owner = user.id.clone();
    if !signal.is_aborted() && chat.start_self_check(user, id.clone(), message).await {
        return;
    }
    let reason = if signal.is_aborted() {
        "Agent self-check stopped."
    } else {
        "Could not start agent self-check."
    };
    let _=db.run_mut(move|db|{
        let tx=db.transaction()?;
        tx.execute("UPDATE agent_threads SET status='error',error=?3,updated_at=?4 WHERE user_id=?1 AND id=?2 AND status='idle'",params![owner,id,reason,super::super::chrono_now()])?;
        if let Some(delivery)=delivery {
            tx.execute("UPDATE team_room_deliveries SET status='failed',error=?3 WHERE id=?1 AND session_id=?2 AND status='running' AND EXISTS(SELECT 1 FROM agent_threads WHERE id=?2 AND user_id=?4 AND status!='running')",params![delivery,id,reason,owner])?;
        }
        tx.commit()?;Ok(())
    }).await;
}

pub(crate) fn finish(
    db: &Connection,
    owner: &str,
    id: &str,
    status: &str,
    error: Option<&str>,
) -> Result<()> {
    let target = match status {
        "completed" => "completed",
        "interrupted" => "interrupted",
        _ => "failed",
    };
    db.execute("UPDATE team_room_deliveries AS d SET status=?3,error=?4 WHERE d.session_id=?1 AND d.status='running' AND EXISTS (SELECT 1 FROM team_room_messages m JOIN team_rooms r ON r.id=m.room_id WHERE m.id=d.message_id AND r.id=d.room_id AND r.user_id=?2 AND json_valid(m.data) AND json_extract(m.data,'$.handoffAuthority.selfCheck')=1)",params![id,owner,target,error])?;
    Ok(())
}

/// Repair a crash after the assignment commits but before the provider starts.
/// Running turns and pending retries belong to the normal recovery worker.
pub(crate) fn recover_unstarted(db: &mut Connection, now: &str) -> Result<()> {
    let tx = db.transaction()?;
    let reason = "Agent self-check interrupted before startup.";
    let mut stmt=tx.prepare("SELECT t.user_id,t.id FROM agent_threads t JOIN sessions s ON s.id=t.session_id AND s.user_id=t.user_id WHERE t.runtime_mode='supervised' AND t.status!='running' AND json_valid(s.metadata) AND json_extract(s.metadata,'$.selfCheckThreadId')=t.id AND NOT EXISTS(SELECT 1 FROM thread_recovery q WHERE q.thread_id=t.id AND q.pending=1) AND (t.status='idle' OR EXISTS(SELECT 1 FROM team_room_deliveries d WHERE d.session_id=t.id AND d.status='running'))")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>>>()?;
    drop(stmt);
    for (owner, id) in rows {
        tx.execute("UPDATE agent_threads SET status='error',error=?3,updated_at=?4 WHERE user_id=?1 AND id=?2 AND status='idle'",params![owner,id,reason,now])?;
        finish(&tx, &owner, &id, "error", Some(reason))?;
    }
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn persona_self_check_recovers_only_unstarted_bound_work() {
        let mut db = super::super::tests::fixture();
        let before = snapshot(&db, "owner", "james", false, 0).unwrap().unwrap();
        let Some(Dispatch::Thread { id, .. }) =
            before.admit(&mut db, "update", false, 0, None).unwrap()
        else {
            panic!()
        };
        let status = |db: &Connection| {
            db.query_row("SELECT t.status FROM agent_threads t JOIN sessions s ON s.id=t.session_id AND s.user_id=t.user_id WHERE t.id=?1 AND s.status='active' AND s.id!='chat'",[&id],|r|r.get::<_,String>(0)).unwrap()
        };
        assert_eq!(status(&db), "idle");
        db.execute("UPDATE agent_threads SET status='running'", [])
            .unwrap();
        recover_unstarted(&mut db, "later").unwrap();
        assert_eq!(status(&db), "running");
        db.execute("UPDATE agent_threads SET status='idle'", [])
            .unwrap();
        recover_unstarted(&mut db, "later").unwrap();
        assert_eq!(status(&db), "error");
    }
}
