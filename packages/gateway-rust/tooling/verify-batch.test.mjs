import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { verifyBatch } from './verify-batch.mjs';

// Keep the exact selector list honest as new recovery scenarios are added.
const recoverySource = readFileSync(new URL('../tests/chat/recovery.rs', import.meta.url), 'utf8');
const recovery = [...recoverySource.matchAll(/(#\[cfg\(unix\)\]\s+)?#\[tokio::test\]\s+async fn (\w+)\(/g)]
  .filter(match => !match[1] || process.platform !== 'win32')
  .map(match => 'recovery::' + match[2]);
const steering = 'thread_steer_replaces_a_turn_waiting_for_consent_through_the_binary';

function pass(onLine, names) {
  for (const name of names) onLine(`test ${name} ... ok`);
  onLine(`test result: ok. ${names.length} passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.01s`);
}

test('batches library filters and the two isolated contract suites once per runner', async () => {
  assert.ok(recovery.length > 0);
  const calls = [];
  await verifyBatch(['--recovery', '--lib', 'stop_and_send', '--steering', '--lib', 'team::', '--recovery', '--lib', 'stop_and_send'],
    async (args, onLine) => {
      calls.push(args);
      if (calls.length === 1) pass(onLine, ['chat::stop_and_send_failure', 'routes::team::delivery']);
      else {
        pass(onLine, recovery);
        pass(onLine, [steering]);
      }
      return 0;
    });
  assert.equal(calls.length, 2);
  assert.deepEqual(calls[0], ['packages/gateway-rust/run.mjs', 'test', '-p', 'jait-gateway', '--lib', '--', 'stop_and_send', 'team::']);
  assert.deepEqual(calls[1].slice(0, 8), [
    'tests/contract/run.mjs', 'test', '--test', 'gateway_rust_chat_sessions', '--test', 'gateway_rust_thread_turns', '--', '--exact',
  ]);
  assert.deepEqual(calls[1].slice(8).sort(), [...recovery, steering].sort());
});

test('a single contract request skips native builds and unrelated targets', async () => {
  await verifyBatch(['--steering'], async (args, onLine) => {
    assert.deepEqual(args, ['tests/contract/run.mjs', 'test', '--test', 'gateway_rust_thread_turns', '--', '--exact', steering]);
    pass(onLine, [steering]);
    return 0;
  });
});

test('rejects invalid selectors before launching either build', async () => {
  for (const args of [[], ['--lib'], ['--lib', ''], ['--lib', '--ignored'], ['--lib', 'a', '--test', 'other'], ['--lib', 'a b']]) {
    await assert.rejects(verifyBatch(args, () => assert.fail('unexpected build')), /Expected --lib/);
  }
});

test('successful exit and another passing match cannot hide a missing or ignored filter', async () => {
  await assert.rejects(verifyBatch(['--lib', 'one', '--lib', 'two'], async (_, onLine) => {
    onLine('test tests::two ... ignored');
    pass(onLine, ['tests::one']);
    return 0;
  }), /Missing passing tests for: two/);
});

test('similar names and empty or incomplete suites cannot substitute for exact contracts', async () => {
  await assert.rejects(verifyBatch(['--steering'], async (_, onLine) => {
    pass(onLine, [steering + '_extra']);
    return 0;
  }), /Missing passing tests/);
  await assert.rejects(verifyBatch(['--recovery', '--steering'], async (_, onLine) => {
    pass(onLine, [...recovery, steering]);
    pass(onLine, []);
    return 0;
  }), /Expected 2 nonempty/);
});

test('stops before contracts on a failed or cancelled library command even if names passed', async () => {
  for (const exit of [101, null]) {
    const calls = [];
    await assert.rejects(verifyBatch(['--lib', 'chat', '--steering'], async (args, onLine) => {
      calls.push(args);
      pass(onLine, ['chat::stop']);
      return exit;
    }), /run.mjs failed/);
    assert.equal(calls.length, 1);
  }
});
