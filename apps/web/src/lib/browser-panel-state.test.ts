import { afterEach, describe, expect, it, vi } from 'vitest'

describe('browser panel state', () => {
  afterEach(() => {
    vi.unstubAllGlobals()
    vi.resetModules()
  })

  it('restores each chat’s minimized choice after a page reload', async () => {
    const entries = new Map<string, string>()
    vi.stubGlobal('window', { sessionStorage: {
      getItem: (key: string) => entries.get(key) ?? null,
      setItem: (key: string, value: string) => entries.set(key, value),
      removeItem: (key: string) => entries.delete(key),
    } })
    const beforeReload = await import('./browser-panel-state')
    beforeReload.rememberBrowserCollapsed('chat-a', true)
    beforeReload.rememberBrowserCollapsed('chat-b', false)
    vi.resetModules()
    const afterReload = await import('./browser-panel-state')
    expect(afterReload.readBrowserCollapsed('chat-a')).toBe(true)
    expect(afterReload.readBrowserCollapsed('chat-b')).toBe(false)
    expect(afterReload.readBrowserCollapsed('chat-c')).toBeUndefined()
  })

  it('ignores a replacement browser when replying to an action on the previous one', async () => {
    const { browserSessionForChat } = await import('./browser-panel-state')
    const current = { sessionId: 'chat-a', browserId: 'live-2' }
    const legacy = { sharedWithAgent: true }
    expect(browserSessionForChat(current, 'chat-a', 'live-1')).toBeUndefined()
    expect(browserSessionForChat({ ...current, browserId: null }, 'chat-a', 'live-2')).toBeUndefined()
    expect(browserSessionForChat(current, 'chat-a', 'live-2')).toBe(current)
    expect(browserSessionForChat(current, 'chat-a')).toBe(current)
    expect(browserSessionForChat(legacy, 'chat-a', 'live-1')).toBe(legacy)
  })

  it('accepts only matching or legacy session responses', async () => {
    const { browserSessionForChat } = await import('./browser-panel-state')
    const own = { sessionId: 'chat-a', status: 'ready' }
    const legacy = { status: 'ready' }
    expect(browserSessionForChat(own, 'chat-a')).toBe(own)
    expect(browserSessionForChat(legacy, 'chat-a')).toBe(legacy)
    for (const invalid of [own, null, [], 'chat-b', { sessionId: null }, { sessionId: '' }]) {
      expect(browserSessionForChat(invalid, 'chat-b')).toBeUndefined()
    }
  })

  it('clears only the current chat’s recovery address for a public browser', async () => {
    const entries = new Map<string, string>()
    vi.stubGlobal('window', { localStorage: {
      getItem: (key: string) => entries.get(key) ?? null,
      setItem: (key: string, value: string) => entries.set(key, value),
      removeItem: (key: string) => entries.delete(key),
    } })
    const state = await import('./browser-panel-state')
    state.rememberBrowserLastUrl('chat-a', 'http://localhost:3000/page')
    state.rememberBrowserLastUrl('chat-b', 'http://localhost:4000/other')
    state.forgetBrowserLastUrl('chat-a')
    expect(state.readBrowserLastUrl('chat-a')).toBeNull()
    expect(state.readBrowserLastUrl('chat-b')).toBe('http://localhost:4000/other')
  })

  it('keeps the choice in memory when session storage is blocked', async () => {
    vi.stubGlobal('window', { get sessionStorage() { throw new Error('blocked') } })
    const state = await import('./browser-panel-state')
    state.rememberBrowserCollapsed('chat-a', true)
    expect(state.readBrowserCollapsed('chat-a')).toBe(true)
  })
})
