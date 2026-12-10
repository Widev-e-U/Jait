import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../../', import.meta.url));

test('translated peers preserve each-row bindings, computed keys, import mocks and mock cleanup', () => {
  const base = join(root, '.jait/artifacts/translator-regressions');
  mkdirSync(base, { recursive: true });
  const project = mkdtempSync(join(base, 'project-'));
  const put = (path, text) => {
    mkdirSync(join(project, path, '..'), { recursive: true });
    writeFileSync(join(project, path), text);
  };
  try {
    symlinkSync(join(root, 'node_modules'), join(project, 'node_modules'), 'dir');
    put('package.json', '{"type":"module"}');
    for (const file of ['translate-tail-tests.mjs', 'source-gates.mjs']) {
      mkdirSync(join(project, 'tests/contract/tooling'), { recursive: true });
      copyFileSync(join(root, 'tests/contract/tooling', file), join(project, 'tests/contract/tooling', file));
    }
    mkdirSync(join(project, 'tests/contract/drivers/tailstatic'), { recursive: true });
    mkdirSync(join(project, 'tests/contract/tests'), { recursive: true });
    copyFileSync(join(root, 'tests/contract/drivers/tailmock.ts'), join(project, 'tests/contract/drivers/tailmock.ts'));
    put('tests/contract/drivers/tailtransport.ts', 'export function observe() {}');
    put('tests/contract/tests/support/tail_assertions.rs', '');
    put('tests/contract/coverage.json', JSON.stringify({
      test_files: [{ path: 'packages/gateway/src/example.test.ts', cases: [] }],
    }));
    put('packages/gateway/src/subject.ts', 'export const value = "original";');
    put('packages/gateway/src/example.test.ts', `
import { it, expect, vi } from 'vitest';
import { value } from './subject.js';
vi.mock(import('./subject.js'), () => ({ value: 'mocked' }));
const issuer = 'outer';
it.each([{ issuer }])('keeps the outer row value', ({ issuer }) => {
  expect(issuer).toBe('outer');
});
it('preserves computed keys', () => {
  const item = { id: 'runtime-key' };
  expect({ 'runtime-key': 3 }).toEqual({ [item.id]: 3 });
  expect({ fixed: 4 }).toEqual({ ['fixed']: 4 });
});
it('loads the import-form mock', () => {
  expect(value).toBe('mocked');
});
it('marks unavailable capability probes as unresolved', async () => {
  try { throw new Error('missing capability'); } catch { return; }
  expect(true).toBe(true);
});
`);
    const generated = spawnSync(process.execPath, [join(project, 'tests/contract/tooling/translate-tail-tests.mjs')], {
      cwd: project, encoding: 'utf8', timeout: 30_000,
    });
    assert.equal(generated.status, 0, generated.stderr);
    const rust = readFileSync(join(project, 'tests/contract/tests/tail_static.rs'), 'utf8');
    assert.match(rust, /#\[ignore = "original source skip or capability gate; unresolved"\]/);
    assert.match(rust, /"dynamic":true/);
    assert.doesNotMatch(rust, /"undefined":3/);
    const fixture = readdirSync(join(project, 'tests/contract/drivers/tailstatic'))[0];
    const path = './tailstatic/' + fixture;
    const source = readFileSync(join(project, 'tests/contract/drivers', path), 'utf8');
    const names = [...source.matchAll(/case "(tailstatic_[^"]+)":/g)].map(match => match[1]);
    put('tests/contract/drivers/check.test.ts', `
import { strict as assert } from 'node:assert';
import { test } from 'bun:test';
import { vi } from './tailmock.ts';
import { run } from ${JSON.stringify(path)};
test('executes translated fixtures and mock lifecycle operations', async () => {
  const [binding, keys, imported] = await Promise.all(${JSON.stringify(names.slice(0, 3))}.map(run));
  assert.equal(binding[0].actual.value, 'outer');
  assert.deepEqual(keys[0].other.value, { 'runtime-key': 3 });
  assert.equal(imported[0].actual.value, 'mocked');
  const object = { method: () => 'original' };
  const spy = vi.spyOn(object, 'method').mockReturnValue('replacement');
  assert.equal(object.method(), 'replacement');
  vi.clearAllMocks();
  assert.equal(spy.mock.calls.length, 0);
  assert.equal(object.method(), 'replacement');
  const fn = vi.fn(() => 'configured');
  fn();
  vi.resetAllMocks();
  assert.equal(fn.mock.calls.length, 0);
  vi.restoreAllMocks();
  assert.equal(object.method(), 'original');
});
`);
    const bun = process.env.JAIT_CONTRACT_BUN ?? 'bun';
    const executed = spawnSync(bun, ['--no-env-file', 'test', 'tests/contract/drivers/check.test.ts'], {
      cwd: project, encoding: 'utf8', timeout: 30_000,
      env: { ...process.env, __JAIT_CLI: '1' },
    });
    assert.equal(executed.status, 0, executed.stdout + executed.stderr);
  } finally {
    rmSync(project, { recursive: true, force: true });
  }
});
