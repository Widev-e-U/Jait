//! Account management is independent of chat search and project sharing.
use crate::{
    memory::{entries::MemoryEntry, sqlite_backend::entry},
    services::storage::Storage,
};
use rusqlite::{Connection, Result, params};

// Only a verified source chat establishes ownership. An imported surface may
// reuse the same source ID, and a shared session does not transfer ownership.
const OWNED: &str = "source_surface='chat' AND source_id<>'' AND ?1<>''
    AND EXISTS (SELECT 1 FROM sessions s WHERE s.id=memories.source_id AND s.user_id=?1 AND s.isolated_context=0)";

pub(super) fn list(db: &Connection, owner: &str) -> Result<Vec<MemoryEntry>> {
    let tx = db.unchecked_transaction()?;
    let now = Storage {
        db: &tx,
        time: None,
    }
    .now()?;
    tx.execute(
        &format!("DELETE FROM memories WHERE expires_at<=?2 AND {OWNED}"),
        params![owner, now],
    )?;
    let entries = tx.prepare(&format!(
        "SELECT id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at
         FROM memories WHERE {OWNED} AND (expires_at IS NULL OR expires_at>?2) ORDER BY created_at"
    ))?.query_map(params![owner, now], entry)?.collect::<Result<Vec<_>>>()?;
    tx.commit()?;
    Ok(entries)
}

pub(super) fn forget(db: &Connection, owner: &str, id: &str) -> Result<bool> {
    let tx = db.unchecked_transaction()?;
    let removed = tx.execute(
        &format!(
            "DELETE FROM memories WHERE id=?2 AND {OWNED}
            AND (expires_at IS NULL OR expires_at>strftime('%Y-%m-%dT%H:%M:%fZ','now'))"
        ),
        params![owner, id],
    )?;
    let deleted = crate::memory::sqlite_backend::verify_removal(&tx, id, removed)?;
    if deleted {
        tx.commit()?;
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_memory_checks_current_ownership_and_preserves_unrelated_rows() {
        let db = crate::db::open_database(std::path::Path::new(":memory:")).unwrap();
        crate::db::migrate_database(&db).unwrap();
        db.execute_batch("
            INSERT INTO users(id,username,password_hash,created_at,updated_at)
              VALUES ('owner','owner','fixture','old','old'),('other','other','fixture','old','old');
            INSERT INTO projects(id,user_id,title,root_path,created_at,last_active_at,status)
              VALUES ('p','owner','P','/p','old','old','active');
            INSERT INTO project_members(project_id,user_id,created_at) VALUES ('p','other','old');
            INSERT INTO sessions(id,user_id,project_id,status,shared_with_project,created_at,last_active_at)
              VALUES ('mine','owner','p','archived',0,'old','old'),
                     ('shared','other','p','active',1,'old','old');
            INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,created_at,updated_at,expires_at)
              VALUES ('mine','project','late','tool','mine','chat','02','old',NULL),
                     ('first','contact','early','agent','mine','chat','01','old','2999'),
                     ('theirs','project','private','tool','shared','chat','00','old',NULL),
                     ('expired','project','expired','agent','mine','chat','00','old','2000'),
                     ('expired-other','project','private','agent','shared','chat','00','old','2000'),
                     ('import','project','unknown','agent','mine','web','00','old','2000'),
                     ('orphan','project','unknown','agent','missing','chat','00','old','2000');
        ").unwrap();
        let count = || {
            db.query_row("SELECT count(*) FROM memories", [], |r| r.get::<_, i64>(0))
                .unwrap()
        };
        assert!(list(&db, "").unwrap().is_empty());
        assert!(!forget(&db, "", "mine").unwrap());
        for id in ["expired", "theirs", "absent"] {
            assert!(!forget(&db, "owner", id).unwrap());
        }
        assert_eq!(count(), 7);
        let entries = list(&db, "owner").unwrap();
        assert_eq!(
            entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(),
            ["first", "mine"]
        );
        assert_eq!(count(), 6);
        assert!(forget(&db, "owner", "first").unwrap());
        assert!(!forget(&db, "owner", "first").unwrap());
        db.execute("UPDATE sessions SET user_id='other' WHERE id='mine'", [])
            .unwrap();
        assert!(!forget(&db, "owner", "mine").unwrap());
        assert!(list(&db, "owner").unwrap().is_empty());
        assert_eq!(count(), 5);
        assert!(forget(&db, "other", "mine").unwrap());
        assert_eq!(count(), 4);
    }
}
