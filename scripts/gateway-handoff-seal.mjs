import { DatabaseSync } from 'node:sqlite';

// Only the controller that just waited for its Rust child to exit may mark
// a boundary. Keep the log for diagnostics. Future replay uses the visible
// transcript up to this point and native events after it.
export function sealRustHistory(path) {
  const db = new DatabaseSync(path);
  try {
    db.exec(`PRAGMA busy_timeout=10000; PRAGMA foreign_keys=ON;
      CREATE INDEX IF NOT EXISTS idx_session_events_rust_chat
        ON session_events(session_id, log_id) WHERE type GLOB 'rust.chat.*';
      BEGIN IMMEDIATE;
      CREATE TABLE IF NOT EXISTS rust_chat_imports(
        session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
        owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        PRIMARY KEY(session_id,message_id)
      );
      CREATE UNIQUE INDEX IF NOT EXISTS rust_chat_import_message ON rust_chat_imports(message_id);
      CREATE TABLE IF NOT EXISTS rust_chat_handoff(
        session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
        owner_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
        through_log INTEGER NOT NULL);
      CREATE TEMP TABLE closed AS
        SELECT s.id AS session_id, s.user_id AS owner_id, max(e.log_id) AS through_log
        FROM sessions s JOIN session_events e ON e.session_id=s.id
        JOIN users u ON u.id=s.user_id
        WHERE e.type GLOB 'rust.chat.*' GROUP BY s.id;
      CREATE UNIQUE INDEX closed_session ON closed(session_id);`);
    // Never claim a row of unknown origin, including after an owner change.
    const known = ["substr(m.id,1,length('rust-chat:'||c.session_id||':'))='rust-chat:'||c.session_id||':'",
      'EXISTS(SELECT 1 FROM rust_chat_imports i WHERE i.session_id=c.session_id AND i.owner_id=c.owner_id AND i.message_id=m.id)'];
    for (const [table, column] of [['rust_chat_client_ids','client_id'], ['rust_chat_fork_messages','message_id'], ['rust_chat_briefings','message_id']]) {
      if (db.prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?").get(table)) {
        known.push(`EXISTS(SELECT 1 FROM ${table} t WHERE t.session_id=c.session_id AND t.${column}=m.id)`);
      }
    }
    if (db.prepare(`SELECT 1 FROM closed c JOIN messages m ON m.session_id=c.session_id
      WHERE NOT (${known.join(' OR ')}) LIMIT 1`).get()) throw new Error('Unrecognized history at Rust shutdown');
    db.exec(`INSERT INTO rust_chat_handoff SELECT * FROM closed WHERE true
        ON CONFLICT(session_id) DO UPDATE SET through_log=excluded.through_log
        WHERE owner_id=excluded.owner_id;
      INSERT INTO rust_chat_imports(session_id,owner_id,message_id)
        SELECT c.session_id,c.owner_id,m.id FROM closed c JOIN messages m ON m.session_id=c.session_id
        WHERE NOT EXISTS(SELECT 1 FROM rust_chat_imports i WHERE i.session_id=c.session_id
          AND i.owner_id=c.owner_id AND i.message_id=m.id);
      COMMIT;`);
  } finally { db.close(); }
}
