// Run under one systemd user unit with KillMode=control-group, on the loopback
// interface. The prepared release and Rust binary share one private canary DB.
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { randomBytes } from 'node:crypto';
import { once } from 'node:events';
import { GatewayHandoff } from './gateway-handoff.mjs';
import { gatewayFront } from './gateway-front.mjs';
import { recoveryServer } from './gateway-recovery.mjs';

process.umask(0o077);
const runtime = realpathSync(process.argv[2]);
const rust = realpathSync(process.argv[3]);
const state = resolve('.jait/artifacts/gateway-handoff-state');
mkdirSync(state, { recursive: true, mode: 0o700 });
if (realpathSync(state) !== state) throw new Error('Expected private state directory');
const database = join(state, 'gateway.sqlite');
const credentials = join(state, 'access.json');
const secret = () => randomBytes(32).toString('hex');
if (!existsSync(credentials)) writeFileSync(credentials, JSON.stringify({ username: 'jakob', password: secret(), recoveryKey: secret() }), { flag: 'wx' });
const access = JSON.parse(readFileSync(credentials, 'utf8'));
const gateway = join(runtime, 'packages/gateway/dist');
const providers = [
  ['codex', 'Codex', 'codex-acp', 'CODEX_HOME'],
  ['claude-code', 'Claude Code', 'claude-agent-acp', 'CLAUDE_CONFIG_DIR'],
].map(([id, name, adapter, variable]) => ({
  id, name, command: process.execPath, providerType: id,
  args: [join(runtime, 'packages/gateway/node_modules/@agentclientprotocol', adapter, 'dist/index.js')],
  env: { [variable]: join(state, 'cli', id) },
})).filter(provider => existsSync(provider.args[0]));
const controller = new GatewayHandoff({ state, database, rust, port: 18326,
  nodeEntry: join(gateway, 'index.js'), env: {
    JAIT_ACP_PROVIDERS: JSON.stringify(providers),
    HOME: state, TMPDIR: state, PATH: process.env.PATH, JWT_SECRET: secret(),
    JAIT_WEB_DIR: join(runtime, 'apps/web/dist'), JAIT_RUST_PROJECT_ROOT: process.cwd(),
  },
});
const server = recoveryServer(controller, 'http://127.0.0.1:18325', access.recoveryKey);
// One address for chat, WebSockets and recovery, independent of the child.
const origins = ['http://localhost:18328', 'http://127.0.0.1:18328', 'http://[::1]:18328'];
const extraOrigins = (process.env.JAIT_HANDOFF_ORIGINS || '').split(',').map(v => v.trim()).filter(Boolean);
for (const value of extraOrigins) {
  if (new URL(value).protocol !== 'https:') throw new Error('HTTPS required');
  origins.push(value);
}
const frontHost = (process.env.JAIT_HANDOFF_HOST || '127.0.0.1').trim();
if (!['127.0.0.1', '::1'].includes(frontHost) && extraOrigins.length === 0) {
  throw new Error('JAIT_HANDOFF_ORIGINS is required when binding outside loopback');
}
const front = gatewayFront(controller, origins, access.recoveryKey, 18326);
front.listen(18328, frontHost);
await once(front, 'listening');
server.listen(18325, '127.0.0.1');
await once(server, 'listening');
try {
  if (!existsSync(database)) {
    const {openDatabase, migrateDatabase} = await import(join(gateway, 'db/index.js'));
    const {UserService} = await import(join(gateway, 'services/users.js'));
    const {db, sqlite} = await openDatabase(database);
    try {
      migrateDatabase(sqlite);
      new UserService(db).createUser(access.username, access.password);
    } finally { sqlite.close(); }
  }
  await controller.switchTo('ts');
} catch (error) {
  front.close();
  server.close();
  throw error;
}
async function stop() {
  front.closeAllConnections?.();
  front.close();
  server.closeAllConnections?.();
  server.close();
  await controller.switchTo('off');
}
process.once('SIGINT', stop);
process.once('SIGTERM', stop);
