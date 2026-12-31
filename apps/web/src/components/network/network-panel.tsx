import { guideButton, guideTarget } from '@/components/app-shell/guide-targets'
import { LoadingState } from '@/components/ui/loading-state'
import { useState, useEffect, useCallback, useRef, useMemo } from 'react'
import ForceGraph2D, { type ForceGraphMethods } from 'react-force-graph-2d'
import { cn } from '@/lib/utils'
import { Button } from '@/components/ui/button'
import { Badge } from '@/components/ui/badge'
import type { NetworkResource } from '@jait/shared'
import { groupNetworkResources } from '@/lib/network-resources'
import linuxSvg from 'simple-icons/icons/linux.svg?raw'
import appleSvg from 'simple-icons/icons/apple.svg?raw'
import androidSvg from 'simple-icons/icons/android.svg?raw'
import dockerSvg from 'simple-icons/icons/docker.svg?raw'
import nginxSvg from 'simple-icons/icons/nginx.svg?raw'
import redisSvg from 'simple-icons/icons/redis.svg?raw'
import postgresqlSvg from 'simple-icons/icons/postgresql.svg?raw'
import homeassistantSvg from 'simple-icons/icons/homeassistant.svg?raw'
import {
  Search,
  RefreshCw,
  Loader2,
  X,
  Server,
  Monitor,
  Smartphone,
  Globe,
  Wifi,
  Shield,
  Terminal,
  Rocket,
  Box,
  Layers,
} from 'lucide-react'
import { SecurityWorkbench } from './security-workbench'
import { JaitNodesPanel } from './jait-nodes-panel'
import { getApiUrl } from '@/lib/gateway-url'
import { TooltipHint } from '@/components/ui/tooltip'

const API_URL = getApiUrl()

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

interface TopologyGateway {
  id: string
  type: 'gateway'
  name: string
  platform: string
  ip: string
  version: string
  osVersion: string | null
  providers: string[]
  online: boolean
}

interface TopologyDevice {
  id: string
  type: 'device'
  name: string
  platform: string
  providers: string[]
  online: boolean
  registeredAt: string
}

interface TopologyHost {
  id: string
  type: 'host'
  name: string
  ip: string
  mac: string | null
  isRouter?: boolean
  openPorts: number[]
  sshReachable: boolean
  agentStatus: string
  osVersion: string | null
  providers: string[]
  online: boolean
}

interface TopologyMeshNode {
  id: string
  type: 'mesh'
  name: string
  ip: string
  platform: string
  version: string
  status: string
  online: boolean
}

type TopologyNode = TopologyGateway | TopologyDevice | TopologyHost | TopologyMeshNode | NetworkResource

interface TopologyResponse {
  gateway: TopologyGateway | null
  devices: TopologyDevice[]
  hosts: TopologyHost[]
  meshNodes: TopologyMeshNode[]
  resources?: NetworkResource[]
  inventory?: { status: 'available' | 'unavailable'; truncated: boolean }
  routerIp?: string | null
  scannedAt: string | null
}

interface GraphNode {
  id: string
  data: TopologyNode
  x?: number
  y?: number
  fx?: number
  fy?: number
}

interface GraphLink {
  source: string
  target: string
  type: 'connected' | 'scanned'
}

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const NODE_COLORS: Record<string, string> = {
  gateway: '#22c55e',
  device: '#3b82f6',
  mesh: '#a855f7',
  host: '#6b7280',
  resource: '#0ea5e9',
}

const NODE_SIZES: Record<string, number> = {
  gateway: 28,
  device: 20,
  mesh: 20,
  host: 16,
  resource: 18,
}

function getNodeColor(node: TopologyNode | null): string {
  if (!node) return '#6b7280'
  if (node.type === 'host' && node.agentStatus === 'running') return '#22c55e'
  return NODE_COLORS[node.type] ?? '#6b7280'
}

function assignInitialPositions(nodes: GraphNode[]) {
  if (nodes.length === 0) return nodes

  const rings: Array<{ type: TopologyNode['type']; radius: number }> = [
    { type: 'device', radius: 150 },
    { type: 'mesh', radius: 235 },
    { type: 'host', radius: 325 },
  ]

  const positionedNodes = nodes.map((node) => {
    if (node.data.type === 'gateway') {
      return { ...node, x: 0, y: 0, fx: 0, fy: 0 }
    }
    return { ...node }
  })

  for (const { type, radius } of rings) {
    const ringNodes = positionedNodes.filter((node) => node.data.type === type)
    const count = ringNodes.length
    if (count === 0) continue

    ringNodes.forEach((node, index) => {
      const angle = (-Math.PI / 2) + ((Math.PI * 2) / count) * index
      node.x = Math.cos(angle) * radius
      node.y = Math.sin(angle) * radius
    })
  }

  return positionedNodes
}

// ---------------------------------------------------------------------------
// OS icon images (pre-loaded SVG data URIs for canvas rendering)
// ---------------------------------------------------------------------------

// Windows logo (4-square) — not in simple-icons, inlined here
const WINDOWS_PATH = 'M0 3.449L9.75 2.1V11.551H0zm10.949-1.564L24 0v11.551H10.949zM0 12.449h9.75v9.451L0 20.551zm10.949-.898H24V24l-13.051-1.869z'

function buildSvgDataUri(path: string, fill: string, viewBox = '0 0 24 24'): string {
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}" fill="${fill}"><path d="${path}"/></svg>`
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`
}

function preloadImage(src: string): HTMLImageElement {
  const img = new Image()
  img.src = src
  return img
}

const logoUri = (svg: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg.replace('<svg ', '<svg fill="#ffffff" '))}`

const OS_IMAGES: Record<string, HTMLImageElement> = {
  windows: preloadImage(buildSvgDataUri(WINDOWS_PATH, '#ffffff')),
  macos: preloadImage(logoUri(appleSvg)),
  linux: preloadImage(logoUri(linuxSvg)),
  android: preloadImage(logoUri(androidSvg)),
  ios: preloadImage(logoUri(appleSvg)),
}

const RESOURCE_IMAGES: Record<NetworkResource['icon'], HTMLImageElement> = {
  docker: preloadImage(logoUri(dockerSvg)),
  jait: preloadImage('/icon.svg'),
  nginx: preloadImage(logoUri(nginxSvg)),
  redis: preloadImage(logoUri(redisSvg)),
  postgresql: preloadImage(logoUri(postgresqlSvg)),
  homeassistant: preloadImage(logoUri(homeassistantSvg)),
}

/** Detect OS family from an osVersion string like "Windows 11 Pro", "Ubuntu 24.04 LTS", etc. */
function detectOsFamily(osVersion: string | null | undefined): string | null {
  if (!osVersion) return null
  const v = osVersion.toLowerCase()
  if (v.includes('windows')) return 'windows'
  if (v.includes('macos') || v.includes('mac os') || v.includes('darwin')) return 'macos'
  if (v.includes('android')) return 'android'
  if (v.includes('ios') || v.includes('iphone') || v.includes('ipad')) return 'ios'
  if (v.includes('linux') || v.includes('ubuntu') || v.includes('debian') || v.includes('fedora') || v.includes('arch') || v.includes('centos') || v.includes('rhel') || v.includes('mint') || v.includes('manjaro') || v.includes('suse') || v.includes('alpine')) return 'linux'
  return null
}

function getOsImage(data: TopologyNode): HTMLImageElement | null {
  if (data.type === 'resource') return RESOURCE_IMAGES[data.icon] ?? RESOURCE_IMAGES.docker
  // Use platform field directly (gateway/device/mesh)
  if ('platform' in data && typeof data.platform === 'string' && OS_IMAGES[data.platform]) {
    return OS_IMAGES[data.platform]!
  }
  // Fall back to parsing osVersion string (hosts)
  if ('osVersion' in data) {
    const family = detectOsFamily((data as { osVersion?: string | null }).osVersion)
    if (family && OS_IMAGES[family]) return OS_IMAGES[family]!
  }
  return null
}

// ---------------------------------------------------------------------------
// Detail Panel
// ---------------------------------------------------------------------------

function NodeDetail({ node, onClose, onDeploy, resources, onSelect, expanded, onToggleGroup }: {
  node: TopologyNode | null; onClose: () => void; onDeploy?: (ip: string) => void
  resources: NetworkResource[]; onSelect: (node: TopologyNode) => void
  expanded: boolean; onToggleGroup: () => void
}) {
  const [resourceQuery, setResourceQuery] = useState('')
  useEffect(() => { setResourceQuery('') }, [node?.id])
  const Icon = node
    ? (node.type === 'resource' ? (node.kind === 'group' ? Layers : Box)
      : node.type === 'gateway' ? Server
      : node.type === 'device' ? ('platform' in node && (node.platform === 'android' || node.platform === 'ios') ? Smartphone : Monitor)
        : node.type === 'mesh' ? Globe
          : ('isRouter' in node && node.isRouter) ? Wifi
          : Monitor)
    : Monitor

  const color = getNodeColor(node)

  // For a running deployed node, fetch its live gateway version from /health
  // (CORS is open on deployed gateways) so it shows in the details panel.
  const runningIp = node && 'agentStatus' in node && node.agentStatus === 'running' && 'ip' in node
    ? (node as TopologyHost).ip
    : null
  const [liveVersion, setLiveVersion] = useState<string | null>(null)
  useEffect(() => {
    setLiveVersion(null)
    if (!runningIp) return
    let cancelled = false
    fetch(`http://${runningIp}:8000/health`)
      .then(r => (r.ok ? r.json() : null))
      .then(d => { if (!cancelled && d && typeof d.version === 'string') setLiveVersion(d.version) })
      .catch(() => { /* unreachable / cross-origin blocked — leave unset */ })
    return () => { cancelled = true }
  }, [runningIp])

  const showDeploy = node && 'sshReachable' in node && node.sshReachable
    && 'agentStatus' in node && node.agentStatus !== 'running'
    && 'ip' in node

  // Already-running node that we can reach over SSH → offer an in-place update
  // (re-runs the same deploy, which reinstalls the latest binary + env).
  const showUpdate = node && 'sshReachable' in node && node.sshReachable
    && 'agentStatus' in node && node.agentStatus === 'running'
    && 'ip' in node

  const nodeVersion = node && 'version' in node && node.version ? node.version : liveVersion

  return (
    <div
      className={cn(
        'absolute right-0 top-0 bottom-0 w-80 max-w-full bg-background border-l z-10 flex flex-col transition-transform duration-200 ease-in-out',
        node ? 'translate-x-0' : 'translate-x-full',
      )}
    >
      {node && (
        <>
          {/* Header */}
          <div className="flex items-center gap-2 px-4 py-3 border-b shrink-0">
            <div className="h-8 w-8 rounded-lg flex items-center justify-center shrink-0"
              style={{ backgroundColor: `${color}22`, color }}>
              {node.type === 'resource'
                ? <img src={RESOURCE_IMAGES[node.icon]?.src ?? RESOURCE_IMAGES.docker.src} alt={`${node.icon} logo`} className="h-6 w-6" />
                : <Icon className="h-4 w-4" />}
            </div>
            <div className="min-w-0 flex-1">
              <div className="truncate text-sm font-medium">{node.name}</div>
              <div className="text-xs text-muted-foreground capitalize">{node.type === 'resource' ? (node.kind === 'group' ? 'Resource group' : node.category === 'sandbox' ? 'Jait sandbox · Docker' : 'Docker container') : 'isRouter' in node && node.isRouter ? 'router' : node.type}</div>
            </div>
            <Button variant="ghost" size="icon" className="h-7 w-7 shrink-0" onClick={onClose} aria-label="Close node details">
              <X className="h-3.5 w-3.5" />
            </Button>
          </div>

          {/* Content */}
          <div className="flex-1 overflow-y-auto px-4 py-3 space-y-3 text-sm">
            {/* Status */}
            <div className="flex items-center gap-2">
              <span className={`h-2.5 w-2.5 rounded-full ${node.online ? 'bg-green-500' : 'bg-red-500'}`} />
              <span>{node.type === 'resource' ? node.status : node.online ? 'Online' : 'Offline'}</span>
            </div>

            {node.type === 'resource' && <>
              <div className="text-xs text-muted-foreground">Runs on this gateway · {node.source}</div>
              {node.addresses.length > 0 && <div><span className="text-muted-foreground">Addresses</span><div className="break-all font-mono text-xs">{node.addresses.join(', ')}</div></div>}
              {node.facts.map(fact => <div key={fact.label} className="space-y-1">
                <div className="text-xs text-muted-foreground">{fact.label}</div>
                <TooltipHint content={fact.value}><div className="break-all text-xs">{fact.value}</div></TooltipHint>
              </div>)}
              <div className="text-xs text-muted-foreground">Observed {new Date(node.observedAt).toLocaleString()}</div>
              {node.kind === 'group' && <>
                <Button size="sm" variant="outline" onClick={onToggleGroup}>{expanded ? 'Collapse sandboxes' : 'Expand sandboxes'}</Button>
                <input aria-label="Find sandbox" placeholder="Find sandbox…" value={resourceQuery} onChange={event => setResourceQuery(event.target.value)} className="w-full rounded border bg-background px-2 py-1 text-xs" />
                <div className="space-y-1" aria-label="Sandbox resources">
                  {resources.filter(resource => resource.category === 'sandbox' && resource.name.toLowerCase().includes(resourceQuery.toLowerCase())).map(resource => <button key={resource.id} type="button" onClick={() => onSelect(resource)} className="block w-full rounded border px-2 py-2 text-left hover:bg-muted">
                    <div className="truncate text-xs font-medium">{resource.name}</div>
                    <div className="text-xs text-muted-foreground">{resource.status} · {resource.addresses.join(', ') || 'No address'}</div>
                  </button>)}
                </div>
              </>}
            </>}

            {node.type !== 'resource' && <div className="space-y-1 text-xs text-muted-foreground">
              <div>{node.type === 'host' ? 'Source: Network discovery' : node.type === 'device' ? 'Source: Connected Jait device' : 'Source: Jait gateway'}</div>
              <div>{node.type === 'host' ? (node.sshReachable ? 'SSH port reachable · login unverified' : 'Discovered address · access unverified') : 'Connected to Jait'}</div>
            </div>}
            {/* Platform */}
            {'platform' in node && node.platform && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">Platform</span>
                <span className="flex items-center gap-1.5 capitalize">{node.platform}</span>
              </div>
            )}

            {/* IP */}
            {'ip' in node && node.ip && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">IP Address</span>
                <code className="text-xs bg-muted px-2 py-0.5 rounded">{node.ip}</code>
              </div>
            )}

            {'isRouter' in node && node.isRouter && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">Role</span>
                <Badge variant="secondary" className="text-2xs">Router</Badge>
              </div>
            )}

            {/* Version */}
            {nodeVersion && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">Version</span>
                <Badge variant="secondary" className="font-mono text-2xs">v{nodeVersion}</Badge>
              </div>
            )}

            {/* OS Version */}
            {'osVersion' in node && node.osVersion && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">OS</span>
                <span className="text-xs">{node.osVersion}</span>
              </div>
            )}

            {/* MAC */}
            {'mac' in node && node.mac && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">MAC Address</span>
                <code className="text-xs bg-muted px-2 py-0.5 rounded">{node.mac}</code>
              </div>
            )}

            {/* Providers */}
            {'providers' in node && node.providers.length > 0 && (
              <div>
                <span className="text-muted-foreground block mb-1.5">Providers</span>
                <div className="flex flex-wrap gap-1">
                  {node.providers.map(p => (
                    <Badge key={p} variant="outline" className="text-2xs">
                      <Terminal className="h-2.5 w-2.5 mr-1" />{p}
                    </Badge>
                  ))}
                </div>
              </div>
            )}

            {/* Open Ports */}
            {'openPorts' in node && node.openPorts.length > 0 && (
              <div>
                <span className="text-muted-foreground block mb-1.5">Open Ports</span>
                <div className="flex flex-wrap gap-1">
                  {node.openPorts.map(p => (
                    <Badge key={p} variant="outline" className="text-2xs font-mono">{p}</Badge>
                  ))}
                </div>
              </div>
            )}

            {/* SSH */}
            {'sshReachable' in node && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">SSH</span>
                <span className="flex items-center gap-1.5">
                  <Shield className="h-3 w-3" />
                  {node.sshReachable ? 'Reachable' : 'Not reachable'}
                </span>
              </div>
            )}

            {/* Agent Status */}
            {'agentStatus' in node && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">Agent</span>
                <Badge variant={node.agentStatus === 'running' ? 'default' : 'secondary'} className="text-2xs">
                  {node.agentStatus}
                </Badge>
              </div>
            )}

            {/* Registered At */}
            {'registeredAt' in node && node.registeredAt && (
              <div className="flex items-center justify-between">
                <span className="text-muted-foreground">Connected</span>
                <span className="text-xs">{new Date(node.registeredAt).toLocaleString()}</span>
              </div>
            )}

            {/* Gateway link for running agents */}
            {('agentStatus' in node && node.agentStatus === 'running' && 'ip' in node) && (
              <Button size="sm" variant="outline" className="w-full mt-2" asChild>
                <a href={`http://${node.ip}:8000`} target="_blank" rel="noopener noreferrer">
                  <Globe className="h-3.5 w-3.5 mr-1.5" />
                  Open Dashboard
                </a>
              </Button>
            )}

            {/* Deploy Node button */}
            {showDeploy && onDeploy && (
              <Button size="sm" variant="default" className="w-full mt-2"
                onClick={() => { onDeploy((node as TopologyHost).ip); onClose(); }}>
                <Rocket className="h-3.5 w-3.5 mr-1.5" />
                Deploy Node
              </Button>
            )}

            {/* Update Node button — re-deploys the latest binary in place */}
            {showUpdate && onDeploy && (
              <Button size="sm" variant="default" className="w-full mt-2"
                onClick={() => { onDeploy((node as TopologyHost).ip); onClose(); }}>
                <RefreshCw className="h-3.5 w-3.5 mr-1.5" />
                Update Node
              </Button>
            )}
          </div>
        </>
      )}
    </div>
  )
}

// ---------------------------------------------------------------------------
// Deploy Dialog
// ---------------------------------------------------------------------------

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
        // Guided deploy: when key auth fails, the gateway requests the SSH/sudo
        // password via the secure secret-input form (rendered as a dialog) — no
        // typing into an embedded terminal.
        const res = await fetch(`${API_URL}/api/network/deploy`, {
          method: 'POST',
          headers,
          body: JSON.stringify({
            ip,
            username: username || 'root',
            sessionId,
            authMethod: 'auto',
            // Link the deployed node back to this gateway as a filesystem node.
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
        setDashboardUrl(body?.url ?? `http://${ip}:8000`)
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
        <Button variant="ghost" size="icon" className="h-7 w-7 shrink-0" onClick={onClose}>
          <X className="h-3.5 w-3.5" />
        </Button>
      </div>

      {!started ? (
        <div className="flex-1 flex flex-col gap-3 p-4">
          <div className="space-y-2">
            <label className="text-xs text-muted-foreground">SSH Username</label>
            <input
              type="text"
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              placeholder="root"
              className="w-full px-3 py-2 text-sm rounded-md border bg-background"
              onKeyDown={(e) => e.key === 'Enter' && setStarted(true)}
            />
          </div>
          <div className="text-2xs text-muted-foreground">
            If the host needs an SSH or sudo password, Jait pops up a secure password form — you don't have to type it into a terminal.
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
                <span>Deploying… enter the password in the popup if prompted.</span>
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

// ---------------------------------------------------------------------------
// Main Panel
// ---------------------------------------------------------------------------

interface NetworkPanelProps {
  token?: string | null
  sessionId: string
}

export function NetworkPanel({ token, sessionId }: NetworkPanelProps) {
  const [showServiceChecks, setShowServiceChecks] = useState(false)
  const [showJaitNodes, setShowJaitNodes] = useState(() => window.innerWidth >= 768)
  const containerRef = useRef<HTMLDivElement>(null)
  const graphRef = useRef<ForceGraphMethods<GraphNode, GraphLink> | undefined>(undefined)
  const didInitialZoom = useRef(false)
  const [dimensions, setDimensions] = useState({ width: 0, height: 0 })
  const [topology, setTopology] = useState<TopologyResponse | null>(null)
  const [scanning, setScanning] = useState(false)
  const [selectedNode, setSelectedNode] = useState<TopologyNode | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [topologyError, setTopologyError] = useState<string | null>(null)
  const [topologyLoading, setTopologyLoading] = useState(true)
  const topologyRequest = useRef<AbortController | null>(null)
  const [hoveredNode, setHoveredNode] = useState<string | null>(null)
  const [sandboxesExpanded, setSandboxesExpanded] = useState(false)
  const [deployIp, setDeployIp] = useState<string | null>(null)

  const headers = useCallback((): Record<string, string> => {
    const h: Record<string, string> = {}
    if (token) h['Authorization'] = `Bearer ${token}`
    return h
  }, [token])

  // Fetch topology — only update state when data actually changed to avoid
  // force-graph restarting its simulation on every poll cycle.
  const topologyJsonRef = useRef<string>('')
  const fetchTopology = useCallback(async (replace = false) => {
    if (topologyRequest.current && !replace) return
    topologyRequest.current?.abort()
    const controller = new AbortController()
    const { signal } = controller
    topologyRequest.current = controller
    setTopologyLoading(true)
    try {
      const res = await fetch(`${API_URL}/api/network/topology`, { headers: headers(), signal })
      if (!res.ok) throw new Error(`Failed to fetch topology: ${res.status}`)
      const text = await res.text()
      if (signal.aborted) return
      if (text !== topologyJsonRef.current) {
        setTopology(JSON.parse(text) as TopologyResponse)
        topologyJsonRef.current = text
      }
      setTopologyError(null)
    } catch (err) {
      if (!signal.aborted) setTopologyError(err instanceof Error ? err.message : 'Failed to fetch topology')
    } finally {
      if (topologyRequest.current === controller) {
        topologyRequest.current = null
        setTopologyLoading(false)
      }
    }
  }, [headers])

  // Trigger network scan
  const handleScan = useCallback(async () => {
    setScanning(true)
    setError(null)
    try {
      const res = await fetch(`${API_URL}/api/network/scan`, {
        method: 'POST',
        headers: { ...headers(), 'Content-Type': 'application/json' },
        body: JSON.stringify({ deep: true }),
      })
      if (!res.ok) throw new Error(`Scan failed: ${res.status}`)
      await fetchTopology(true)
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Scan failed')
    } finally {
      setScanning(false)
    }
  }, [headers, fetchTopology])

  // Initial load + polling (paused when tab is hidden)
  useEffect(() => {
    void fetchTopology()
    let interval: ReturnType<typeof setInterval> | null = null
    const start = () => { if (!interval) interval = setInterval(() => void fetchTopology(), 60_000) }
    const stop = () => { if (interval) { clearInterval(interval); interval = null } }
    const onVisibility = () => { document.hidden ? stop() : start() }
    document.addEventListener('visibilitychange', onVisibility)
    if (!document.hidden) start()
    return () => {
      stop()
      document.removeEventListener('visibilitychange', onVisibility)
      topologyRequest.current?.abort()
      topologyRequest.current = null
    }
  }, [fetchTopology])

  // Resize observer
  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    const ro = new ResizeObserver(([entry]) => {
      if (entry) {
        setDimensions({
          width: entry.contentRect.width,
          height: entry.contentRect.height,
        })
      }
    })
    ro.observe(el)
    return () => {
      ro.disconnect()
      didInitialZoom.current = false
    }
  }, [showServiceChecks])

  // Build graph data
  const graphData = useMemo(() => {
    if (!topology) return { nodes: [] as GraphNode[], links: [] as GraphLink[] }

    const { gateway } = topology
    const nodes: GraphNode[] = []
    const links: GraphLink[] = []

    // Gateway (center)
    if (gateway) nodes.push({ id: gateway.id, data: gateway })

    // Connected devices
    for (const d of topology.devices) {
      nodes.push({ id: d.id, data: d })
      if (gateway) links.push({ source: d.id, target: gateway.id, type: 'connected' })
    }

    // Mesh nodes
    for (const m of topology.meshNodes) {
      nodes.push({ id: m.id, data: m })
      if (gateway) links.push({ source: m.id, target: gateway.id, type: 'connected' })
    }

    // Scanned hosts (skip if the host IP matches the gateway IP)
    for (const h of topology.hosts) {
      if (h.ip === gateway?.ip) continue
      nodes.push({ id: h.id, data: h })
      if (gateway) links.push({ source: h.id, target: gateway.id, type: 'scanned' })
    }

    for (const resource of groupNetworkResources(topology.resources ?? [], sandboxesExpanded)) {
      nodes.push({ id: resource.id, data: resource })
      links.push({ source: resource.id, target: resource.parentId, type: 'connected' })
    }
    const nodeIds = new Set(nodes.map(node => node.id))
    return { nodes: assignInitialPositions(nodes), links: links.filter(link => nodeIds.has(link.target)) }
  }, [topology, sandboxesExpanded])

  useEffect(() => {
    if (!selectedNode) return
    const updatedNode = graphData.nodes.find((node) => node.data.id === selectedNode.id)?.data
      ?? topology?.resources?.find(resource => resource.id === selectedNode.id) ?? null
    if (updatedNode !== selectedNode) setSelectedNode(updatedNode)
  }, [graphData, selectedNode, topology])

  const resourceOptions = useMemo(() => {
    const nodes = new Map(graphData.nodes.map(({ data }) => [data.id, data]))
    for (const resource of topology?.resources ?? []) nodes.set(resource.id, resource)
    return Array.from(nodes.values(), (node) => <option key={node.id} value={node.id}>{node.name}</option>)
  }, [graphData, topology?.resources])

  // Set the initial zoom once the graph and its container are ready
  useEffect(() => {
    if (showServiceChecks || didInitialZoom.current || graphData.nodes.length === 0 || !dimensions.width || !dimensions.height) return
    // Defer so ForceGraph2D has mounted and graphRef is populated
    const frame = requestAnimationFrame(() => {
      const fg = graphRef.current
      if (!fg) return
      didInitialZoom.current = true
      // Moderate repulsion — more distance between nodes than default
      const charge = fg.d3Force('charge')
      if (charge && typeof (charge as any).strength === 'function') {
        ;(charge as any).strength(-200)
      }
      // Slightly longer link distance
      const link = fg.d3Force('link')
      if (link && typeof (link as any).distance === 'function') {
        ;(link as any).distance(80)
      }
      fg.zoom(dimensions.width < 640 ? 1.2 : 3.5, 0)
    })
    return () => cancelAnimationFrame(frame)
  }, [graphData, dimensions.width, dimensions.height, showServiceChecks])

  // Draw node
  const drawNode = useCallback((node: GraphNode, ctx: CanvasRenderingContext2D, globalScale: number) => {
    const { data } = node
    const x = node.x ?? 0
    const y = node.y ?? 0
    const size = NODE_SIZES[data.type] ?? 8
    const color = getNodeColor(data)
    const isHovered = hoveredNode === node.id
    const isSelected = selectedNode?.id === data.id

    // Glow for gateway
    if (data.type === 'gateway') {
      ctx.beginPath()
      ctx.arc(x, y, size + 4, 0, 2 * Math.PI)
      ctx.fillStyle = `${color}33`
      ctx.fill()
    }

    // SSH ring indicator for hosts
    if (data.type === 'host' && 'sshReachable' in data && data.sshReachable) {
      ctx.beginPath()
      ctx.arc(x, y, size + 3, 0, 2 * Math.PI)
      ctx.strokeStyle = '#f59e0b55'
      ctx.lineWidth = 1.5 / globalScale
      ctx.stroke()
    }

    // Outer ring on hover/select
    if (isHovered || isSelected) {
      ctx.beginPath()
      ctx.arc(x, y, size + 2.5, 0, 2 * Math.PI)
      ctx.strokeStyle = color
      ctx.lineWidth = 1.5 / globalScale
      ctx.stroke()
    }

    // Main circle
    ctx.beginPath()
    ctx.arc(x, y, size, 0, 2 * Math.PI)
    ctx.fillStyle = color
    ctx.fill()

    // Online indicator dot
    if (data.online) {
      ctx.beginPath()
      ctx.arc(x + size * 0.65, y - size * 0.65, 2.5, 0, 2 * Math.PI)
      ctx.fillStyle = '#22c55e'
      ctx.fill()
      ctx.strokeStyle = '#0a0a0a'
      ctx.lineWidth = 0.5
      ctx.stroke()
    }

    // OS icon inside node circle
    const osImg = getOsImage(data)
    if (osImg?.complete && osImg.naturalWidth > 0) {
      const iconSize = size * 1.1
      ctx.drawImage(osImg, x - iconSize / 2, y - iconSize / 2, iconSize, iconSize)
    }

    // Label below
    const fontSize = Math.max(3.5, 10 / globalScale)
    ctx.font = `${fontSize}px -apple-system, BlinkMacSystemFont, sans-serif`
    ctx.textAlign = 'center'
    ctx.textBaseline = 'top'
    ctx.fillStyle = isHovered ? '#ffffff' : '#a1a1aa'
    const label = data.name.length > 20 ? data.name.slice(0, 18) + '\u2026' : data.name
    ctx.fillText(label, x, y + size + 3)

    // Resource role remains readable even when a logo is unfamiliar.
    if (data.type === 'resource') {
      ctx.font = `${Math.max(3, 8 / globalScale)}px -apple-system, BlinkMacSystemFont, sans-serif`
      ctx.fillStyle = color
      ctx.fillText(data.kind === 'group' ? data.status : 'DOCKER', x, y + size + fontSize + 5)
    }
    // Type badge for gateway
    if (data.type === 'gateway') {
      ctx.font = `bold ${Math.max(3, 8 / globalScale)}px -apple-system, BlinkMacSystemFont, sans-serif`
      ctx.fillStyle = '#22c55e'
      ctx.fillText('GATEWAY', x, y + size + 3 + fontSize + 2)
    } else if (data.type === 'host' && 'isRouter' in data && data.isRouter) {
      ctx.font = `bold ${Math.max(3, 8 / globalScale)}px -apple-system, BlinkMacSystemFont, sans-serif`
      ctx.fillStyle = '#f59e0b'
      ctx.fillText('ROUTER', x, y + size + 3 + fontSize + 2)
    }

    // Providers label below name (for devices and hosts with providers)
    const providers = ('providers' in data && Array.isArray(data.providers)) ? data.providers : []
    if (providers.length > 0) {
      const provFontSize = Math.max(2.5, 7 / globalScale)
      ctx.font = `${provFontSize}px -apple-system, BlinkMacSystemFont, sans-serif`
      ctx.fillStyle = '#a855f7'
      const yOffset = data.type === 'gateway' ? fontSize * 2 + 6 : fontSize + 5
      ctx.fillText(providers.join(' \u00b7 '), x, y + size + 3 + yOffset)
    }

    // Port count badge for hosts (top-left of node)
    if (data.type === 'host' && 'openPorts' in data && data.openPorts.length > 0) {
      const portCount = data.openPorts.length
      const badgeFontSize = Math.max(2.5, 7 / globalScale)
      ctx.font = `bold ${badgeFontSize}px -apple-system, BlinkMacSystemFont, sans-serif`
      ctx.fillStyle = '#3b82f6'
      ctx.textAlign = 'center'
      ctx.textBaseline = 'middle'
      // Small badge circle
      const bx = x - size * 0.65
      const by = y - size * 0.65
      ctx.beginPath()
      ctx.arc(bx, by, 3.5, 0, 2 * Math.PI)
      ctx.fillStyle = '#3b82f6'
      ctx.fill()
      ctx.fillStyle = '#ffffff'
      ctx.fillText(String(portCount), bx, by)
    }
  }, [hoveredNode, selectedNode])

  // Draw link
  const drawLink = useCallback((link: GraphLink, ctx: CanvasRenderingContext2D) => {
    const source = link.source as unknown as GraphNode
    const target = link.target as unknown as GraphNode
    if (source?.x == null || target?.x == null) return

    ctx.beginPath()
    ctx.moveTo(source.x, source.y!)
    ctx.lineTo(target.x, target.y!)

    if (link.type === 'connected') {
      ctx.strokeStyle = '#3b82f644'
      ctx.lineWidth = 1.5
      ctx.setLineDash([])
    } else {
      ctx.strokeStyle = '#6b728033'
      ctx.lineWidth = 0.5
      ctx.setLineDash([4, 4])
    }
    ctx.stroke()
    ctx.setLineDash([])
  }, [])

  const deviceCount = topology
    ? 1 + topology.devices.length + topology.meshNodes.length + topology.hosts.length + (topology.resources?.length ?? 0)
    : 0

  if (showServiceChecks) return <div className="flex h-full flex-col">
    <header className="ui-workspace-header flex flex-wrap items-center justify-between gap-2 px-4 py-1.5">
      <h1 className="ui-workspace-heading">Network · Security assessments</h1>
      <Button size="panel" variant="ghost" onClick={() => setShowServiceChecks(false)}>Back to network</Button>
    </header>
    <SecurityWorkbench token={token ?? null} sessionId={sessionId} />
  </div>

  return (
    <div className="flex h-full min-w-0 flex-col">
      <header className="ui-workspace-header flex flex-wrap items-center justify-between gap-2 px-4 py-1.5">
        <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
          <Wifi aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
          <h1 className="ui-workspace-heading">Network</h1>
          {deviceCount > 0 && (
            <Badge variant="secondary" className="justify-center px-1 text-2xs tabular-nums">
              {deviceCount} resources
            </Badge>
          )}
          <span className="text-xs text-muted-foreground" aria-label="Visible graph nodes">{graphData.nodes.length} shown</span>
          {topology?.scannedAt && (
            <span className="text-2xs text-muted-foreground hidden sm:inline">
              Last scan: {new Date(topology.scannedAt).toLocaleTimeString()}
            </span>
          )}
        </div>
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <select {...guideTarget('network', 'resource')} aria-label="Inspect resource" value={selectedNode?.id ?? ''}
            onChange={event => {
              const id = event.target.value
              if (id) setShowJaitNodes(false)
              setSelectedNode(graphData.nodes.find(node => node.id === id)?.data ?? topology?.resources?.find(resource => resource.id === id) ?? null)
            }} className="ui-inset-surface h-8 max-w-44 rounded-lg border border-input px-2 text-sm focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring [@media(pointer:coarse)]:h-11 sm:text-xs">
            <option value="">Inspect resource…</option>
            {resourceOptions}
          </select>
          {(topology?.resources?.filter(resource => resource.category === 'sandbox').length ?? 0) > 1 &&
            <Button size="panel" variant="outline" onClick={() => { setSandboxesExpanded(value => !value); setSelectedNode(null) }}>
              {sandboxesExpanded ? 'Collapse sandboxes' : 'Expand sandboxes'}
            </Button>}
          <Button size="panel" variant={showJaitNodes ? 'selected' : 'ghost'} aria-pressed={showJaitNodes} {...guideButton('network', 'nodes', () => { setShowJaitNodes(value => !value); setSelectedNode(null); setDeployIp(null) })}>Jait nodes</Button>
          <Button size="panel" variant="ghost" {...guideTarget('network', 'checks')} onClick={() => setShowServiceChecks(true)}>Security checks</Button>
          <TooltipHint content="Refresh">
            <Button size="panel-icon" variant="ghost" {...guideTarget('network', 'refresh')} onClick={() => void fetchTopology()} disabled={topologyLoading} aria-label="Refresh">
              <RefreshCw aria-hidden="true" />
            </Button>
          </TooltipHint>
          <Button
            size="panel"
            variant="default"
            onClick={() => void handleScan()}
            disabled={scanning}
          >
            {scanning ? <Loader2 aria-hidden="true" className="animate-spin" /> : <Search aria-hidden="true" />}
            {scanning ? 'Scanning…' : topology?.scannedAt ? 'Rescan network' : 'Discover devices'}
          </Button>
        </div>
      </header>
      {topology?.inventory?.status === 'unavailable' && <div role="status" className="ui-meta px-4 py-1">Docker inventory unavailable; showing network discoveries.</div>}
      {topology?.inventory?.truncated && <div role="status" className="ui-meta px-4 py-1">Showing the first 512 containers.</div>}

      {topology && topologyError && (
        <LoadingState
          label="Loading network topology…"
          variant="inline"
          className="px-4 py-2"
          error={topologyError}
          retrying={topologyLoading}
          onRetry={() => { void fetchTopology() }}
        />
      )}
      {error && (
        <div role="alert" className="flex items-center gap-2 bg-destructive/10 px-4 py-2 text-sm text-destructive [overflow-wrap:anywhere]">
          <X aria-hidden="true" className="size-icon-sm shrink-0" />
          {error}
        </div>
      )}

      {/* Legend */}
      <div className="flex items-center gap-4 px-4 py-2 border-b text-2xs text-muted-foreground shrink-0 flex-wrap">
        <span className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: NODE_COLORS.gateway }} />
          Gateway
        </span>
        <span className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: NODE_COLORS.device }} />
          Connected Device
        </span>
        <span className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: NODE_COLORS.mesh }} />
          Mesh Node
        </span>
        <span className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: NODE_COLORS.host }} />
          Network Host
        </span>
        <span className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full" style={{ backgroundColor: NODE_COLORS.gateway }} />
          Running Jait
        </span>
        <span className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full border border-amber-500/50" style={{ backgroundColor: 'transparent' }} />
          SSH Available
        </span>
      </div>

      {/* Graph */}
      <div ref={containerRef} className="flex-1 min-h-0 relative bg-background overflow-hidden">
        {graphData.nodes.length > 0 && dimensions.width > 0 && dimensions.height > 0 ? (
          <ForceGraph2D
            ref={graphRef as React.MutableRefObject<ForceGraphMethods<GraphNode, GraphLink> | undefined>}
            width={dimensions.width}
            height={dimensions.height}
            graphData={graphData}
            nodeId="id"
            nodeCanvasObject={drawNode}
            nodePointerAreaPaint={(node: GraphNode, color, ctx) => {
              const size = NODE_SIZES[node.data.type] ?? 6
              ctx.beginPath()
              ctx.arc(node.x ?? 0, node.y ?? 0, size + 4, 0, 2 * Math.PI)
              ctx.fillStyle = color
              ctx.fill()
            }}
            linkCanvasObject={drawLink}
            onNodeClick={(node: GraphNode) => { setShowJaitNodes(false); setSelectedNode(node.data) }}
            onNodeHover={(node: GraphNode | null) => setHoveredNode(node?.id ?? null)}
            cooldownTicks={80}
            d3VelocityDecay={0.3}
            d3AlphaDecay={0.02}
            minZoom={0.65}
            maxZoom={8}
            enableNodeDrag
            enableZoomInteraction
            enablePanInteraction
            backgroundColor="transparent"
          />
        ) : !topology ? (
          <LoadingState
            label="Loading network topology…"
            variant="page"
            className="h-full"
            error={topologyError}
            retrying={topologyLoading && Boolean(topologyError)}
            onRetry={() => { void fetchTopology() }}
          />
        ) : (
          <div className="flex flex-col items-center justify-center h-full gap-3">
            <div className="h-12 w-12 rounded-full bg-muted flex items-center justify-center">
              <Monitor className="h-6 w-6 text-muted-foreground" />
            </div>
            <div className="text-sm font-medium">No devices found</div>
            <div className="text-xs text-muted-foreground max-w-xs text-center">
              Use the toolbar to discover devices on your local network.
            </div>
          </div>
        )}

        {showJaitNodes && <JaitNodesPanel gateway={topology?.gateway ?? null} meshNodes={topology?.meshNodes ?? []} devices={topology?.devices ?? []} loadError={topologyError} loading={topologyLoading} onRetry={() => { void fetchTopology() }} token={token} onClose={() => setShowJaitNodes(false)} />}

        {/* Node detail sidebar */}
        <NodeDetail node={selectedNode} resources={topology?.resources ?? []} onSelect={setSelectedNode}
          expanded={sandboxesExpanded} onToggleGroup={() => setSandboxesExpanded(value => !value)}
          onClose={() => setSelectedNode(null)} onDeploy={(ip) => setDeployIp(ip)} />

        {/* Deploy view (overlays sidebar area) */}
        <div className={cn(
          'absolute top-0 right-0 h-full w-80 border-l bg-background transition-transform duration-200 ease-in-out z-30',
          deployIp ? 'translate-x-0' : 'translate-x-full'
        )}>
          <DeployView ip={deployIp} token={token} sessionId={sessionId} onClose={() => setDeployIp(null)} />
        </div>
      </div>
    </div>
  )
}
