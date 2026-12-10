import { getApiUrl } from './gateway-url'

export interface SignInMethods {
  passkeys: boolean
  oidc: { label: string; icon?: string | null } | null
}

export async function signInRequest<T>(path: string, method = 'GET', body?: unknown, token?: string) {
  const response = await fetch(`${getApiUrl()}/api/auth/${path}`, {
    method,
    credentials: 'include',
    headers: {
      ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  if (!response.ok) {
    const error = await response.json().catch(() => null)
    throw new Error(error?.detail || 'Sign-in request failed')
  }
  return (response.status === 204 ? undefined : await response.json()) as T
}

export function sameOriginSignIn() {
  return typeof window !== 'undefined' && window.isSecureContext && getApiUrl() === window.location.origin
}
