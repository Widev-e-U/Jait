import Fastify from 'fastify'
import { describe, expect, it, vi } from 'vitest'
import { loadConfig } from '../config.js'
import { ProviderRegistry } from '../providers/registry.js'
import { signAuthToken } from '../security/http-auth.js'
import { ProviderUpdateService } from '../services/provider-updates.js'
import { registerProviderRoutes } from './providers.js'

/**
 * Route-level coverage for provider/device scoping. These tests stub the
 * account service so they can run without a database (the DB-backed suites
 * need an SQLite build with FTS5).
 */

const USER = { id: 'user-1', username: 'scope-user' }

function gatewayJaitProvider() {
  return {
    id: 'jait',
    info: {
      id: 'jait',
      name: 'Jait',
      description: 'Gateway provider',
      available: true,
      modes: ['full-access', 'supervised'],
    },
    checkAvailability: async () => true,
    listModels: async () => [{ id: 'gateway-model', name: 'Gateway model' }],
  }
}

function gatewayCodexAccount() {
  return {
    id: 'codex-gateway',
    providerType: 'codex',
    ownerUserId: USER.id,
    info: {
      id: 'codex-gateway',
      providerType: 'codex',
      name: 'Codex — Gateway',
      description: 'Codex on the gateway',
      available: true,
      modes: ['full-access', 'supervised'],
    },
    checkAvailability: async () => true,
    getAuthStatus: async () => ({ login: true, logout: true, deviceCode: true, authenticated: true }),
    listModels: async () => [{ id: 'gateway-codex-model', name: 'Gateway Codex model' }],
  }
}

const WINDOWS_NODE = {
  id: 'windows-node',
  name: 'Windows workstation',
  platform: 'windows',
  clientId: 'client-1',
  isGateway: false,
  providers: ['codex'],
  registeredAt: new Date().toISOString(),
}

const WINDOWS_ACCOUNT = {
  id: 'codex-windows',
  userId: USER.id,
  providerType: 'codex',
  nodeId: WINDOWS_NODE.id,
  label: 'Windows',
  createdAt: new Date().toISOString(),
  updatedAt: new Date().toISOString(),
}

const GATEWAY_ACCOUNT = {
  id: 'codex-gateway',
  userId: USER.id,
  providerType: 'codex',
  nodeId: 'gateway',
  label: 'Gateway',
  createdAt: new Date().toISOString(),
  updatedAt: new Date().toISOString(),
}

async function buildApp(
  proxyProviderOp = vi.fn(async () => [] as unknown),
  providerUpdateService?: ProviderUpdateService,
) {
  const config = { ...loadConfig(), jwtSecret: 'provider-node-scope-test', logLevel: 'silent' }
  const token = await signAuthToken(USER, config.jwtSecret)

  const registry = new ProviderRegistry()
  registry.register(gatewayJaitProvider() as never)
  registry.register(gatewayCodexAccount() as never)

  const accounts = [GATEWAY_ACCOUNT, WINDOWS_ACCOUNT]
  const types: { id: string; name: string }[] = []
  const providerAccountService = {
    list: () => accounts,
    get: (id: string) => accounts.find((account) => account.id === id) ?? null,
    listTypes: () => types,
    // The listing route resolves a display name through this. The stub is cast
    // to `never`, so a missing method is not a type error — it surfaces as a
    // 500 from the route instead. Derived from listTypes like the real service,
    // so filling one keeps the other honest.
    getType: (providerType: string) => types.find((type) => type.id === providerType) ?? null,
  }

  const ws = {
    getFsNodes: () => [WINDOWS_NODE],
    findNodeByDeviceId: (nodeId: string) => nodeId === WINDOWS_NODE.id ? WINDOWS_NODE : undefined,
    proxyProviderOp,
  }

  const app = Fastify({ logger: false })
  registerProviderRoutes(app, config, {
    providerRegistry: registry,
    providerAccountService: providerAccountService as never,
    providerUpdateService,
    ws: ws as never,
  })

  return { app, headers: { authorization: `Bearer ${token}` }, proxyProviderOp }
}

describe('provider listing', () => {
  it('returns one flat list where every provider names the device it runs on', async () => {
    const proxyProviderOp = vi.fn(async (_nodeId: string, op: string) => (
      op === 'auth-status'
        ? { authenticated: true, login: true, logout: true, deviceCode: true }
        : []
    ))
    const { app, headers } = await buildApp(proxyProviderOp as never)

    const response = await app.inject({ method: 'GET', url: '/api/providers', headers })
    expect(response.statusCode).toBe(200)
    const { providers, remoteProviders } = response.json()

    expect(providers.map((provider: { id: string; nodeId: string }) => [provider.id, provider.nodeId])).toEqual([
      ['jait', 'gateway'],
      ['codex-gateway', 'gateway'],
      ['codex-windows', 'windows-node'],
    ])
    const windows = providers.find((provider: { id: string }) => provider.id === 'codex-windows')
    expect(windows.nodeName).toBe('Windows workstation')
    expect(windows.installed).toBe(true)
    expect(windows.available).toBe(true)

    // Grouped view stays available for the settings screen.
    expect(remoteProviders).toHaveLength(1)
    expect(remoteProviders[0].providers).toContain('codex-windows')

    await app.close()
  })

  it('lists providers while local and remote version checks are pending, then includes their results', async () => {
    const remoteUpdate = {
      currentVersion: '1.0.0',
      latestVersion: '1.1.0',
      updateAvailable: true,
      checkedAt: '2026-09-23T12:00:00.000Z',
    }
    let completeRemoteUpdate!: (value: typeof remoteUpdate) => void
    const remoteUpdatePending = new Promise<typeof remoteUpdate>((resolve) => { completeRemoteUpdate = resolve })
    let completeRegistryVersion!: (value: string) => void
    const registryVersionPending = new Promise<string>((resolve) => { completeRegistryVersion = resolve })
    const providerUpdates = new ProviderUpdateService({
      execFile: async () => ({ stdout: '1.0.0', stderr: '' }),
      fetchImpl: async () => Response.json({ version: await registryVersionPending }),
    })
    const proxyProviderOp = vi.fn(async (_nodeId: string, op: string) => {
      if (op === 'update-status') return remoteUpdatePending
      return { authenticated: true, login: true, logout: true, deviceCode: true }
    })
    const { app, headers } = await buildApp(proxyProviderOp as never, providerUpdates)

    try {
      for (const url of ['/api/providers', '/api/providers?fresh=1']) {
        const response = await app.inject({ method: 'GET', url, headers })
        expect(response.statusCode).toBe(200)
        expect(response.json().providers).toEqual(expect.arrayContaining([
          expect.objectContaining({ id: 'codex-gateway', available: true }),
          expect.objectContaining({ id: 'codex-windows', available: true }),
        ]))
      }
      expect(proxyProviderOp.mock.calls.filter(([, operation]) => operation === 'update-status')).toHaveLength(1)

      completeRemoteUpdate(remoteUpdate)
      completeRegistryVersion('1.2.0')
      await providerUpdates.getStatus('codex')

      const response = await app.inject({ method: 'GET', url: '/api/providers', headers })
      expect(response.json().providers).toEqual(expect.arrayContaining([
        expect.objectContaining({ id: 'codex-gateway', update: expect.objectContaining({ latestVersion: '1.2.0', updateAvailable: true }) }),
        expect.objectContaining({ id: 'codex-windows', update: remoteUpdate }),
      ]))
    } finally {
      completeRemoteUpdate(remoteUpdate)
      completeRegistryVersion('1.2.0')
      await app.close()
    }
  })

  it('keeps gateway providers available when a remote auth probe times out', async () => {
    const proxyProviderOp = vi.fn(async () => { throw new Error('Remote auth probe timed out') })
    const { app, headers } = await buildApp(proxyProviderOp as never)

    try {
      const response = await app.inject({ method: 'GET', url: '/api/providers?fresh=1', headers })
      expect(response.statusCode).toBe(200)
      expect(response.json().providers).toEqual(expect.arrayContaining([
        expect.objectContaining({ id: 'codex-gateway', available: true }),
        expect.objectContaining({ id: 'codex-windows', available: false, unavailableReason: 'Remote auth probe timed out' }),
      ]))
      expect(proxyProviderOp).toHaveBeenCalledWith(
        'windows-node', 'auth-status', { providerId: 'codex-windows', providerType: 'codex' }, 8_000,
      )
    } finally {
      await app.close()
    }
  })

  it('marks a device account unavailable with a reason when it is not signed in', async () => {
    const proxyProviderOp = vi.fn(async (_nodeId: string, op: string) => (
      op === 'auth-status'
        ? { authenticated: false, login: true, logout: false, deviceCode: true }
        : []
    ))
    const { app, headers } = await buildApp(proxyProviderOp as never)

    const response = await app.inject({ method: 'GET', url: '/api/providers', headers })
    const windows = response.json().providers.find((provider: { id: string }) => provider.id === 'codex-windows')

    expect(windows.installed).toBe(true)
    expect(windows.available).toBe(false)
    expect(windows.unavailableReason).toContain('Login required')
    expect(windows.auth.authenticated).toBe(false)

    await app.close()
  })
})

describe('provider model routing', () => {
  it('loads models from the device that hosts the account, ignoring a stale nodeId hint', async () => {
    const proxyProviderOp = vi.fn(async () => [{ id: 'windows-model', name: 'Windows model' }])
    const { app, headers } = await buildApp(proxyProviderOp as never)

    const response = await app.inject({
      method: 'GET',
      url: '/api/providers/codex-windows/models?nodeId=gateway',
      headers,
    })

    expect(response.statusCode).toBe(200)
    expect(response.json().models).toEqual([{ id: 'windows-model', name: 'Windows model' }])
    expect(proxyProviderOp).toHaveBeenCalledWith(
      'windows-node',
      'list-models',
      { providerId: 'codex-windows', providerType: 'codex' },
      90_000,
    )

    await app.close()
  })

  it('keeps a gateway account on the gateway even inside a project pinned to a device', async () => {
    const { app, headers, proxyProviderOp } = await buildApp()

    const response = await app.inject({
      method: 'GET',
      url: '/api/providers/codex-gateway/models?nodeId=windows-node',
      headers,
    })

    expect(response.statusCode).toBe(200)
    expect(response.json().models).toEqual([{ id: 'gateway-codex-model', name: 'Gateway Codex model' }])
    expect(proxyProviderOp).not.toHaveBeenCalled()

    await app.close()
  })

  it('returns the remote model discovery error instead of Fastify\'s generic 500 label', async () => {
    const proxyProviderOp = vi.fn(async (_nodeId: string, op: string) => {
      if (op === 'auth-status') {
        return { authenticated: true, login: true, logout: true, deviceCode: true }
      }
      throw new Error('Codex model discovery exited (code 1) - provider stderr: invalid config')
    })
    const { app, headers } = await buildApp(proxyProviderOp as never)

    const response = await app.inject({
      method: 'GET',
      url: '/api/providers/codex-windows/models',
      headers,
    })

    expect(response.statusCode).toBe(500)
    expect(response.json()).toEqual({
      error: 'Codex model discovery exited (code 1) - provider stderr: invalid config',
    })

    await app.close()
  })
})

describe('provider update routing', () => {
  it('updates a remote provider on the device that owns the account', async () => {
    const result = {
      ok: true,
      message: 'Updated Codex to 0.157.0',
      currentVersion: '0.157.0',
      latestVersion: '0.157.0',
      updateAvailable: false,
      checkedAt: '2026-09-23T12:00:00.000Z',
    }
    const proxyProviderOp = vi.fn(async () => result)
    const { app, headers } = await buildApp(proxyProviderOp as never)

    const response = await app.inject({
      method: 'POST',
      url: '/api/providers/codex-windows/update',
      headers,
    })

    expect(response.statusCode).toBe(200)
    expect(response.json()).toEqual(result)
    expect(proxyProviderOp).toHaveBeenCalledWith(
      'windows-node',
      'update',
      { providerId: 'codex-windows', providerType: 'codex' },
      300_000,
    )

    await app.close()
  })

  it('rejects an update for an unknown provider', async () => {
    const { app, headers, proxyProviderOp } = await buildApp()

    const response = await app.inject({
      method: 'POST',
      url: '/api/providers/unknown/update',
      headers,
    })

    expect(response.statusCode).toBe(404)
    expect(proxyProviderOp).not.toHaveBeenCalled()

    await app.close()
  })
})
