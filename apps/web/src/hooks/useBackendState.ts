/**
 * useBackendState - Syncs per-entity key-value state with the backend.
 *
 * Unified replacement for the former useSessionState / useProjectState pair:
 *   const [value, setValue, loading] = useBackendState<T>('sessions', sessionId, 'chat.mode', token)
 *   const [ui, setUI, loadingUI]    = useBackendState<T>('projects', projectId, 'project.ui', token)
 *
 * - On mount / entity change: fetches value via the batched state fetcher
 * - setValue does an optimistic local update + debounced PATCH to the server;
 *   pass `{ immediate: true }` to write right away with `keepalive` (mobile reloads)
 * - Pass `null` to delete the key
 * - Values are only exposed for the entity whose request completed (no cross-entity leaks)
 */
import { useState, useEffect, useRef, useCallback } from 'react'
import { getApiUrl } from '@/lib/gateway-url'
import { fetchStateBatched, primeStateValue } from '@/lib/state-batch'

const API_URL = getApiUrl()

export type BackendStateScope = 'sessions' | 'projects'

export type BackendStateSetterOptions = { immediate?: boolean }

export type BackendStateSetter<T> = (value: T | null, options?: BackendStateSetterOptions) => void

export type BackendState<T> = [T | null, BackendStateSetter<T>, boolean, (value: T | null) => void]

function authHeaders(token?: string | null): Record<string, string> {
  const h: Record<string, string> = { 'Content-Type': 'application/json' }
  if (token) h['Authorization'] = `Bearer ${token}`
  return h
}

export function createBackendStatePersistRequestInit(
  token: string | null | undefined,
  key: string,
  value: unknown,
  options?: BackendStateSetterOptions,
): RequestInit {
  return {
    method: 'PATCH',
    headers: authHeaders(token),
    body: JSON.stringify({ [key]: value }),
    // `keepalive` makes immediate writes much more reliable during mobile
    // reloads/navigation where the document can be torn down mid-request.
    keepalive: options?.immediate === true,
  }
}

export function shouldApplyBackendStateFetchResult(
  fetchWriteVersion: number,
  currentWriteVersion: number,
): boolean {
  return fetchWriteVersion === currentWriteVersion
}

export function getBackendStateRequestKey(
  scopeId: string | null,
  key: string,
  token?: string | null,
): string | null {
  return scopeId && token ? `${scopeId}:${key}:${token}` : null
}

export function resolveBackendStateSnapshot<T>(
  value: T | null,
  loading: boolean,
  requestKey: string | null,
  loadedRequestKey: string | null,
): { value: T | null; loading: boolean } {
  if (!requestKey) return { value: null, loading: false }
  const matchesCurrentEntity = requestKey === loadedRequestKey
  return {
    value: matchesCurrentEntity ? value : null,
    loading: loading || !matchesCurrentEntity,
  }
}

export function useBackendState<T>(
  scope: BackendStateScope,
  id: string | null,
  key: string,
  token?: string | null,
  { preferFresh = false }: { preferFresh?: boolean } = {},
): BackendState<T> {
  const [value, setValueLocal] = useState<T | null>(null)
  const [loading, setLoading] = useState(false)
  const [loadedRequestKey, setLoadedRequestKey] = useState<string | null>(null)
  const debounceRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const localWriteVersionRef = useRef(0)
  const requestKey = getBackendStateRequestKey(id, key, token)

  // Fetch on mount / entity change
  useEffect(() => {
    if (!id || !token) {
      setValueLocal(null)
      setLoading(false)
      setLoadedRequestKey(null)
      return
    }

    // Cancel pending debounced writes when changing entities.
    if (debounceRef.current) {
      clearTimeout(debounceRef.current)
      debounceRef.current = null
    }

    // Reset to null immediately so stale values from the previous entity
    // don't briefly leak into UI while the fetch for the new one completes.
    setValueLocal(null)
    setLoadedRequestKey(null)

    let cancelled = false
    const fetchVersion = localWriteVersionRef.current
    const nextRequestKey = getBackendStateRequestKey(id, key, token)
    setLoading(true)

    fetchStateBatched(scope, id, key, token, { preferFresh })
      .then((val) => {
        if (cancelled) return
        if (!shouldApplyBackendStateFetchResult(fetchVersion, localWriteVersionRef.current)) return
        const next = val as T | null
        setValueLocal(next)
      })
      .catch(() => {
        if (!cancelled && shouldApplyBackendStateFetchResult(fetchVersion, localWriteVersionRef.current)) setValueLocal(null)
      })
      .finally(() => {
        if (!cancelled) {
          setLoading(false)
          setLoadedRequestKey(nextRequestKey)
        }
      })

    return () => {
      cancelled = true
    }
  }, [scope, id, key, token, preferFresh])

  const updateValue = useCallback((next: T | null) => {
    localWriteVersionRef.current += 1
    setValueLocal(next)
    setLoadedRequestKey(requestKey)
    if (id && token) primeStateValue(scope, id, token, key, next)
  }, [scope, id, key, token, requestKey])

  const applyRemoteValue = useCallback((next: T | null) => {
    // A delayed write for the previous value must not undo the newer snapshot.
    if (debounceRef.current) {
      clearTimeout(debounceRef.current)
      debounceRef.current = null
    }
    updateValue(next)
    setLoading(false)
  }, [updateValue])

  const setValue = useCallback<BackendStateSetter<T>>(
    (next, options) => {
      updateValue(next)
      if (!id || !token) return

      const persist = () => {
        fetch(`${API_URL}/api/${scope}/${id}/state`, {
          ...createBackendStatePersistRequestInit(token, key, next, options),
        }).catch(() => {
          // Silently ignore write failures - local state stays optimistic
        })
      }
      if (debounceRef.current) clearTimeout(debounceRef.current)
      if (options?.immediate) {
        persist()
        return
      }
      debounceRef.current = setTimeout(persist, 300)
    },
    [scope, id, key, token, updateValue],
  )

  // Flush on unmount
  useEffect(() => {
    return () => {
      if (debounceRef.current) clearTimeout(debounceRef.current)
    }
  }, [])

  const snapshot = resolveBackendStateSnapshot(value, loading, requestKey, loadedRequestKey)
  return [snapshot.value, setValue, snapshot.loading, applyRemoteValue]
}