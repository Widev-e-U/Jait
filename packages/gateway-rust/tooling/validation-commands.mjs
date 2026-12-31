import { existsSync } from 'node:fs';
import { join } from 'node:path';

// Native ledger targets can be library paths, native integration suites,
// individual tests in those suites, or suites in the separate contract crate.
export function validationPlan(root, targets, fullContracts = false, credited = []) {
  const path = file => join(root, file);
  const native = path('packages/gateway-rust/run.mjs');
  const suites = new Set();
  const libraryCases = [];
  const integrationCases = [];
  const contracts = [];
  for (const target of targets) {
    if (target.includes('::')) {
      libraryCases.push(target);
      continue;
    }
    if (!/^[\w-]+$/.test(target)) throw new Error(`Invalid validation target: ${target}`);
    if (existsSync(path(`tests/contract/tests/${target}.rs`))) {
      contracts.push(target);
      continue;
    }
    const files = credited.filter(row => row.targets.includes(target)).flatMap(row => row.contracts);
    const candidates = new Set(files.map(file => /^packages\/gateway-rust\/tests\/([\w-]+)\.rs$/.exec(file)?.[1]).filter(Boolean));
    if (candidates.has(target)) {
      suites.add(target);
    } else if (candidates.size === 1) {
      suites.add([...candidates][0]);
      integrationCases.push(target);
    } else {
      throw new Error(`Unknown or ambiguous validation target: ${target}`);
    }
  }
  const selectors = names => [...names].flatMap(name => ['--test', name]);
  const nativeCommands = [
    ['--test', path('packages/gateway-rust/tooling/parallel-contracts.test.mjs'), path('packages/gateway-rust/tooling/progress.test.mjs'), path('packages/gateway-rust/tooling/rust-build-queue.test.mjs')],
    [native, 'fmt'],
    [native, 'clippy', '--all-targets', '--', '-D', 'warnings'],
    [native, 'test', '--lib'],
  ];
  if (suites.size) nativeCommands.push([native, 'test', '--no-fail-fast', ...selectors(suites)]);
  // Comparison tests can invoke the retired implementation even inside a Rust suite.
  const commands = nativeCommands.map(args => args[0] === native && args[1] === 'test'
    ? [...args, '--features', 'jait-gateway/reference-tests'] : args);
  if (fullContracts || contracts.length) {
    commands.push([path('tests/contract/run.mjs'), 'test', ...(fullContracts ? [] : ['--no-fail-fast', ...selectors(contracts)])]);
  }
  return { commands, nativeCommands, requiredCases: args => args[0] !== native || args[1] !== 'test' ? []
    : args.includes('--lib') ? libraryCases : integrationCases };
}

export function validationCommands(root, targets, fullContracts = false) {
  return validationPlan(root, targets, fullContracts).commands;
}

// A successful suite with a removed, renamed or ignored case is insufficient.
export function recordPassingCase(pending, line) {
  const name = /^test ([\w:]+) \.\.\. ok$/.exec(line)?.[1];
  if (!name) return;
  pending.delete(name);
  for (const target of pending) {
    if (target.endsWith('::') && name.startsWith(target)) pending.delete(target);
  }
}
