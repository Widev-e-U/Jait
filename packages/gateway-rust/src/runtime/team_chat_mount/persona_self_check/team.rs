use super::{
    Dispatch, INTERVAL, Snapshot, SqlDirectory, SqlSessions, SqlStore, TITLE, TeamChatService,
};
use crate::services::team_chat::{PostInput, TeamSender};
use rusqlite::{OptionalExtension, Result, Transaction, params};
use serde_json::json;

const TASK: &str = "You identified an actionable next step on your existing work. Review your assigned milestones and prior work. Continue only the next step you already have authority to take. If the context has changed or the same blocker still applies, stop without repeating a status update.";

impl Snapshot {
    pub(super) fn queue_team(
        &self,
        tx: &Transaction<'_>,
        room: &str,
        now_ms: i64,
        workspace: Option<&str>,
    ) -> Result<Option<Dispatch>> {
        let key = format!(
            "persona-self-check:{}:{}",
            self.agent,
            now_ms.div_euclid(INTERVAL.as_millis() as i64)
        );
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM team_room_messages WHERE room_id=?1 AND client_key=?2)",
            [room, &key],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
        let Some(chat) = super::super::profile_chat_in(tx, &self.owner, &self.agent)? else {
            return Ok(None);
        };
        let tools = crate::services::team_handoff_authority::profile_tools(&self.profile)
            .unwrap_or_default();
        // The snapshot already excluded live, queued and recovering work. Never revive a stopped thread.
        let target:Option<String>=tx.query_row("SELECT t.id FROM team_room_deliveries d JOIN agent_threads t ON t.id=d.session_id
            WHERE d.room_id=?1 AND d.agent_id=?2 AND t.persona_agent_id=?2 AND t.user_id=?3
            AND t.working_directory IS ?5 AND (t.session_id IS NULL OR EXISTS (SELECT 1 FROM sessions s WHERE s.id=t.session_id AND s.user_id=?3 AND s.status='active' AND json_extract(s.metadata,'$.selfCheckThreadId')=t.id)) AND t.runtime_mode='supervised' AND t.status NOT IN ('running','interrupted') AND (?4 OR t.provider_id='jait')
            ORDER BY (t.status='error'),d.rowid DESC LIMIT 1",params![room,self.agent,self.owner,tools.is_empty(),workspace],|r|r.get(0)).optional()?;
        let mut store = SqlStore(tx);
        let sessions = SqlSessions(tx);
        let directory = SqlDirectory(tx);
        let mut writer = SqlDirectory(tx);
        let resolve = |_: &str, _: &crate::services::team_chat::PersonaAgentProfile| {
            workspace.map(str::to_owned)
        };
        let mut team = TeamChatService::new(&mut store, &sessions, &directory, &mut writer);
        team.set_workspace_for_agent(&resolve);
        let Ok(post) = team.post(
            &self.owner,
            room,
            PostInput {
                sender: TeamSender {
                    kind: "system".into(),
                    id: "persona-self-check".into(),
                    name: TITLE.into(),
                    avatar: None,
                    source_session_id: Some(chat.id.clone()),
                    source_thread_id: None,
                },
                content: TASK.into(),
                recipient_ids: Some(vec![self.agent.clone()]),
                kind: Some("assignment".into()),
                client_key: key,
                target_session_id: target,
                attachments: None,
                routing_decision: None,
                parent_message_id: None,
                work_session_id: None,
                work_thread_id: None,
            },
        ) else {
            return Ok(None);
        };
        // Authority stays in storage only. The public TeamRoomMessage omits this field.
        let authority = json!({"runtimeMode":"supervised","allowedTools":(!tools.is_empty()).then_some(tools),"consentSessionId":chat.id,"selfCheck":true});
        if tx.execute("UPDATE team_room_messages SET data=json_set(data,'$.handoffAuthority',json(?3)) WHERE room_id=?1 AND id=?2",params![room,post.id,authority.to_string()])? != 1 {return Err(rusqlite::Error::QueryReturnedNoRows)}
        let (id,delivery)=tx.query_row("SELECT t.id,d.id FROM team_room_deliveries d JOIN agent_threads t ON t.id=d.session_id JOIN team_rooms r ON r.id=d.room_id
            WHERE d.room_id=?1 AND d.message_id=?2 AND d.agent_id=?3 AND t.persona_agent_id=?3 AND t.user_id=?4 AND r.user_id=?4 AND t.runtime_mode='supervised' AND d.status='queued'",params![room,post.id,self.agent,self.owner],|r|Ok((r.get(0)?,r.get(1)?)))?;
        Ok(Some(Dispatch::Team {
            id,
            delivery,
            message: TASK.into(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::team_handoff_authority::for_thread;
    #[test]
    fn persona_self_check_team_rolls_back_partial_delivery_and_persists_consent() {
        let mut db = super::super::tests::fixture();
        db.execute_batch(r#"UPDATE persona_agents SET data=json_set(data,'$.allowedTools',json('["todo","file.read"]'));
            INSERT INTO team_rooms VALUES('room','owner','james','{"id":"room","rootAgentId":"james","name":"Review"}');
            INSERT INTO agent_threads(id,user_id,persona_agent_id,title,provider_id,status,created_at,updated_at) VALUES('stopped','owner','james','Review','jait','interrupted','old','old');
            CREATE TRIGGER reject_delivery BEFORE INSERT ON team_room_deliveries BEGIN SELECT RAISE(ABORT,'delivery'); END;"#).unwrap();
        let read = |db: &rusqlite::Connection| {
            super::super::snapshot(db, "owner", "james", false, 0).unwrap()
        };
        let before = read(&db).unwrap();
        assert!(before.admit(&mut db, "work", false, 0, None).is_err());
        assert_eq!(read(&db).as_ref(), Some(&before));
        db.execute_batch("DROP TRIGGER reject_delivery").unwrap();
        let Some(Dispatch::Team { id, delivery, .. }) =
            before.admit(&mut db, "work", false, 0, None).unwrap()
        else {
            panic!("expected a team assignment")
        };
        assert_ne!(id, "stopped");
        assert!(read(&db).is_none());
        assert_eq!(
            db.query_row(
                "SELECT status FROM team_room_deliveries WHERE id=?1",
                [delivery],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "running"
        );
        let scope = for_thread(&db, "owner", &id).unwrap().unwrap();
        assert!(scope.requires_supervision());
        let chat: String = db
            .query_row(
                "SELECT json_extract(data,'$.chatSessionId') FROM persona_agents WHERE id='james'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_ne!(chat, "chat");
        assert_eq!(scope.consent_session_id, chat);
        assert_eq!(
            scope.allowed_tools.unwrap(),
            [
                "todo",
                "file.read",
                "team.chat",
                "tools.search",
                "jait.catalog"
            ]
        );
        assert!(for_thread(&db, "foreign", &id).unwrap().is_none());
        let status = || {
            db.query_row(
                "SELECT status FROM team_room_deliveries WHERE session_id=?1",
                [&id],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        };
        super::super::live::finish(&db, "foreign", &id, "completed", None).unwrap();
        assert_eq!(status(), "running");
        super::super::live::finish(&db, "owner", &id, "interrupted", None).unwrap();
        super::super::live::finish(&db, "owner", &id, "completed", None).unwrap();
        assert_eq!(status(), "interrupted");
    }
}
