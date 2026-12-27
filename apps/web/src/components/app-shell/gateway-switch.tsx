import type React from 'react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { ArrowLeftRight, ArrowUpRight, ChevronDown, Loader2, ServerCog } from 'lucide-react'
import { apiFetch } from '@/lib/api-fetch'
import { getApiUrl } from '@/lib/gateway-url'
import { Button } from '@/components/ui/button'
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu'

export interface LiveGatewaySwitchStatus {
  enabled: boolean
  active: 'ts' | 'rust' | null
  switching: boolean
  target: 'ts' | 'rust' | null
  phase: string
  phaseLabel: string
  lastError: string | null
  lastSwitchAt: number | null
  recoveryPath: string
  releases?: { rustAvailable?: boolean }
}

export function switchStatusUrl(apiBase: string): string | null {
  try {
    const site = new URL(apiBase)
    if (!['https:', 'http:'].includes(site.protocol) || site.username || site.password) return null
    return new URL('/_jait/gateway/status', site.origin).href
  } catch {
    return null
  }
}

export function switchActionUrl(apiBase: string): string | null {
  try {
    const site = new URL(apiBase)
    if (!['https:', 'http:'].includes(site.protocol) || site.username || site.password) return null
    return new URL('/_jait/gateway/switch', site.origin).href
  } catch {
    return null
  }
}

// Both gateways set jait_token. Cookies ignore ports, so keep the two hosts distinct.
export function localGatewayPair({ protocol, hostname, port }: Pick<Location, 'protocol' | 'hostname' | 'port'>) {
  if (protocol !== 'http:' || (hostname !== 'localhost' && hostname !== '127.0.0.1')) return null
  if (port !== '8000' && port !== '18323') return null
  const rust = port === '18323'
  const host = hostname === 'localhost' ? '127.0.0.1' : 'localhost'
  return {
    current: rust ? 'Rust' : 'TS',
    destination: rust ? 'TypeScript' : 'Rust',
    href: `http://${host}:${rust ? '8000' : '18323'}/`,
  }
}

// A phone's localhost is the phone itself. Only use an explicitly paired origin
// for remote access. No sign-in tokens or page parameters travel with the link.
export function gatewayPair(current: string, tsOrigin?: string, rustOrigin?: string) {
  try {
    const source = new URL(current)
    if (tsOrigin && rustOrigin) {
      const ts = new URL(tsOrigin)
      const rust = new URL(rustOrigin)
      if (source.origin === ts.origin || source.origin === rust.origin) {
        if (ts.hostname === rust.hostname || ts.protocol !== rust.protocol ||
            !['https:', 'http:'].includes(ts.protocol) ||
            [ts, rust].some(url => url.href !== `${url.origin}/`)) return null
        return source.origin === ts.origin
          ? { current: 'TS', destination: 'Rust', href: rust.href }
          : { current: 'Rust', destination: 'TypeScript', href: ts.href }
      }
    }
    return localGatewayPair(source)
  } catch {
    return null
  }
}

export function recoveryUrl(api: string, origin: string) {
  try {
    if (origin === '/_jait/gateway') {
      const site = new URL(api)
      const local = site.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(site.hostname)
      if ((!local && site.protocol !== 'https:') || site.username || site.password) return null
      return new URL(origin, site.origin).href
    }
    const target = new URL(origin)
    const source = new URL(api)
    if (target.origin !== origin || source.protocol !== target.protocol || target.origin === source.origin) return null
    if (target.protocol === 'https:' || (target.protocol === 'http:' &&
        [source, target].every(url => ['localhost', '127.0.0.1'].includes(url.hostname)))) return target.href
  } catch { return null }
  return null
}

function sameOriginRecoveryHref(api: string, path = '/_jait/gateway'): string | null {
  try {
    const site = new URL(api)
    if (!['https:', 'http:'].includes(site.protocol) || site.username || site.password) return null
    return new URL(path, site.origin).href
  } catch {
    return null
  }
}

function isLiveStatusPayload(value: unknown): value is LiveGatewaySwitchStatus {
  if (!value || typeof value !== 'object') return false
  const record = value as Record<string, unknown>
  return record.enabled === true && (record.active === 'ts' || record.active === 'rust' || record.active === null)
}

export function GatewaySwitch({
  className = '',
  mobile = false,
  inline = false,
}: {
  className?: string
  mobile?: boolean
  inline?: boolean
}) {
  const [liveStatus, setLiveStatus] = useState<LiveGatewaySwitchStatus | null>(null)
  const [pendingTarget, setPendingTarget] = useState<'ts' | 'rust' | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const [menuOpen, setMenuOpen] = useState(false)
  const pollTimerRef = useRef<number | null>(null)
  const reloadingRef = useRef(false)

  const clearPoll = useCallback(() => {
    if (pollTimerRef.current !== null) {
      window.clearInterval(pollTimerRef.current)
      pollTimerRef.current = null
    }
  }, [])

  const fetchStatusDetailed = useCallback(async (): Promise<{ status: LiveGatewaySwitchStatus | null; retryable: boolean }> => {
    if (typeof window === 'undefined') return { status: null, retryable: false }
    const url = switchStatusUrl(getApiUrl())
    if (!url) return { status: null, retryable: false }
    try {
      const response = await apiFetch(url, { credentials: 'include', cache: 'no-store' })
      if (response.status === 502 || response.status === 503 || response.status === 504) {
        return { status: null, retryable: true }
      }
      if (!response.ok || !response.headers.get('content-type')?.includes('application/json')) {
        return { status: null, retryable: false }
      }
      const data: unknown = await response.json()
      if (!isLiveStatusPayload(data)) return { status: null, retryable: false }
      setLiveStatus(data)
      return { status: data, retryable: false }
    } catch {
      return { status: null, retryable: true }
    }
  }, [])

  const fetchStatus = useCallback(async (): Promise<LiveGatewaySwitchStatus | null> => {
    const result = await fetchStatusDetailed()
    return result.status
  }, [fetchStatusDetailed])

  useEffect(() => {
    let cancelled = false
    let retryTimer: number | null = null
    const load = async (attempt = 0) => {
      const { status: data, retryable } = await fetchStatusDetailed()
      if (cancelled) return
      if (data?.switching && data.target) {
        setPendingTarget(data.target)
      } else if (!data && retryable && attempt < 4) {
        retryTimer = window.setTimeout(() => { void load(attempt + 1) }, 2000)
      }
    }
    void load()
    const onGatewayUrlChanged = () => {
      if (retryTimer !== null) {
        window.clearTimeout(retryTimer)
        retryTimer = null
      }
      void load(0)
    }
    window.addEventListener('jait-gateway-url-changed', onGatewayUrlChanged)
    return () => {
      cancelled = true
      if (retryTimer !== null) window.clearTimeout(retryTimer)
      clearPoll()
      window.removeEventListener('jait-gateway-url-changed', onGatewayUrlChanged)
    }
  }, [clearPoll, fetchStatusDetailed])

  useEffect(() => {
    if (!pendingTarget) {
      clearPoll()
      return
    }
    let stopped = false
    const tick = async () => {
      const data = await fetchStatus()
      if (stopped || !data) return
      if (!data.switching) {
        clearPoll()
        if (data.active === pendingTarget) {
          if (!reloadingRef.current) {
            reloadingRef.current = true
            window.location.reload()
          }
        } else {
          setPendingTarget(null)
          setActionError(data.lastError || `Could not switch to ${pendingTarget === 'rust' ? 'Rust' : 'TypeScript'}.`)
        }
      }
    }
    pollTimerRef.current = window.setInterval(() => { void tick() }, 500)
    return () => {
      stopped = true
      clearPoll()
    }
  }, [clearPoll, fetchStatus, pendingTarget])

  const triggerSwitch = useCallback(async (target: 'ts' | 'rust') => {
    const url = switchActionUrl(getApiUrl())
    if (!url) return
    setActionError(null)
    setPendingTarget(target)
    try {
      const response = await apiFetch(url, {
        method: 'POST',
        credentials: 'include',
        headers: {
          'Content-Type': 'application/json',
          'X-Jait-Switch': '1',
        },
        body: JSON.stringify({ target }),
      })
      const data = await response.json().catch(() => null)
      if (!response.ok) {
        setPendingTarget(null)
        const reason = data && typeof data === 'object' && typeof (data as Record<string, unknown>).error === 'string'
          ? String((data as Record<string, unknown>).error)
          : `HTTP ${response.status}`
        setActionError(`Switch request failed: ${reason}`)
        return
      }
      if (isLiveStatusPayload(data)) {
        setLiveStatus(data)
        if (data.active === target && !data.switching) {
          setPendingTarget(null)
          return
        }
      }
    } catch (error) {
      setPendingTarget(null)
      setActionError(error instanceof Error ? error.message : 'Could not reach gateway switcher.')
    }
  }, [])

  const openRecoveryLink = (href: string) => (event: React.MouseEvent<HTMLAnchorElement>) => {
    const openExternal = (window.jaitDesktop as { openExternal?: (url: string) => Promise<unknown> } | undefined)?.openExternal
    if (openExternal) {
      event.preventDefault()
      void openExternal(href)
    }
  }

  if (liveStatus && typeof window !== 'undefined') {
    const isSwitching = liveStatus.switching || pendingTarget !== null
    const active = liveStatus.active
    const recoveryHref = sameOriginRecoveryHref(getApiUrl(), liveStatus.recoveryPath || '/_jait/gateway')
    const shortLabel = isSwitching
      ? 'Switching…'
      : active === 'rust'
        ? 'Rust'
        : active === 'ts'
          ? 'TS'
          : 'Offline'
    const fullLabel = isSwitching
      ? `Switching to ${(pendingTarget ?? liveStatus.target) === 'rust' ? 'Rust' : 'TypeScript'}…`
      : active === 'rust'
        ? 'Rust'
        : active === 'ts'
          ? 'TypeScript'
          : 'Offline'
    const dotClass = isSwitching
      ? 'bg-amber-500 animate-pulse'
      : active === 'rust'
        ? 'bg-orange-500'
        : active === 'ts'
          ? 'bg-emerald-500'
          : 'bg-destructive'
    const positionClass = mobile
      ? 'relative z-[101] h-10 shrink-0'
      : inline
        ? 'relative z-[101] h-7 shrink-0'
        : 'absolute top-2 z-[101] h-7'
    const errorMessage = actionError || (!isSwitching ? liveStatus.lastError : null)

    return (
      <DropdownMenu
        open={menuOpen}
        onOpenChange={(nextOpen) => {
          setMenuOpen(nextOpen)
          if (nextOpen) void fetchStatus()
        }}
      >
        <DropdownMenuTrigger asChild>
          <Button
            size="sm"
            variant="outline"
            aria-label={`Switch gateway (current: ${fullLabel})`}
            className={`gap-1.5 rounded-full bg-background/95 px-2.5 text-xs backdrop-blur-sm ${positionClass} ${className}`}
          >
            {mobile ? (
              <span className="relative inline-flex items-center justify-center">
                {isSwitching ? (
                  <Loader2 aria-hidden="true" className="size-4 animate-spin" />
                ) : (
                  <ServerCog aria-hidden="true" className="size-4" />
                )}
                <span aria-hidden="true" className={`absolute -right-0.5 -top-0.5 size-2 rounded-full ${dotClass}`} />
              </span>
            ) : (
              <>
                {isSwitching ? (
                  <Loader2 aria-hidden="true" className="size-3 animate-spin text-amber-500" />
                ) : (
                  <span aria-hidden="true" className={`size-2 rounded-full ${dotClass}`} />
                )}
                <span>{shortLabel}</span>
                <ChevronDown aria-hidden="true" className="size-3 opacity-70" />
              </>
            )}
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent data-gateway-switch-menu="" align="end" className="z-[120] w-72">
          <DropdownMenuLabel className="flex items-center justify-between gap-2">
            <span>Gateway · {fullLabel}</span>
            {active && !isSwitching && (
              <span className="rounded-full bg-muted px-2 py-0.5 text-[10px] font-medium text-muted-foreground">
                Active
              </span>
            )}
          </DropdownMenuLabel>
          {isSwitching && (
            <p className="px-2 py-1.5 text-xs text-muted-foreground">
              {liveStatus.phaseLabel || 'Switching gateway backend and waiting for health check…'}
            </p>
          )}
          {errorMessage && (
            <p className="mx-2 my-1 rounded-md border border-destructive/30 bg-destructive/10 px-2 py-1.5 text-xs text-destructive">
              {errorMessage}
            </p>
          )}
          <DropdownMenuSeparator />
          {active !== 'rust' && (
            <DropdownMenuItem
              disabled={isSwitching || liveStatus.releases?.rustAvailable === false}
              onSelect={(event) => {
                event.preventDefault()
                void triggerSwitch('rust')
              }}
            >
              {isSwitching && (pendingTarget ?? liveStatus.target) === 'rust' ? (
                <Loader2 aria-hidden="true" className="mr-2 size-4 animate-spin" />
              ) : (
                <ArrowLeftRight aria-hidden="true" className="mr-2 size-4" />
              )}
              <span>{liveStatus.releases?.rustAvailable === false ? 'Latest Rust build unavailable' : 'Switch to Rust gateway'}</span>
            </DropdownMenuItem>
          )}
          {active !== 'ts' && (
            <DropdownMenuItem
              disabled={isSwitching}
              onSelect={(event) => {
                event.preventDefault()
                void triggerSwitch('ts')
              }}
            >
              {isSwitching && (pendingTarget ?? liveStatus.target) === 'ts' ? (
                <Loader2 aria-hidden="true" className="mr-2 size-4 animate-spin" />
              ) : (
                <ArrowLeftRight aria-hidden="true" className="mr-2 size-4" />
              )}
              <span>Switch to TypeScript gateway</span>
            </DropdownMenuItem>
          )}
          {recoveryHref && (
            <>
              <DropdownMenuSeparator />
              <DropdownMenuItem asChild>
                <a
                  href={recoveryHref}
                  target="_blank"
                  rel="noopener noreferrer"
                  onClick={openRecoveryLink(recoveryHref)}
                >
                  Open recovery page <ArrowUpRight aria-hidden="true" className="ml-auto size-3.5" />
                </a>
              </DropdownMenuItem>
            </>
          )}
          <p className="px-2 py-1.5 text-[11px] leading-snug text-muted-foreground">
            Switches this gateway for all connected clients on the same database. If Rust breaks the UI, open{' '}
            <code className="text-[11px]">/_jait/gateway</code> to jump back to TypeScript.
          </p>
        </DropdownMenuContent>
      </DropdownMenu>
    )
  }

  // Fallback for explicit build-time recovery/pair configurations when supervisor status is absent.
  const recovery = import.meta.env.VITE_GATEWAY_RECOVERY_ORIGIN
  if (recovery && typeof window !== 'undefined') {
    const shared = recovery === '/_jait/gateway'
    const target = recoveryUrl(getApiUrl(), recovery)
    return (
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button size="sm" variant="outline" aria-label="Switch gateway" className={`rounded-full bg-background px-2 text-xs ${mobile ? 'relative z-[101] h-10 shrink-0' : inline ? 'relative z-[101] h-7 shrink-0' : 'absolute top-2 z-[101] h-7'} ${className}`}>
            {mobile ? <ServerCog aria-hidden="true" className="size-4" /> : <>Gateway <ChevronDown aria-hidden="true" className="size-3" /></>}
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent data-gateway-switch-menu="" align="end" className="z-[120] w-64">
          <DropdownMenuLabel>{shared ? 'Gateway switch' : 'Rust / TypeScript trial'}</DropdownMenuLabel>
          <p className="px-2 py-1.5 text-xs text-muted-foreground">
            {target
              ? shared
                ? 'Finish active work first. Switching restarts this gateway for every connected client.'
                : 'The trial uses a separate database. Finish any work in the trial before switching.'
              : 'Gateway switching hasn’t been configured for this address.'}
          </p>
          {target && <DropdownMenuItem asChild>
            <a href={target} target="_blank" rel="noopener noreferrer" onClick={openRecoveryLink(target)}>Choose Rust or TypeScript <ArrowUpRight aria-hidden="true" /></a>
          </DropdownMenuItem>}
        </DropdownMenuContent>
      </DropdownMenu>
    )
  }
  const pair = typeof window !== 'undefined' && gatewayPair(
    getApiUrl(), import.meta.env.VITE_TS_GATEWAY_ORIGIN, import.meta.env.VITE_RUST_GATEWAY_ORIGIN,
  )
  if (!pair) return null
  return (
    <DropdownMenu>
      <DropdownMenuTrigger asChild>
        <Button variant="outline" size="sm" className={`gap-0.5 rounded-full bg-background px-1 text-xs [&_svg]:size-3 ${mobile ? 'relative z-[101] h-10 w-10 shrink-0' : inline ? 'relative z-[101] h-7 w-12 shrink-0' : 'absolute top-2 z-[101] h-7 w-12'} ${className}`}
          aria-label={`Switch gateway (current: ${pair.current})`}>
          {pair.current}{!mobile && <ChevronDown aria-hidden="true" />}
        </Button>
      </DropdownMenuTrigger>
      <DropdownMenuContent data-gateway-switch-menu="" align="end" className="z-[120] w-60">
        <DropdownMenuLabel>Local gateway · {pair.current}</DropdownMenuLabel>
        <DropdownMenuItem asChild>
          <a href={pair.href} target="_blank" rel="noopener noreferrer">
            Open {pair.destination} in a new tab <ArrowUpRight aria-hidden="true" />
          </a>
        </DropdownMenuItem>
        <p className="px-2 py-1.5 text-xs text-muted-foreground">
          Sign in separately. New chats stay on the gateway where you start them. Close the tab to return.
        </p>
      </DropdownMenuContent>
    </DropdownMenu>
  )
}
