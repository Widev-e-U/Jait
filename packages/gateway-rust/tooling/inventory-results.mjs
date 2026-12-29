// Join one completed Cargo run to the current inventory. A test name is scoped
// to its binary. Missing, ignored and incomplete suites never count as passes.
import { readFileSync } from 'node:fs';
import { basename, join } from 'node:path';
import { pathToFileURL } from 'node:url';

function cargoResults(log) {
  const results = new Map();
  let target;
  let suite;
  let diagnostics = false;
  const failedNames = new Set();
  for (const raw of log.split(/\r?\n/)) {
    const line = raw.replaceAll('\\', '/');
    // libtest prints captured stdout between two failures: headings. It can
    // contain a whole nested Cargo run. Only the original failure list and
    // failed summary close this section, never a copied suite heading.
    if (target && line === 'failures:') {
      diagnostics = true;
      failedNames.clear();
      continue;
    }
    if (diagnostics) {
      const failure = /^    ([\w:]+)$/.exec(line);
      if (failure) failedNames.add(failure[1]);
      if (!/^test result: FAILED\./.test(line) || !failedNames.size) continue;
      const expected = [...suite].filter(([, state]) => state === 'FAILED');
      if (expected.length !== failedNames.size
          || expected.some(([key]) => !failedNames.has(key.slice(target.length + 2)))) continue;
      diagnostics = false;
    }
    const heading = /^\s*Running (tests\/[\w/-]+\.rs) \(/.exec(line);
    if (heading) {
      target = heading[1];
      suite = new Map();
      continue;
    }
    if (!target) continue;
    if (/^test result: (ok|FAILED)\./.test(line)) {
      for (const [key, state] of suite) {
        // A duplicate occurrence cannot erase a previous failure.
        if (!results.has(key) || state !== 'ok') results.set(key, state);
      }
      target = undefined;
      continue;
    }
    const test = /^test ([\w:]+) \.\.\. (ok|FAILED|ignored)\b/.exec(line);
    if (test) {
      const key = `${target}::${test[1]}`;
      if (!suite.has(key) || test[2] !== 'ok') suite.set(key, test[2]);
    }
  }
  return results;
}

export function inventoryResults(inventory, run, log) {
  if (run.mode !== 'test' || run.status !== 'finished' || !Number.isInteger(run.exit) || run.signal) {
    throw new Error('Expected a finished gateway test run with an exit code');
  }
  const outcomes = cargoResults(log);
  const counts = {};
  const gaps = [];
  let passed = 0;
  for (const group of ['http', 'ws', 'services']) {
    counts[group] = { passed: 0, total: inventory[group].length };
    for (const row of inventory[group]) {
      const tests = (row.binaryTests ?? []).map(({ file, name }) => {
        const key = `${file}::${name}`;
        return { key, outcome: outcomes.get(key) ?? 'missing' };
      });
      if (row.status === 'native-tested' && tests.length > 0 && tests.every(t => t.outcome === 'ok')) {
        counts[group].passed++;
        passed++;
      } else {
        const entry = row.path ? `${row.method} ${row.path}` : row.name ?? `${row.direction} ${row.type}`;
        gaps.push({ group, entry, status: row.status, tests: tests.filter(t => t.outcome !== 'ok') });
      }
    }
  }
  const total = passed + gaps.length;
  if (!total) throw new Error('Expected a nonempty gateway API inventory');
  return { exit: run.exit, passed, total, percentage: Number((100 * passed / total).toFixed(2)), counts, gaps };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const directory = process.argv[2];
  if (!directory || process.argv.length !== 3) throw new Error('Usage: node inventory-results.mjs <cargo-run-directory>');
  const inventory = JSON.parse(readFileSync(new URL('../docs/api-inventory.json', import.meta.url), 'utf8'));
  const metadata = JSON.parse(readFileSync(join(directory, 'run.json'), 'utf8'));
  const report = inventoryResults(inventory, metadata, readFileSync(join(directory, 'validation.log'), 'utf8'));
  console.log(JSON.stringify({ run: basename(directory), ...report }, null, 2));
  if (report.exit !== 0 || report.gaps.length) process.exitCode = 1;
}
