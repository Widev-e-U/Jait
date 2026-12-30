import { execFileSync } from 'node:child_process';
import { createHash, randomUUID } from 'node:crypto';
import { constants, promises as fs } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';

export function deploymentKey(options, env = process.env) {
  const settings = Object.keys(env).filter(name =>
    /^(CARGO($|_)|RUST|JAIT_RUST_|VITE_|NODE_OPTIONS$|CC$|CXX$|CFLAGS$|LDFLAGS$)/.test(name)
  ).sort().map(name => [name, env[name]]);
  return createHash('sha256').update(JSON.stringify([options, settings])).digest('hex');
}

async function writeRecord(path, value) {
  const temp = path + '.' + randomUUID();
  await fs.writeFile(temp, JSON.stringify(value), { flag: 'wx', mode: 0o600 });
  await fs.rename(temp, path);
}

async function readRecord(path) {
  try {
    return JSON.parse(await fs.readFile(path, 'utf8'));
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
  }
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    if (error.code !== 'ESRCH') throw error;
    return false;
  }
}

// A kernel lock covers the entire run. The pointer only identifies the run;
// its private record remains readable even after the next leader starts.
export async function coordinateDeployment(base, key, digest, deploy, {
  interval = 500, timeout = 7200000, log = console.log,
} = {}) {
  const deadline = Date.now() + timeout;
  const pointer = join(base, 'rust-current.json');
  const lock = await fs.open(join(base, 'rust-deploy.lock'),
    constants.O_CREAT | constants.O_RDWR | constants.O_NOFOLLOW, 0o600);
  async function pause() {
    if (Date.now() >= deadline) throw new Error('Timed out waiting for shared Rust deployment');
    await delay(interval);
  }
  try {
    for (;;) {
      try {
        execFileSync('flock', ['-n', '-E', '73', '3'], {
          stdio: ['ignore', 'ignore', 'pipe', lock.fd],
        });
        break;
      } catch (error) {
        if (error.status !== 73) throw error;
      }
      const current = await readRecord(pointer);
      if (!current || !Number.isSafeInteger(current.pid) || current.pid <= 0 || !alive(current.pid)) {
        await pause();
        continue;
      }
      const { id, pid } = current;
      if (!/^\d+-[a-f0-9]{8}$/.test(id)) throw new Error('Invalid Rust deployment run');
      const run = join(base, 'runs', id);
      const record = join(run, 'deployment.json');
      let state = await readRecord(record);
      if (!state || state.done) {
        await pause();
        continue;
      }
      let compatible = current.key === key;
      if (compatible && !state.pending) {
        // Hash once, even if the leader is still copying the source.
        const requested = await digest();
        while (!state.sourceHash && !state.done && alive(pid)) {
          await pause();
          state = await readRecord(record);
        }
        compatible = state.sourceHash === requested;
      }
      if (!compatible) {
        log('[rust deploy] Waiting for a separate deployment after ' + id);
        while ((await readRecord(pointer))?.id === id && alive(pid)) await pause();
        continue;
      }
      log('[rust deploy] Joining ' + run);
      while (!state.done) {
        await pause();
        const running = alive(pid);
        state = await readRecord(record);
        if (!running && !state.done) throw new Error('Deployment interrupted: ' + run);
      }
      if (!state.passed) throw new Error(state.error + ' (shared run ' + run + ')');
      log('[rust deploy] Shared deployment succeeded: ' + (state.buildId ?? id) + ' at ' + run);
      return;
    }

    const id = Date.now() + '-' + randomUUID().slice(0, 8);
    const run = join(base, 'runs', id);
    await fs.mkdir(run, { recursive: true, mode: 0o700 });
    const record = join(run, 'deployment.json');
    let state = { pending: true };
    const update = async fields => {
      state = { ...state, ...fields };
      await writeRecord(record, state);
    };
    await writeRecord(record, state);
    await writeRecord(pointer, { id, key, pid: process.pid });
    log('[rust deploy] Starting ' + run);
    try {
      const buildId = await deploy(run, async snapshot => {
        await update({ pending: false });
        const provenance = await snapshot();
        await update({ sourceHash: provenance.sourceHash });
        return provenance;
      });
      await update({ done: true, passed: true, buildId });
    } catch (error) {
      await update({ done: true, passed: false, error: error.message });
      throw error;
    } finally {
      await fs.unlink(pointer);
    }
  } finally {
    await lock.close();
  }
}

export async function waitForActivation(base, run, buildId, timeout = 600000) {
  const deadline = Date.now() + timeout;
  // Activation writes its evidence before removing the publisher lock.
  while (true) {
    try {
      await fs.lstat(join(base, 'lock'));
    } catch (error) {
      if (error.code === 'ENOENT') break;
      throw error;
    }
    if (Date.now() >= deadline) throw new Error('Activation timed out: ' + run);
    await delay(500);
  }
  const result = await readRecord(join(run, 'activation.json'));
  if (result?.buildId !== buildId || result.passed !== true) {
    throw new Error(result?.error || 'Missing or invalid activation evidence: ' + run);
  }
}
