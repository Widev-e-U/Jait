/** Runs the packaged runtime, not the developer's Node or workspace modules. */
import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { hasExited, terminateChild } from './smoke-process.mjs';
import { mkdtempSync, mkdirSync, rmSync, readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
const root = resolve(dirname(fileURLToPath(import.meta.url)), '../../..');
const bundle = process.env.JAIT_HOSTING_TEST_RESOURCES || join(root, 'apps/desktop/src-tauri/gateway');
const runtime = join(bundle, 'runtime', process.platform === 'win32' ? 'node.exe' : 'node');
const entry = join(bundle, 'node_modules/@jait/gateway/bin/desktop-host.mjs');
const artifacts = join(root, '.jait/artifacts');
mkdirSync(artifacts, { recursive: true });
const temporary = mkdtempSync(join(artifacts, 'jait-desktop-smoke-'));
const socket = createServer();
socket.listen(0, '127.0.0.1');
await once(socket, 'listening');
const port = socket.address().port;
await new Promise(resolve => socket.close(resolve));
let child;
let output = '';
async function stop(eof = false) {
  if (hasExited(child)) return;
  const exited = once(child, 'exit');
  if (!eof) child.stdin.write('stop\n');
  child.stdin.end();
  // 10s was too tight on the slower windows-latest CI VM (v0.1.907 and
  // v0.1.913): the packaged runtime was still mid-shutdown (closing watchers,
  // finishing migrations) when the kill fired, so the process died with a
  // non-zero exit and 'graceful shutdown' tripped. Give slow VMs real room;
  // the kill only fires for a genuinely hung runtime.
  const timer = setTimeout(() => child.kill(), 30000);
  const [code] = await exited;
  clearTimeout(timer);
  assert.equal(code, 0, 'graceful shutdown');
}
async function start() {
  output = '';
  child = spawn(runtime, [entry, temporary, String(port), 'local'], {
    cwd: temporary, windowsHide: true,
    env: { ...process.env, NODE_OPTIONS: '', JAIT_GRAPHIFY_COMMAND: join(temporary, 'no-optional-python') },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  child.stdout.on('data', data => { output = (output + data).slice(-40000); });
  child.stderr.on('data', data => { output = (output + data).slice(-40000); });
  const deadline = Date.now() + 90000;
  while (!output.includes(`JAIT_DESKTOP_READY ${port}`)) {
    if (hasExited(child) || Date.now() > deadline) throw new Error(`Packaged gateway startup failed:\n${output}`);
    await new Promise(resolve => setTimeout(resolve, 100));
  }
}
async function removeTemporary() {
  // Windows keeps ConPTY and cmd.exe handles open for a moment after the
  // runtime exits, so an immediate rmdir throws EBUSY. That used to replace the
  // real smoke result with a confusing filesystem error, so retry with backoff
  // and only warn if the directory genuinely cannot be removed.
  const backoff = [100, 250, 500, 1000, 2000, 3000];
  for (let attempt = 0; attempt <= backoff.length; attempt += 1) {
    try {
      rmSync(temporary, { recursive: true, force: true });
      return;
    } catch (error) {
      if (attempt === backoff.length) {
        console.warn(`smoke cleanup could not remove ${temporary}: ${error.code ?? error.message}`);
        return;
      }
      await new Promise(resolve => setTimeout(resolve, backoff[attempt]));
    }
  }
}
try {
  const jait = join(dirname(entry), 'jait.mjs');
  const nodeHelp = execFileSync(runtime, [jait, 'node', '--help'], {
    cwd: temporary, encoding: 'utf8', windowsHide: true, timeout: 30_000,
  });
  assert.match(nodeHelp, /\bUsage:\s+jait node\b/);
  const nodeWithoutGateway = spawnSync(runtime, [jait, 'node'], {
    cwd: temporary, encoding: 'utf8', windowsHide: true, timeout: 30_000,
    env: { ...process.env, JAIT_STATE_DIR: join(temporary, 'node-state'), JAIT_PRIMARY_GATEWAY: '', JAIT_PRIMARY_TOKEN: '' },
  });
  assert.ifError(nodeWithoutGateway.error);
  assert.match(nodeWithoutGateway.stderr, /Pass a gateway URL/);
  assert.equal(nodeWithoutGateway.status, 1);

  const codex = createRequire(entry).resolve('@openai/codex/bin/codex.js');
  const codexVersion = execFileSync(runtime, [codex, '--version'], {
    cwd: temporary, encoding: 'utf8', windowsHide: true, timeout: 30_000,
  });
  assert.match(codexVersion, /\bcodex-cli \d+\./);

  // Validate the two native dependencies through the packaged Node and modules.
  const nativeCheck = join(temporary, 'native-check.cjs');
  writeFileSync(nativeCheck, `
const { createRequire } = require('node:module');
const { existsSync } = require('node:fs');
const { pathToFileURL } = require('node:url');
// Simulate launching from a terminal which already loaded integration.
process.env.JAIT_SHELL_INTEGRATION = '1';
const requireGateway = createRequire(${JSON.stringify(entry)});
const pty = requireGateway('node-pty');
const watcher = requireGateway('@parcel/watcher');
(async () => {
  const subscription = await watcher.subscribe(${JSON.stringify(temporary)}, () => {});
  await subscription.unsubscribe();
  const windows = process.platform === 'win32';
  const term = pty.spawn(windows ? 'cmd.exe' : '/bin/sh', windows ? ['/c', 'echo jait-pty-ok'] : ['-c', 'echo jait-pty-ok'], { cols: 80, rows: 24, ...(windows ? { useConptyDll: true } : {}) });
  let text = '';
  term.onData(data => { text += data; });
  await new Promise(resolve => term.onExit(() => setTimeout(resolve, 50)));
  if (!text.includes('jait-pty-ok')) { console.error('PTY output missing: ' + JSON.stringify(text)); process.exit(1); }

  // Shell integration must resolve inside the packaged bundle AND actually drive
  // OSC 633 through a PTY. A regression here is what silently disabled prompt,
  // exit-code, CWD, and background-completion tracking for the terminal tool.
  const terminalModule = requireGateway.resolve('@jait/gateway/dist/surfaces/terminal.js');
  const { shellIntegrationScript } = await import(pathToFileURL(terminalModule).href);
  const integration = shellIntegrationScript(windows ? 'pwsh.exe' : '/bin/bash');
  if (!integration) { console.error('shellIntegrationScript returned null'); process.exit(1); }
  if (!existsSync(integration.path)) { console.error('missing integration script: ' + integration.path); process.exit(1); }

  if (integration.type === 'bash') {
    const shell = pty.spawn('/bin/bash', ['--rcfile', integration.path], { cols: 80, rows: 24, env: { ...process.env, TERM: 'xterm-256color' } });
    let shellText = '';
    shell.onData(data => { shellText += data; });
    await new Promise(resolve => setTimeout(resolve, 1500));
    shell.kill();
    if (!shellText.includes('\\x1b]633;A') || !shellText.includes('\\x1b]633;B') || !shellText.includes('\\x1b]633;D')) {
      console.error('missing OSC 633 prompt markers: ' + JSON.stringify(shellText.slice(0, 400)));
      process.exit(1);
    }
  }
  process.exit(0);
})().catch(error => { console.error(error); process.exit(1); });
`);
  const probe = spawn(runtime, [nativeCheck], { stdio: 'inherit', windowsHide: true });
  assert.equal((await once(probe, 'exit'))[0], 0, 'packaged PTY, watcher, and shell integration');
  await start();
  const duplicate = spawn(runtime, [entry, temporary, String(port), 'local'], { stdio: 'ignore', windowsHide: true });
  assert.equal((await once(duplicate, 'exit'))[0], 1, 'rejects a second owner of the same state');
  const base = `http://127.0.0.1:${port}`;
  assert.equal((await fetch(`${base}/health`)).status, 200);
  const anonymousTerminal = await fetch(`${base}/api/terminals`, {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ projectRoot: temporary }),
  });
  assert.equal(anonymousTerminal.status, 401, 'anonymous terminal creation is blocked');
  const credentials = { username: 'desktop-smoke', password: 'smoke-test-password-123' };
  const registered = await fetch(`${base}/api/auth/register`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(credentials) });
  assert.equal(registered.status, 200, 'account creation on packaged SQLite');
  const { access_token: token } = await registered.json();
  assert.equal(typeof token, 'string', 'registration returns an auth token');
  assert.ok(token.length > 0, 'registration returns a nonempty auth token');
  const headers = { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` };
  // Exercise the authenticated HTTP execution path. In particular,
  // a silent failure must preserve the shell exit code instead of guessing zero.
  const terminalResponse = await fetch(`${base}/api/terminals`, {
    method: 'POST', headers,
    body: JSON.stringify({ projectRoot: temporary }),
  });
  assert.equal(terminalResponse.status, 201, 'create packaged terminal');
  const terminal = await terminalResponse.json();
  try {
    const cases = process.platform === 'win32'
      ? [['echo JAIT_TERM_OK', 0, 'JAIT_TERM_OK'], ['cmd /c exit 7', 7, null], ['echo JAIT_RECOVERED', 0, 'JAIT_RECOVERED']]
      : [['echo JAIT_TERM_OK', 0, 'JAIT_TERM_OK'], ['false', 1, null], ['echo $((6*7))', 0, '42']];
    for (const [command, exitCode, expectedOutput] of cases) {
      // Windows ConPTY occasionally delivers the shell's echo of the command
      // before the command's own output. The route settles on a short quiet
      // window, so a loaded CI VM can be observed as
      // {output:"(no output)", exitCode:0} even though the PTY is healthy.
      // Re-run the observation a couple of times — the assertions below stay
      // strict, so a genuinely broken runtime still fails the gate.
      let result;
      for (let attempt = 1; ; attempt++) {
        const response = await fetch(`${base}/api/terminals/${terminal.id}/execute`, {
          method: 'POST', headers,
          body: JSON.stringify({ command, timeout: 10000 }),
          signal: AbortSignal.timeout(15000),
        });
        assert.equal(response.status, 200, command);
        result = await response.json();
        const lostOutput = expectedOutput && result.exitCode === exitCode && !result.output.includes(expectedOutput);
        if (!lostOutput || attempt >= 3) break;
        console.warn(`${command}: output not captured on attempt ${attempt} (${JSON.stringify(result)}), retrying`);
        await new Promise(resolve => setTimeout(resolve, 250));
      }
      assert.equal(result.timedOut, false, command);
      assert.equal(result.exitCode, exitCode, command);
      if (expectedOutput) assert.ok(result.output.includes(expectedOutput),
        `${command}: ${JSON.stringify({ output: result.output, exitCode: result.exitCode, timedOut: result.timedOut })}`);
    }
  } finally {
    const deleted = await fetch(`${base}/api/terminals/${terminal.id}`, { method: 'DELETE', headers: { Authorization: headers.Authorization } });
    assert.equal(deleted.status, 200, 'delete authenticated packaged terminal');
  }
  const secrets = readFileSync(join(temporary, 'host-secrets.json'), 'utf8');
  await stop();
  await start();
  assert.equal(readFileSync(join(temporary, 'host-secrets.json'), 'utf8'), secrets, 'stable signing secrets');
  const login = await fetch(`${base}/api/auth/login`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(credentials) });
  assert.equal(login.status, 200, 'account persists across restart');
  const { access_token: loginToken } = await login.json();
  const account = await fetch(`${base}/api/auth/me`, { headers: { Authorization: `Bearer ${loginToken}` } });
  assert.equal(account.status, 200, 'persisted account token authenticates after restart');
  assert.equal((await account.json()).username, credentials.username, 'persisted account identity');
  await stop(true);
  console.log('Packaged gateway smoke passed: PTY, watcher, shell integration (OSC 633), anonymous terminal rejection, authenticated HTTP terminal execution and exit codes, SQLite account persistence, stable secrets, exclusive state ownership, stop and parent-pipe closure.');
} catch (error) {
  console.error('Packaged gateway smoke failed:', error);
  console.error('Gateway output:', output);
  throw error;
} finally {
  await terminateChild(child);
  await removeTemporary();
}
