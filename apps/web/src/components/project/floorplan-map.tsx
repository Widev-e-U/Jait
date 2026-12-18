import { useCallback, useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { AlertTriangle, ExternalLink, Hammer, Map as MapIcon, MoreHorizontal, RefreshCw, ScanSearch } from 'lucide-react'
import { API_URL } from '@/lib/gateway-url'
import { getAuthToken } from '@/lib/auth-token'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { LoadingState } from '@/components/ui/loading-state'
import type { ArchitectureViewControls } from './architecture-workspace'

/**
 * A project's floor plan: the whole codebase drawn as a plan you can walk
 * around, with flows, health notes, and an Ask bar that answers questions
 * about the code. The map itself is a self-contained page served by the
 * gateway, so it runs in an iframe exactly as it does standalone.
 */

interface FloorplanCounts {
  files: number
  edges: number
  endpoints: number
  subsystems: number
  modules: number
  risks: number
}

interface FloorplanStatus {
  projectRoot: string
  hasScan: boolean
  scanAt: string | null
  hasArchitecture: boolean
  hasMap: boolean
  builtAt: string | null
  title: string | null
  description: string | null
  needsArchitecture: boolean
  counts: FloorplanCounts
}

interface FloorplanMapProps {
  controls: ArchitectureViewControls
  projectRoot?: string | null
  theme?: 'dark' | 'light'
}

type Busy = 'scan' | 'build' | null

export function FloorplanMap({ controls, projectRoot, theme }: FloorplanMapProps) {
  const [status, setStatus] = useState<FloorplanStatus | null>(null)
  const [busy, setBusy] = useState<Busy>(null)
  const [error, setError] = useState<string | null>(null)
  const [frameKey, setFrameKey] = useState(0)
  const [loading, setLoading] = useState(false)
  const requestRef = useRef(0)

  const authHeaders = useCallback((): Record<string, string> => {
    const token = getAuthToken()
    return token ? { Authorization: `Bearer ${token}` } : {}
  }, [])

  const load = useCallback(async () => {
    if (!projectRoot) {
      setStatus(null)
      return
    }
    const requestId = ++requestRef.current
    setLoading(true)
    try {
      const response = await fetch(
        `${API_URL}/api/floorplan?projectRoot=${encodeURIComponent(projectRoot)}`,
        { headers: authHeaders() },
      )
      if (!response.ok) throw new Error(`Could not read the floor plan (${response.status})`)
      const data = (await response.json()) as FloorplanStatus
      if (requestId === requestRef.current) {
        setStatus(data)
        setError(null)
      }
    } catch (err) {
      if (requestId === requestRef.current) setError(err instanceof Error ? err.message : 'Could not read the floor plan')
    } finally {
      if (requestId === requestRef.current) setLoading(false)
    }
  }, [projectRoot, authHeaders])

  useEffect(() => {
    void load()
  }, [load])

  // Coming back to the tab after a chat turn built the map should show it.
  useEffect(() => {
    const onFocus = () => { void load() }
    window.addEventListener('focus', onFocus)
    return () => window.removeEventListener('focus', onFocus)
  }, [load])

  const run = useCallback(
    async (action: 'scan' | 'build') => {
      if (!projectRoot) return
      setBusy(action)
      setError(null)
      try {
        const response = await fetch(`${API_URL}/api/floorplan/${action}`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', ...authHeaders() },
          body: JSON.stringify({ projectRoot }),
        })
        const data = (await response.json().catch(() => null)) as
          | { ok?: boolean; error?: string; status?: FloorplanStatus }
          | null
        if (!response.ok || data?.ok === false) {
          throw new Error(data?.error || `The ${action} did not finish`)
        }
        if (data?.status) setStatus(data.status)
        else await load()
        if (action === 'build') setFrameKey((key) => key + 1)
      } catch (err) {
        setError(err instanceof Error ? err.message : `The ${action} did not finish`)
      } finally {
        setBusy(null)
      }
    },
    [projectRoot, authHeaders, load],
  )

  // The embedded map follows Jait's theme, not the viewer's own Auto setting.
  const resolvedTheme = theme
    ?? (typeof document !== 'undefined' && document.documentElement.classList.contains('dark') ? 'dark' : 'light')

  const pageUrl = (() => {
    if (!projectRoot) return ''
    const token = getAuthToken()
    const params = new URLSearchParams({ projectRoot })
    if (token) params.set('token', token)
    params.set('theme', resolvedTheme)
    // Previously built maps honor this fragment to skip the first-visit tour.
    return `${API_URL}/api/floorplan/page?${params.toString()}#tour=0`
  })()

  const busyLabel = busy === 'scan' ? 'Scanning the project…' : 'Building the floor plan…'
  const canBuild = Boolean(status?.hasArchitecture)
  const hasMap = Boolean(status?.hasMap && pageUrl)

  return (
    <>
      {controls.actionsContainer && projectRoot && (status || error) && createPortal(
        <DropdownMenu>
          <DropdownMenuTrigger asChild>
            <Button size="panel-icon" variant="ghost" aria-label="Floor plan options" title="Floor plan options">
              <MoreHorizontal aria-hidden="true" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end" portalContainer={controls.menuContainer}>
            <DropdownMenuItem disabled={busy !== null} onSelect={() => void run('scan')} className="gap-2">
              <ScanSearch aria-hidden="true" className="size-icon-md" />
              {status?.hasScan ? 'Rescan project' : 'Scan project'}
            </DropdownMenuItem>
            {canBuild && (
              <DropdownMenuItem disabled={busy !== null} onSelect={() => void run('build')} className="gap-2">
                <Hammer aria-hidden="true" className="size-icon-md" />
                {hasMap ? 'Rebuild floor plan' : 'Build floor plan'}
              </DropdownMenuItem>
            )}
            {hasMap && (
              <>
                <DropdownMenuSeparator />
                <DropdownMenuItem onSelect={() => setFrameKey((key) => key + 1)} className="gap-2">
                  <RefreshCw aria-hidden="true" className="size-icon-md" />
                  Reload floor plan
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => window.open(pageUrl, '_blank', 'noopener')} className="gap-2">
                  <ExternalLink aria-hidden="true" className="size-icon-md" />
                  Open floor plan in new tab
                </DropdownMenuItem>
              </>
            )}
          </DropdownMenuContent>
        </DropdownMenu>,
        controls.actionsContainer,
      )}
      {error && (
        <div role="alert" className="flex items-center gap-2 border-b border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          <AlertTriangle aria-hidden="true" className="size-icon-sm shrink-0" />
          <span className="min-w-0 break-words">{error}</span>
        </div>
      )}
      {hasMap ? (
        <>
          {busy && <LoadingState label={busyLabel} variant="inline" className="border-b px-3 py-1 text-xs" />}
          <iframe
            key={frameKey}
            src={pageUrl}
            title={`Floor plan for ${projectRoot ?? 'this project'}`}
            className="min-h-0 w-full flex-1 border-0 bg-background"
            sandbox="allow-scripts allow-same-origin allow-popups allow-downloads allow-forms"
          />
        </>
      ) : busy || (loading && !status) ? (
        <LoadingState label={busy ? busyLabel : 'Loading floor plan…'} className="min-h-0 flex-1" />
      ) : (
        <div className="grid min-h-0 flex-1 place-content-center justify-items-center gap-3 overflow-auto px-6 py-4 text-center">
          <MapIcon aria-hidden="true" className="size-6 text-muted-foreground" />
          <div className="max-w-xs space-y-1">
            <div className="text-sm font-medium text-foreground">{!projectRoot ? 'Select a project' : error && !status ? 'Couldn’t load the floor plan' : 'No floor plan yet'}</div>
            <p className="text-xs leading-relaxed text-muted-foreground">
              {!projectRoot
                ? 'Open a project to see its floor plan.'
                : canBuild
                  ? 'The architecture is ready to turn into a floor plan.'
                  : status?.hasScan
                    ? 'Ask Jait in chat to plan the architecture. You can build the floor plan here once it’s ready.'
                    : !error && 'Scan the project first to find its files, routes, and call paths.'}
            </p>
          </div>
          {projectRoot && (canBuild ? (
            <Button size="panel" onClick={() => void run('build')}>
              <Hammer aria-hidden="true" />
              Build floor plan
            </Button>
          ) : error && !status ? (
            <Button size="panel" onClick={() => void load()}>Retry</Button>
          ) : !status?.hasScan ? (
            <Button size="panel" onClick={() => void run('scan')}>
              <ScanSearch aria-hidden="true" />
              Scan project
            </Button>
          ) : null)}
        </div>
      )}
    </>
  )
}
