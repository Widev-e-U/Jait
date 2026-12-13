import { useCallback, useEffect, useRef, useState } from 'react'
import { AlertTriangle, ExternalLink, Hammer, Loader2, RefreshCw, ScanSearch } from 'lucide-react'
import { API_URL } from '@/lib/gateway-url'
import { getAuthToken } from '@/lib/auth-token'
import { Button } from '@/components/ui/button'
import { TooltipHint } from '@/components/ui/tooltip'
import { LoadingState } from '@/components/ui/loading-state'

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
  projectRoot?: string | null
  theme?: 'dark' | 'light'
}

type Busy = 'scan' | 'build' | null

export function FloorplanMap({ projectRoot, theme }: FloorplanMapProps) {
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

  const pageUrl = (() => {
    if (!projectRoot) return ''
    const token = getAuthToken()
    const params = new URLSearchParams({ projectRoot })
    if (token) params.set('token', token)
    if (theme) params.set('theme', theme)
    return `${API_URL}/api/floorplan/page?${params.toString()}`
  })()

  const counts = status?.counts
  const summary = counts
    ? `${counts.files.toLocaleString()} files · ${counts.subsystems} subsystems · ${counts.modules} modules`
    : null

  return (
    <div className="flex h-full min-h-0 flex-col bg-background">
      <div className="flex h-10 shrink-0 items-center gap-2 border-b bg-muted/20 px-2">
        <Button
          size="sm"
          variant="ghost"
          className="h-7 gap-1.5 px-2 text-xs"
          disabled={!projectRoot || busy !== null}
          onClick={() => void run('scan')}
        >
          {busy === 'scan' ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <ScanSearch className="h-3.5 w-3.5" />}
          Scan
        </Button>
        <Button
          size="sm"
          variant="ghost"
          className="h-7 gap-1.5 px-2 text-xs"
          disabled={!projectRoot || busy !== null || !status?.hasArchitecture}
          onClick={() => void run('build')}
        >
          {busy === 'build' ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Hammer className="h-3.5 w-3.5" />}
          {status?.hasMap ? 'Rebuild' : 'Build'}
        </Button>
        <TooltipHint content="Reload the map from disk">
          <Button
            size="sm"
            variant="ghost"
            className="h-7 w-7 p-0"
            disabled={!status?.hasMap}
            onClick={() => setFrameKey((key) => key + 1)}
          >
            <RefreshCw className="h-3.5 w-3.5" />
          </Button>
        </TooltipHint>
        <div className="min-w-0 flex-1 truncate text-[11px] text-muted-foreground">
          {busy ? <LoadingState label={busy === 'scan' ? 'Scanning the project…' : 'Building the map…'} variant="inline" className="text-[11px]" />
            : summary ?? (loading ? <LoadingState label="Loading map…" variant="inline" className="text-[11px]" /> : null)}
        </div>
        {status?.hasMap ? (
          <TooltipHint content="Open the map in a browser tab">
            <Button size="sm" variant="ghost" className="h-7 w-7 p-0" onClick={() => window.open(pageUrl, '_blank', 'noopener')}>
              <ExternalLink className="h-3.5 w-3.5" />
            </Button>
          </TooltipHint>
        ) : null}
      </div>

      {error ? (
        <div className="flex items-start gap-2 border-b border-destructive/30 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
          <span className="min-w-0 break-words">{error}</span>
        </div>
      ) : null}

      <div className="min-h-0 flex-1">
        {status?.hasMap && pageUrl ? (
          <iframe
            key={frameKey}
            src={pageUrl}
            title={`Floor plan for ${projectRoot ?? 'this project'}`}
            className="h-full w-full border-0"
            sandbox="allow-scripts allow-same-origin allow-popups allow-downloads allow-forms"
          />
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center">
            <div className="text-sm font-medium text-foreground">No floor plan yet</div>
            <p className="max-w-md text-xs leading-relaxed text-muted-foreground">
              {status?.needsArchitecture
                ? 'This project is scanned. Ask Jait in chat to plan the map, then press Build.'
                : status?.hasScan
                  ? 'Scanned, but the map has not been built yet.'
                  : 'Scan this project to inventory its files, routes and call paths. Jait then lays them out as a floor plan you can explore.'}
            </p>
            <div className="flex items-center gap-2">
              <Button size="sm" className="gap-1.5" disabled={!projectRoot || busy !== null} onClick={() => void run('scan')}>
                {busy === 'scan' ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <ScanSearch className="h-3.5 w-3.5" />}
                Scan project
              </Button>
              {status?.hasArchitecture ? (
                <Button size="sm" variant="secondary" className="gap-1.5" disabled={busy !== null} onClick={() => void run('build')}>
                  {busy === 'build' ? <Loader2 className="h-3.5 w-3.5 animate-spin" /> : <Hammer className="h-3.5 w-3.5" />}
                  Build map
                </Button>
              ) : null}
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
