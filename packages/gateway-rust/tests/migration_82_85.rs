use jait_gateway::db::{
    apply_migrations_through, migrate_database, migration_inventory, schema_version,
};
use rusqlite::{Connection, params};

#[test]
fn meeting_migrations_preserve_pending_uploads_and_add_review_fields() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
    apply_migrations_through(&db, 81).unwrap();
    apply_migrations_through(&db, 82).unwrap();
    let insert = "INSERT INTO meeting_recordings
        (id, user_id, started_at, stage, mime_type, total_bytes, uploaded_bytes, created_at)
        VALUES (?, ?, '2026-11-29T02:00:00.000Z', ?, 'audio/wav', 3, 3, '2026-11-29T02:00:00.000Z')";
    db.execute(insert, params!["pending", "owner", "uploading"])
        .unwrap();
    db.execute(
        "INSERT INTO meeting_recording_chunks VALUES ('pending', 0, x'616263')",
        [],
    )
    .unwrap();
    for _ in 0..2 {
        migrate_database(&db).unwrap();
    }
    let latest = migration_inventory()
        .into_iter()
        .map(|(id, _)| id)
        .max()
        .unwrap();
    assert_eq!(schema_version(&db), latest);
    let fields = db.query_row("SELECT live_edits, auto_save, data.audio FROM meeting_recordings AS job
        JOIN meeting_recording_chunks AS data ON job.id = data.recording_id WHERE job.id = 'pending'",
        [], |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, bool>(1)?, row.get::<_, Vec<u8>>(2)?))).unwrap();
    assert_eq!(fields, (None, false, b"abc".to_vec()));
    assert!(
        db.execute(insert, params!["second", "owner", "reviewing"])
            .is_err()
    );
    db.execute(insert, params!["second", "other", "reviewing"])
        .unwrap();
    db.execute(insert, params!["finished", "owner", "complete"])
        .unwrap();
    db.execute("DELETE FROM meeting_recordings WHERE id = 'pending'", [])
        .unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM meeting_recording_chunks", [], |row| {
            row.get::<_, u32>(0)
        })
        .unwrap(),
        0
    );
}
