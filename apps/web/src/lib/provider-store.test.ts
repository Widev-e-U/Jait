import { afterEach, expect, it, vi } from 'vitest'
import { agentsApi } from './agents-api'
import { publishGatewayEvent } from './gateway-events'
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

const devices = ['Laptop', 'Workstation'].map((nodeName, index) => ({
  nodeId: `node-${index}`, nodeName, platform: 'linux', providers: ['jait'],
  availableProviderTypes: index === 0 ? ['codex'] : ['claude-code'],
}))
const paired = { ...healthy, remoteProviders: devices }

it('checks devices once after registrations during the Settings probe, across subscribers', async () => {
  subscribeToProviders(() => {})
  subscribeToProviders(() => {})
  const probe = Promise.withResolvers<typeof healthy>()
  vi.mocked(agentsApi.listProvidersFresh).mockReturnValueOnce(probe.promise)
  vi.mocked(agentsApi.listProvidersLive).mockResolvedValue(paired)

  const loading = refreshProviders({ fresh: true, force: true })
  for (const device of devices) {
    publishGatewayEvent('node.updated', { id: device.nodeId })
    publishGatewayEvent('fs.node-registered', device)
  }
  expect(agentsApi.listProvidersLive).not.toHaveBeenCalled()
  probe.resolve(healthy)
  const result = await loading
  expect(result.remoteProviders).toEqual(devices)
  expect(getProviderSnapshot()).toBe(result)
  expect(agentsApi.listProvidersLive).toHaveBeenCalledTimes(1)
  expect(agentsApi.listProvidersFresh).toHaveBeenCalledTimes(1)
})

it('keeps the selected device visible until the post-registration listing arrives', async () => {
  const updates: string[][] = []
  subscribeToProviders(() => {
    updates.push(getProviderSnapshot().remoteProviders.map(device => device.nodeId))
  })
  vi.mocked(agentsApi.listProvidersLive).mockResolvedValue(paired)
  await refreshProviders()
  updates.length = 0

  vi.mocked(agentsApi.listProvidersFresh).mockResolvedValueOnce(healthy)
  const checking = refreshProviders({ fresh: true, force: true })
  publishGatewayEvent('fs.node-registered', devices[0])
  const result = await checking
  expect(updates.length).toBeGreaterThan(0)
  for (const ids of updates) expect(ids).toContain(devices[0].nodeId)
  expect(result.remoteProviders).toEqual(devices)
  expect(result.loading).toBe(false)
})

it('rechecks warm listings on reconnect and disconnect using only the scoped response', async () => {
  subscribeToProviders(() => {})
  vi.mocked(agentsApi.listProvidersLive)
    .mockResolvedValueOnce(healthy)
    .mockResolvedValueOnce(paired)
    .mockResolvedValueOnce(healthy)
  await refreshProviders()
  publishGatewayEvent('node.registry', { nodes: [{ id: 'outside-account', capabilities: { providers: ['amp'] } }] })
  await refreshProviders()
  expect(getProviderSnapshot().remoteProviders).toEqual(devices)
  publishGatewayEvent('fs.node-disconnected', { nodeId: devices[0].nodeId })
  await refreshProviders()
  expect(getProviderSnapshot().remoteProviders).toEqual([])
  expect(agentsApi.listProvidersLive).toHaveBeenCalledTimes(3)
  expect(agentsApi.listProvidersFresh).not.toHaveBeenCalled()
})

it('checks a node change immediately after a failed read without a second retry', async () => {
  vi.useFakeTimers()
  subscribeToProviders(() => {})
  vi.mocked(agentsApi.listProvidersLive).mockRejectedValueOnce(new Error('timeout')).mockResolvedValue(paired)
  const loading = refreshProviders()
  publishGatewayEvent('fs.node-registered', devices[0])
  await loading
  expect(getProviderSnapshot()).toMatchObject({ remoteProviders: devices, error: null, loading: false })
  await vi.advanceTimersByTimeAsync(65_000)
  expect(agentsApi.listProvidersLive).toHaveBeenCalledTimes(2)
})

it('lets a newer explicit check satisfy earlier events and ignores a late live response', async () => {
  subscribeToProviders(() => {})
  const older = Promise.withResolvers<typeof healthy>()
  vi.mocked(agentsApi.listProvidersLive).mockReturnValueOnce(older.promise)
  vi.mocked(agentsApi.listProvidersFresh).mockResolvedValue(paired)
  const initial = refreshProviders()
  publishGatewayEvent('node.updated', { id: devices[0].nodeId })
  await refreshProviders({ fresh: true, force: true })
  older.resolve(healthy)
  await initial
  expect(getProviderSnapshot().remoteProviders).toEqual(devices)
  expect(agentsApi.listProvidersLive).toHaveBeenCalledTimes(1)
})

it('stops listening and cancels the queued check when the last subscriber leaves', async () => {
  const unsubscribe = subscribeToProviders(() => {})
  vi.mocked(agentsApi.listProvidersLive).mockResolvedValue(healthy)
  const loading = refreshProviders()
  publishGatewayEvent('node.updated', { id: 'laptop' })
  unsubscribe()
  await loading
  publishGatewayEvent('node.registry', { nodes: [] })
  expect(agentsApi.listProvidersLive).toHaveBeenCalledTimes(1)
})
