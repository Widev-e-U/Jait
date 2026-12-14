import { runInNewContext } from 'node:vm';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { applyCommand, pickRefreshToken, removeCommand, tenantApplyCommand, TeamsReauthService } from './bridge-reauth.js';

const CID = '5e3ce6c0-2b1f-4285-8d4b-75ee78787346';
const url = 'https://login.microsoftonline.com/common/oauth2/v2.0/token';
const token = 'r'.repeat(120);
const entry = (over: Record<string, unknown> = {}) => ({
  url, status: 200,
  requestBody: { text: `client_id=${CID}&grant_type=authorization_code` },
  responseBody: { text: JSON.stringify({ refresh_token: token }) },
  ...over,
});

describe('pickRefreshToken', () => {
  it('returns the refresh token of the Teams web client', () => {
    expect(pickRefreshToken([entry()])).toBe(token);
  });
  it('waits for a response for the selected tenant instead of accepting the home tenant', () => {
    const guest = '11111111-1111-1111-1111-111111111111';
    const home = '22222222-2222-2222-2222-222222222222';
    const idToken = (tid: string) => `header.${Buffer.from(JSON.stringify({ tid })).toString('base64url')}.signature`;
    const response = (tid: string) => ({ text: JSON.stringify({ refresh_token: token, id_token: idToken(tid) }) });
    expect(pickRefreshToken([entry({ responseBody: response(home) })], guest)).toBeNull();
    expect(pickRefreshToken([entry({ responseBody: response(home) }), entry({ responseBody: response(guest) })], guest)).toBe(token);
    expect(pickRefreshToken([entry({ url: `https://login.microsoftonline.com/${guest}/oauth2/v2.0/token` })], guest)).toBe(token);
    expect(pickRefreshToken([entry({ url: `https://login.microsoftonline.com/${guest}/oauth2/v2.0/token`, responseBody: response(home) })], guest)).toBeNull();
    expect(pickRefreshToken([entry()], guest)).toBeNull();
    expect(pickRefreshToken([entry({ responseBody: response(guest), requestBody: null })], guest)).toBeNull();
    expect(pickRefreshToken([entry({ url: `https://example.com/${guest}/oauth2/v2.0/token`, responseBody: response(guest) })], guest)).toBeNull();
    expect(pickRefreshToken([entry({ responseBody: { text: JSON.stringify({ refresh_token: token, id_token: 'bad' }) } })], guest)).toBeNull();
  });
  it('ignores other clients, failures and short tokens', () => {
    expect(pickRefreshToken([entry({ requestBody: { text: 'client_id=other' } })])).toBeNull();
    expect(pickRefreshToken([entry({ status: 400 })])).toBeNull();
    expect(pickRefreshToken([entry({ responseBody: { text: '{"refresh_token":"short"}' } })])).toBeNull();
    expect(pickRefreshToken([entry({ responseBody: { text: '{"refresh' } })])).toBeNull();
  });
});

describe('removeCommand', () => {
  it('derives the remove script next to the apply script', () => {
    expect(removeCommand({ JAIT_TEAMS_REAUTH_CMD: 'ssh a@b /x/teams-reauth.sh' })).toBe('ssh a@b /x/teams-remove-login.sh');
    expect(removeCommand({ JAIT_TEAMS_REMOVE_CMD: 'rm-it' })).toBe('rm-it');
    expect(removeCommand({})).toBeUndefined();
  });
});

describe('applyCommand', () => {
  it('derives the apply script from the reauth command', () => {
    expect(applyCommand({ JAIT_TEAMS_REAUTH_CMD: 'ssh a@b /x/teams-reauth.sh' })).toBe('ssh a@b /x/teams-apply-token.sh');
    expect(applyCommand({ JAIT_TEAMS_APPLY_CMD: 'foo' })).toBe('foo');
    expect(applyCommand({})).toBeUndefined();
  });
});


describe('Teams sign-in browser startup', () => {
  afterEach(() => {
    vi.unstubAllEnvs();
    vi.useRealTimers();
  });

  function setup(urls: string[]) {
    vi.stubEnv('JAIT_TEAMS_APPLY_CMD', 'unused');
    const navigate = vi.fn();
    for (const url of urls) navigate.mockResolvedValueOnce({ url });
    const evaluate = vi.fn();
    const surface = { state: 'running', getLiveViewInfo: () => ({ websockifyPort: 1234 }), navigate, evaluate,
      networkLog: vi.fn().mockResolvedValue({ nextSeq: 0, entries: [] }) };
    const registry = { getSurface: () => surface, stopSurface: vi.fn().mockResolvedValue(undefined), startSurface: vi.fn().mockResolvedValue(surface) };
    return { service: new TeamsReauthService(registry as never), registry, navigate, evaluate };
  }

  it.each([true, false])('opens calendar authorization after Teams connects and preserves chat (access=%s)', async granted => {
    vi.useFakeTimers();
    const { registry, navigate } = setup(['https://teams.microsoft.com/']);
    vi.stubEnv('JAIT_TEAMS_APPLY_CMD', 'node -e "process.stdin.resume()"');
    registry.getSurface().networkLog.mockResolvedValue({ nextSeq: 1, entries: [entry()] });
    const startCalendar = vi.fn(() => ({ authUrl: 'https://login.microsoftonline.com/authorize', result: Promise.resolve(granted) }));
    const applied = vi.fn();
    const service = new TeamsReauthService(registry as never, applied, undefined, undefined, startCalendar);
    await service.start('owner');
    expect(startCalendar).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(2500);
    await vi.waitFor(() => expect(service.get('owner')).toMatchObject({ phase: 'done', calendarConnected: granted }));
    expect(applied).toHaveBeenCalledOnce();
    expect(startCalendar).toHaveBeenCalledWith('owner', expect.any(AbortSignal));
    expect(navigate).toHaveBeenLastCalledWith('https://login.microsoftonline.com/authorize');
    expect(registry.stopSurface).toHaveBeenLastCalledWith(expect.any(String), 'teams-reauth-finished');
  });

  it('retries an unexpected DuckDuckGo page before showing the sign-in view', async () => {
    const { service, navigate } = setup(['https://duckduckgo.com/', 'https://login.microsoftonline.com/common/login']);
    const state = await service.start('user');
    expect(state.phase).toBe('waiting_login');
    expect(navigate).toHaveBeenCalledTimes(2);
    expect(navigate).toHaveBeenNthCalledWith(1, 'https://teams.microsoft.com/');
    expect(navigate).toHaveBeenNthCalledWith(2, 'https://teams.microsoft.com/');
    await service.cancel('user');
  });

  it('stops and reports an error if the search page persists', async () => {
    const { service, registry, navigate } = setup(['https://duckduckgo.com/', 'https://www.duckduckgo.com/']);
    const state = await service.start('user');
    expect(state.phase).toBe('error');
    expect(state.liveViewUrl).toBeNull();
    expect(navigate).toHaveBeenCalledTimes(2);
    expect(registry.stopSurface).toHaveBeenCalledWith('teams-reauth-user', 'teams-reauth-finished');
  });

  it('opens the passkey chooser only in the current owner’s Microsoft login', async () => {
    const { service, evaluate } = setup(['https://teams.microsoft.com/']);
    const location = { origin: 'https://login.microsoftonline.com.example.org' };
    const click = vi.fn();
    const document = { querySelectorAll: vi.fn(() => [{ click, getClientRects: () => [{}], getAttribute: () => null }]) };
    evaluate.mockImplementation(async expression => ({ value: runInNewContext(expression, { location, document }) }));
    const { startedAt } = await service.start('user');
    try {
      expect(await service.openPasskey('other', startedAt!)).toBe('closed');
      expect(await service.openPasskey('user', 'stale')).toBe('closed');
      expect(evaluate).not.toHaveBeenCalled();
      expect(await service.openPasskey('user', startedAt!)).toBe('unavailable');
      expect(document.querySelectorAll).not.toHaveBeenCalled();
      location.origin = 'https://login.microsoftonline.com';
      expect(await service.openPasskey('user', startedAt!)).toBe('opened');
      expect(click).toHaveBeenCalledOnce();
      document.querySelectorAll.mockReturnValueOnce([]);
      expect(await service.openPasskey('user', startedAt!)).toBe('options');
    } finally {
      await service.cancel('user');
    }
  });

  it('resolves only the signed-in user’s saved Microsoft email and keeps it out of the result', async () => {
    const { registry, evaluate } = setup(['https://teams.microsoft.com/']);
    const vault = {
      list: vi.fn(() => [{ id: 'my-account', key: 'random' }]),
      getValue: vi.fn(() => 'sam@example.com'),
    };
    const service = new TeamsReauthService(registry as never, undefined, undefined, vault as never);
    const { startedAt } = await service.start('user');
    try {
      expect(await service.openPasskey('user', startedAt!, 'another-account')).toBe('missing');
      expect(vault.getValue).not.toHaveBeenCalled();
      evaluate.mockResolvedValueOnce({ value: true }).mockResolvedValueOnce({ value: 'options' });
      expect(await service.openPasskey('user', startedAt!, 'my-account')).toBe('options');
      expect(vault.list).toHaveBeenCalledWith('user', 'microsoft-passkey-reference');
      expect(vault.getValue).toHaveBeenCalledWith('user', 'microsoft-passkey-reference', 'random');
      expect(evaluate.mock.calls[0]?.[0]).toContain('sam@example.com');
      expect(JSON.stringify(service.get('user'))).not.toContain('sam@example.com');
    } finally {
      await service.cancel('user');
    }
  });

  it('fills the Microsoft email field once after a delayed redirect', async () => {
    vi.useFakeTimers();
    const { service, evaluate } = setup(['https://teams.microsoft.com/']);
    const field = { value: '', getClientRects: () => [{}], dispatchEvent: vi.fn() };
    const location = { origin: 'https://identity.example.com' };
    const document = { querySelector: vi.fn(() => field) };
    evaluate.mockImplementation(async expression => ({ value: runInNewContext(expression, { location, document, Event }) }));
    const email = 'sam@example.com';
    try {
      expect((await service.start('user', undefined, email)).phase).toBe('waiting_login');
      expect(document.querySelector).not.toHaveBeenCalled();
      location.origin = 'https://login.microsoftonline.com';
      await vi.advanceTimersByTimeAsync(2_500);
      expect(field.value).toBe(email);
      expect(field.dispatchEvent.mock.calls.map(([event]) => event.type)).toEqual(['input', 'change']);
      field.value = '';
      await vi.advanceTimersByTimeAsync(2_500);
      expect(field.value).toBe('');
    } finally {
      await service.cancel('user');
    }
  });

  it('preserves a Microsoft email already present in the field', async () => {
    const { service, evaluate } = setup(['https://login.microsoftonline.com/common/login']);
    const field = { value: 'different@example.com', getClientRects: () => [{}], dispatchEvent: vi.fn() };
    evaluate.mockImplementation(async expression => ({ value: runInNewContext(expression, {
      location: { origin: 'https://login.microsoftonline.com' }, document: { querySelector: () => field }, Event,
    }) }));
    await service.start('user', undefined, 'sam@example.com');
    await service.cancel('user');
    expect(field.value).toBe('different@example.com');
    expect(field.dispatchEvent).not.toHaveBeenCalled();
  });

  it('allows external identity providers reached from Teams', async () => {
    const { service, navigate } = setup(['https://identity.example.com/login']);
    expect((await service.start('user')).phase).toBe('waiting_login');
    expect(navigate).toHaveBeenCalledTimes(1);
    await service.cancel('user');
  });
});

describe('tenant sign-in', () => {
  it('uses only a dedicated tenant importer', () => {
    expect(tenantApplyCommand({ JAIT_TEAMS_REAUTH_CMD: 'ssh a@b /x/teams-reauth.sh' })).toBe('ssh a@b /x/teams-apply-tenant.sh');
    expect(tenantApplyCommand({ JAIT_TEAMS_APPLY_CMD: 'custom-generic' })).toBeUndefined();
    expect(tenantApplyCommand({ JAIT_TEAMS_TENANT_APPLY_CMD: 'tenant-import' })).toBe('tenant-import');
  });
  it('rejects malformed tenant IDs without starting a browser', async () => {
    const registry = { stopSurface: () => { throw new Error('should not start'); } };
    const service = new TeamsReauthService(registry as never);
    const state = await service.start('user', { accountId: 'invalid', tenantId: 'invalid' });
    expect(state.phase).toBe('error');
  });
});
