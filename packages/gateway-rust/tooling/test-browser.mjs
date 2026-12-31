// Run the one test that requires real Chromium. Cargo alone also succeeds for zero matches.
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const { chromium } = createRequire(new URL('../../gateway/package.json', import.meta.url))('playwright');
const executable = chromium.executablePath();
if (!existsSync(executable)) {
  throw new Error('Chromium is required. See docs/tool-testing.md for browser setup.');
}

const test = 'runtime::preview_docker::tests::chromium::native_browser_controls';
const result = spawnSync(process.execPath, [
  'packages/gateway-rust/run.mjs', 'test', '--lib', '--', '--ignored', '--exact', test, '--format=pretty', '--color=never',
], {
  cwd: root,
  env: { ...process.env, JAIT_TEST_CHROMIUM: executable },
  stdio: ['ignore', 'pipe', 'inherit'],
  encoding: 'utf8',
});
if (result.error) throw result.error;
process.stdout.write(result.stdout);
if (result.status !== 0) process.exitCode = result.status ?? 1;
else if (!result.stdout.split(/\r?\n/).includes(`test ${test} ... ok`)) {
  throw new Error(`Required native Chromium test did not run: ${test}`);
}
