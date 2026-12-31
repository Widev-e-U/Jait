// Development evidence only. The native gateway itself has no JS runtime dependency.
import { appendFileSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { createHash } from 'node:crypto';
import { spawn } from 'node:child_process';
import { performance } from 'node:perf_hooks';
import { createInterface } from 'node:readline';
import { validationPlan, recordPassingCase } from './validation-commands.mjs';
import { gatewaySourcePaths, nativeMappingIssues, validationRuntimePaths } from './progress.mjs';
import { evidenceDirectory, recordChild, startRun, writeEvidence } from './run-evidence.mjs';

const flags = process.argv.slice(2);
if (flags.some(flag => !['--preflight', '--native-only', '--full-contracts'].includes(flag))
  || (flags.includes('--native-only') && flags.includes('--full-contracts'))) {
  throw new Error('Expected --preflight, --native-only or --full-contracts');
}
const preflightOnly = flags.includes('--preflight');
const fullContracts = flags.includes('--full-contracts');
const nativeOnly = flags.includes('--native-only');
const root = fileURLToPath(new URL('../../../', import.meta.url));
const coveragePath = 'packages/gateway-rust/native-coverage.json';
const inventoryPath = 'tests/contract/coverage.json';
const read = path => readFileSync(join(root, path));
const sha256 = value => createHash('sha256').update(value).digest('hex');
const hash = path => {
  try { return sha256(read(path)); }
  catch (error) { if (error.code === 'ENOENT') return null; throw error; }
};

function preflight() {
  const manifestBytes = read(coveragePath);
  const inventoryBytes = read(inventoryPath);
  const manifest = JSON.parse(manifestBytes);
  const inventory = JSON.parse(inventoryBytes);
  const known = new Set(inventory.source_files.map(file => file.path));
  const live = gatewaySourcePaths(root);
  const credited = manifest.components.filter(component => component.status === 'verified');
  const issues = nativeMappingIssues(manifest, inventory, live);
  if (known.size !== inventory.source_files.length) issues.push('Duplicate reference inventory paths');
  if (known.size !== manifest.inventory_total) {
    issues.push(`Reference inventory has ${known.size} paths; native ledger denominator is ${manifest.inventory_total}. Review new and removed entries.`);
  }
  if (new Set(credited.map(component => component.reference)).size !== credited.length) {
    issues.push('Duplicate native component credit');
  }
  for (const component of manifest.components) {
    if (component.status === 'verified' && (!component.native?.length || !component.contracts?.length || !component.targets?.length || !component.review)) {
      issues.push(`Missing component evidence: ${component.reference}`);
    }
  }
  const sources = fingerprint(known, credited);
  if (sources[coveragePath] !== sha256(manifestBytes) || sources[inventoryPath] !== sha256(inventoryBytes)) {
    issues.push('Evidence inputs changed during preflight; retry on stable sources');
  }
  for (const [path, value] of Object.entries(sources)) {
    if (value === null) issues.push(`Missing validation input: ${path}`);
  }
  for (const component of credited) {
    if (sources[component.reference] !== component.reference_sha256) {
      issues.push(`Reference changed; review native parity: ${component.reference}`);
    }
  }
  return { issues, sources, credited, inventoryTotal: manifest.inventory_total, liveInventoryTotal: live.length, known };
}

function fingerprint(known, credited) {
  const paths = [...new Set([
    ...known, ...gatewaySourcePaths(root), ...validationRuntimePaths(root), 'packages/gateway-rust/run.mjs', 'packages/gateway/package.json',
    coveragePath, inventoryPath, 'packages/gateway-rust/Cargo.toml', 'packages/gateway-rust/Cargo.lock',
    'packages/gateway-rust/tooling/validate-frozen.py',
    'packages/gateway-rust/tooling/check-native.mjs', 'packages/gateway-rust/tooling/run-evidence.mjs',
    'packages/gateway-rust/tooling/shared-cargo.mjs', 'packages/gateway-rust/tooling/rust-build-queue.mjs', 'packages/gateway-rust/tooling/rust-build-queue.test.mjs',
    'packages/gateway-rust/tooling/rust-build-resources.mjs',
    'packages/gateway-rust/tooling/snapshot-binary.mjs', 'packages/gateway-rust/tooling/validation-commands.mjs',
    'packages/gateway-rust/tooling/progress.mjs', 'packages/gateway-rust/tooling/progress.test.mjs',
    'packages/gateway-rust/tooling/parallel-contracts.mjs', 'packages/gateway-rust/tooling/parallel-contracts.test.mjs',
    'tests/contract/run.mjs', 'tests/contract/tooling/test_native_validation_output.py',
    'tests/contract/tooling/test_native_inventory_metadata.py', 'tests/contract/tooling/test_native_validation_lock.py',
    'tests/contract/Cargo.toml', 'tests/contract/Cargo.lock', 'tests/contract/src/internal_driver.rs', 'tests/contract/tests/internal_driver_transport.rs', 'tests/contract/drivers/internals.ts',
    // Supplementary deployment regression; not additional component credit.
    'scripts/local-deploy.mjs', 'scripts/local-deploy.sh', 'scripts/local-deploy.test.mjs',
    'tests/contract/drivers/localdeploy.ts', 'tests/contract/tests/local_deploy_pipeline.rs', 'tests/contract/tests/local_deploy_host.rs',
    ...credited.flatMap(component => [component.reference, ...(component.native ?? []), ...(component.contracts ?? [])]),
  ])].sort();
  return Object.fromEntries(paths.map(path => [path, hash(path)]));
}

const started = performance.now();
const { issues, sources, credited, inventoryTotal, liveInventoryTotal, known } = preflight();
const preflightSummary = { passed: issues.length === 0, inventory_total: inventoryTotal, reference_inventory_total: known.size, live_inventory_total: liveInventoryTotal, duration_ms: Math.round(performance.now() - started), issues };
console[preflightSummary.passed ? 'log' : 'error'](JSON.stringify({ preflight: preflightSummary }, null, issues.length ? 2 : 0));
if (!preflightSummary.passed) process.exitCode = 1;
if (!preflightOnly) {
  const run = startRun(root, nativeOnly ? 'native-checks/runs' : 'native-progress/runs', {
    native_only: nativeOnly, full_contracts: fullContracts, preflight: preflightSummary,
  });
  appendFileSync(run.log, JSON.stringify({ preflight: preflightSummary }) + '\n');
  if (preflightSummary.passed) await validate(run);
  else run.update({ status: 'finished', exit: 1, duration_ms: preflightSummary.duration_ms, finished_at: new Date().toISOString() });
}

async function validate(run) {
  const sourceDigest = sha256(JSON.stringify(sources));
  const targets = [...new Set([...credited.flatMap(component => component.targets), 'internal_driver_transport', 'local_deploy_pipeline', 'local_deploy_host'])];
  const plan = validationPlan(root, targets, fullContracts, credited);
  const commands = nativeOnly ? plan.nativeCommands : plan.commands;
  const checks = [];
  writeEvidence(join(run.directory, 'sources.json'), sources);
  run.update({ source_sha256: sourceDigest, checks });
  let interrupted = false;
  let child;
  const stop = signal => { interrupted = true; child?.kill(signal); };
  const terminate = () => stop('SIGTERM');
  const cancel = () => stop('SIGINT');
  process.on('SIGTERM', terminate);
  process.on('SIGINT', cancel);
  try {
    for (const args of commands) {
      if (interrupted) break;
      const stageStart = performance.now();
      const stage = { args: args.map(arg => arg.startsWith(root) ? arg.slice(root.length) : arg), started_at: new Date().toISOString() };
      console.error(`[rust gate] starting ${stage.args.slice(0, 2).join(' ')}`);
      child = spawn(process.execPath, args, { cwd: root, stdio: ['ignore', 'pipe', 'pipe'] });
      const pending = new Set(plan.requiredCases(args));
      if (pending.size) {
        createInterface({ input: child.stdout, crlfDelay: Infinity }).on('line', line => recordPassingCase(pending, line));
      }
      const result = await recordChild(child, run.log, child_pid => run.update({ active: { ...stage, child_pid } }));
      if (result.exit === 0 && pending.size) {
        stage.missing_cases = [...pending];
        console.error(`[rust gate] missing passing tests: ${stage.missing_cases.join(', ')}`);
      }
      checks.push({ ...stage, ...result, duration_ms: Math.round(performance.now() - stageStart) });
      child = undefined;
      run.update({ active: null, checks });
      if (result.exit !== 0 || pending.size) break;
    }
  } finally {
    process.off('SIGTERM', terminate);
    process.off('SIGINT', cancel);
  }
  const testExit = !interrupted && checks.length === commands.length && checks.every(check => check.exit === 0 && !check.missing_cases) ? 0 : 1;
  const sourcesUnchanged = JSON.stringify(sources) === JSON.stringify(fingerprint(known, credited));
  const passed = testExit === 0 && sourcesUnchanged;
  if (nativeOnly) {
    // Native tests alone cannot establish reference parity or replace its last report.
    run.update({ status: 'finished', exit: passed ? 0 : 1, sources_unchanged: sourcesUnchanged,
      duration_ms: Math.round(performance.now() - started), finished_at: new Date().toISOString() });
    console.log(JSON.stringify({ passed, native_only: true, checks: checks.length, log: run.log }));
    if (!passed) process.exitCode = 1;
    return;
  }
  const report = {
    format: 1, generated_at: new Date().toISOString(), passed, test_exit: testExit,
    sources_unchanged: sourcesUnchanged, source_sha256: sourceDigest, inventory_total: inventoryTotal,
    verified_components: passed ? credited.length : 0,
    verified_percent: passed && inventoryTotal > 0 ? Number((100 * credited.length / inventoryTotal).toFixed(2)) : 0,
    replacement_ready: false, full_contracts: fullContracts, checks, targets, sources, components: credited,
  };
  const reportPath = join(run.directory, 'report.json');
  writeEvidence(reportPath, report);
  writeEvidence(join(evidenceDirectory(root, 'native-progress'), 'report.json'), report);
  run.update({ status: 'finished', exit: passed ? 0 : 1, duration_ms: Math.round(performance.now() - started), finished_at: new Date().toISOString(), report: reportPath });
  console.log(JSON.stringify({ passed, verified: report.verified_components, total: inventoryTotal, percent: report.verified_percent, report: reportPath }));
  if (!passed) process.exitCode = 1;
}
