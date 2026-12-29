import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import ForceGraph2D, { type ForceGraphMethods } from 'react-force-graph-2d'
import type {
  CodeGraphEdge,
  CodeGraphIndex,
  CodeGraphNode,
  CodeGraphQueryResult,
  CodeGraphSnapshot,
} from '@jait/shared'
import { AlertCircle, Braces, DatabaseZap, GitBranch, Loader2, Minus, MoreHorizontal, Plus, RefreshCw, Search, X } from 'lucide-react'
import { Button } from '@/components/ui/button'
import { DropdownMenu, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator, DropdownMenuTrigger } from '@/components/ui/dropdown-menu'
import { Input } from '@/components/ui/input'
import { LoadingState } from '@/components/ui/loading-state'
import { Textarea } from '@/components/ui/textarea'
import { apiFetch } from '@/lib/api-fetch'
import { getApiUrl } from '@/lib/gateway-url'
import { GraphActivity, shouldRefreshGraph } from './graph-activity'
import type { ArchitectureViewControls } from './architecture-workspace'

interface GraphNode extends CodeGraphNode {
  x?: number
  y?: number
  vx?: number
  vy?: number
}

interface GraphLink {
  id: string
  source: string | GraphNode
  target: string | GraphNode
  data: CodeGraphEdge
}

interface CodeGraphPanelProps {
  controls: ArchitectureViewControls
  fullscreen: boolean
  onQuery: () => void
  queryBack: ReactNode
  projectRoot?: string | null
  mode: 'graph' | 'query'
  theme?: 'dark' | 'light'
}

const NODE_COLORS: Record<string, string> = {
  class: '#8b5cf6',
  function: '#3b82f6',
  method: '#06b6d4',
  module: '#f59e0b',
  file: '#64748b',
  interface: '#ec4899',
  variable: '#22c55e',
  unknown: '#94a3b8',
}

function nodeColor(node: CodeGraphNode): string {
  return NODE_COLORS[node.type.toLowerCase()] ?? '#64748b'
}

async function readJson<T>(response: Response): Promise<T> {
  const data = await response.json().catch(() => ({})) as T & { error?: string }
  if (!response.ok) throw new Error(data.error || `Request failed (${response.status})`)
  return data
}

const QUERY_MODES: Record<CodeGraphQueryResult['mode'], string> = {
  structural: 'Structural',
  hybrid: 'Hybrid',
  global: 'Global',
}

export function CodeGraphPanel({ controls, fullscreen, onQuery, queryBack, projectRoot, mode, theme = 'dark' }: CodeGraphPanelProps) {
  const containerRef = useRef<HTMLDivElement>(null)
  const filterInput = useRef<HTMLInputElement>(null)
  const queryInput = useRef<HTMLTextAreaElement>(null)
  const previousMode = useRef(mode)
  const previousFullscreen = useRef(fullscreen)
  const fitAfterFullscreen = useRef(false)
  const graphRef = useRef<ForceGraphMethods<GraphNode, GraphLink> | undefined>(undefined)
  const [dimensions, setDimensions] = useState({ width: 0, height: 0 })
  const [index, setIndex] = useState<CodeGraphIndex | null>(null)
  const [snapshot, setSnapshot] = useState<CodeGraphSnapshot | null>(null)
  const [selectedNode, setSelectedNode] = useState<CodeGraphNode | null>(null)
  const [filter, setFilter] = useState('')
  const [query, setQuery] = useState('')
  const [queryMode, setQueryMode] = useState<CodeGraphQueryResult['mode']>('hybrid')
  const [queryResult, setQueryResult] = useState<CodeGraphQueryResult | null>(null)
  const [autoRefresh, setAutoRefresh] = useState(false)
  const [loading, setLoading] = useState(false)
  const [checking, setChecking] = useState(Boolean(projectRoot))
  const [querying, setQuerying] = useState(false)
  const [preparing, setPreparing] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    const element = containerRef.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) => {
      if (!entry) return
      setDimensions({ width: entry.contentRect.width, height: entry.contentRect.height })
    })
    observer.observe(element)
    return () => observer.disconnect()
  }, [mode, snapshot])

  useEffect(() => {
    if (fullscreen !== previousFullscreen.current) {
      previousFullscreen.current = fullscreen
      fitAfterFullscreen.current = Boolean(graphRef.current)
    }
    const container = containerRef.current
    if (!fitAfterFullscreen.current || !container || !graphRef.current) return
    // Wait for the resize observer to send the new viewport dimensions to the canvas.
    if (Math.round(dimensions.width) !== container.clientWidth || Math.round(dimensions.height) !== container.clientHeight) return

    const frame = window.requestAnimationFrame(() => {
      fitAfterFullscreen.current = false
      graphRef.current?.zoomToFit(0, 52)
    })
    return () => window.cancelAnimationFrame(frame)
  }, [dimensions, fullscreen])

  useEffect(() => {
    if (previousMode.current === mode) return
    previousMode.current = mode
    if (mode === 'query') queryInput.current?.focus()
    else filterInput.current?.focus()
  }, [mode])

  const loadStatus = useCallback(async (signal?: AbortSignal) => {
    if (!projectRoot) return
    const params = new URLSearchParams({ projectRoot })
    const response = await apiFetch(`${getApiUrl()}/api/code-graph?${params}`, { signal })
    const data = await readJson<{ index: CodeGraphIndex }>(response)
    if (signal?.aborted) return
    setIndex(data.index)
    return data.index
  }, [projectRoot])

  const loadSnapshot = useCallback(async () => {
    if (!projectRoot) return
    const params = new URLSearchParams({ projectRoot, maxNodes: '2500' })
    const response = await apiFetch(`${getApiUrl()}/api/code-graph/snapshot?${params}`)
    const data = await readJson<{ snapshot: CodeGraphSnapshot }>(response)
    setSnapshot(data.snapshot)
    setQueryResult(null)
    setSelectedNode(null)
  }, [projectRoot])

  useEffect(() => {
    setIndex(null)
    setSnapshot(null)
    setQueryResult(null)
    setSelectedNode(null)
    setError(null)
    if (!projectRoot) return
    setChecking(true)
    void loadStatus()
      .then((nextIndex) => nextIndex?.status === 'ready' ? loadSnapshot() : undefined)
      .catch((loadError) => setError(loadError instanceof Error ? loadError.message : 'Failed to load code graph'))
      .finally(() => setChecking(false))
  }, [loadSnapshot, loadStatus, projectRoot])

  const handleIndex = useCallback(async () => {
    if (!projectRoot) return
    setLoading(true)
    setError(null)
    try {
      const response = await apiFetch(`${getApiUrl()}/api/code-graph/index`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ projectRoot }),
      })
      const data = await readJson<{ index: CodeGraphIndex }>(response)
      setIndex(data.index)
      await loadSnapshot()
      await loadStatus()
    } catch (indexError) {
      setAutoRefresh(false)
      setError(indexError instanceof Error ? indexError.message : 'Failed to index project')
      await loadStatus().catch(() => undefined)
    } finally {
      setLoading(false)
    }
  }, [loadSnapshot, loadStatus, projectRoot])

  const canMonitor = Boolean(index?.toolUsage)
  useEffect(() => {
    if (!projectRoot || loading || checking || preparing || querying || !canMonitor) return
    const controller = new AbortController()
    let timer: number
    const check = async () => {
      try {
        if (document.visibilityState === 'hidden') return
        const next = await loadStatus(controller.signal)
        if (!next || controller.signal.aborted) return
        if (shouldRefreshGraph(next, autoRefresh)) {
          await handleIndex()
        } else if (next.status === 'ready' && next.graphVersion !== snapshot?.index.graphVersion) {
          await loadSnapshot()
        } else if (next.status === 'error') {
          setAutoRefresh(false)
        }
      } catch (reason) {
        if (controller.signal.aborted) return
        setAutoRefresh(false)
        setError(reason instanceof Error ? reason.message : 'Failed to check graph status')
      } finally {
        if (!controller.signal.aborted) timer = window.setTimeout(check, 30_000)
      }
    }
    timer = window.setTimeout(check, 30_000)
    return () => {
      controller.abort()
      window.clearTimeout(timer)
    }
  }, [autoRefresh, canMonitor, checking, handleIndex, loadSnapshot, loadStatus, loading, preparing, projectRoot, querying, snapshot?.index.graphVersion])

  const handlePrepareGraphRag = useCallback(async () => {
    if (!projectRoot) return
    setPreparing(true)
    setError(null)
    try {
      const response = await apiFetch(`${getApiUrl()}/api/code-graph/graphrag/prepare`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ projectRoot }),
      })
      const data = await readJson<{ index: CodeGraphIndex }>(response)
      setIndex(data.index)
      await loadStatus()
    } catch (prepareError) {
      setError(prepareError instanceof Error ? prepareError.message : 'Failed to prepare GraphRAG data')
      await loadStatus().catch(() => undefined)
    } finally {
      setPreparing(false)
    }
  }, [loadStatus, projectRoot])

  const handleQuery = useCallback(async () => {
    if (!projectRoot || !query.trim()) return
    setQuerying(true)
    setError(null)
    try {
      const response = await apiFetch(`${getApiUrl()}/api/code-graph/query`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ projectRoot, query: query.trim(), mode: queryMode, maxNodes: 160, maxDepth: 3 }),
      })
      const data = await readJson<{ result: CodeGraphQueryResult }>(response)
      setQueryResult(data.result)
    } catch (queryError) {
      setError(queryError instanceof Error ? queryError.message : 'Graph query failed')
    } finally {
      setQuerying(false)
    }
  }, [projectRoot, query, queryMode])

  const graphData = useMemo(() => {
    const source = queryResult ?? snapshot
    if (!source) return { nodes: [] as GraphNode[], links: [] as GraphLink[] }
    const normalized = filter.trim().toLowerCase()
    const nodes = source.nodes
      .filter((node) => !normalized || [node.label, node.type, node.sourceFile].some((value) => value?.toLowerCase().includes(normalized)))
      .map((node) => ({ ...node }))
    const ids = new Set(nodes.map((node) => node.id))
    const links = source.edges
      .filter((edge) => ids.has(edge.source) && ids.has(edge.target))
      .map((edge) => ({ id: edge.id, source: edge.source, target: edge.target, data: edge }))
    return { nodes, links }
  }, [filter, queryResult, snapshot])

  const drawNode = useCallback((node: GraphNode, context: CanvasRenderingContext2D, globalScale: number) => {
    const radius = Math.max(3.5, Math.min(10, 3.5 + Math.log2(node.degree + 1)))
    context.beginPath()
    context.arc(node.x ?? 0, node.y ?? 0, radius, 0, Math.PI * 2)
    context.fillStyle = nodeColor(node)
    context.fill()
    if (selectedNode?.id === node.id) {
      context.strokeStyle = theme === 'dark' ? '#f8fafc' : '#0f172a'
      context.lineWidth = 1.5 / globalScale
      context.stroke()
    }
    if (globalScale > 1.7 || selectedNode?.id === node.id) {
      const fontSize = 11 / globalScale
      context.font = `${fontSize}px ui-sans-serif, system-ui`
      context.fillStyle = theme === 'dark' ? '#e2e8f0' : '#1e293b'
      context.textAlign = 'center'
      context.textBaseline = 'top'
      context.fillText(node.label, node.x ?? 0, (node.y ?? 0) + radius + 2 / globalScale)
    }
  }, [selectedNode, theme])

  if (!projectRoot) {
    return <div className="grid min-h-0 flex-1 place-content-center px-6 text-center text-sm text-muted-foreground">Open a project to see its code graph.</div>
  }

  function adjustZoom(factor: number) {
    const graph = graphRef.current
    if (graph) graph.zoom(graph.zoom() * factor)
  }

  const graphReady = index?.status === 'ready'
  const graphBuilding = index?.status === 'building' || loading
  const visibleNode = selectedNode && graphData.nodes.some((node) => node.id === selectedNode.id) ? selectedNode : null
  const actionMenu = controls.actionsContainer && createPortal(
    mode === 'query' ? queryBack : (
      <DropdownMenu>
        <DropdownMenuTrigger asChild>
          <Button size="panel-icon" variant="ghost" title="Code graph options" aria-label="Code graph options">
            <MoreHorizontal aria-hidden="true" />
          </Button>
        </DropdownMenuTrigger>
        <DropdownMenuContent align="end" portalContainer={controls.menuContainer}>
          <DropdownMenuItem disabled={!graphReady} onSelect={onQuery} className="gap-2">
            <Braces aria-hidden="true" className="size-icon-md" />
            Query code graph
          </DropdownMenuItem>
          <DropdownMenuSeparator />
          <DropdownMenuItem disabled={graphBuilding || checking} onSelect={() => void handleIndex()} className="gap-2">
            <RefreshCw aria-hidden="true" className="size-icon-md" />
            {graphReady ? 'Refresh code index' : 'Build code index'}
          </DropdownMenuItem>
          <DropdownMenuItem disabled={!graphReady || preparing} onSelect={() => void handlePrepareGraphRag()} className="gap-2">
            <DatabaseZap aria-hidden="true" className="size-icon-md" />
            {index?.graphRagStatus === 'prepared' ? 'Rebuild GraphRAG' : 'Prepare GraphRAG'}
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    ),
    controls.actionsContainer,
  )
  const activity = index && (
    <GraphActivity index={index} enabled={autoRefresh} onChange={(enabled) => {
      setAutoRefresh(enabled)
      if (!checking && !graphBuilding && !preparing && !querying && shouldRefreshGraph(index, enabled)) {
        void handleIndex()
      }
    }} />
  )
  const errorMessage = error && (
    <div role="alert" className="flex shrink-0 items-center gap-2 border-b border-destructive/30 bg-destructive/10 px-3 text-xs text-destructive">
      <AlertCircle aria-hidden="true" className="size-icon-sm shrink-0" />
      <span className="min-w-0 flex-1 break-words py-2">{error}</span>
      <Button size="panel-icon" variant="ghost" onClick={() => setError(null)} aria-label="Dismiss error"><X aria-hidden="true" /></Button>
    </div>
  )

  if (mode === 'query') {
    return (
      <div className="flex min-h-0 flex-1 flex-col">
        {actionMenu}
        {errorMessage}
        {activity}
        <div className="min-h-0 flex-1 overflow-auto p-4 sm:p-6">
          <div className="mx-auto max-w-3xl">
            <h2 className="mb-3 text-sm font-medium">Query code graph</h2>
            <form className="rounded-xl border border-border bg-background p-2 focus-within:ring-1 focus-within:ring-ring" onSubmit={(event) => {
              event.preventDefault()
              if (!querying && graphReady) void handleQuery()
            }}>
              <Textarea
                ref={queryInput}
                value={query}
                onChange={(event) => setQuery(event.target.value)}
                onKeyDown={(event) => {
                  if ((event.metaKey || event.ctrlKey) && event.key === 'Enter' && !querying && graphReady) {
                    event.preventDefault()
                    void handleQuery()
                  }
                }}
                placeholder="Trace a request from the API route to storage…"
                aria-label="Graph query"
                className="min-h-16 resize-y border-none shadow-none focus-visible:ring-0"
              />
              <div className="mt-1 flex items-center justify-between gap-2">
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button type="button" size="panel" variant="ghost" aria-label={`Query mode, ${QUERY_MODES[queryMode]}`} title="Query mode">
                      <Braces aria-hidden="true" className="text-muted-foreground" />
                      {QUERY_MODES[queryMode]}
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start" portalContainer={controls.menuContainer}>
                    <DropdownMenuLabel>Query mode</DropdownMenuLabel>
                    <DropdownMenuRadioGroup value={queryMode} onValueChange={(value) => setQueryMode(value as CodeGraphQueryResult['mode'])}>
                      {Object.entries(QUERY_MODES).map(([value, label]) => (
                        <DropdownMenuRadioItem key={value} value={value}>{label}</DropdownMenuRadioItem>
                      ))}
                    </DropdownMenuRadioGroup>
                  </DropdownMenuContent>
                </DropdownMenu>
                <Button type="submit" size="panel" disabled={querying || !query.trim() || !graphReady}>
                  {querying && <Loader2 aria-hidden="true" className="animate-spin" />}
                  {querying ? 'Querying…' : 'Run query'}
                </Button>
              </div>
            </form>
            {queryMode === 'global' && index?.graphRagStatus !== 'prepared' && (
              <Button size="panel" variant="ghost" disabled={preparing} onClick={() => void handlePrepareGraphRag()} className="mt-2">
                {preparing ? <Loader2 aria-hidden="true" className="animate-spin" /> : <DatabaseZap aria-hidden="true" />}
                {preparing ? 'Preparing GraphRAG…' : 'Prepare GraphRAG for global queries'}
              </Button>
            )}
            {queryResult && (
              <section className="mt-5 space-y-3 border-t border-border pt-4" aria-label="Query result">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <h3 className="text-sm font-medium">Retrieved context</h3>
                  <span className="text-xs text-muted-foreground">{queryResult.nodes.length} nodes · {queryResult.edges.length} relationships</span>
                </div>
                <pre className="whitespace-pre-wrap break-words font-mono text-xs leading-5 text-muted-foreground">{queryResult.context}</pre>
                {queryResult.nodes.length > 0 && (
                  <details className="border-t pt-3 text-xs text-muted-foreground">
                    <summary className="cursor-pointer text-foreground">Top symbols</summary>
                    <ul className="mt-2 space-y-1">
                      {queryResult.nodes.slice(0, 12).map((node) => (
                        <li key={node.id} className="break-words" title={node.sourceFile}>{node.label} · {node.type}</li>
                      ))}
                    </ul>
                  </details>
                )}
              </section>
            )}
          </div>
        </div>
      </div>
    )
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {actionMenu}
      {errorMessage}
      {activity}
      {preparing && <LoadingState label="Preparing GraphRAG…" variant="inline" className="border-b px-3 py-1 text-xs" />}
      <div ref={containerRef} className="relative min-h-0 min-w-0 flex-1 overflow-hidden bg-background">
        {snapshot && graphData.nodes.length > 0 && dimensions.width > 0 && dimensions.height > 0 ? (
          <ForceGraph2D
            ref={graphRef}
            width={dimensions.width}
            height={dimensions.height}
            graphData={graphData}
            nodeId="id"
            nodeCanvasObject={drawNode}
            nodePointerAreaPaint={(node: GraphNode, color, context) => {
              context.beginPath()
              context.arc(node.x ?? 0, node.y ?? 0, 9, 0, Math.PI * 2)
              context.fillStyle = color
              context.fill()
            }}
            linkColor={(link: GraphLink) => link.data.confidence === 'EXTRACTED' ? '#64748b' : '#475569'}
            linkWidth={(link: GraphLink) => link.data.confidence === 'EXTRACTED' ? 1.2 : 0.65}
            linkDirectionalArrowLength={2.5}
            linkDirectionalArrowRelPos={1}
            onNodeClick={(node: GraphNode) => setSelectedNode(node)}
            onEngineStop={() => graphRef.current?.zoomToFit(0, 52)}
            cooldownTicks={100}
            d3VelocityDecay={0.3}
            minZoom={0.3}
            maxZoom={12}
            enableNodeDrag
            enableZoomInteraction
            enablePanInteraction
            backgroundColor="transparent"
          />
        ) : checking || graphBuilding ? (
          <LoadingState label={graphBuilding ? 'Building the code index…' : 'Loading code graph…'} className="h-full" />
        ) : snapshot ? (
          <p className="grid h-full place-content-center px-6 text-center text-sm text-muted-foreground">
            {filter ? 'No symbols match the filter.' : queryResult ? 'No symbols match the query.' : 'The code index contains no symbols.'}
          </p>
        ) : (
          <div className="flex h-full flex-col items-center justify-center gap-3 overflow-auto px-6 text-center">
            <GitBranch aria-hidden="true" className="size-6 text-muted-foreground" />
            <div className="max-w-xs space-y-1">
              <h2 className="text-sm font-medium">{error ? 'Couldn’t load the code graph' : 'No code graph yet'}</h2>
              <p className="text-xs text-muted-foreground">Index the project to explore its symbols and how they connect.</p>
            </div>
            <Button size="panel" onClick={() => void handleIndex()}>
              <GitBranch aria-hidden="true" />
              {error || index?.status === 'error' ? 'Retry indexing' : 'Build code index'}
            </Button>
          </div>
        )}
        {snapshot && (
          <>
            <div className="absolute inset-x-2 top-2 flex w-auto max-w-xs flex-col items-start gap-1.5">
              <div className="relative w-full">
                <Search aria-hidden="true" className="pointer-events-none absolute left-2.5 top-1/2 size-icon-md -translate-y-1/2 text-muted-foreground" />
                <Input ref={filterInput} value={filter} onChange={(event) => setFilter(event.target.value)} placeholder="Filter symbols, files, types…" aria-label="Filter code graph" className="h-11 bg-background pl-8 [@media(pointer:fine)]:h-8 [@media(pointer:fine)]:text-sm" />
              </div>
              {queryResult && (
                <Button size="panel" variant="outline" className="bg-background" onClick={() => setQueryResult(null)}>
                  <X aria-hidden="true" />
                  Clear query filter
                </Button>
              )}
            </div>
            {graphData.nodes.length > 0 && (
              <div className="absolute bottom-2 right-2 flex items-center rounded-lg border bg-background p-0.5 text-muted-foreground" role="group" aria-label="Graph zoom">
                <Button size="panel-icon" variant="ghost" aria-label="Zoom out" title="Zoom out" onClick={() => adjustZoom(0.8)}><Minus aria-hidden="true" /></Button>
                <Button size="panel" variant="ghost" aria-label="Fit graph to view" title="Fit graph to view" onClick={() => graphRef.current?.zoomToFit(0, 52)}>
                  Fit
                </Button>
                <Button size="panel-icon" variant="ghost" aria-label="Zoom in" title="Zoom in" onClick={() => adjustZoom(1.25)}><Plus aria-hidden="true" /></Button>
              </div>
            )}
          </>
        )}
        {snapshot?.truncated && !queryResult && (
          <p className="absolute bottom-2 left-2 max-w-[calc(100%-10rem)] rounded-md border bg-background px-2 py-1 text-2xs text-muted-foreground">
            Showing the 2,500 most connected nodes.
          </p>
        )}
        {visibleNode && (
          <div className="absolute bottom-14 right-2 max-h-[45%] w-[min(17rem,calc(100%-1rem))] overflow-auto rounded-lg border bg-background p-3 shadow-sm">
            <div className="flex items-center gap-2">
              <span className="size-2.5 shrink-0 rounded-full" style={{ backgroundColor: nodeColor(visibleNode) }} aria-hidden="true" />
              <div className="min-w-0 flex-1">
                <p className="break-words text-sm font-medium">{visibleNode.label}</p>
                <p className="text-xs text-muted-foreground">{visibleNode.type} · {visibleNode.degree} connections</p>
              </div>
              <Button size="panel-icon" variant="ghost" onClick={() => setSelectedNode(null)} aria-label="Close symbol details"><X aria-hidden="true" /></Button>
            </div>
            {visibleNode.sourceFile && (
              <p className="mt-2 break-all rounded-md bg-muted/40 p-2 font-mono text-xs">
                {visibleNode.sourceFile}{visibleNode.line ? `:${visibleNode.line}` : ''}
              </p>
            )}
            {(visibleNode.community || visibleNode.fileType) && (
              <dl className="mt-3 grid grid-cols-2 gap-2 border-t pt-2 text-xs">
                {visibleNode.community && <div><dt className="text-muted-foreground">Community</dt><dd>{visibleNode.community}</dd></div>}
                {visibleNode.fileType && <div><dt className="text-muted-foreground">File type</dt><dd>{visibleNode.fileType}</dd></div>}
              </dl>
            )}
          </div>
        )}
      </div>
    </div>
  )
}
