import { scrollBehavior } from '@/lib/motion'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Activity, AlertCircle, Camera, ExternalLink, Globe, Sparkles, MessageSquare, Play, RefreshCw, Square, TerminalSquare, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { BrowserViewLayout } from '@/components/remote/browser-view-layout'
import { NoVncSessionView } from '@/components/remote/no-vnc-session-view'
import { isNoVncViewerUrl, isWebSocketUrl } from '@/lib/no-vnc'
import { PreviewMetricsPanel, type PreviewPerformanceMetrics } from '@/components/project/project-preview-inspect-panel'
import { getApiUrl } from '@/lib/gateway-url'
import { deriveManagedPreviewSessionId, isSamePreviewSession } from '@/lib/preview-session'
import { subscribePreviewSession } from '@/lib/preview-events'
import { TooltipHint } from '@/components/ui/tooltip'

// BrowserSession was removed — keep a minimal type alias for residual references
type BrowserSession = { id: string; controller: string; previewUrl?: string; targetUrl?: string; origin?: string; secretSafe?: boolean }

interface DevPreviewPanelProps {
  onClose: () => void
  initialTarget?: string | null
  autoOpenKey?: number
  sessionId?: string | null
  token?: string | null
  projectRoot?: string | null
}

interface ResolvedPreviewTarget {
  iframeSrc: string
  label: string
}

function isRemoteGatewayUrl(url: string): boolean {
  try {
    const parsed = new URL(url)
    return !isLoopbackHost(parsed.hostname)
  } catch {
    return false
  }
}

interface PreviewBrowserEvent {
  id: number
  timestamp: string
  type: 'console' | 'pageerror' | 'requestfailed' | 'response'
  level?: string
  text?: string
  url?: string
  method?: string
  status?: number
}

interface PreviewLogEntry {
  id: number
  stream: 'stdout' | 'stderr' | 'system'
  text: string
  timestamp: string
}

interface PreviewSessionState {
  id: string
  sessionId: string
  projectRoot: string | null
  mode: 'local' | 'docker' | 'url'
  status: 'starting' | 'ready' | 'error' | 'stopped'
  target: string | null
  command: string | null
  port: number | null
  url: string | null
  browserId: string | null
  sharedWithAgent: boolean
  processId: number | null
  containerId: string | null
  logs: PreviewLogEntry[]
  browserEvents: PreviewBrowserEvent[]
  metrics: PreviewPerformanceMetrics | null
  remoteBrowser: {
    containerName: string
    novncUrl: string
    novncPort: number
    vncPort: number | null
    startedAt: string
  } | null
  lastError: string | null
  createdAt: string
  updatedAt: string
}

interface PreviewSessionResponse {
  session: PreviewSessionState | null
  browserSession?: BrowserSession | null
}

function authHeaders(token?: string | null): HeadersInit {
  return token ? { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' } : { 'Content-Type': 'application/json' }
}

function encodePreviewFilePath(path: string): string {
  return btoa(unescape(encodeURIComponent(path)))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/g, '')
}

function isHtmlFilePath(input: string): boolean {
  return /\.(?:html?)$/i.test(input.trim())
}

function isLoopbackHost(hostname: string): boolean {
  const normalized = hostname.trim().toLowerCase()
  return normalized === 'localhost'
    || normalized === '127.0.0.1'
    || normalized === '0.0.0.0'
    || normalized === '::1'
    || normalized === '[::1]'
}

export function resolvePreviewTarget(input: string): ResolvedPreviewTarget | null {
  const trimmed = input.trim()
  if (!trimmed) return null

  if (trimmed.startsWith('/')) {
    return {
      iframeSrc: `${getApiUrl()}${trimmed}`,
      label: trimmed,
    }
  }

  if (!/^[a-z]+:\/\//i.test(trimmed) && isHtmlFilePath(trimmed)) {
    return {
      iframeSrc: `${getApiUrl()}/api/dev-file/${encodePreviewFilePath(trimmed)}`,
      label: trimmed,
    }
  }

  if (/^\d+$/.test(trimmed)) {
    const port = Number.parseInt(trimmed, 10)
    if (!Number.isFinite(port) || port < 1 || port > 65535) return null
    return {
      iframeSrc: `${getApiUrl()}/api/dev-proxy/${port}/`,
      label: `localhost:${port}`,
    }
  }

  const withScheme = /^[a-z]+:\/\//i.test(trimmed) ? trimmed : `http://${trimmed}`
  let url: URL
  try {
    url = new URL(withScheme)
  } catch {
    return null
  }

  if (!isLoopbackHost(url.hostname)) return null

  const port = Number.parseInt(url.port, 10)
  if (!Number.isFinite(port) || port < 1 || port > 65535) return null

  const path = `${url.pathname || '/'}${url.search}${url.hash}`
  return {
    iframeSrc: `${getApiUrl()}/api/dev-proxy/${port}${path.startsWith('/') ? path : `/${path}`}`,
    label: `${url.hostname}:${port}${url.pathname || '/'}`,
  }
}

export function getPreviewTargetWarning(input: string): string | null {
  const trimmed = input.trim()
  if (!trimmed) return null

  const isLoopbackPort = /^\d+$/.test(trimmed)
  const isLoopbackUrl = (() => {
    if (!/^[a-z]+:\/\//i.test(trimmed)) return false
    try {
      return isLoopbackHost(new URL(trimmed).hostname)
    } catch {
      return false
    }
  })()

  if (!isLoopbackPort && !isLoopbackUrl) return null

  const apiUrl = getApiUrl()
  if (!isRemoteGatewayUrl(apiUrl)) return null

  return `Preview proxy requests go through ${apiUrl}, so localhost resolves on that gateway host, not this browser device. Use a project-backed managed preview or connect to a local gateway to preview local ports.`
}

export function DevPreviewPanel({
  onClose,
  initialTarget = null,
  autoOpenKey = 0,
  sessionId = null,
  token = null,
  projectRoot = null,
}: DevPreviewPanelProps) {
  const managedPreviewSessionId = deriveManagedPreviewSessionId(sessionId)
  const [input, setInput] = useState(initialTarget?.trim() || '')
  const [command, setCommand] = useState('')
  const [port, setPort] = useState('')
  const [managedSession, setManagedSession] = useState<PreviewSessionState | null>(null)
  const [managedBrowserSession, setManagedBrowserSession] = useState<BrowserSession | null>(null)
  const [isBusy, setIsBusy] = useState(false)
  const [panelError, setPanelError] = useState<string | null>(null)
  const [panelWarning, setPanelWarning] = useState<string | null>(null)
  const [activeTab, setActiveTab] = useState<'preview' | 'logs' | 'console' | 'issues' | 'network' | 'metrics'>('preview')
  const [screenshotUrl, setScreenshotUrl] = useState<string | null>(null)
  const [isFrameLoading, setIsFrameLoading] = useState(false)
  const logsEndRef = useRef<HTMLDivElement>(null)
  const consoleEndRef = useRef<HTMLDivElement>(null)
  const networkEndRef = useRef<HTMLDivElement>(null)

  const remotePreviewUrl = managedSession?.remoteBrowser?.novncUrl ?? null
  const previewLabel = remotePreviewUrl ?? managedBrowserSession?.previewUrl ?? managedBrowserSession?.targetUrl ?? managedSession?.url ?? null
  const previewOpenTarget = remotePreviewUrl ?? managedBrowserSession?.previewUrl ?? managedBrowserSession?.targetUrl ?? managedSession?.url ?? null
  const livePreviewFrameSrc = useMemo(() => {
    const trimmed = (remotePreviewUrl ?? previewOpenTarget)?.trim()
    if (!trimmed) return null
    // Only allow noVNC/WebSocket URLs — never embed plain HTTP directly.
    if (isWebSocketUrl(trimmed)) return trimmed
    const resolved = trimmed.startsWith('/') ? `${getApiUrl()}${trimmed}` : trimmed
    if (isNoVncViewerUrl(resolved)) return resolved
    return null
  }, [previewOpenTarget, remotePreviewUrl])
  const showLoadingBar = isFrameLoading && activeTab === 'preview' && !screenshotUrl

  const fetchManagedSession = useCallback(async () => {
    if (!managedPreviewSessionId || !token) return null
    const response = await fetch(`${getApiUrl()}/api/preview/session/${managedPreviewSessionId}`, {
      headers: authHeaders(token),
    })
    if (!response.ok) return null
    const data = await response.json() as PreviewSessionResponse
    setManagedSession((current) => isSamePreviewSession(current, data.session) ? current : data.session)
    setManagedBrowserSession(data.browserSession ?? null)
    return data.session
  }, [managedPreviewSessionId, token])

  useEffect(() => {
    void fetchManagedSession()
  }, [fetchManagedSession])

  // Subscribe to WS-pushed preview session updates instead of polling
  useEffect(() => {
    if (!managedPreviewSessionId) return
    return subscribePreviewSession((session) => {
      if (session.sessionId !== managedPreviewSessionId) return
      setManagedSession((current) => isSamePreviewSession(current, session as any) ? current : session as any)
    })
  }, [managedPreviewSessionId])

  useEffect(() => {
    const next = initialTarget?.trim()
    if (!next) return
    setInput(next)
  }, [initialTarget])

  const startManagedPreview = useCallback(async () => {
    if (!managedPreviewSessionId || !token) {
      setPanelError('Login is required to start a live preview session.')
      return
    }
    setIsBusy(true)
    setPanelError(null)
    setPanelWarning(null)
    setScreenshotUrl(null)
    setIsFrameLoading(true)
    try {
      const response = await fetch(`${getApiUrl()}/api/preview/start`, {
        method: 'POST',
        headers: authHeaders(token),
        body: JSON.stringify({
          sessionId: managedPreviewSessionId,
          projectRoot,
          target: input.trim() || null,
          command: command.trim() || null,
          port: port.trim() ? Number.parseInt(port.trim(), 10) : null,
        }),
      })
      const data = await response.json().catch(() => ({})) as { session?: PreviewSessionState; error?: string }
      if (!response.ok || !data.session) {
        throw new Error(data.error || 'Failed to start preview')
      }
      setManagedSession((current) => isSamePreviewSession(current, data.session ?? null) ? current : (data.session ?? null))
      setActiveTab('preview')
    } catch (error) {
      setPanelError(error instanceof Error ? error.message : 'Failed to start preview')
      setIsFrameLoading(false)
    } finally {
      setIsBusy(false)
    }
  }, [command, input, managedPreviewSessionId, port, token, projectRoot])

  const handleOpenPreview = useCallback(() => {
    void startManagedPreview()
  }, [startManagedPreview])

  const handleRestart = useCallback(async () => {
    if (!managedPreviewSessionId || !token) return
    setIsBusy(true)
    setIsFrameLoading(true)
    setPanelError(null)
    try {
      const response = await fetch(`${getApiUrl()}/api/preview/restart`, {
        method: 'POST',
        headers: authHeaders(token),
        body: JSON.stringify({ sessionId: managedPreviewSessionId }),
      })
      const data = await response.json().catch(() => ({})) as { session?: PreviewSessionState; error?: string }
      if (!response.ok || !data.session) {
        throw new Error(data.error || 'Failed to restart preview')
      }
      setManagedSession((current) => isSamePreviewSession(current, data.session ?? null) ? current : (data.session ?? null))
      setManagedBrowserSession(null)
    } catch (error) {
      setPanelError(error instanceof Error ? error.message : 'Failed to restart preview')
    } finally {
      setIsBusy(false)
    }
  }, [managedPreviewSessionId, token])

  const handleShareWithAgent = useCallback(async () => {
    if (!managedPreviewSessionId || !token || !managedSession) return
    setIsBusy(true)
    setPanelError(null)
    try {
      const response = await fetch(`${getApiUrl()}/api/preview/share`, {
        method: 'POST',
        headers: authHeaders(token),
        body: JSON.stringify({
          sessionId: managedPreviewSessionId,
          sharedWithAgent: !managedSession.sharedWithAgent,
        }),
      })
      const data = await response.json().catch(() => ({})) as { session?: PreviewSessionState; error?: string }
      if (!response.ok || !data.session) throw new Error(data.error || 'Failed to update preview sharing')
      setManagedSession(data.session)
    } catch (error) {
      setPanelError(error instanceof Error ? error.message : 'Failed to update preview sharing')
    } finally {
      setIsBusy(false)
    }
  }, [managedPreviewSessionId, managedSession, token])

  const handleStop = useCallback(async () => {
    if (!managedPreviewSessionId || !token) {
      setManagedSession(null)
      return
    }
    setIsBusy(true)
    setPanelError(null)
    try {
      await fetch(`${getApiUrl()}/api/preview/stop`, {
        method: 'POST',
        headers: authHeaders(token),
        body: JSON.stringify({ sessionId: managedPreviewSessionId }),
      })
      setManagedSession(null)
      setManagedBrowserSession(null)
      setScreenshotUrl(null)
    } catch (error) {
      setPanelError(error instanceof Error ? error.message : 'Failed to stop preview')
    } finally {
      setIsBusy(false)
    }
  }, [managedPreviewSessionId, token])

  useEffect(() => {
    if (!initialTarget?.trim()) return
    void startManagedPreview()
  }, [autoOpenKey, initialTarget, startManagedPreview])

  const issueEvents = useMemo(
    () => managedSession?.browserEvents.filter((event) =>
      event.type === 'pageerror' || event.type === 'requestfailed' || (event.type === 'response' && (event.status ?? 0) >= 400),
    ) ?? [],
    [managedSession?.browserEvents],
  )

  const consoleEvents = useMemo(
    () => managedSession?.browserEvents.filter((event) => event.type === 'console') ?? [],
    [managedSession?.browserEvents],
  )

  const networkEvents = useMemo(
    () => managedSession?.browserEvents.filter((event) => event.type === 'response' || event.type === 'requestfailed') ?? [],
    [managedSession?.browserEvents],
  )

  const handleScreenshot = useCallback(async () => {
    if (!managedPreviewSessionId || !token) return
    try {
      const response = await fetch(`${getApiUrl()}/api/preview/screenshot/${managedPreviewSessionId}`, {
        headers: authHeaders(token),
      })
      if (!response.ok) return
      const data = await response.json() as { screenshot: string | null; suppressed?: boolean; reason?: string }
      if (data.suppressed) {
        setPanelWarning(data.reason || 'Preview capture is currently suppressed for this session.')
        return
      }
      if (data.screenshot) {
        setScreenshotUrl(`data:image/png;base64,${data.screenshot}`)
        setActiveTab('preview')
      }
    } catch {
      // ignore
    }
  }, [managedPreviewSessionId, token])

  const secretSafeWarning = managedBrowserSession?.secretSafe
    ? 'Secret-safe mode is active. Preview screenshots and browser inspection capture are suppressed until the session is returned to normal agent flow.'
    : null

  // Auto-scroll logs and console
  useEffect(() => {
    if (activeTab === 'logs') logsEndRef.current?.scrollIntoView({ behavior: scrollBehavior() })
  }, [managedSession?.logs.length, activeTab])
  useEffect(() => {
    if (activeTab === 'console') consoleEndRef.current?.scrollIntoView({ behavior: scrollBehavior() })
  }, [consoleEvents.length, activeTab])
  useEffect(() => {
    if (activeTab === 'network') networkEndRef.current?.scrollIntoView({ behavior: scrollBehavior() })
  }, [networkEvents.length, activeTab])

  const closePanel = useCallback(async () => {
    if (managedSession) {
      await handleStop()
    }
    onClose()
  }, [handleStop, managedSession, onClose])

  return (
    <section className="shrink-0 border-b bg-background">
      <div className="flex items-center gap-2 border-b px-3 py-2">
        <div className="flex min-w-0 items-center gap-2">
          <Globe className="h-4 w-4 text-muted-foreground" />
          <span className="text-sm font-medium">Managed Preview</span>
          {managedSession ? (
            <>
              <span className="rounded bg-muted px-2 py-0.5 text-2xs uppercase tracking-wide text-muted-foreground">
                {managedSession.status}
              </span>
              <span className="rounded bg-muted px-1.5 py-0.5 text-2xs uppercase tracking-wide text-muted-foreground">
                {managedSession.mode}
              </span>
              {managedBrowserSession?.origin ? (
                <span className="rounded bg-muted px-1.5 py-0.5 text-2xs uppercase tracking-wide text-muted-foreground">
                  {managedBrowserSession.origin}
                </span>
              ) : null}
              {managedBrowserSession?.secretSafe ? (
                <span className="rounded bg-destructive/10 px-1.5 py-0.5 text-2xs uppercase tracking-wide text-destructive">
                  secret-safe
                </span>
              ) : null}
            </>
          ) : null}
          {previewLabel ? (
            <TooltipHint content={previewLabel}>
            <span className="truncate text-xs text-muted-foreground">
              {previewLabel}
            </span>
            </TooltipHint>
          ) : null}
        </div>
        <div className="ml-auto flex items-center gap-1">
          {managedSession ? (
            <>
              {managedSession.status === 'ready' && managedSession.browserId ? (
                <TooltipHint content={managedSession.sharedWithAgent
                  ? 'Agent can read and control this live browser, including its page and saved session data. Click to stop sharing.'
                  : 'Allow the agent to read and control this live browser, including its page and saved session data.'}>
                  <Button
                    type="button"
                    variant={managedSession.sharedWithAgent ? 'secondary' : 'outline'}
                    size="sm"
                    className={managedSession.sharedWithAgent ? 'h-7 px-2 text-xs text-primary' : 'h-7 px-2 text-xs'}
                    aria-pressed={managedSession.sharedWithAgent}
                    onClick={() => { void handleShareWithAgent() }}
                    disabled={isBusy}
                  >
                    <Sparkles className="mr-1 h-3 w-3" />
                    {managedSession.sharedWithAgent ? 'Sharing with Agent' : 'Share with Agent'}
                  </Button>
                </TooltipHint>
              ) : null}
              <Button
                type="button"
                variant="ghost"
                size="sm"
                className="h-7 px-2 text-xs"
                onClick={() => { void handleScreenshot() }}
                disabled={isBusy || managedBrowserSession?.secretSafe}
              >
                <Camera className="mr-1 h-3 w-3" />
                Screenshot
              </Button>
              <Button type="button" variant="ghost" size="sm" className="h-7 px-2 text-xs" onClick={handleRestart} disabled={isBusy}>
                <RefreshCw className="mr-1 h-3 w-3" />
                Restart
              </Button>
              <Button type="button" variant="ghost" size="sm" className="h-7 px-2 text-xs" onClick={() => setActiveTab('console')}>
                <MessageSquare className="mr-1 h-3 w-3" />
                Console
              </Button>
              <Button type="button" variant="ghost" size="sm" className="h-7 px-2 text-xs" onClick={handleStop} disabled={isBusy}>
                <Square className="mr-1 h-3 w-3" />
                Stop
              </Button>
            </>
          ) : null}
          {previewOpenTarget ? (
            <a href={previewOpenTarget} target="_blank" rel="noreferrer" className="inline-flex">
              <Button type="button" variant="ghost" size="sm" className="h-7 px-2 text-xs">
                <ExternalLink className="mr-1 h-3 w-3" />
                Open
              </Button>
            </a>
          ) : null}
          <Button type="button" variant="ghost" size="icon" className="h-7 w-7" onClick={() => { void closePanel() }}>
            <X className="h-3.5 w-3.5" />
          </Button>
        </div>
      </div>

      <div className="space-y-2 border-b bg-muted/10 px-3 py-2">
        <div className="grid gap-2 md:grid-cols-[minmax(0,1fr)_minmax(200px,0.6fr)_110px_auto]">
          <Input
            value={input}
            onChange={(event) => setInput(event.target.value)}
            placeholder="Optional target override such as 3000 or http://127.0.0.1:3000/"
            className="h-8"
          />
          <Input
            value={command}
            onChange={(event) => setCommand(event.target.value)}
            placeholder={projectRoot ? 'Optional command override' : 'Command override unavailable without project'}
            className="h-8"
            disabled={!projectRoot}
          />
          <Input
            value={port}
            onChange={(event) => setPort(event.target.value)}
            placeholder="Port"
            className="h-8"
            disabled={!projectRoot}
          />
          <Button type="button" size="sm" className="h-8 shrink-0" onClick={handleOpenPreview} disabled={isBusy || !sessionId || !token}>
            <Play className="mr-1 h-3 w-3" />
            Start Live Preview
          </Button>
        </div>
        {projectRoot ? (
          <p className="text-xs text-muted-foreground">
            Project: <code>{projectRoot}</code>
          </p>
        ) : null}
        {managedBrowserSession ? (
          <p className="text-xs text-muted-foreground">
            Browser session: <code>{managedBrowserSession.id}</code> · controller <code>{managedBrowserSession.controller}</code>
          </p>
        ) : null}
        {managedSession?.remoteBrowser ? (
          <p className="text-xs text-muted-foreground">
            Live view: <code>{managedSession.remoteBrowser.novncUrl}</code>
          </p>
        ) : null}
        {secretSafeWarning ? (
          <div className="flex items-start gap-2 rounded border border-amber-500/30 bg-amber-500/5 px-2 py-1 text-xs text-amber-700">
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{secretSafeWarning}</span>
          </div>
        ) : null}
        {panelError ? (
          <div className="flex items-center gap-2 rounded border border-destructive/30 bg-destructive/5 px-2 py-1 text-xs text-destructive">
            <AlertCircle className="h-3.5 w-3.5" />
            {panelError}
          </div>
        ) : null}
        {panelWarning ? (
          <div className="flex items-start gap-2 rounded border border-amber-500/30 bg-amber-500/5 px-2 py-1 text-xs text-amber-700">
            <AlertCircle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{panelWarning}</span>
          </div>
        ) : null}
      </div>

      <div className="border-b px-3 py-1.5">
        <div className="flex items-center gap-1 text-xs">
          <Button type="button" variant={activeTab === 'preview' ? 'secondary' : 'ghost'} size="sm" className="h-7 px-2" onClick={() => setActiveTab('preview')}>Preview</Button>
          <Button type="button" variant={activeTab === 'logs' ? 'secondary' : 'ghost'} size="sm" className="h-7 px-2" onClick={() => setActiveTab('logs')}>
            <TerminalSquare className="mr-1 h-3 w-3" />
            Logs
          </Button>
          <Button type="button" variant={activeTab === 'console' ? 'secondary' : 'ghost'} size="sm" className="h-7 px-2" onClick={() => setActiveTab('console')}>
            <MessageSquare className="mr-1 h-3 w-3" />
            Console{consoleEvents.length > 0 ? ` (${consoleEvents.length})` : ''}
          </Button>
          <Button type="button" variant={activeTab === 'issues' ? 'secondary' : 'ghost'} size="sm" className="h-7 px-2" onClick={() => setActiveTab('issues')}>
            <AlertCircle className="mr-1 h-3 w-3" />
            Issues{issueEvents.length > 0 ? ` (${issueEvents.length})` : ''}
          </Button>
          <Button type="button" variant={activeTab === 'network' ? 'secondary' : 'ghost'} size="sm" className="h-7 px-2" onClick={() => setActiveTab('network')}>
            <Activity className="mr-1 h-3 w-3" />
            Network{networkEvents.length > 0 ? ` (${networkEvents.length})` : ''}
          </Button>
          <Button type="button" variant={activeTab === 'metrics' ? 'secondary' : 'ghost'} size="sm" className="h-7 px-2" onClick={() => setActiveTab('metrics')}>
            Metrics
          </Button>
        </div>
      </div>

      <div className={`h-[420px] bg-muted/5 ${managedSession?.sharedWithAgent && activeTab === 'preview' ? 'preview-shared-frame' : ''}`}>
        {activeTab === 'preview' ? (
          screenshotUrl ? (
            <div className="relative h-full">
              <img src={screenshotUrl} alt="Preview screenshot" className="h-full w-full object-contain bg-white" />
              <Button type="button" variant="secondary" size="sm" className="absolute top-2 right-2 h-7 px-2 text-xs" onClick={() => setScreenshotUrl(null)}>
                Back to live
              </Button>
            </div>
          ) : livePreviewFrameSrc ? (
            <BrowserViewLayout addressBar={managedSession?.status === 'ready' && managedSession.browserId && managedPreviewSessionId ? {
              sessionId: managedPreviewSessionId, authToken: token, currentUrl: managedSession.metrics?.url ?? managedSession.target,
              sharedWithAgent: managedSession.sharedWithAgent, disabled: isBusy,
            } : undefined}>
              {showLoadingBar ? (
                <div className="absolute inset-x-0 top-0 z-10 h-1 overflow-hidden bg-transparent">
                  <div className="h-full w-full animate-pulse bg-primary/80" />
                </div>
              ) : null}
              <NoVncSessionView
                source={livePreviewFrameSrc}
                title={previewLabel ?? 'Live preview'}
                className="h-full w-full bg-white"
                onLoad={() => setIsFrameLoading(false)}
              />
            </BrowserViewLayout>
          ) : managedSession?.status === 'starting' ? (
            <div className="flex h-full items-center justify-center px-6 text-center text-sm text-muted-foreground">
              Starting preview session…
            </div>
          ) : managedSession?.status === 'ready' ? (
            <div className="flex h-full flex-col items-center justify-center gap-2 px-6 text-center text-sm text-muted-foreground">
              <p>Preview is running but the VNC viewer could not connect.</p>
              <p className="text-xs">Check that Docker is running and the <code>jait/sandbox-browser</code> image is available.</p>
            </div>
          ) : (
            <div className="flex h-full items-center justify-center px-6 text-center text-sm text-muted-foreground">
              Start a live preview to attach a VNC browser session.
            </div>
          )
        ) : activeTab === 'logs' ? (
          <div className="h-full overflow-auto bg-zinc-950 px-3 py-2 font-mono text-xs text-zinc-100">
            {managedSession?.logs.length ? managedSession.logs.map((entry) => (
              <div key={entry.id} className="mb-1 whitespace-pre-wrap break-words">
                <span className={entry.stream === 'stderr' ? 'text-red-400' : entry.stream === 'system' ? 'text-sky-300' : 'text-zinc-100'}>
                  [{entry.stream}]
                </span>{' '}
                {entry.text}
              </div>
            )) : (
              <div className="text-zinc-400">No preview logs yet.</div>
            )}
            <div ref={logsEndRef} />
          </div>
        ) : activeTab === 'console' ? (
          <div className="h-full overflow-auto bg-zinc-950 px-3 py-2 font-mono text-xs text-zinc-100">
            {consoleEvents.length > 0 ? consoleEvents.map((event) => (
              <div key={event.id} className="mb-1 whitespace-pre-wrap break-words">
                <span className={
                  event.level === 'error' ? 'text-red-400'
                    : event.level === 'warning' || event.level === 'warn' ? 'text-yellow-400'
                    : event.level === 'info' ? 'text-sky-300'
                    : 'text-zinc-300'
                }>
                  [{event.level ?? 'log'}]
                </span>{' '}
                {event.text}
              </div>
            )) : (
              <div className="text-zinc-400">No console messages yet.</div>
            )}
            <div ref={consoleEndRef} />
          </div>
        ) : activeTab === 'network' ? (
          <div className="h-full overflow-auto bg-zinc-950 font-mono text-xs text-zinc-100">
            {networkEvents.length > 0 ? networkEvents.map((event) => {
              const isError = event.type === 'requestfailed' || (event.status ?? 0) >= 500
              const isWarn = !isError && (event.status ?? 0) >= 400
              const statusColor = isError ? 'text-red-400' : isWarn ? 'text-yellow-400' : 'text-green-400'
              return (
                <div key={event.id} className="flex items-baseline gap-2 border-b border-zinc-800 px-3 py-1 hover:bg-zinc-900">
                  <span className="w-10 shrink-0 text-right">
                    {event.type === 'requestfailed'
                      ? <span className="text-red-400">ERR</span>
                      : <span className={statusColor}>{event.status}</span>}
                  </span>
                  <span className="w-12 shrink-0 text-zinc-400">{event.method ?? ''}</span>
                  <span className="min-w-0 break-all text-zinc-200">{event.url ?? event.text ?? ''}</span>
                </div>
              )
            }) : (
              <div className="flex h-full items-center justify-center text-zinc-400">No network requests captured yet.</div>
            )}
            <div ref={networkEndRef} />
          </div>
        ) : activeTab === 'metrics' ? (
          <div className="h-full overflow-auto px-3 py-2 text-xs">
            <PreviewMetricsPanel metrics={managedSession?.metrics} />
          </div>
        ) : (
          <div className="h-full overflow-auto px-3 py-2 text-xs">
            {issueEvents.length > 0 ? issueEvents.map((event) => (
              <div key={event.id} className="mb-2 rounded border bg-background px-2 py-1.5">
                <div className="font-medium">
                  {event.type}
                  {event.status ? ` (${event.status})` : ''}
                  {event.level ? ` · ${event.level}` : ''}
                </div>
                {event.text ? <div className="mt-0.5 whitespace-pre-wrap break-words text-muted-foreground">{event.text}</div> : null}
                {event.url ? <div className="mt-0.5 break-all text-xs text-muted-foreground">{event.method ? `${event.method} ` : ''}{event.url}</div> : null}
              </div>
            )) : (
              <div className="flex h-full items-center justify-center text-sm text-muted-foreground">
                No browser issues captured yet.
              </div>
            )}
          </div>
        )}
      </div>
    </section>
  )
}
