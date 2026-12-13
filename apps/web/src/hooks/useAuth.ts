import { createContext, createElement, useMemo, useState, useEffect, useCallback, useContext, type ReactNode } from 'react'
import { clearAuthToken, getAuthToken, setAuthToken, initAuthToken, clearAuthCookie } from '@/lib/auth-token'
import { startAuthentication, type PublicKeyCredentialRequestOptionsJSON } from '@simplewebauthn/browser'
import { signInRequest } from '@/lib/sign-in-methods'
import { getApiUrl } from '@/lib/gateway-url'
import type { JaitBackend, RuntimeMode } from '@jait/shared'
import type { ModelFavorite, ModelRecent } from '@/components/chat/model-favorites'

const API_URL = getApiUrl()

export type ThemeMode = 'light' | 'dark' | 'system'
export type SttProvider = 'wyoming' | 'whisper' | 'gpt' | 'elevenlabs'
export type ChatProvider = string
/** Default composer action while the agent is streaming — set in Settings → General. */
export type ChatStreamingAction = 'steer' | 'queue' | 'thread'
/** Single source of truth lives in @jait/shared — re-exported so the UI can never drift from the gateway's validation. */
export type { JaitBackend }
export type ReasoningEffort = 'minimal' | 'low' | 'medium' | 'high'

interface User {
  id: string
  username: string
}

interface UserSettings {
  theme: ThemeMode
  api_keys: Record<string, string>
  stt_provider: SttProvider
  default_chat_runtime_mode: RuntimeMode
  default_agent_sandbox?: boolean
  chat_streaming_action: ChatStreamingAction
  chat_provider: ChatProvider
  jait_backend: JaitBackend
  recent_models: string[]
  selected_model: string | null
  reasoning_effort: ReasoningEffort | null
  project_picker_path: string | null
  project_picker_node_id: string | null
  navigation_order?: string[]
  model_favorites?: ModelFavorite[]
  model_recents?: ModelRecent[]
  updated_at: string
}

interface AuthState {
  user: User | null
  token: string | null
  settings: UserSettings | null
  isLoading: boolean
}

interface AuthResponse {
  access_token: string
  user: User
}

const EMPTY_SETTINGS: UserSettings = {
  theme: 'system',
  api_keys: {},
  stt_provider: 'whisper',
  default_chat_runtime_mode: 'supervised',
  default_agent_sandbox: false,
  chat_streaming_action: 'steer',
  chat_provider: 'jait',
  jait_backend: 'openai',
  recent_models: [],
  selected_model: null,
  reasoning_effort: null,
  project_picker_path: null,
  project_picker_node_id: null,
  model_favorites: [],
  model_recents: [],
  updated_at: new Date(0).toISOString(),
}

async function fetchSettings(token: string, signal?: AbortSignal): Promise<UserSettings | null> {
  try {
    const timeout = AbortSignal.timeout(10_000)
    const response = await fetch(`${API_URL}/api/auth/settings`, {
      cache: 'no-store',
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
      headers: {
        Authorization: `Bearer ${token}`,
      },
    })
    if (!response.ok) return null
    return await response.json() as UserSettings
  } catch {
    return null
  }
}

function useAuthState() {
  const [state, setState] = useState<AuthState>({
    user: null,
    token: null,
    settings: null,
    isLoading: true,
  })

  const loadFromToken = useCallback(async (token: string) => {
    try {
      const response = await fetch(`${API_URL}/api/auth/me`, {
        headers: {
          Authorization: `Bearer ${token}`,
        },
      })

      if (!response.ok) {
        clearAuthToken()
        setState({ user: null, token: null, settings: null, isLoading: false })
        return
      }

      const user = await response.json() as User
      const settings = await fetchSettings(token)
      setState({
        user,
        token,
        settings,
        isLoading: false,
      })
    } catch {
      clearAuthToken()
      setState({ user: null, token: null, settings: null, isLoading: false })
    }
  }, [])

  useEffect(() => {
    void (async () => {
      await initAuthToken()
      const token = getAuthToken()
      if (token) {
        setState((prev) => ({ ...prev, token }))
        void loadFromToken(token)
        return
      }
      setState((prev) => ({ ...prev, isLoading: false }))
    })()
  }, [loadFromToken])

  const persistAuth = useCallback(async (payload: AuthResponse) => {
    setAuthToken(payload.access_token)
    setState({
      user: payload.user,
      token: payload.access_token,
      settings: null,
      isLoading: true,
    })

    const settings = await fetchSettings(payload.access_token)
    setState((prev) => prev.token === payload.access_token
      ? { ...prev, settings: prev.settings ?? settings, isLoading: false }
      : prev)
  }, [])

  const login = useCallback(async (username: string, password: string) => {
    const response = await fetch(`${API_URL}/api/auth/login`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({ username, password }),
    })
    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: 'Login failed' }))
      throw new Error(error.detail ?? 'Login failed')
    }
    const data = await response.json() as AuthResponse
    await persistAuth(data)
    return data
  }, [persistAuth])

  const loginWithPasskey = useCallback(async () => {
    const optionsJSON = await signInRequest<PublicKeyCredentialRequestOptionsJSON>('passkeys/login/options', 'POST')
    const credential = await startAuthentication({ optionsJSON })
    const data = await signInRequest<AuthResponse>('passkeys/login/verify', 'POST', credential)
    await persistAuth(data)
    return data
  }, [persistAuth])

  const register = useCallback(async (username: string, password: string, invitation?: string) => {
    const response = await fetch(`${API_URL}/api/auth/register`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({ username, password, invitation }),
    })
    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: 'Registration failed' }))
      throw new Error(error.detail ?? 'Registration failed')
    }
    const data = await response.json() as AuthResponse
    await persistAuth(data)
    return data
  }, [persistAuth])

  const logout = useCallback(() => {
    clearAuthToken()
    void clearAuthCookie()
    setState({ user: null, token: null, settings: null, isLoading: false })
  }, [])

  const refreshSettings = useCallback(async (signal?: AbortSignal) => {
    if (!state.token) return null
    const settings = await fetchSettings(state.token, signal)
    if (settings && !signal?.aborted) {
      setState((prev) => prev.token === state.token ? { ...prev, settings } : prev)
      return settings
    }
    return null
  }, [state.token])

  const updateSettings = useCallback(async (patch: {
    theme?: ThemeMode
    api_keys?: Record<string, string>
    stt_provider?: SttProvider
    default_chat_runtime_mode?: RuntimeMode
    default_agent_sandbox?: boolean
    chat_streaming_action?: ChatStreamingAction
    chat_provider?: ChatProvider
    jait_backend?: JaitBackend
    recent_models?: string[]
    selected_model?: string | null
    reasoning_effort?: ReasoningEffort | null
    project_picker_path?: string | null
    project_picker_node_id?: string | null
    navigation_order?: string[]
    model_favorites?: ModelFavorite[]
    model_recents?: ModelRecent[]
  }) => {
    if (!state.token) throw new Error('Not authenticated')
    const response = await fetch(`${API_URL}/api/auth/settings`, {
      method: 'PATCH',
      headers: {
        Authorization: `Bearer ${state.token}`,
        'Content-Type': 'application/json',
      },
      body: JSON.stringify(patch),
    })
    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: 'Failed to update settings' }))
      throw new Error(error.detail ?? 'Failed to update settings')
    }
    const settings = await response.json() as UserSettings
    setState((prev) => prev.token === state.token ? { ...prev, settings } : prev)
    return settings
  }, [state.token])

  const clearSessionArchive = useCallback(async () => {
    if (!state.token) throw new Error('Not authenticated')
    const response = await fetch(`${API_URL}/api/auth/settings/archive`, {
      method: 'DELETE',
      headers: {
        Authorization: `Bearer ${state.token}`,
      },
    })
    if (!response.ok) {
      const error = await response.json().catch(() => ({ detail: 'Failed to clear archive' }))
      throw new Error(error.detail ?? 'Failed to clear archive')
    }
    return await response.json() as { ok: boolean; removed: number }
  }, [state.token])

  const bindSession = useCallback(async (sessionId: string) => {
    if (!state.token) return
    try {
      await fetch(`${API_URL}/api/auth/session/bind`, {
        method: 'POST',
        headers: {
          Authorization: `Bearer ${state.token}`,
          'Content-Type': 'application/json',
        },
        body: JSON.stringify({ session_id: sessionId }),
      })
    } catch {
      // no-op
    }
  }, [state.token])

  // `AuthProvider` sits above the chat panels, so every consumer of this hook
  // re-renders whenever the provider renders — and App re-renders for each
  // streamed token of the main chat. Returning a fresh object literal here made
  // the context value change on every one of those renders, which re-rendered
  // the (memoized) parallel panels through their composers and defeated the
  // `ParallelChatPanel` memoization. Keep the value stable unless real auth
  // state changes.
  return useMemo(() => ({
    user: state.user,
    token: state.token,
    settings: state.settings ?? EMPTY_SETTINGS,
    settingsLoaded: state.settings !== null,
    isLoading: state.isLoading,
    isAuthenticated: !!state.user,
    login,
    loginWithPasskey,
    register,
    logout,
    bindSession,
    refreshSettings,
    updateSettings,
    clearSessionArchive,
  }), [
    state.user,
    state.token,
    state.settings,
    state.isLoading,
    login,
    loginWithPasskey,
    register,
    logout,
    bindSession,
    refreshSettings,
    updateSettings,
    clearSessionArchive,
  ])
}

type AuthContextValue = ReturnType<typeof useAuthState>

const AuthContext = createContext<AuthContextValue | null>(null)

export function AuthProvider({ children }: { children: ReactNode }) {
  const auth = useAuthState()
  return createElement(AuthContext.Provider, { value: auth }, children)
}

export function useAuth(): AuthContextValue {
  const auth = useContext(AuthContext)
  if (!auth) throw new Error('useAuth must be used within AuthProvider')
  return auth
}
