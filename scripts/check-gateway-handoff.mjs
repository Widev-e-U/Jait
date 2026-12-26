// Run after building the TypeScript gateway. Never accepts an existing database.
// python3 scripts/artifact-retention.py --run handoff -- node scripts/check-gateway-handoff.mjs <rust-binary>
import { GatewayHandoff } from './gateway-handoff.mjs';
import { createServer } from 'node:net';
import { randomBytes } from 'node:crypto';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, realpathSync } from 'node:fs';
import { join } from 'node:path';
import { openDatabase, migrateDatabase, verifySchema } from '../packages/gateway/dist/db/index.js';

const binary = realpathSync(process.argv[2]);
const root = realpathSync(process.env.JAIT_DISPOSABLE_DIR);
assert.ok(root.startsWith(realpathSync('.jait/artifacts/disposable') + '/'));
const state = mkdtempSync(join(root, 'handoff-'));
const path = join(state, 'gateway.sqlite');
async function typescript(work) {
  const { sqlite } = await openDatabase(path);
  try {
    migrateDatabase(sqlite);
    verifySchema(sqlite);
    work(sqlite);
  } finally {
    sqlite.close();
  }
}
function rust(mode) {
  const output = execFileSync(binary, [`--${mode}-node-history`], {
    cwd: state, timeout: 30000, encoding: 'utf8',
    env: { HOME: state, JAIT_STATE_DIR: state, JAIT_RUST_DB: path },
  });
  const report = JSON.parse(output.trim());
  console.log(mode, report);
  assert.equal(report.conflicts, 0, 'Rust cannot resume this TypeScript history');
  assert.equal(report.unowned, 0);
}
await typescript(db => db.exec(`
  INSERT INTO users(id,username,password_hash,created_at,updated_at) VALUES('u','fixture','disabled',datetime('now'),datetime('now'));
  INSERT INTO sessions(id,user_id,created_at,last_active_at,status) VALUES('s','u','2025-01-01T00:00:00Z','2025-01-01T00:00:00Z','active');
  INSERT INTO messages(id,session_id,role,content,created_at) VALUES('a','s','user','first','2025-01-01T00:00:00Z');
`));
const listener = createServer();
await new Promise(resolve => listener.listen(0, '127.0.0.1', resolve));
const { port } = listener.address();
await new Promise(resolve => listener.close(resolve));
const controller = new GatewayHandoff({ state, database: path, rust: binary, port,
  nodeEntry: realpathSync('packages/gateway/dist/index.js'),
  env: { HOME: state, TMPDIR: state, PATH: process.env.PATH, JWT_SECRET: randomBytes(32).toString('hex'), JAIT_RUST_PROJECT_ROOT: state },
});
try {
  for (const target of ['ts', 'rust', 'ts']) {
    await controller.switchTo(target);
    assert.equal(controller.active, target);
    console.log('healthy', target);
  }
} finally { await controller.switchTo('off'); }
await typescript(db => {
  assert.equal(db.prepare("SELECT content FROM messages WHERE id='a'").get().content, 'first');
  db.exec("INSERT INTO messages(id,session_id,role,content,created_at) VALUES('b','s','assistant','second','2025-01-01T00:00:01Z')");
});
rust('check');
rust('import');
await typescript(db => {
  assert.equal(db.prepare("SELECT count(*) AS n FROM rust_chat_imports WHERE owner_id='u' AND session_id='s'").get().n, 2);
  assert.equal(db.prepare('PRAGMA integrity_check').get().integrity_check, 'ok');
});
// A failed preflight must leave TypeScript serving the existing data.
await typescript(db => db.exec(`INSERT INTO messages(id,session_id,role,content,created_at)
 VALUES('rust-chat:s:invalid','s','user','bad','2025-01-02T00:00:00Z')`));
try {
  await controller.switchTo('ts');
  await assert.rejects(controller.switchTo('rust'), /mixed or invalid chat histories/);
  assert.equal(controller.active, 'ts');
  console.log('TypeScript fallback after invalid import passed');
} finally { await controller.switchTo('off'); }
