import { test } from 'node:test';
import assert from 'node:assert/strict';
import { promises as fs } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { join } from 'node:path';
import { coordinateDeployment, deploymentKey, waitForActivation } from './rust-deploy-queue.mjs';

function scenario(name, run) {
  test(name, { skip: process.platform !== 'linux', timeout: 15000 }, async t => {
    const scratch = fileURLToPath(new URL('../.jait/artifacts/disposable/', import.meta.url));
    await fs.mkdir(scratch, { recursive: true });
    const base = await fs.mkdtemp(join(scratch, 'deploy-queue-'));
    t.after(() => fs.rm(base, { recursive: true, force: true }));
    const request = (deploy, log = () => {}, hash = 'a', key = 'default') =>
      coordinateDeployment(base, key, async () => hash, deploy, { interval: 15, timeout: 8000, log });
    await run(request, base);
  });
}

function signal(prefix) {
  const { promise, resolve } = Promise.withResolvers();
  return { promise, log: line => { if (line.includes(prefix)) resolve(); } };
}

scenario('pending callers share the latest snapshot and later commands deploy anew', async request => {
  const pending = Promise.withResolvers();
  const joined = signal('Joining');
  let source = 'a';
  const builds = [];
  const deploy = async (_, freeze) => {
    pending.resolve();
    await joined.promise;
    builds.push((await freeze(() => ({ sourceHash: source }))).sourceHash);
  };
  const first = request(deploy);
  await pending.promise;
  source = 'b';
  await Promise.all([first, request(deploy, joined.log, source)]);
  assert.deepEqual(builds, ['b']);
  await request(deploy);
  assert.deepEqual(builds, ['b', 'b']);
});

scenario('active match joins and two changed callers share one follow-up', async request => {
  const frozen = Promise.withResolvers();
  const match = signal('Joining');
  const changed = [signal('Waiting'), signal('Waiting')];
  const next = signal('Joining');
  const builds = [];
  const first = request(async (_, freeze) => {
    await freeze(() => ({ sourceHash: 'a' }));
    builds.push('a');
    frozen.resolve();
    await Promise.all([match.promise, ...changed.map(s => s.promise)]);
  });
  await frozen.promise;
  const follow = async (_, freeze) => {
    await next.promise;
    builds.push((await freeze(() => ({ sourceHash: 'c' }))).sourceHash);
  };
  await Promise.all([first, request(assert.fail, match.log), ...changed.map((s, i) =>
    request(follow, line => { s.log(line); next.log(line); }, i ? 'c' : 'b'))]);
  assert.deepEqual(builds, ['a', 'c']);
});

scenario('incompatible requests serialize even with identical sources', async request => {
  const waiting = signal('Waiting');
  const started = Promise.withResolvers();
  const events = [];
  const first = request(async () => {
    started.resolve();
    await waiting.promise;
    events.push('finished');
  });
  await started.promise;
  await Promise.all([first, request(async () => events.push('next'), waiting.log, 'a', 'tests')]);
  assert.deepEqual(events, ['finished', 'next']);
});

scenario('activation failure reaches both callers, then the lock is reusable', async (request, base) => {
  const joined = signal('Joining');
  const active = Promise.withResolvers();
  const first = request(async (run, freeze) => {
    await freeze(() => ({ sourceHash: 'a' }));
    active.resolve();
    await joined.promise;
    await fs.writeFile(join(run, 'activation.json'), JSON.stringify({ buildId: 'one', passed: false, error: 'canary failed' }));
    await waitForActivation(base, run, 'one');
  });
  await active.promise;
  await Promise.all([first, request(assert.fail, joined.log)].map(p => assert.rejects(p, /canary failed/)));
  await request(async run => {
    await fs.writeFile(join(run, 'activation.json'), JSON.stringify({ buildId: 'two', passed: true }));
    await assert.rejects(waitForActivation(base, run, 'one'), /invalid activation/);
    await waitForActivation(base, run, 'two');
  });
});

test('verification, target and compiler settings affect compatibility', () => {
  const key = deploymentKey({}, {});
  for (const flag of ['restartRust', 'keepActive', 'prepare', 'stageRust', 'skipTests', 'rebuildWebFlag']) {
    assert.notEqual(key, deploymentKey({ [flag]: true }, {}));
  }
  for (const env of [{ JAIT_RUST_BUILD_PROFILE: 'release' }, { RUSTFLAGS: '-g' }]) {
    assert.notEqual(key, deploymentKey({}, env));
  }
});

scenario('another terminal joins through the kernel lock and waits for evidence', async (request, base) => {
  const script = new URL('./rust-deploy-queue.mjs', import.meta.url).href;
  let completion;
  await request(async (run, freeze) => {
    await freeze(() => ({ sourceHash: 'a' }));
    const child = spawn(process.execPath, ['--input-type=module', '-e', `
      import { coordinateDeployment } from ${JSON.stringify(script)};
      await coordinateDeployment(process.argv[1], 'default', async () => 'a',
        async () => { throw new Error('duplicate deploy'); });
    `, base], { stdio: ['ignore', 'pipe', 'inherit'] });
    completion = once(child, 'close');
    const line = await Promise.race([once(child.stdout, 'data'), completion]);
    assert.match(String(line[0]), /Joining/);
    assert.equal(child.exitCode, null);
    await fs.mkdir(join(base, 'lock'));
    const activation = waitForActivation(base, run, 'live');
    await fs.writeFile(join(run, 'activation.json'), JSON.stringify({ buildId: 'live', passed: true }));
    await fs.rmdir(join(base, 'lock'));
    await activation;
  });
  assert.deepEqual(await completion, [0, null]);
});

scenario('a caller during copying checks the frozen digest before joining', async (request, base) => {
  const copying = Promise.withResolvers();
  const hashed = Promise.withResolvers();
  const joined = signal('Joining');
  const first = request(async (_, freeze) => {
    await freeze(async () => {
      copying.resolve();
      await hashed.promise;
      return { sourceHash: 'a' };
    });
    await joined.promise;
    throw new Error('verification failed');
  });
  await copying.promise;
  const second = coordinateDeployment(base, 'default', async () => {
    hashed.resolve();
    return 'a';
  }, assert.fail, { interval: 15, log: joined.log });
  await Promise.all([first, second].map(p => assert.rejects(p, /verification failed/)));
});
