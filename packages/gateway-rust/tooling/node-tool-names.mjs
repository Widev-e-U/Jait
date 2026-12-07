// Lists every tool name the Node gateway's createToolRegistry registers when every optional
// dependency is present. Each dependency is a universal inert proxy, so conditional groups
// (email, calendar, messenger, browser workflows, ...) register too. Tool factories must stay
// side-effect free at create time (the same contract extract-tool-metadata.mjs relies on).
//
// Usage: bun packages/gateway-rust/tooling/node-tool-names.mjs [--write | --check]
// The plain Node inventory reads the generated docs/node-tools.json snapshot.
import { readFileSync, writeFileSync } from 'node:fs';

function inert() {
  const target = function () {};
  const proxy = new Proxy(target, {
    get(_target, key) {
      if (key === Symbol.toPrimitive) return () => '';
      if (key === Symbol.iterator) return function* () {};
      if (key === 'then') return undefined;
      if (key === 'toString') return () => '';
      return proxy;
    },
    apply() { return proxy; },
    construct() { return proxy; },
    has() { return true; },
  });
  return proxy;
}

const [mode, ...rest] = process.argv.slice(2);
if (rest.length || (mode !== undefined && !['--write', '--check'].includes(mode))) {
  console.error('usage: bun tooling/node-tool-names.mjs [--write | --check]');
  process.exit(2);
}
const { createToolRegistry } = await import('../../gateway/src/tools/index.ts');
const deps = new Proxy({}, { get: (_target, key) => (key === 'then' ? undefined : inert()) });
const registry = createToolRegistry(inert(), deps);
const names = registry.list().map((tool) => tool.name).sort();
const json = JSON.stringify(names, null, 2) + '\n';
const snapshot = new URL('../docs/node-tools.json', import.meta.url);
if (mode === '--write') {
  writeFileSync(snapshot, json);
} else if (mode === '--check') {
  if (readFileSync(snapshot, 'utf8') !== json) {
    console.error('Node tool snapshot is stale. Run bun tooling/node-tool-names.mjs --write.');
    process.exitCode = 1;
  } else {
    console.log(`Node tool snapshot matches the live registry (${names.length} names).`);
  }
} else {
  process.stdout.write(json);
}
