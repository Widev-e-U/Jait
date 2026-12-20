import { describe, expect, it } from 'vitest'
import type { ProviderAccount, ProviderInfo } from '@/lib/agents-api'
import { findRemoteProviderAccount, getGatewayProviderAccounts } from './provider-account-actions'

const account: ProviderAccount = {
  id: 'junie-account', providerType: 'junie', nodeId: 'gateway', label: 'Personal',
  userId: 'owner', createdAt: '', updatedAt: '',
}
const provider: ProviderInfo = {
  id: account.id, name: 'Junie — Personal', description: '', available: false,
  modes: ['full-access'], auth: { login: false, logout: false, deviceCode: false, authenticated: null },
}

describe('gateway provider account management', () => {
  it('keeps saved accounts visible when startup fails and auth actions are absent', () => {
    expect(getGatewayProviderAccounts([provider], [account], [])).toEqual([provider])
    expect(getGatewayProviderAccounts([{ ...provider, auth: undefined }], [account], []).map(p => p.id)).toEqual([account.id])
  })

  it('keeps an account removable when its provider is missing from the registry', () => {
    const [row] = getGatewayProviderAccounts([], [account], [])
    expect(row).toMatchObject({ id: account.id, name: 'junie — Personal', available: false })
    expect(row.unavailableReason).toContain('remove this account')
  })

  it('removes deleted accounts and excludes native and remote providers', () => {
    expect(getGatewayProviderAccounts([provider, { ...provider, id: 'jait' }], [], [])).toEqual([])
    expect(getGatewayProviderAccounts([{ ...provider, nodeId: 'desktop' }], [{ ...account, nodeId: 'desktop' }], [])).toEqual([])
  })

  it('does not include a gateway row only because a remote account shares its ID', () => {
    const remoteAccount = { ...account, nodeId: 'node-remote' }
    expect(getGatewayProviderAccounts([{ ...provider, auth: undefined }], [remoteAccount], [])).toEqual([])
  })
})

describe('remote provider account matching', () => {
  const first = { ...account, id: 'first-account', providerType: 'codex', nodeId: 'node-remote', label: 'First' }
  const second = { ...account, id: 'second-account', providerType: 'codex', nodeId: 'node-remote', label: 'Second' }

  it('prefers an exact account ID over an earlier account of the same type', () => {
    expect(findRemoteProviderAccount([first, second], 'node-remote', second.id, 'codex')).toEqual(second)
  })

  it('uses a provider-type fallback only when it is unambiguous and on the same node', () => {
    expect(findRemoteProviderAccount([first], 'node-remote', 'status-id', 'codex')).toEqual(first)
    expect(findRemoteProviderAccount([first, second], 'node-remote', 'status-id', 'codex')).toBeUndefined()
    expect(findRemoteProviderAccount([{ ...first, nodeId: 'other-node' }], 'node-remote', 'status-id', 'codex')).toBeUndefined()
  })
})
