import { spawn } from 'node:child_process';
import { createHash } from 'node:crypto';
import { constants, copyFileSync, createReadStream, existsSync, readFileSync, readdirSync } from 'node:fs';
import { basename, dirname, join, relative } from 'node:path';
import { createInterface } from 'node:readline';
import { writeEvidence } from './run-evidence.mjs';

// Internal worker. Keep the queue admission through compilation and publication.
const [cargo, manifest, directory] = process.argv.slice(2);
const crate = dirname(manifest);
const root = dirname(dirname(crate));
function sources() {
  const paths = [manifest, join(crate, 'Cargo.lock'), join(crate, '../gateway/package.json')];
  if (existsSync(join(crate, 'build.rs'))) paths.push(join(crate, 'build.rs'));
  for (const directory of [join(crate, 'src'), join(crate, 'crates')]) {
    if (!existsSync(directory)) continue;
    for (const entry of readdirSync(directory, { recursive: true, withFileTypes: true })) {
      if (entry.isFile() || entry.isSymbolicLink()) paths.push(join(entry.parentPath, entry.name));
    }
  }
  for (const path of [join(root, '.cargo/config'), join(root, '.cargo/config.toml'), join(root, 'rust-toolchain.toml')]) {
    if (existsSync(path)) paths.push(path);
  }
  return Object.fromEntries(paths.sort().map(path => [relative(root, path), createHash('sha256').update(readFileSync(path)).digest('hex')]));
}
const before = sources();
const child = spawn(cargo, ['build', '--locked', '--manifest-path', manifest, '--bin', 'jait-gateway', '--message-format=json-render-diagnostics'], {
  stdio: ['inherit', 'pipe', 'inherit'],
});
const completion = new Promise((resolve, reject) => {
  child.once('error', reject);
  child.once('close', (exit, signal) => resolve({ exit, signal }));
});
let interrupted = false;
for (const signal of ['SIGINT', 'SIGTERM']) process.on(signal, () => {
  interrupted = true;
  child.kill(signal);
});
const artifacts = createInterface({ input: child.stdout });
let executable;
let invalidOutput = false;
const parsing = (async () => {
  for await (const line of artifacts) {
    try {
      const event = JSON.parse(line);
      if (event.reason === 'compiler-artifact' && event.target.name === 'jait-gateway' && event.executable) {
        executable = event.executable;
      }
    } catch { invalidOutput = true; }
  }
})();
const [{ exit, signal }] = await Promise.all([completion, parsing]);
if (interrupted || exit !== 0 || signal || invalidOutput || !executable) throw new Error('Cargo did not produce a gateway executable');
if (JSON.stringify(sources()) !== JSON.stringify(before)) throw new Error('Gateway source changed during compilation');
const binary = join(directory, basename(executable));
copyFileSync(executable, binary, constants.COPYFILE_EXCL | constants.COPYFILE_FICLONE);
const hash = createHash('sha256');
for await (const chunk of createReadStream(binary)) hash.update(chunk);
if (interrupted) throw new Error('Gateway binary snapshot interrupted');
writeEvidence(join(directory, 'binary.json'), { binary, sha256: hash.digest('hex'), sources: before });
console.log(binary);
