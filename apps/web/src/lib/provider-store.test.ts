import { afterEach, expect, it, vi } from 'vitest'
import { agentsApi } from './agents-api'
import { getProviderSnapshot, refreshProviders, resetProviderStore, subscribeToProviders } from './provider-store'

vi.mock('./auth-token', () => ({ getAuthToken: () => 'test' }))
vi.mock('./agents-api', () => ({ agentsApi: { listProvidersLive: vi.fn(), listProvidersFresh: vi.fn() } }))

const provider = { name: 'Test', description: '', id: 'jait', modes: [], installed: true, available: true } as const
const healthy = { providers: [{ ...provider, modes: [] }], remoteProviders: [] }

afterEach(() => {
  resetProviderStore()
  vi.resetAllMocks()
  vi.useRealTimers()
})

it('recovers a timed-out load once across subscribers and stops on success', async () => {
  vi.useFakeTimers()
  subscribeToProviders(() => {})
  subscribeToProviders(() => {})
  vi.mocked(agentsApi.listProvidersLive).mockRejectedValueOnce(new Error('timeout')).mockResolvedValue(healthy)
  await refreshProviders()
  expect(getProviderSnapshot().error).toBe('timeout')
  await vi.advanceTimersByTimeAsync(65_000)
  expect(agentsApi.listProvidersLive).toHaveBeenCalledTimes(2)
  expect(getProviderSnapshot()).toMatchObject({ loaded: true, error: null, ...healthy })
})

it('re-probes failed installed providers after the ACP failure cache expires', async () => {
  vi.useFakeTimers()
  const unsubscribe = subscribeToProviders(() => {})
  vi.mocked(agentsApi.listProvidersLive).mockResolvedValue({ providers: [{ ...provider, modes: [], available: false }], remoteProviders: [] })
  vi.mocked(agentsApi.listProvidersFresh).mockResolvedValue(healthy)
  await refreshProviders()
  await vi.advanceTimersByTimeAsync(16_000)
  expect(getProviderSnapshot().providers[0]?.available).toBe(true)
  await refreshProviders({ force: true })
  unsubscribe()
  await vi.advanceTimersByTimeAsync(90_000)
  expect(agentsApi.listProvidersFresh).toHaveBeenCalledTimes(1)
})
