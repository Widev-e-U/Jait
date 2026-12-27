import { afterEach, expect, it, vi } from 'vitest'
import { teamChatApi } from './team-chat-api'

vi.mock('./auth-token', () => ({ getAuthToken: () => 'test-token' }))
vi.mock('./gateway-url', () => ({ getApiUrl: () => 'https://example.test' }))

afterEach(() => { vi.unstubAllGlobals() })

it('omits the JSON header on bodyless team room requests', async () => {
  const fetch = vi.fn(async (_url: string, _init: RequestInit) => Response.json({}))
  vi.stubGlobal('fetch', fetch)
  await teamChatApi.list()
  await teamChatApi.get('room', { limit: 50, before: 'message' })
  await teamChatApi.remove('room')
  expect(fetch).toHaveBeenCalledTimes(3)
  for (const [, init] of fetch.mock.calls) {
    const headers = new Headers(init.headers)
    expect(headers.get('Authorization')).toBe('Bearer test-token')
    expect(headers.has('Content-Type')).toBe(false)
    expect(init.body).toBeUndefined()
  }
})

it('keeps JSON headers on team room creation and messages', async () => {
  const fetch = vi.fn(async (_url: string, _init: RequestInit) => Response.json({}))
  vi.stubGlobal('fetch', fetch)
  await teamChatApi.create({ name: 'Team', memberIds: ['agent'] })
  await teamChatApi.post('room', { content: 'Hi', clientKey: 'key' })
  expect(fetch).toHaveBeenCalledTimes(2)
  for (const [, init] of fetch.mock.calls) {
    const headers = new Headers(init.headers)
    expect(headers.get('Authorization')).toBe('Bearer test-token')
    expect(headers.get('Content-Type')).toBe('application/json')
    expect(init.body).toBeTruthy()
  }
})
