// Only overlap is reusable. The leader holds its own evidence file locked until
// the result is durable. A crashed leader releases that lock automatically.
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { once } from 'node:events';
import { closeSync, constants, copyFileSync, fstatSync, lstatSync, openSync, readFileSync, readSync, realpathSync, unlinkSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { writeEvidence } from './run-evidence.mjs';

export function requestKey(root, invocation, env) {
  const files = spawnSync('git', ['ls-files', '-co', '--exclude-standard', '-z'], {
    cwd: root, encoding: 'utf8', maxBuffer: 8 << 20, timeout: 5000,
  });
  if (files.status !== 0 || !files.stdout || files.stdout.includes('\ufffd')) return;
  const hash = createHash('sha256').update(JSON.stringify([root, invocation, Object.entries(env).sort()]));
  // Local inode identity and nanosecond change time also cover uncommitted
  // edits and replacements with a restored modification time.
  for (const name of files.stdout.split('\0')) {
    if (!name) continue;
    const stat = lstatSync(join(root, name), { bigint: true, throwIfNoEntry: false });
    if (stat?.isSymbolicLink() || stat?.isDirectory()) return;
    hash.update(JSON.stringify([name, stat && [stat.dev, stat.ino, stat.ctimeNs, stat.size].map(String)]));
  }
  return hash.digest('hex');
}

const stdio = fd => ['ignore', 'ignore', 'inherit', fd];
function acquire(fd, wait) {
  const result = spawnSync('flock', ['-w', wait, '3'], { stdio: stdio(fd) });
  if (result.status !== 0 && result.status !== 1) throw Error('Cannot lock Cargo run evidence');
  return result.status === 0;
}

export function joinRun(run, key) {
  if (!key) return;
  const base = dirname(run.directory);
  const pointer = join(base, 'active-' + key + '.json');
  // Serialize only registration. No queue waits or compilation under this lock.
  const guard = openSync(base, constants.O_DIRECTORY | constants.O_RDONLY);
  try {
    if (!acquire(guard, '2')) return;
    let previous;
    try { previous = JSON.parse(readFileSync(pointer, 'utf8')); }
    catch (error) { if (error.code !== 'ENOENT') throw error; }
    if (typeof previous === 'string' && /^run-[a-zA-Z0-9]+$/.test(previous)) {
      const directory = join(base, previous);
      let fd;
      try {
        if (realpathSync(directory) !== directory) throw Error('Unexpected shared evidence path');
        fd = openSync(join(directory, 'validation.log'), constants.O_RDONLY | constants.O_NOFOLLOW);
      }
      catch (error) { if (error.code !== 'ENOENT') throw error; }
      if (fd !== undefined) {
        if (!acquire(fd, '0')) return { directory, follow: () => follow(directory, fd, run.log) };
        closeSync(fd);
      }
    }
    const fd = openSync(run.log, 'r+');
    if (!acquire(fd, '0')) throw Error('New run evidence is already locked');
    writeEvidence(pointer, basename(run.directory));
    return {
      release() {
        try { unlinkSync(pointer); } finally { closeSync(fd); }
      },
    };
  } finally { closeSync(guard); }
}

async function follow(directory, fd, log) {
  console.error('[rust queue] sharing ' + directory);
  const waiter = spawn('flock', ['-s', '-w', '5400', '3'], { stdio: stdio(fd) });
  closeSync(fd);
  const stop = () => waiter.kill();
  process.on('SIGINT', stop);
  process.on('SIGTERM', stop);
  try {
    const [exit] = await once(waiter, 'close');
    if (exit !== 0) return exit === 1 ? 75 : 1;
  } finally {
    process.off('SIGINT', stop);
    process.off('SIGTERM', stop);
  }
  const status = JSON.parse(readFileSync(join(directory, 'run.json'), 'utf8'));
  if (status.status !== 'finished') throw Error('Shared Cargo run interrupted');
  // Keep the follower's evidence usable by inventory and timing reports.
  copyFileSync(join(directory, 'validation.log'), log, constants.COPYFILE_FICLONE);
  const chunks = JSON.parse(readFileSync(join(directory, 'channels.json'), 'utf8'));
  const input = openSync(log, constants.O_RDONLY | constants.O_NOFOLLOW);
  try {
    let remaining = fstatSync(input).size;
    for (const size of chunks) {
      if (!Number.isSafeInteger(size) || Math.abs(size) > remaining) throw Error('Invalid shared output index');
      const stream = size > 0 ? process.stdout : process.stderr;
      for (let left = Math.abs(size); left > 0;) {
        const bytes = Buffer.allocUnsafe(Math.min(left, 65536));
        const count = readSync(input, bytes);
        if (!count) throw Error('Incomplete shared output');
        if (!stream.write(bytes.subarray(0, count))) await once(stream, 'drain');
        left -= count;
        remaining -= count;
      }
    }
    if (remaining) throw Error('Missing shared output index');
  } finally { closeSync(input); }
  return status.exit ?? 1;
}
