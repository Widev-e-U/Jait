/** Verify the user service, independently of the public version shared by local builds. */
import { execFileSync } from 'node:child_process';
import { readFileSync, realpathSync } from 'node:fs';
import { join } from 'node:path';

export function readGatewayIdentity(unit) {
  const pid = Number(execFileSync('systemctl', ['--user', 'show', unit, '--property=MainPID', '--value'], {
    encoding: 'utf8', timeout: 5_000,
  }));
  if (!Number.isInteger(pid) || pid < 1) throw new Error('Gateway service has no main process');
  return inspectGatewayProcess(pid);
}

export function inspectGatewayProcess(pid) {
  const argv = id => readFileSync(`/proc/${id}/cmdline`, 'utf8').split('\0');
  const launcher = argv(pid).find(arg => arg.endsWith('/bin/jait.mjs'));
  if (!launcher) throw new Error('Cannot identify the running gateway launcher');
  const environment = readFileSync(`/proc/${pid}/environ`, 'utf8').split('\0');
  const setting = key => environment.find(v => v.startsWith(`${key}=`))?.slice(key.length + 1).trim() || undefined;
  const rustBinary = setting('JAIT_GATEWAY_SWITCH_RUST_BIN');
  const releases = setting('JAIT_GATEWAY_SWITCH_RUST_RELEASES');
  if (!rustBinary) return { launcher, releases };

  // The switch supervisor owns exactly one backend. Do not mistake a failed
  // Rust start followed by a healthy TypeScript fallback for success.
  const children = readFileSync(`/proc/${pid}/task/${pid}/children`, 'utf8').trim().split(/\s+/).filter(Boolean);
  if (children.length !== 1) throw new Error('Cannot identify a single supervised gateway');
  const child = children[0];
  const activeRust = argv(child).includes(launcher) ? undefined : realpathSync(`/proc/${child}/exe`);
  return { launcher, rustBinary: realpathSync(rustBinary), releases, activeRust };
}

export function verifyGatewayIdentity(wanted, actual) {
  for (const key of ['launcher', 'rustBinary', 'releases', 'activeRust']) {
    if (actual[key] !== wanted[key]) {
      throw new Error(`Gateway ${key} mismatch: expected ${wanted[key] ?? 'none'}, found ${actual[key] ?? 'none'}`);
    }
  }
  return actual;
}

export async function launcherTarget(runtime, before) {
  const expected = { ...before, launcher: join(runtime, 'packages/gateway/bin/jait.mjs') };
  if (!before.rustBinary && !before.activeRust && !before.releases) return expected;
  if (!before.releases || !before.rustBinary) {
    throw new Error('Rust selection differs from the restart target. Deploy Rust before updating the launcher.');
  }
  const { verifiedRustRelease, rustBuildTime } = await import('../packages/gateway/bin/gateway-switch-supervisor.mjs');
  const latest = await verifiedRustRelease(before.releases);
  for (const binary of [before.rustBinary, before.activeRust]) {
    if (!binary || binary === latest.binary) continue;
    const id = binary.split('/').at(-5);
    if (rustBuildTime(id) >= rustBuildTime(latest.info.buildId)) throw new Error('Rust downgrade refused');
  }
  return { ...expected, activeRust: before.activeRust ? latest.binary : undefined };
}
