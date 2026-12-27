export const NODE_PAIRING_PATH = '/node-pairing'

const SIGN_IN_REQUEST_KEY = 'jait:node-pairing-sign-in'
const SIGN_IN_ATTEMPT_MS = 5 * 60 * 1000
const REQUEST_ID = /^[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}$/i

export function readNodePairingRequestId(query: URLSearchParams): string | null {
  const id = query.get('requestId')
  return id && REQUEST_ID.test(id) ? id : null
}

export function rememberNodePairingSignIn(requestId: string): void {
  // The confirmation code is separate and stays in the terminal during sign-in.
  window.sessionStorage.setItem(SIGN_IN_REQUEST_KEY, JSON.stringify({
    requestId,
    expiresAt: Date.now() + SIGN_IN_ATTEMPT_MS,
  }))
}

export function resumeNodePairingSignIn(): void {
  // The existing OIDC callback returns to the gateway root in the same tab.
  if (window.location.pathname !== '/') return
  const query = new URLSearchParams(window.location.search)
  const status = query.get('sign-in')
  if (window.location.search && status !== 'failed' && status !== 'unlinked') return

  try {
    const saved = window.sessionStorage.getItem(SIGN_IN_REQUEST_KEY)
    if (!saved) return
    window.sessionStorage.removeItem(SIGN_IN_REQUEST_KEY)
    const { requestId, expiresAt } = JSON.parse(saved) as { requestId?: unknown; expiresAt?: unknown }
    if (typeof requestId !== 'string' || !REQUEST_ID.test(requestId) ||
        typeof expiresAt !== 'number' || expiresAt <= Date.now()) return

    const params = new URLSearchParams({ requestId })
    if (status) params.set('sign-in', status)
    window.history.replaceState(null, '', NODE_PAIRING_PATH + '?' + params)
  } catch {
    // When storage is unavailable or invalid, continue to the normal home page.
  }
}
