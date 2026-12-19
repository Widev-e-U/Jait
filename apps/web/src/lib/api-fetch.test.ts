import { beforeEach, describe, expect, it, vi } from 'vitest'
import { clearAuthToken, setAuthToken } from './auth-token'
import { apiFetch, getApiErrorMessage } from './api-fetch'

describe('apiFetch', () => {
  const fetchMock = vi.fn(async () => new Response(null, { status: 204 }))

  beforeEach(() => {
    vi.restoreAllMocks()
    fetchMock.mockClear()
    vi.stubGlobal('fetch', fetchMock)
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: {
        location: { port: '3000' },
        localStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        sessionStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
      },
    })
    clearAuthToken()
  })

  it('adds Bearer authorization for native app requests', async () => {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: {
        location: { port: '3000' },
        localStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        sessionStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        jaitDesktop: {},
      },
    })
    setAuthToken('native-token')

    await apiFetch('https://example.test/api')

    expect(fetchMock).toHaveBeenCalledTimes(1)
    const [, init] = fetchMock.mock.calls[0]!
    const headers = new Headers(init?.headers)
    expect(headers.get('Authorization')).toBe('Bearer native-token')
    expect(init?.credentials).toBeUndefined()
  })

  it('does not overwrite an explicit authorization header on native requests', async () => {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: {
        location: { port: '3000' },
        localStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        sessionStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        jaitDesktop: {},
      },
    })
    setAuthToken('native-token')

    await apiFetch('https://example.test/api', {
      headers: {
        Authorization: 'Bearer explicit-token',
      },
    })

    const [, init] = fetchMock.mock.calls[0]!
    const headers = new Headers(init?.headers)
    expect(headers.get('Authorization')).toBe('Bearer explicit-token')
  })

  it('does not add bearer authorization to browser requests', async () => {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: {
        location: { port: '3000' },
        localStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        sessionStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
      },
    })
    setAuthToken('web-token')

    await apiFetch('https://example.test/api')

    const [, init] = fetchMock.mock.calls[0]!
    expect(new Headers(init?.headers).get('Authorization')).toBeNull()
  })

  it('keeps same-origin browser requests unchanged', async () => {
    Object.defineProperty(globalThis, 'window', {
      configurable: true,
      value: {
        location: { port: '8000' },
        localStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
        sessionStorage: {
          getItem: vi.fn(() => null),
          setItem: vi.fn(),
          removeItem: vi.fn(),
        },
      },
    })

    await apiFetch('https://example.test/api')

    const [, init] = fetchMock.mock.calls[0]!
    expect(init?.credentials).toBeUndefined()
  })
})

describe('getApiErrorMessage', () => {
  it('reads detail, error, and message response shapes', async () => {
    for (const [body, reason] of [
      [{ detail: 'Invalid API key' }, 'Invalid API key'],
      [{ error: 'Database is locked' }, 'Database is locked'],
      [{ message: 'Gateway unavailable' }, 'Gateway unavailable'],
      [{ error: 'Internal Server Error', message: 'database is locked' }, 'database is locked'],
    ] as const) {
      const response = new Response(JSON.stringify(body), { status: 400, statusText: 'Bad Request' })
      expect(await getApiErrorMessage(response, 'Failed to save')).toBe(`Failed to save (HTTP 400 Bad Request): ${reason}`)
    }
  })

  it('uses text failures and includes a useful status fallback', async () => {
    const text = new Response('upstream timed out', { status: 502 })
    expect(await getApiErrorMessage(text, 'Failed to save')).toBe('Failed to save (HTTP 502): upstream timed out')

    const empty = new Response(null, { status: 503 })
    expect(await getApiErrorMessage(empty, 'Failed to save')).toBe(
      'Failed to save (HTTP 503). Check the gateway connection and try again.',
    )
  })
})
