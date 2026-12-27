import { readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

export const SMALL_CGROUP_GIB = 16;

function optionalRead(path, read) {
  try { return read(path, 'utf8').trim(); }
  catch (error) {
    if (!['ENOENT', 'ENOTDIR'].includes(error.code)) {
      console.error('[rust] Could not read build memory limit: ' + error.message);
    }
    return undefined;
  }
}

export function cgroupLimitGiB(read = readFileSync) {
  const group = /^0::(\/.*)$/m.exec(optionalRead('/proc/self/cgroup', read) ?? '');
  if (!group) return Infinity;
  const root = '/sys/fs/cgroup';
  let directory = resolve(root, '.' + group[1].trim());
  if (directory !== root && !directory.startsWith(root + '/')) {
    console.error('[rust] Ignoring cgroup path outside the mounted hierarchy');
    return Infinity;
  }
  let limit = Infinity;
  // Limits are inherited even when the current scope reports "max".
  for (;;) {
    for (const file of ['memory.high', 'memory.max']) {
      const path = join(directory, file);
      const raw = optionalRead(path, read);
      if (raw === undefined || raw === 'max') continue;
      const bytes = Number(raw);
      if (!/^\d+$/.test(raw) || !Number.isFinite(bytes)) {
        console.error('[rust] Ignoring invalid build memory limit: ' + path);
        continue;
      }
      limit = Math.min(limit, bytes / 1024 ** 3);
    }
    if (directory === root) return limit;
    directory = dirname(directory);
  }
}

// The gateway's cold incremental query graph can exceed a small terminal scope
// and spend hours throttling. Explicit overrides still permit warm-cache tuning.
export function incrementalOverride(env = process.env, limit = cgroupLimitGiB()) {
  if (env.CARGO_INCREMENTAL !== undefined) return {};
  return limit < SMALL_CGROUP_GIB ? { CARGO_INCREMENTAL: '0' } : {};
}

// Only the local dev executable was measured in a 12 GiB scope. Extra target,
// profile or job flags must fall back to the general memory policy.
const diagnosticFlags = new Set(['--timings', '--offline', '--quiet', '-q', '--verbose', '-v']);
export function nativeBuildDefaults(mode, args, env, limit, automaticJobs) {
  const requested = env.CARGO_BUILD_JOBS ?? env.JAIT_BUILD_JOBS;
  if (limit >= 12 && limit < SMALL_CGROUP_GIB && !env.CI &&
      mode === 'build' && args[0] === '--bin' && args[1] === 'jait-gateway' &&
      args.slice(2).every(arg => diagnosticFlags.has(arg)) &&
      env.CARGO_INCREMENTAL === undefined && (!requested || ['1', '2'].includes(requested))) {
    return {
      CARGO_BUILD_JOBS: requested || String(Math.min(2, automaticJobs)),
      CARGO_INCREMENTAL: '1',
    };
  }
  return { CARGO_BUILD_JOBS: requested || String(automaticJobs), ...incrementalOverride(env, limit) };
}
