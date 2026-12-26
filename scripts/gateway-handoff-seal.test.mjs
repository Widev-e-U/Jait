import { test } from 'node:test';
import assert from 'node:assert/strict';
import { DatabaseSync } from 'node:sqlite';
import { join } from 'node:path';
import { mkdtempSync, mkdirSync } from 'node:fs';
import { sealRustHistory } from './gateway-handoff-seal.mjs';

test('seal only recognized Rust rows and roll back on foreign messages', () => {
  const root = '.jait/artifacts/disposable';
  mkdirSync(root, {recursive: true});
  const path = join(mkdtempSync(join(root, 'handoff-seal-')), 'fixture.sqlite');
  const db = new DatabaseSync(path);
  try {
    db.exec(`CREATE TABLE users(id TEXT PRIMARY KEY);
      CREATE TABLE sessions(id TEXT PRIMARY KEY,user_id TEXT);
      CREATE TABLE messages(id TEXT PRIMARY KEY,session_id TEXT);
      CREATE TABLE session_events(session_id TEXT,log_id INTEGER,type TEXT);
      CREATE TABLE rust_chat_imports(session_id TEXT,owner_id TEXT,message_id TEXT PRIMARY KEY);
      INSERT INTO users VALUES('u'); INSERT INTO sessions VALUES('s','u');
      INSERT INTO messages VALUES('rust-chat:s:1:user','s');
      INSERT INTO session_events VALUES('s',1,'rust.chat.message');`);
    sealRustHistory(path);
    sealRustHistory(path);
    assert.equal(db.prepare('SELECT owner_id FROM rust_chat_imports').get().owner_id,'u');
    db.exec("INSERT INTO messages VALUES('other','s'); INSERT INTO session_events VALUES('s',2,'rust.chat.message')");
    assert.throws(() => sealRustHistory(path), /Unrecognized/);
    assert.equal(db.prepare('SELECT through_log FROM rust_chat_handoff').get().through_log,1);
  } finally { db.close(); }
});
