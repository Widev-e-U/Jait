use crate::services::sessions::{SessionRecord, SessionService};
use rusqlite::{Connection, Transaction, TransactionBehavior};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Restart {
    Unavailable,
    NotFound,
    NotUser,
    Changed,
    Done,
}

pub(super) struct Selection {
    pub message_id: String,
    pub from_end: i64,
    pub index: i64,
    pub expected: Option<String>,
}

pub(super) fn truncate(
    db: &Connection,
    admitted: &SessionRecord,
    selection: Selection,
) -> rusqlite::Result<Restart> {
    let Selection {
        message_id,
        from_end,
        index,
        expected,
    } = selection;
    let target_session = &admitted.id;

    // Cancellation can await a running turn. Acquire write access only afterwards.
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let Some(owner) = admitted.user_id.as_deref().filter(|id| !id.is_empty()) else {
        return Ok(Restart::Unavailable);
    };
    let current = SessionService::new(&tx).get(target_session, Some(owner))?;
    if !current.is_some_and(|session| {
        session.status.as_deref() == Some("active")
            && session.project_id == admitted.project_id
            && session.project_path == admitted.project_path
    }) {
        return Ok(Restart::Unavailable);
    }
    let visible = {
        let mut statement = tx.prepare(
                "SELECT id, role, content FROM messages WHERE session_id = ?1 AND role != 'tool' ORDER BY created_at, id",
            )?;
        let visible: Vec<(String, String, String)> = statement
            .query_map([target_session], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                ))
            })?
            .collect::<Result<_, _>>()?;

        visible
    };
    let len = visible.len() as i64;
    let mut target = (0..visible.len())
        .find(|i| !message_id.is_empty() && format!("{target_session}-{i}") == message_id)
        .map(|i| i as i64)
        .unwrap_or(-1);
    if target == -1 && (0..len).contains(&from_end) {
        target = len - 1 - from_end;
    }
    if target == -1 && (0..len).contains(&index) {
        target = index;
    }
    if target == -1 {
        return Ok(Restart::NotFound);
    }
    if visible[target as usize].1 != "user" {
        match (0..target as usize).rev().find(|i| visible[*i].1 == "user") {
            Some(i) => target = i as i64,
            None => return Ok(Restart::NotUser),
        }
    }
    if let Some(expected) = &expected
        && &visible[target as usize].2 != expected
    {
        let best = (0..visible.len())
            .filter(|i| visible[*i].1 == "user" && &visible[*i].2 == expected)
            .min_by_key(|i| (*i as i64 - target).abs());
        match best {
            Some(i) => target = i as i64,
            None => return Ok(Restart::Changed),
        }
    }
    let target_id = &visible[target as usize].0;

    crate::runtime::chat_edit_history::record(
        &tx,
        target_session,
        target_id,
        &visible[target as usize].2,
    )?;

    let ordered_ids = || -> rusqlite::Result<Vec<String>> {
        tx.prepare_cached("SELECT id FROM messages WHERE session_id=?1 ORDER BY created_at,id")?
            .query_map([target_session], |row| row.get(0))?
            .collect()
    };
    let ids = ordered_ids()?;
    let Some(cut) = ids.iter().position(|id| id == target_id) else {
        return Ok(Restart::Changed);
    };
    {
        let mut delete = tx.prepare_cached("DELETE FROM messages WHERE session_id=?1 AND id=?2")?;
        for id in &ids[cut..] {
            let count = delete.execute([target_session, id])?;
            if count != 1 {
                return Err(rusqlite::Error::StatementChangedRows(count));
            }
        }
    }
    if ordered_ids()? != ids[..cut] {
        return Err(rusqlite::Error::InvalidQuery);
    }
    tx.commit()?;
    Ok(Restart::Done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    fn fixture() -> (Connection, SessionRecord) {
        let db = db::open_database(std::path::Path::new(":memory:")).unwrap();
        db::migrate_database(&db).unwrap();
        db.execute_batch("
            INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES
              ('owner','owner','fixture','1','1'),('other','other','fixture','1','1');
            INSERT INTO projects(id,user_id,title,root_path,node_id,created_at,last_active_at,status)
              VALUES ('project','owner','Fixture','/root','gateway','1','1','active');
            INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES
              ('chat','owner','1','1','active'),('unrelated','other','1','1','active');
            INSERT INTO messages(id,session_id,role,content,created_at) VALUES
              ('a','chat','user','first','1'),('b','chat','assistant','answer','2'),
              ('c','chat','user','second','3'),('d','chat','tool','result','4'),
              ('e','chat','assistant','response','5'),('f','unrelated','user','foreign','6');
        ").unwrap();
        let admitted = SessionService::new(&db)
            .get("chat", Some("owner"))
            .unwrap()
            .unwrap();
        (db, admitted)
    }

    fn ids(db: &Connection) -> Vec<String> {
        db.prepare("SELECT id FROM messages ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn index(db: &Connection) -> Vec<(String, String)> {
        db.prepare("SELECT message_id,body FROM messages_fts ORDER BY message_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn edit() -> Selection {
        Selection {
            message_id: "chat-3".into(),
            from_end: -1,
            index: -1,
            expected: Some("second".into()),
        }
    }

    #[test]
    fn chat_edit_rechecks_scope_before_selection() {
        for change in [
            "user_id='other'",
            "status='archived'",
            "status='deleted'",
            "project_id='project'",
            "project_path='/changed'",
        ] {
            let (db, admitted) = fixture();
            db.execute(&format!("UPDATE sessions SET {change} WHERE id='chat'"), [])
                .unwrap();
            let before = index(&db);
            assert_eq!(
                truncate(&db, &admitted, edit()).unwrap(),
                Restart::Unavailable,
                "{change}"
            );
            assert_eq!(ids(&db), ["a", "b", "c", "d", "e", "f"]);
            assert_eq!(index(&db), before);
        }
        let (db, admitted) = fixture();
        db.execute("DELETE FROM sessions WHERE id='chat'", [])
            .unwrap();
        assert_eq!(
            truncate(&db, &admitted, edit()).unwrap(),
            Restart::Unavailable
        );
    }

    #[test]
    fn chat_edit_rolls_back_partial_deletion_and_can_retry() {
        for action in [
            "SELECT RAISE(IGNORE);",
            "SELECT RAISE(ABORT,'fixture');",
            "DELETE FROM messages WHERE id='a';",
        ] {
            let (db, admitted) = fixture();
            let before = index(&db);
            assert!(
                before
                    .iter()
                    .any(|(id, text)| id == "c" && text == "second")
            );
            db.execute_batch(&format!("CREATE TRIGGER stop_edit BEFORE DELETE ON messages WHEN OLD.id='d' BEGIN {action} END;")).unwrap();
            assert!(truncate(&db, &admitted, edit()).is_err());
            assert_eq!(ids(&db), ["a", "b", "c", "d", "e", "f"]);
            assert_eq!(index(&db), before);
            db.execute_batch("DROP TRIGGER stop_edit").unwrap();
            assert_eq!(truncate(&db, &admitted, edit()).unwrap(), Restart::Done);
            assert_eq!(ids(&db), ["a", "b", "f"]);
            assert_eq!(
                index(&db),
                before
                    .into_iter()
                    .filter(|(id, _)| matches!(id.as_str(), "a" | "b" | "f"))
                    .collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn chat_edit_preserves_selection_and_reanchors_expected_text() {
        let (db, admitted) = fixture();
        assert_eq!(
            truncate(
                &db,
                &admitted,
                Selection {
                    expected: Some("stale".into()),
                    ..edit()
                }
            )
            .unwrap(),
            Restart::Changed
        );
        assert_eq!(
            truncate(
                &db,
                &admitted,
                Selection {
                    message_id: String::new(),
                    ..edit()
                }
            )
            .unwrap(),
            Restart::NotFound
        );
        assert_eq!(ids(&db), ["a", "b", "c", "d", "e", "f"]);
        assert_eq!(
            truncate(
                &db,
                &admitted,
                Selection {
                    message_id: "chat-0".into(),
                    ..edit()
                }
            )
            .unwrap(),
            Restart::Done
        );
        assert_eq!(ids(&db), ["a", "b", "f"]);
        assert_eq!(
            truncate(
                &db,
                &admitted,
                Selection {
                    message_id: String::new(),
                    from_end: 0,
                    index: -1,
                    expected: None
                }
            )
            .unwrap(),
            Restart::Done
        );
        assert_eq!(ids(&db), ["f"]);
    }

    fn native_fixture() -> (Connection, SessionRecord) {
        let (db, session) = fixture();
        db.execute_batch(crate::runtime::chat_projection::CLIENT_IDS_SCHEMA)
            .unwrap();
        db.execute_batch(r#"
            INSERT INTO rust_chat_client_ids VALUES('a','chat',1),('c','chat',3);
            INSERT INTO session_events VALUES
              ('chat',1,'rust.chat.message','{"version":1,"event":{"type":"user","content":"first"}}',1),
              ('chat',2,'rust.chat.message','{"version":1,"event":{"type":"assistant","content":"answer","thinking":"","tool_calls":[]}}',2),
              ('chat',3,'rust.chat.message','{"version":1,"event":{"type":"user","content":"second"}}',3),
              ('chat',4,'rust.chat.stream','{"sessionId":"chat","type":"tool.output","content":"obsolete"}',4),
              ('chat',5,'rust.chat.message','{"version":1,"event":{"type":"assistant","content":"response","thinking":"","tool_calls":[]}}',5),
              ('chat',6,'rust.chat.stream','{"type":"done"}',6),
              ('unrelated',3,'rust.chat.message','{}',3);
            INSERT INTO chat_history_checkpoints VALUES('chat','owner','a','c','obsolete');
        "#).unwrap();
        (db, session)
    }

    fn replay_ids(db: &Connection, session: &str) -> Vec<i64> {
        let events = crate::runtime::chat_edit_history::source(db, session).unwrap();
        db.prepare(&format!(
            "SELECT log_id FROM {events} WHERE session_id=? ORDER BY log_id"
        ))
        .unwrap()
        .query_map([session], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    #[test]
    fn native_edit_keeps_journal_and_later_turns_across_repeated_cuts() {
        let (db, session) = native_fixture();
        assert_eq!(truncate(&db, &session, edit()).unwrap(), Restart::Done);
        assert_eq!(replay_ids(&db, "chat"), [1, 2]);
        assert_eq!(replay_ids(&db, "unrelated"), [3]);
        assert_eq!(ids(&db), ["a", "b", "f"]);
        assert!(!index(&db).iter().any(|(id, _)| id == "c" || id == "e"));
        assert_eq!(
            db.query_row("SELECT count(*) FROM chat_history_checkpoints", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            0
        );
        db.execute_batch(r#"
            INSERT INTO session_events VALUES
              ('chat',7,'rust.chat.message','{"version":1,"event":{"type":"user","content":"corrected"}}',7),
              ('chat',8,'rust.chat.message','{"version":1,"event":{"type":"user","content":"second"}}',8);
            INSERT INTO messages(id,session_id,role,content,created_at) VALUES
              ('rust-chat:chat:7:user','chat','user','corrected','7'),
              ('rust-chat:chat:8:user','chat','user','second','8');
        "#).unwrap();
        assert_eq!(replay_ids(&db, "chat"), [1, 2, 7, 8]);
        assert_eq!(truncate(&db, &session, edit()).unwrap(), Restart::Done);
        assert_eq!(replay_ids(&db, "chat"), [1, 2, 7]);
        let first = Selection {
            message_id: "chat-0".into(),
            expected: Some("first".into()),
            ..edit()
        };
        assert_eq!(truncate(&db, &session, first).unwrap(), Restart::Done);
        assert!(replay_ids(&db, "chat").is_empty());
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM session_events WHERE session_id='chat'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            8
        );
        assert_eq!(
            db.query_row(
                "SELECT count(*) FROM rust_chat_client_ids WHERE session_id='chat'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
    }

    #[test]
    fn native_edit_denials_and_partial_writes_keep_replay_intact() {
        for sql in [
            "INSERT INTO rust_chat_client_ids VALUES('alias','chat',3)",
            "UPDATE rust_chat_client_ids SET log_id=1 WHERE client_id='c'",
            "UPDATE sessions SET user_id='other' WHERE id='chat'",
            "CREATE TRIGGER fail_delete BEFORE DELETE ON messages WHEN OLD.id='d' BEGIN SELECT RAISE(IGNORE); END;",
            "CREATE TABLE rust_chat_edits(session_id TEXT,first_log INTEGER,last_log INTEGER);
             CREATE TRIGGER skip_marker BEFORE INSERT ON rust_chat_edits BEGIN SELECT RAISE(IGNORE); END;",
        ] {
            let (db,session)=native_fixture();
            db.execute_batch(sql).unwrap();
            let before=index(&db);
            let result=truncate(&db,&session,edit());
            assert!(matches!(result,Err(_) | Ok(Restart::Unavailable)));
            assert_eq!(replay_ids(&db,"chat"),[1,2,3,4,5,6]);
            assert_eq!(index(&db),before);
            assert_eq!(ids(&db),["a","b","c","d","e","f"]);
            assert_eq!(db.query_row("SELECT count(*) FROM chat_history_checkpoints",[],|r|r.get::<_,i64>(0)).unwrap(),1);
        }
    }
}
