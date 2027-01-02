import { useState, useEffect, useCallback, useRef, useMemo } from 'react'
import { Globe, Layers, Loader2, Monitor, Network, RefreshCw, Rocket, Search, Server, ShieldCheck, X } from 'lucide-react'
import { guideButton, guideTarget } from '@/components/app-shell/guide-targets'
import { Button } from '@/components/ui/button'
import { LoadingState } from '@/components/ui/loading-state'
import { TooltipHint } from '@/components/ui/tooltip'
import { getApiUrl } from '@/lib/gateway-url'
import { SANDBOX_GROUP_ID } from '@/lib/network-resources'
import { networkMap, nodeAccess, parseTopology, type AccessKind, type TopologyResponse } from '@/lib/network-topology'
import { cn } from '@/lib/utils'
import { SecurityWorkbench } from './security-workbench'
import { JaitNodesPanel } from './jait-nodes-panel'
import { MachinePanel } from './machines/machine-panel'
import { NetworkDetail } from './network-detail'
import { NetworkGraph } from './network-graph'
import { ResourcePicker } from './resource-picker'
import './network-panel.css'

const API_URL = getApiUrl()

function DeployView({ ip, token, sessionId, onClose }: { ip: string | null; token?: string | null; sessionId: string; onClose: () => void }) {
  const [logs, setLogs] = useState<string[]>([])
  const [status, setStatus] = useState<'ready' | 'deploying' | 'done' | 'error'>('ready')
  const [username, setUsername] = useState('')
  const [started, setStarted] = useState(false)
  const [dashboardUrl, setDashboardUrl] = useState<string | null>(null)
  const logRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (logRef.current) logRef.current.scrollTop = logRef.current.scrollHeight
  }, [logs])

  useEffect(() => {
    if (!ip || !started) return
    setLogs([])
    setStatus('deploying')
    setDashboardUrl(null)

    const controller = new AbortController()
    const run = async () => {
      try {
        const headers: Record<string, string> = { 'Content-Type': 'application/json' }
        if (token) headers['Authorization'] = `Bearer ${token}`
        const res = await fetch(`${API_URL}/api/network/deploy`, {
          method: 'POST',
          headers,
          body: JSON.stringify({
            ip,
            username: username || 'root',
            sessionId,
            authMethod: 'auto',
            primaryUrl: API_URL || window.location.origin,
          }),
          signal: controller.signal,
        })
        const body = await res.json().catch(() => null) as { ok?: boolean; logs?: string[]; error?: string; url?: string } | null
        if (!res.ok || body?.ok === false) {
          setLogs([...(body?.logs ?? []), `Error: ${body?.error ?? res.statusText}`])
          setStatus('error')
          return
        }
        setLogs(body?.logs?.length ? body.logs : [`Gateway deployed to ${username || 'root'}@${ip}.`])
        setDashboardUrl(body?.url ?? null)
        setStatus('done')
      } catch (err) {
        if (!controller.signal.aborted) {
          setLogs(prev => [...prev, `Error: ${err instanceof Error ? err.message : 'Connection failed'}`])
          setStatus('error')
        }
      }
    }
    void run()
    return () => controller.abort()
  }, [ip, sessionId, started, token, username])

  if (!ip) return null

  return (
    <div className="absolute inset-0 z-20 bg-background flex flex-col">
      {/* Header */}
      <div className="flex items-center gap-2 px-4 py-3 border-b shrink-0">
        <Rocket className="h-4 w-4 text-primary" />
        <div className="flex-1 min-w-0">
          <div className="text-sm font-medium truncate">Deploy to {ip}</div>
          <div className="text-2xs text-muted-foreground">
            {status === 'ready' && 'Ready'}
            {status === 'deploying' && 'Deploying...'}
            {status === 'done' && 'Deployed'}
            {status === 'error' && 'Failed'}
          </div>
        </div>
        <Button variant="ghost" size="icon" aria-label="Close deployment" onClick={onClose}>
          <X className="h-3.5 w-3.5" />
        </Button>
      </div>

      {!started ? (
        <div className="flex-1 flex flex-col gap-3 p-4">
          <div className="space-y-2">
            <label htmlFor="network-deploy-user" className="text-xs text-muted-foreground">SSH username</label>
            <input
              id="network-deploy-user" type="text"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="root"
              className="w-full px-3 py-2 text-sm rounded-md border bg-background"
              onKeyDown={(e) => e.key === 'Enter' && setStarted(true)}
            />
          </div>
          <div className="text-2xs text-muted-foreground">
            This uses the gateway’s SSH credentials. Only continue for a machine you administer within an authorized scope.
          </div>
          <Button className="w-full" onClick={() => setStarted(true)}>
            <Rocket className="h-3.5 w-3.5 mr-1.5" />
            Deploy
          </Button>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col">
          {/* Log output */}
          <div ref={logRef} className="flex-1 overflow-y-auto p-3 font-mono text-xs leading-5 space-y-0.5">
            {logs.map((line, i) => (
              <div key={i} className={cn(
                line.startsWith('✓') ? 'text-green-500' :
                line.startsWith('Error') || line.startsWith('✗') ? 'text-red-500' :
                line.startsWith('[') ? 'text-blue-400' :
                'text-muted-foreground'
              )}>
                {line}
              </div>
            ))}
            {status === 'deploying' && (
              <div className="flex items-center gap-2 text-muted-foreground">
                <Loader2 className="h-3 w-3 animate-spin" />
                <span>Connecting over SSH…</span>
              </div>
            )}
          </div>

          {/* Footer */}
          {status === 'done' && (
            <div className="p-3 border-t shrink-0 space-y-2">
              {dashboardUrl && (
                <a href={dashboardUrl} target="_blank" rel="noreferrer" className="flex items-center gap-1.5 text-xs text-primary hover:underline">
                  <Globe className="h-3.5 w-3.5" /> {dashboardUrl}
                </a>
              )}
              <Button size="sm" variant="outline" className="w-full" onClick={onClose}>Done</Button>
            </div>
          )}
          {status === 'error' && (
            <div className="p-3 border-t shrink-0">
              <Button size="sm" variant="outline" className="w-full" onClick={() => { setStarted(false); setLogs([]); setStatus('ready') }}>
                Try Again
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  )
}

interface NetworkPanelProps {
  token?: string | null
  sessionId: string
}

export function NetworkPanel(props: NetworkPanelProps) {
  // An account switch must clear the old owner's inventory immediately.
  return <NetworkWorkspace key={props.token} {...props} />
}

function NetworkWorkspace({ token, sessionId }: NetworkPanelProps) {
  const [workbench, setWorkbench] = useState<'checks' | 'tcp' | 'machines' | null>(null)
  const [showJaitNodes, setShowJaitNodes] = useState(false)
  const [topology, setTopology] = useState<TopologyResponse | null>(null)
  const [filter, setFilter] = useState<AccessKind>()
  const [selectedId, setSelectedId] = useState<string>()
  const [topologyError, setTopologyError] = useState<string | null>(null)
  const [topologyLoading, setTopologyLoading] = useState(true)
  const [checkedAt, setCheckedAt] = useState(0)
  const topologyRequest = useRef<AbortController | null>(null)
  const [expanded, setExpanded] = useState<Set<string>>(new Set())
  const [deployIp, setDeployIp] = useState<string | null>(null)

  const headers = useCallback((): Record<string, string> => {
    const h: Record<string, string> = {}
    if (token) h['Authorization'] = `Bearer ${token}`
    return h
  }, [token])

  const topologyJsonRef = useRef<string>('')
  const fetchTopology = useCallback(async (replace = false) => {
    if (topologyRequest.current && !replace) return
    topologyRequest.current?.abort()
    const controller = new AbortController()
    const { signal } = controller
    topologyRequest.current = controller
    const timeout = setTimeout(() => {
      if (topologyRequest.current !== controller) return
      controller.abort()
      setTopologyError('The gateway took too long to return the network map.')
    }, 15_000)
    setTopologyLoading(true)
    try {
      const res = await fetch(`${API_URL}/api/network/topology`, { headers: headers(), signal, cache: 'no-store' })
      if (signal.aborted) return
      if (res.status === 401 || res.status === 403) {
        setTopology(null)
        topologyJsonRef.current = ''
        setSelectedId(undefined)
        setFilter(undefined)
        setDeployIp(null)
      }
      if (!res.ok) throw new Error(`Failed to fetch topology: ${res.status}`)
      const text = await res.text()
      if (signal.aborted) return
      if (text !== topologyJsonRef.current) {
        setTopology(parseTopology(text))
        topologyJsonRef.current = text
      }
      setCheckedAt(Date.now())
      setTopologyError(null)
    } catch (err) {
      if (!signal.aborted) {
        setTopologyError(err instanceof Error ? err.message : 'Failed to fetch topology')
      }
    } finally {
      clearTimeout(timeout)
      if (topologyRequest.current === controller) {
        topologyRequest.current = null
        setTopologyLoading(false)
      }
    }
  }, [headers])

  // Initial load + polling (paused when tab is hidden)
  useEffect(() => {
    void fetchTopology()
    let interval: ReturnType<typeof setInterval> | null = null
    const start = () => { if (!interval) interval = setInterval(() => void fetchTopology(), 30_000) }
    const stop = () => { if (interval) { clearInterval(interval); interval = null } }
    const onVisibility = () => {
      if (document.hidden) {
        stop()
      } else {
        setCheckedAt(0)
        void fetchTopology(true)
        start()
      }
    }
    document.addEventListener('visibilitychange', onVisibility)
    if (!document.hidden) start()
    return () => {
      stop()
      document.removeEventListener('visibilitychange', onVisibility)
      topologyRequest.current?.abort()
      topologyRequest.current = null
    }
  }, [fetchTopology])

  const map = useMemo(() => networkMap(topology, expanded), [topology, expanded])
  const access = useMemo(() => new Map(Array.from(map.all, ([id, node]) =>
    [id, nodeAccess(node, checkedAt, !checkedAt || Boolean(topologyError))])), [map, checkedAt, topologyError])
  const counts = useMemo(() => {
    const totals = new Map<AccessKind, number>()
    for (const node of map.visible) {
      if (node.type === 'gateway' || node.type === 'resource') continue
      const kind = access.get(node.id)!.kind
      totals.set(kind, (totals.get(kind) ?? 0) + 1)
    }
    return totals
  }, [map, access])
  const shown = useMemo(() => filter
    ? map.visible.filter(node => node.type === 'gateway' || (node.type !== 'resource' && access.get(node.id)?.kind === filter))
    : map.visible, [map, access, filter])
  // SSH evidence can expire between refreshes. Update the label and the link
  // together without making another request to the gateway or the machine.
  useEffect(() => {
    let next = Infinity
    for (const state of access.values()) {
      if (state.expiresAt) next = Math.min(next, state.expiresAt)
    }
    if (!Number.isFinite(next)) return
    const timer = setTimeout(() => setCheckedAt(Date.now()), Math.max(0, next - Date.now()))
    return () => clearTimeout(timer)
  }, [access])
  const selected = selectedId ? map.all.get(selectedId) : undefined
  const sandboxLabel = expanded.has(SANDBOX_GROUP_ID) ? 'Collapse sandboxes' : 'Expand sandboxes'
  const discoverLabel = topology?.scannedAt ? 'Rescan network' : 'Discover devices'
  const [discoveryAction, discoveryTarget] = discoverLabel.split(' ')

  function select(id?: string) {
    setShowJaitNodes(false)
    setDeployIp(null)
    if (filter && id && !shown.some(node => node.id === id)) setFilter(undefined)
    setSelectedId(id)
  }

  function toggleFilter(kind: AccessKind) {
    const next = filter === kind ? undefined : kind
    if (next && selected && selected.type !== 'gateway' && access.get(selected.id)?.kind !== next) select()
    setFilter(next)
  }

  function toggleGroup(id: string) {
    setExpanded(current => {
      const next = new Set(current)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }

  if (workbench === 'machines') return <MachinePanel token={token} hosts={topology?.hosts}
    back={() => { setWorkbench(null); void fetchTopology(true) }} />

  if (workbench) return <div className="flex h-full min-w-0 flex-col">
    <header className="ui-workspace-header flex flex-wrap items-center justify-between gap-2 px-4 py-1.5">
      <h1 className="ui-workspace-heading">Network · Security assessments</h1>
      <Button size="panel" variant="ghost" onClick={() => { setWorkbench(null); void fetchTopology(true) }}>Back to network</Button>
    </header>
    <SecurityWorkbench token={token ?? null} sessionId={sessionId} initialTab={workbench} />
  </div>

  return (
    <div className="network-workspace flex h-full min-w-0 flex-col" onKeyDown={event => {
      if (event.key === 'Escape' && !event.defaultPrevented && !deployIp) select()
    }}>
      <header className="network-header ui-workspace-header flex max-h-[35%] shrink-0 flex-wrap items-center justify-between gap-x-4 gap-y-1 overflow-y-auto px-3 py-1.5">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <Network aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
          <h1 className="ui-workspace-heading">Network</h1>
          {map.count > 0 && <span className="text-xs tabular-nums text-muted-foreground">
            {map.count} {map.count === 1 ? 'resource' : 'resources'} · <span aria-label="Visible graph nodes">{shown.length} shown</span>
          </span>}
          {topology?.scannedAt && <span className="hidden text-xs text-muted-foreground xl:inline">
            Last scan {new Date(topology.scannedAt).toLocaleString()}
          </span>}
        </div>
        <div className="network-actions flex min-w-0 flex-wrap items-center gap-1">
          <ResourcePicker nodes={map.all} selected={selected?.id} access={access} onSelect={select} />
          <div className="network-tools">
            {map.members.has(SANDBOX_GROUP_ID) && <TooltipHint content={sandboxLabel}>
              <Button className="network-shortcut" size="panel" variant="ghost" aria-label={sandboxLabel}
                onClick={() => toggleGroup(SANDBOX_GROUP_ID)}><Layers aria-hidden="true" /><span>{sandboxLabel}</span></Button>
            </TooltipHint>}
            <TooltipHint content="Jait nodes">
              <Button className="network-shortcut" size="panel" variant={showJaitNodes ? 'selected' : 'ghost'}
                aria-label="Jait nodes" aria-pressed={showJaitNodes}
                {...guideButton('network', 'nodes', () => { setShowJaitNodes(value => !value); setSelectedId(undefined); setDeployIp(null) })}>
                <Monitor aria-hidden="true" /><span>Jait nodes</span>
              </Button>
            </TooltipHint>
            <TooltipHint content="Agent machines">
              <Button className="network-shortcut" size="panel" variant="ghost" aria-label="Agent machines"
                {...guideButton('network', 'machines', () => setWorkbench('machines'))}>
                <Server aria-hidden="true" /><span>Machines</span>
              </Button>
            </TooltipHint>
            <TooltipHint content="Security checks">
              <Button className="network-shortcut" size="panel" variant="ghost" aria-label="Security checks"
                {...guideTarget('network', 'checks')} onClick={() => setWorkbench('checks')}>
                <ShieldCheck aria-hidden="true" /><span>Security checks</span>
              </Button>
            </TooltipHint>
            <TooltipHint content="Refresh">
              <Button className="network-refresh" size="panel-icon" variant="ghost" {...guideTarget('network', 'refresh')}
                onClick={() => void fetchTopology(true)} disabled={topologyLoading} aria-label="Refresh">
                <RefreshCw aria-hidden="true" className={cn(topologyLoading && 'motion-safe:animate-spin')} />
              </Button>
            </TooltipHint>
            <TooltipHint content={discoverLabel}>
              <Button className="network-discover" size="panel" aria-label={discoverLabel} onClick={() => setWorkbench('tcp')}>
                <Search aria-hidden="true" />
                <span>{discoveryAction}<span className="network-label-tail"> {discoveryTarget}</span></span>
              </Button>
            </TooltipHint>
          </div>
        </div>
      </header>
      {topology?.inventory?.status === 'unavailable' && <div role="status" className="ui-meta px-4 py-1">Docker inventory unavailable. Showing network discoveries.</div>}
      {topology?.inventory?.truncated && <div role="status" className="ui-meta px-4 py-1">Showing the first 512 containers.</div>}
      {topology && topologyError && <LoadingState label="Loading network topology…" variant="inline" className="px-4 py-2"
        error={topologyError} retrying={topologyLoading} onRetry={() => void fetchTopology()} />}

      <div className="relative flex min-h-0 min-w-0 flex-1 overflow-hidden bg-background">
        {map.visible.length > 0 ? (
          <NetworkGraph nodes={shown} counts={counts} filter={filter} onFilter={toggleFilter}
            access={access} selected={selected?.id} onSelect={select} />
        ) : !topology ? (
          <LoadingState label="Loading network topology…" variant="page" className="h-full w-full" error={topologyError}
            retrying={topologyLoading && Boolean(topologyError)} onRetry={() => void fetchTopology()} />
        ) : (
          <div className="flex h-full flex-1 flex-col items-center justify-center gap-3 p-4 text-center">
            <Monitor className="size-6 text-muted-foreground" />
            <p className="text-sm font-medium">No devices found</p>
            <p className="text-xs text-muted-foreground">No gateway information available.</p>
            <p className="text-xs text-muted-foreground">Use Discover devices to check addresses you’re authorized to inspect.</p>
          </div>
        )}
        {showJaitNodes && <JaitNodesPanel gateway={topology?.gateway ?? null} meshNodes={topology?.meshNodes ?? []}
          devices={topology?.devices ?? []} loadError={topologyError} loading={topologyLoading}
          onRetry={() => void fetchTopology()} token={token} onClose={() => setShowJaitNodes(false)} />}
        {selected && !deployIp && <NetworkDetail key={selected.id} node={selected} access={access.get(selected.id)!}
          parent={selected.type === 'resource' ? map.all.get(selected.parentId) : undefined}
          members={map.members.get(selected.id)} onSelect={select} expanded={expanded.has(selected.id)}
          onToggleGroup={() => toggleGroup(selected.id)} onClose={() => select()} onDeploy={setDeployIp} />}
        {deployIp && <div className="absolute inset-y-0 right-0 z-30 w-80 max-w-full border-l bg-background">
          <DeployView ip={deployIp} token={token} sessionId={sessionId} onClose={() => { setDeployIp(null); void fetchTopology(true) }} />
        </div>}
      </div>
    </div>
  )
}
