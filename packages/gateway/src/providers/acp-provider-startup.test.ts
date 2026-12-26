import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, it } from 'vitest';
import { AcpProvider } from './acp-provider.js';
import { ProviderSnapshotCache } from './provider-snapshot.js';
import { ProviderRegistry } from './registry.js';

it('disables an installed ACP launcher after initialization fails and recovers after refresh', async () => {
  const root = join(import.meta.dirname, '../../../../.jait/artifacts');
  mkdirSync(root, { recursive: true });
  const directory = mkdtempSync(join(root, 'acp-startup-'));
  const script = join(directory, 'agent.cjs');
  const agentScript = (fail: boolean) => `
    require('node:readline').createInterface({ input: process.stdin }).on('line', line => {
      const request = JSON.parse(line);
      const response = ${fail}
        ? { error: { code: -32603, message: 'Junie startup failed' } }
        : { result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] } };
      process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: request.id, ...response }) + '\\n');
    });
  `;
  writeFileSync(script, agentScript(true));
  const provider = new AcpProvider({ id: 'junie-account', providerType: 'junie', name: 'Junie', description: '', command: process.execPath, args: [script], auth: 'acp' });
  const registry = new ProviderRegistry();
  registry.register(provider);
  const cache = new ProviderSnapshotCache(registry);
  try {
    const [failed] = await cache.get(true);
    expect(failed).toMatchObject({ installed: true, available: false, auth: { login: false, logout: false, authenticated: null } });
    expect(failed.unavailableReason).toContain('Junie startup failed');
    expect(failed.auth?.detail).toBe(failed.unavailableReason);
    // A second launcher check must not erase the cached startup failure.
    expect((await cache.get(true))[0].available).toBe(false);
    writeFileSync(script, agentScript(false));
    provider.resetModels();
    expect((await cache.get(true))[0]).toMatchObject({ installed: true, available: true, unavailableReason: undefined });
  } finally {
    await provider.dispose();
    rmSync(directory, { recursive: true, force: true });
  }
});

it('only disables the native Muse sandbox in full-access mode', () => {
  const launcher = join(import.meta.dirname, 'acp-binary-launcher.ts');
  const encodedSpec = Buffer.from(JSON.stringify({ args: ['acp'] })).toString('base64url');
  const provider = new AcpProvider({
    id: 'muse-code',
    providerType: 'muse-code',
    name: 'Muse Code',
    description: '',
    command: process.execPath,
    args: [launcher, encodedSpec],
    registry: { id: 'muse-code', version: '1.5.1', distribution: 'binary' },
  });

  expect((provider as any).spawnArgs('supervised')).toEqual([launcher, encodedSpec]);
  expect((provider as any).spawnArgs('full-access')).toEqual([launcher, encodedSpec, '--disable-sandbox']);
  expect((provider as any).spawnArgs('supervised', { hasMcpServers: true })).toEqual([launcher, encodedSpec, '--trust-workspace']);
  expect((provider as any).spawnArgs('full-access', { hasMcpServers: true })).toEqual([launcher, encodedSpec, '--disable-sandbox', '--trust-workspace']);

  const direct = new AcpProvider({
    id: 'muse-code-direct',
    providerType: 'muse-code',
    name: 'Muse Code',
    description: '',
    command: '/usr/bin/muse',
    args: ['acp'],
  });
  expect((direct as any).spawnArgs('full-access')).toEqual(['acp', '--disable-sandbox']);
  expect((direct as any).spawnArgs('full-access', { hasMcpServers: true })).toEqual(['acp', '--disable-sandbox', '--trust-workspace']);

  const nodeHosted = new AcpProvider({
    id: 'muse-code-node-hosted',
    providerType: 'muse-code',
    name: 'Muse Code',
    description: '',
    command: process.execPath,
    args: ['-e', 'process.exit(0)'],
  });
  expect((nodeHosted as any).spawnArgs('full-access')).toEqual(['-e', 'process.exit(0)']);
});

it.each(['supervised', 'full-access'] as const)('respects %s mode for the Muse adapter sandbox', async (mode) => {
  const script = `
    const reply = (request, result) => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: request.id, result }) + '\\n');
    require('node:readline').createInterface({ input: process.stdin }).on('line', line => {
      const request = JSON.parse(line);
      if (request.method === 'initialize') {
        if ((process.env.MUSE_CODE_ACP_ALLOW_YOLO === '1') !== ${mode === 'full-access'}) {
          process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: request.id, error: { code: -32603, message: 'missing sandbox opt-in' } }) + '\\n');
          return;
        }
        reply(request, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
      } else if (request.method === 'session/new') {
        reply(request, { sessionId: 'muse-adapter-session', configOptions: [{
          id: 'sandbox', name: 'OS sandbox', type: 'select', currentValue: 'enabled',
          options: [{ value: 'enabled', name: 'enabled' }, { value: 'disabled', name: 'disabled' }],
        }] });
      } else if (request.method === 'session/set_config_option') {
        if (request.params.configId !== 'sandbox' || request.params.value !== 'disabled') {
          process.stdout.write(JSON.stringify({ jsonrpc: '2.0', id: request.id, error: { code: -32602, message: 'wrong sandbox selection' } }) + '\\n');
          return;
        }
        process.stdout.write(JSON.stringify({
          jsonrpc: '2.0', method: 'session/update',
          params: { sessionId: 'muse-adapter-session', update: {
            sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'sandbox-disabled' },
          } },
        }) + '\\n');
        reply(request, { configOptions: [] });
      } else if (request.method === 'session/set_mode' || request.method === 'session/close') {
        reply(request, {});
      }
    });
  `;
  const provider = new AcpProvider({
    id: 'muse-adapter-test',
    providerType: 'muse',
    name: 'Muse Code',
    description: '',
    command: process.execPath,
    args: ['-e', script, '@bex-co/muse-code-acp'],
  });
  const events: any[] = [];
  provider.onEvent(event => events.push(event));
  try {
    const session = await provider.startSession({
      threadId: 'thread-muse-adapter',
      mode,
      workingDirectory: process.cwd(),
    });
    expect(session.status).toBe('running');
    const disabled = { type: 'token', sessionId: session.id, content: 'sandbox-disabled' };
    if (mode === 'full-access') {
      expect(events).toContainEqual(disabled);
      provider.setRuntimeMode(session.id, 'supervised');
      expect(session.status).toBe('completed');
    } else {
      expect(events).not.toContainEqual(disabled);
    }
  } finally {
    await provider.dispose();
  }
});
