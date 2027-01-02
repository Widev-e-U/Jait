import { afterEach, beforeEach, expect, it, vi } from 'vitest'

let token: string | null = 'alice'
vi.mock('@/lib/auth-token', () => ({ getAuthToken: () => token }))
vi.mock('@/lib/gateway-url', () => ({ getApiUrl: () => 'http://gateway' }))
const data = (percent: number) => ({ generatedAt: new Date().toISOString(), profiles: [{ id: 'profile', percent }] })
beforeEach(() => { token = 'alice'; vi.resetModules(); vi.useFakeTimers() })
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals() })

it('shares prefetches and keeps prepared usage on reopen without another request', async () => {
  const fetch = vi.fn().mockImplementation(async (url: string) => Response.json(data(url.endsWith('=0') ? 10 : 42)))
  vi.stubGlobal('fetch', fetch)
  const store = await import('./usage-summary-store')
  await Promise.all([store.refreshUsageSummary(), store.refreshUsageSummary()])
  expect(fetch).toHaveBeenCalledTimes(2) // local snapshot + one live request
  expect(store.getUsageSummary()).toEqual(data(42))
  await store.refreshUsageSummary()
  expect(fetch).toHaveBeenCalledTimes(2)
  vi.advanceTimersByTime(300_000)
  await store.refreshUsageSummary()
  expect(fetch).toHaveBeenCalledTimes(3)
})

it('runs the live refresh a user asked for even while a background request is in flight', async () => {
  const modes: string[] = []
  const releases: Array<(response: Response) => void> = []
  vi.stubGlobal('fetch', vi.fn().mockImplementation((url: string) => {
    const query = new URL(url).searchParams
    modes.push(query.get('profileId') ?? query.get('refresh')!)
    return new Promise<Response>(resolve => { releases.push(resolve) })
  }))
  const store = await import('./usage-summary-store')
  const automatic = store.refreshUsageSummary()
  await vi.advanceTimersByTimeAsync(0)
  expect(modes).toEqual(['0'])
  releases[0](Response.json(data(10)))
  await vi.advanceTimersByTimeAsync(0)
  expect(modes).toEqual(['0', '1'])
  const manual = store.refreshUsageSummary(true)
  expect(modes).toEqual(['0', '1', '0'])
  releases[2](Response.json(data(10)))
  await vi.advanceTimersByTimeAsync(0)
  expect(modes).toEqual(['0', '1', '0', 'profile'])
  releases[3](Response.json(data(100)))
  await manual
  expect(store.getUsageSummary()).toEqual(data(100))
  releases[1](Response.json(data(20)))
  await automatic
  expect(store.getUsageSummary()).toEqual(data(100))
})

it('does not publish a previous user response after switching accounts', async () => {
  let release!: (response: Response) => void
  vi.stubGlobal('fetch', vi.fn().mockImplementation(() => new Promise<Response>(resolve => { release = resolve })))
  const store = await import('./usage-summary-store')
  const old = store.refreshUsageSummary()
  token = 'bob'
  expect(store.getUsageSummary()).toBeNull()
  release(Response.json(data(90)))
  await old
  expect(store.getUsageSummary()).toBeNull()
})

it('keeps the saved snapshot and backs off when a provider refresh fails', async () => {
  const fetch = vi.fn().mockImplementation(async (url: string) => url.endsWith('=0')
    ? Response.json(data(10)) : new Response('unavailable', { status: 503 }))
  vi.stubGlobal('fetch', fetch)
  const store = await import('./usage-summary-store')
  await expect(store.refreshUsageSummary()).rejects.toThrow('503')
  expect(store.getUsageSummary()).toEqual(data(10))
  vi.advanceTimersByTime(5 * 60_000)
  await store.refreshUsageSummary()
  expect(fetch).toHaveBeenCalledTimes(2)
  vi.advanceTimersByTime(5 * 60_000)
  await expect(store.refreshUsageSummary()).rejects.toThrow('503')
  expect(fetch).toHaveBeenCalledTimes(3)
})

it('uses the newest saved quota if a manual check fails and clears it on recovery', async () => {
  const values = [0.98, 0.41, 0.12]
  const profile = (index: number) => ({
    id: 'muse', providerType: 'muse-code', profileLabel: 'Personal', error: null,
    quotas: [{ utilization: values[index], updatedAt: new Date(index * 60_000).toISOString() }],
  })
  let round = 0
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const query = new URL(url).searchParams
    if (query.get('refresh') === 'force' && round === 1) return new Response(null, { status: 503 })
    return Response.json({ generatedAt: new Date().toISOString(), profiles: [profile(round)] })
  }))
  const store = await import('./usage-summary-store')
  await store.refreshUsageSummary()
  round = 1
  await store.refreshUsageSummary(true)
  expect(store.getUsageSummary()?.profiles[0]).toEqual({ ...profile(1), error: 'Usage request failed (503)' })
  round = 2
  await store.refreshUsageSummary(true)
  expect(store.getUsageSummary()?.profiles[0]).toEqual(profile(2))
})

it('clears stale errors during a retry and reports only current failures', async () => {
  const snapshot = { generatedAt: new Date().toISOString(), profiles: [
    { id: 'a', error: 'Old warning', quotas: [{ utilization: 0.3 }] },
    { id: 'b', error: 'Old warning', quotas: [] },
  ] }
  let finish!: (response: Response) => void
  vi.stubGlobal('fetch', vi.fn(async (url: string) => {
    const query = new URL(url).searchParams
    if (query.get('profileId') === 'a') return new Promise<Response>(resolve => { finish = resolve })
    if (query.get('profileId') === 'b') return new Response(null, { status: 503 })
    return Response.json(snapshot)
  }))
  const store = await import('./usage-summary-store')
  await store.refreshUsageSummary()
  const retry = store.refreshUsageSummary(true)
  await vi.advanceTimersByTimeAsync(0)
  expect([...store.getRefreshingUsageProfiles()]).toEqual(['a'])
  expect(store.getUsageSummary()?.profiles[0]).toEqual({ ...snapshot.profiles[0], error: null })
  expect(store.getUsageSummary()?.profiles[1].error).toContain('503')
  finish(Response.json({ ...snapshot, profiles: [{ id: 'a', error: null, quotas: [{ utilization: 0.6 }] }] }))
  await retry
  expect(store.getUsageSummary()?.profiles[0].quotas[0].utilization).toBe(0.6)
  expect(store.getRefreshingUsageProfiles().size).toBe(0)
})

it('keeps measurements on a provider error but follows renames and account changes', async () => {
  const quota = { utilization: 0.6, updatedAt: new Date().toISOString() }
  const profile = { id: 'local', providerType: 'ollama', profileLabel: 'Local', accountLabel: 'one', quotas: [quota] }
  let saved = false
  let accountLabel = 'one'
  vi.stubGlobal('fetch', vi.fn(async () => Response.json({
    generatedAt: new Date().toISOString(),
    profiles: [saved ? { ...profile, accountLabel, profileLabel: 'Renamed', quotas: [], error: 'Unavailable' } : profile],
  })))
  const store = await import('./usage-summary-store')
  await store.refreshUsageSummary()
  saved = true
  vi.advanceTimersByTime(300_000)
  await store.refreshUsageSummary()
  expect(store.getUsageSummary()?.profiles[0]).toMatchObject({ profileLabel: 'Renamed', quotas: [quota], error: 'Unavailable' })
  await store.refreshUsageSummary(true)
  expect(store.getUsageSummary()?.profiles[0].quotas).toEqual([quota])
  accountLabel = 'two'
  await store.refreshUsageSummary(true)
  expect(store.getUsageSummary()?.profiles[0].quotas).toEqual([])
})
