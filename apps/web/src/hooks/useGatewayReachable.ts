import { useCallback, useEffect, useRef, useState } from 'react'
import { getApiUrl } from '@/lib/gateway-url'

export interface UseGatewayReachableResult {
  /** `null` until the first probe resolves, then `true`/`false`. */
  gatewayReachable: boolean | null
  /** Whether the gateway has accounts, when reported by the health endpoint. */
  serverHasUsers: boolean | null
  /** Reset and re-probe the gateway (used by the "unavailable" retry button). */
  retry: () => void
}

/** Probes the gateway `/health` endpoint once on mount and exposes a manual retry. */
export function useGatewayReachable(): UseGatewayReachableResult {
  const [gatewayReachable, setGatewayReachable] = useState<boolean | null>(null)
  const [serverHasUsers, setServerHasUsers] = useState<boolean | null>(null)
  const gatewayCheckRef = useRef(false)

  const checkGatewayReachable = useCallback(async () => {
    try {
      const res = await fetch(`${getApiUrl()}/health`, { signal: AbortSignal.timeout(5000) })
      const health = res.ok ? await res.json().catch(() => null) as { hasUsers?: boolean } | null : null
      setServerHasUsers(typeof health?.hasUsers === 'boolean' ? health.hasUsers : null)
      setGatewayReachable(res.ok)
    } catch {
      setGatewayReachable(false)
    }
  }, [])

  useEffect(() => {
    if (gatewayCheckRef.current) return
    gatewayCheckRef.current = true
    void checkGatewayReachable()
  }, [checkGatewayReachable])

  const retry = useCallback(() => {
    gatewayCheckRef.current = false
    setGatewayReachable(null)
    void checkGatewayReachable()
  }, [checkGatewayReachable])

  return { gatewayReachable, serverHasUsers, retry }
}
