// The outer process owns the scratch copy. Only its build worker takes the
// command lock. Both stages stream into the original runner's evidence log.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { constants, copyFileSync, lstatSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { spawnRustCommand } from './rust-build-queue.mjs';
import { evidenceDirectory } from './run-evidence.mjs';

const script = fileURLToPath(import.meta.url);
const root = resolve(dirname(script), '../../..');
const [cargo, manifest, ...filters] = process.argv.slice(2);
let interrupted = false;
async function wait(child) {
  function stop(signal) { interrupted = true; child.kill(signal); }
  for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, stop);
  try {
    const [exit] = await once(child, 'close');
    return interrupted ? 1 : exit ?? 1;
  } finally {
    for (const signal of ['SIGINT', 'SIGTERM']) process.off(signal, stop);
  }
}

// Cargo may place the executable in deps or in a per-package build directory.
// In the latter layout the package and build hash must also match its name.
export function isGatewayTestPath(target, executable) {
  const name = basename(executable);
  const hash = /^jait_gateway-([0-9a-f]{16})$/.exec(name)?.[1];
  if (!hash) return false;
  return executable === join(target, 'debug', 'deps', name) ||
    executable === join(target, 'debug', 'build', 'jait-gateway', hash, 'out', name);
}

async function build(binary) {
  writeFileSync(binary + '.start', String(Date.now()), { flag: 'wx' });
  const child = spawn(cargo, ['test', '--locked', '--manifest-path', manifest,
    '-p', 'jait-gateway', '--lib', '--no-run', '--message-format=json-render-diagnostics'],
    { stdio: ['inherit', 'pipe', 'inherit'] });
  const artifacts = [];
  let invalid = false;
  createInterface({ input: child.stdout }).on('line', line => {
    try {
      const event = JSON.parse(line);
      if (event.reason === 'compiler-artifact' && event.executable) artifacts.push(event);
    } catch { invalid = true; }
  });
  const exit = await wait(child);
  if (exit) return exit;
  const [artifact] = artifacts;
  if (invalid || artifacts.length !== 1 || artifact.manifest_path !== manifest ||
      artifact.target.name !== 'jait_gateway' || !artifact.target.kind.includes('lib') ||
      !artifact.profile.test || !isGatewayTestPath(process.env.CARGO_TARGET_DIR, artifact.executable) ||
      realpathSync(artifact.executable) !== artifact.executable || !lstatSync(artifact.executable).isFile()) {
    throw new Error('Expected one native gateway library test executable');
  }
  copyFileSync(artifact.executable, binary, constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE);
  console.error(`[rust filters] Cargo ${artifact.fresh ? 'reused' : 'built'} the library test executable`);
  return 0;
}

async function run() {
  const directory = mkdtempSync(join(evidenceDirectory(root, '../disposable'), 'rust-filters-'));
  const binary = join(directory, 'jait_gateway');
  try {
    const exit = await wait(spawnRustCommand(root, process.execPath,
      [script, cargo, manifest, '--build', binary], { stdio: 'inherit' }));
    if (exit || interrupted) return exit || 1;
    // Spend only the unused part of the command deadline on test execution.
    const limit = Number(process.env.JAIT_RUST_COMMAND_TIMEOUT_SECONDS ?? 3600);
    const elapsed = Date.now() - Number(readFileSync(binary + '.start', 'utf8'));
    const remaining = limit - Math.max(0, elapsed) / 1000;
    if (!(remaining > 0)) return 124;
    console.error('[rust filters] queue released, running private copy');
    return await wait(spawn('timeout', ['--verbose', '--signal=KILL', remaining + 's', binary, ...filters],
      { cwd: dirname(manifest), stdio: 'inherit' }));
  } finally {
    rmSync(directory, { recursive: true, force: true });
  }
}

if (process.argv[1] && resolve(process.argv[1]) === script) {
  process.exitCode = filters[0] === '--build' ? await build(filters[1]) : await run();
}
