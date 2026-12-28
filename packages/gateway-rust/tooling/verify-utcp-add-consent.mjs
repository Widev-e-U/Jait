import assert from 'node:assert/strict';
import { join } from 'node:path';
import { ConsentAwareExecutor } from '../../gateway/src/security/consent-executor.ts';
import { ConsentManager } from '../../gateway/src/security/consent-manager.ts';
import { TrustEngine } from '../../gateway/src/security/trust-engine.ts';
import { ToolRegistry } from '../../gateway/src/tools/registry.ts';
import { createUtcpAddManualTool, loadUtcpManualConfigs } from '../../gateway/src/tools/utcp-server-tools.ts';

const directory = process.env.JAIT_DISPOSABLE_DIR;
assert.ok(directory, 'Run with the project artifact retention helper');
const input = { name: 'Manual 0', url: 'http://127.0.0.1:19876/manual' };

async function runCase(mode) {
  const configPath = join(directory, mode + '.json');
  const context = {
    userId: 'owner', sessionId: mode, actionId: 'add-' + mode,
    projectRoot: directory, requestedBy: 'chat', runtimeMode: 'guarded',
  };
  let discoveries = 0;
  const registry = new ToolRegistry();
  const definition = createUtcpAddManualTool({
    configPath,
    users: { findById: id => ({ id }), isOwner: id => id === context.userId },
    manager: {
      getConfigs: () => [], removeManual() {}, addManual() {},
      connect: async () => {
        discoveries += 1;
        return { status: 'disconnected' };
      },
    },
  });
  registry.register(definition);
  const consent = new ConsentManager({ defaultTimeoutMs: 2000 });
  const executor = new ConsentAwareExecutor({
    toolRegistry: registry, consentManager: consent, trustEngine: new TrustEngine(),
    permissions: new Map(), sessionApprovals: new Set(),
  });

  if (mode === 'session-approval') consent.enableApproveAllForSession(context.sessionId);
  const resultPromise = executor.execute(definition.name, input, context);
  if (mode === 'session-approval') {
    assert.equal(consent.pendingCount, 0);
  } else {
    assert.equal(consent.pendingCount, 1);
    const [request] = consent.listPending(context.sessionId);
    assert.equal(request.actionId, context.actionId);
    assert.equal(request.policy.consentLevel, 'dangerous');
    assert.equal(request.individualApproval, undefined);
    assert.equal(discoveries, 0);
    assert.equal(await Bun.file(configPath).exists(), false);
    const responded = mode === 'rejected'
      ? consent.reject(request.id, 'click')
      : consent.approve(request.id, 'click', undefined, 'once');
    assert.equal(responded, true);
  }

  const result = await resultPromise;
  if (mode === 'rejected') {
    assert.equal(result.ok, false);
    assert.equal(discoveries, 0);
    assert.equal(await Bun.file(configPath).exists(), false);
  } else {
    assert.equal(result.ok, true, result.message);
    assert.equal(discoveries, 1);
    const saved = await loadUtcpManualConfigs(configPath);
    assert.deepEqual(saved.map(row => [row.id, row.ownerId, row.callTemplate.url]), [
      ['manual_0', context.userId, input.url],
    ]);
  }
}

for (const mode of ['explicit-once', 'rejected', 'session-approval']) {
  await runCase(mode);
}
console.log('TypeScript saved after an explicit one-time approval, rejected a denial, and saved under session-wide approval without a new prompt.');
