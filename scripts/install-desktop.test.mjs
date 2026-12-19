import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { cleanDependencyDirectories, INSTALL_PHASES, installDesktop, phaseArguments } from './install-desktop.mjs';

const ROOT = fileURLToPath(new URL('../', import.meta.url));
const DISPOSABLE = join(ROOT, '.jait/artifacts/disposable');

function fixture(t) {
  mkdirSync(DISPOSABLE, { recursive: true });
  const base = mkdtempSync(join(DISPOSABLE, 'install-desktop-'));
  const root = join(base, 'repo');
  mkdirSync(root, { recursive: true });
  t.after(() => rmSync(base, { recursive: true, force: true }));
  write(root, 'package.json', JSON.stringify({
    name: 'jait',
    workspaces: ['packages/*', 'apps/*', 'extensions/*', 'skills/*'],
  }));
  return { base, root };
}

function write(root, path, content = 'generated') {
  const target = join(root, path);
  mkdirSync(dirname(target), { recursive: true });
  writeFileSync(target, content);
  return target;
}

test('cleans only root and direct Bun workspace dependency directories', t => {
  const { root } = fixture(t);
  const removed = [
    'node_modules/root.txt',
    'apps/web/node_modules/web.txt',
    'apps/mobile/node_modules/mobile.txt',
    'packages/gateway/node_modules/gateway.txt',
    'extensions/example/node_modules/extension.txt',
    'skills/example/node_modules/skill.txt',
  ];
  const preserved = [
    'tests/e2e/node_modules/e2e.txt',
    'apps/desktop/node_modules/desktop.txt',
    'apps/web/src/node_modules/nested.txt',
    'apps/web/keep.txt',
    'packages/gateway/src/keep.ts',
  ];
  for (const path of [...removed, ...preserved]) write(root, path);
  for (const path of [
    'apps/web/package.json',
    'apps/mobile/package.json',
    'packages/gateway/package.json',
    'extensions/example/package.json',
    'skills/example/package.json',
  ]) write(root, path, '{}');

  const targets = cleanDependencyDirectories(root);

  assert.equal(targets.length, 6);
  for (const path of removed) assert.equal(existsSync(join(root, path)), false, path);
  for (const path of preserved) assert.equal(existsSync(join(root, path)), true, path);
});

test('rejects an unsafe workspace pattern before removing anything', t => {
  const { root } = fixture(t);
  const keep = write(root, 'node_modules/keep.txt', 'keep');
  write(root, 'package.json', JSON.stringify({ name: 'jait', workspaces: ['../outside/*'] }));

  assert.throws(() => cleanDependencyDirectories(root), /Unsupported workspace pattern/);
  assert.equal(existsSync(keep), true);
});

test('refuses symlinked dependency directories before any cleanup', { skip: process.platform === 'win32' }, t => {
  const { base, root } = fixture(t);
  const rootKeep = write(root, 'node_modules/keep.txt', 'root');
  const webKeep = write(root, 'apps/web/node_modules/keep.txt', 'web');
  const outside = join(base, 'outside');
  mkdirSync(outside, { recursive: true });
  const valuable = join(outside, 'valuable.txt');
  writeFileSync(valuable, 'keep');
  write(root, 'apps/web/package.json', '{}');
  write(root, 'packages/linked/package.json', '{}');
  symlinkSync(outside, join(root, 'packages/linked/node_modules'), 'dir');

  assert.throws(() => cleanDependencyDirectories(root), /symlinked dependency directory/);
  assert.equal(existsSync(rootKeep), true);
  assert.equal(existsSync(webKeep), true);
  assert.equal(readFileSync(valuable, 'utf8'), 'keep');
});

test('refuses symlinked workspace parents for explicit workspaces', { skip: process.platform === 'win32' }, t => {
  const { base, root } = fixture(t);
  const keep = write(root, 'node_modules/keep.txt', 'keep');
  const outside = join(base, 'outside');
  write(outside, 'node_modules/valuable.txt', 'keep');
  write(outside, 'package.json', '{}');
  mkdirSync(join(root, 'apps'), { recursive: true });
  symlinkSync(outside, join(root, 'apps/linked'), 'dir');
  write(root, 'package.json', JSON.stringify({ name: 'jait', workspaces: ['apps/linked'] }));

  assert.throws(() => cleanDependencyDirectories(root), /symlinked workspace path/);
  assert.equal(existsSync(keep), true);
  assert.equal(existsSync(join(outside, 'node_modules/valuable.txt')), true);
});

test('runs one cleanup followed by the two frozen install phases', t => {
  const { root } = fixture(t);
  const events = [];
  installDesktop({
    root,
    clean: path => {
      events.push({ type: 'clean', path });
      return [];
    },
    spawn: (command, args, options) => {
      events.push({ type: 'spawn', command, args, options });
      return { status: 0 };
    },
  });

  assert.equal(events[0].type, 'clean');
  assert.equal(events[0].path, root);
  const calls = events.filter(event => event.type === 'spawn');
  assert.equal(calls.length, 2);
  assert.deepEqual(calls.map(call => call.args), INSTALL_PHASES.map(phase => phaseArguments(root, phase)));
  assert.deepEqual(calls[0].args, [
    'install', '--cwd', root, '--frozen-lockfile', '--omit=peer',
    '--filter', '@jait/web', '--filter', '@jait/shared', '--filter', '@jait/api-client', '--filter', '@jait/ui-shared',
  ]);
  assert.deepEqual(calls[1].args, [
    'install', '--cwd', root, '--frozen-lockfile',
    '--filter', '@jait/gateway', '--filter', '@jait/cli', '--filter', '@jait/screen-share', '--filter', '@jait/shared',
  ]);
  for (const call of calls) {
    assert.equal(call.command, 'bun');
    assert.equal(call.options.cwd, root);
    assert.equal(call.options.stdio, 'inherit');
  }
});

test('stops before the gateway phase when the web install fails', t => {
  const { root } = fixture(t);
  let cleanCalls = 0;
  let installCalls = 0;
  assert.throws(() => installDesktop({
    root,
    clean: () => {
      cleanCalls += 1;
      return [];
    },
    spawn: () => {
      installCalls += 1;
      return { status: 17 };
    },
  }), /web phase failed \(exit code 17\)/);
  assert.equal(cleanCalls, 1);
  assert.equal(installCalls, 1);
});
