import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import Fastify from 'fastify';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AppConfig } from '../config.js';
import { signAuthToken } from '../security/http-auth.js';
import { SandboxManager } from '../security/sandbox-manager.js';
import { profileBrowserArgs } from '../security/profile-browser.js';
import { BrowserProfiles, browserProfiles } from '../services/browser-profiles.js';
import { privateBrowserOwner, privateViewerToken, registerBrowserProfiles } from './browser-profiles.js';

const secret = 'browser-profile-test-secret';
async function fixture() {
  vi.stubEnv('JAIT_STATE_DIR', mkdtempSync(join(tmpdir(), 'profiles-')));
  const app = Fastify();
  const sandbox = new SandboxManager();
  const start = vi.spyOn(sandbox, 'startBrowserSandbox').mockResolvedValue({
    containerName: 'test', novncPort: 45120, vncPort: 45121, novncUrl: 'test',
  });
  const stop = vi.spyOn(sandbox, 'stopProfileBrowser').mockResolvedValue();
  registerBrowserProfiles(app, { jwtSecret: secret } as AppConfig, sandbox);
  const call = async (owner: string, payload?: Record<string, unknown>) => app.inject({
    method: payload ? 'POST' : 'GET', url: '/api/browser-profiles', payload,
    headers: owner ? { authorization: `Bearer ${await signAuthToken({ id: owner, username: owner }, secret)}` } : {},
  });
  const created = await call('alice', { action: 'create', name: 'Work' });
  const id = created.json().profiles[0].id;
  return { app, start, stop, call, id };
}
afterEach(() => { vi.unstubAllEnvs(); vi.restoreAllMocks(); });

describe('browser profiles', () => {
  it('scopes profile selection to the owner and persists it across restarts', async () => {
    const { call, id, app } = await fixture();
    expect((await call('')).statusCode).toBe(401);
    expect((await call('bob')).json().profiles).toEqual([]);
    expect((await call('bob', { action: 'select', target: 'agents', id })).statusCode).toBe(409);
    expect((await call('alice', { action: 'create', name: '  ' })).statusCode).toBe(400);
    await call('alice', { action: 'select', target: 'teams', id });
    await call('alice', { action: 'rename', id, name: 'Office' });
    expect(new BrowserProfiles().read('alice')).toEqual({ profiles: [{ id, name: 'Office' }], teams: id, agents: null });
    expect(() => profileBrowserArgs('../volume')).toThrow();
    await app.close();
  });

  it('excludes agent and Teams sessions during setup and revokes the viewer on close', async () => {
    const { call, id, start, stop, app } = await fixture();
    for (const target of ['agents', 'teams']) await call('alice', { action: 'select', target, id });
    const opened = await call('alice', { action: 'open', id, store: true });
    expect(opened.statusCode).toBe(200);
    expect(start.mock.calls[0]?.[0]).toMatchObject({ mountMode: 'none', setup: 'store' });
    expect(start.mock.calls[0]?.[0].cdpPort).toBeUndefined();
    expect(privateBrowserOwner(45120)).toBe('alice');
    expect(privateViewerToken(45120)).toBeTruthy();
    expect(opened.body).not.toContain(privateViewerToken(45120));
    await call('bob', { action: 'close', id });
    expect(stop).not.toHaveBeenCalled();
    expect(() => browserProfiles.acquire('alice', 'agents')).toThrow(/busy/);
    expect(() => browserProfiles.acquire('alice', 'teams')).toThrow(/busy/);
    await call('alice', { action: 'close', id });
    expect(privateBrowserOwner(45120)).toBeUndefined();
    const lease = browserProfiles.acquire('alice', 'teams')!;
    expect(lease.key).toBe(start.mock.calls[0]?.[0].profileKey);
    expect((await call('alice', { action: 'open', id })).statusCode).toBe(409);
    lease.release();
    await app.close();
  });

  it('releases failed starts and closes active setups on shutdown', async () => {
    const { call, id, start, stop, app } = await fixture();
    start.mockRejectedValueOnce(new Error('runtime unavailable'));
    expect((await call('alice', { action: 'open', id })).statusCode).toBe(503);
    expect((await call('alice', { action: 'open', id })).statusCode).toBe(200);
    await app.close();
    expect(stop).toHaveBeenCalledWith('test');
    expect(browserProfiles.busy('alice', id)).toBeUndefined();
  });
});
