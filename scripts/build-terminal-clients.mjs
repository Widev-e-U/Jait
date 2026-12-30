#!/usr/bin/env node
/** Build only the terminal clients in the frozen local Rust workspace. */
import assert from 'node:assert/strict';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { dirname, join, relative, resolve, sep } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const src = 'packages/gateway/src';
const dist = resolve(root, 'packages/gateway/dist');
// Resolve esbuild through Vite so isolated dependency layouts work without an install.
const web = createRequire(new URL('../apps/web/package.json', import.meta.url));
const { build } = createRequire(web.resolve('vite/package.json'))('esbuild');
const options = { absWorkingDir: root, platform: 'node', target: 'node22', format: 'esm', write: false };

const chat = await build({
  ...options,
  entryPoints: ['packages/cli/src/commands/chat.ts'],
  outfile: join(dist, 'terminal-chat.js'),
  bundle: true,
  // Commander uses require for Node built-ins inside the ESM bundle.
  banner: { js: "import { createRequire as makeRequire } from 'node:module'; const require = makeRequire(import.meta.url);" },
});

// Discover only runtime imports. Keep each module at its original depth because
// the runner resolves package.json, update helpers and shell scripts relative to it.
const graph = await build({
  ...options,
  entryPoints: [src + '/node-runner.ts'],
  bundle: true,
  metafile: true,
  packages: 'external',
  external: ['./packages/gateway/bin/*'],
});
const sources = Object.keys(graph.metafile.inputs);
for (const file of sources) {
  assert(file.startsWith(src + '/') && file.endsWith('.ts'), 'Unexpected node client input ' + file);
}
const node = await build({ ...options, entryPoints: sources, outbase: src, outdir: dist });

// Never follow a copied directory link or truncate a file shared with a live release.
assert.equal(await realpath(dist), dist, 'Unexpected symlink in client output directory');
for (const file of [...chat.outputFiles, ...node.outputFiles]) {
  assert(file.path.startsWith(dist + sep), 'Client output outside staged dist');
  let dir = dist;
  for (const part of relative(dist, dirname(file.path)).split(sep).filter(Boolean)) {
    dir = join(dir, part);
    await mkdir(dir, { recursive: true });
    assert.equal(await realpath(dir), dir, 'Unexpected symlink in client output directory');
  }
  await rm(file.path, { force: true });
  await writeFile(file.path, file.contents, { flag: 'wx' });
}

// Probe the packaged clients with a disposable identity. Never start a connection.
const scratch = join(root, '.jait/artifacts');
await mkdir(scratch, { recursive: true });
const home = await mkdtemp(join(scratch, 'terminal-client-'));
try {
  process.env.HOME = home;
  process.env.JAIT_STATE_DIR = join(home, '.jait');
  const terminal = await import(pathToFileURL(join(dist, 'terminal-chat.js')));
  for (const key of ['createChatCommand', 'runChat', 'canUseTerminalTui', 'createTerminalPrompts']) {
    assert.equal(typeof terminal[key], 'function', 'Missing terminal export ' + key);
  }
  const client = await import(pathToFileURL(join(dist, 'node-runner.js')));
  assert.equal(client.getStateDirectory(), process.env.JAIT_STATE_DIR);
  const runner = client.prepareNode({ gateway: 'ws://127.0.0.1:1/ws', quiet: true });
  for (const key of ['terminalChatCredential', 'setTerminalChatProjectRoot', 'setTerminalChatProjectRoots', 'start', 'stop']) {
    assert.equal(typeof runner[key], 'function', 'Missing node method ' + key);
  }
  assert.equal(runner.terminalChatCredential(), undefined);
  runner.setTerminalChatProjectRoots([]);
  runner.stop();
  console.log('Built and checked terminal chat and the outbound node client.');
} finally {
  await rm(home, { recursive: true, force: true });
}
