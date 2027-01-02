import { useLayoutEffect, useMemo, useRef, useState } from 'react'
import { Box, CheckCircle2, CircleDashed, Globe, KeyRound, Layers, Maximize, Minus, Monitor, Network, Plus, RotateCcw, Server, Smartphone, Unplug, Wifi } from 'lucide-react'
import docker from 'simple-icons/icons/docker.svg'
import homeassistant from 'simple-icons/icons/homeassistant.svg'
import nginx from 'simple-icons/icons/nginx.svg'
import postgresql from 'simple-icons/icons/postgresql.svg'
import redis from 'simple-icons/icons/redis.svg'
import { Button } from '@/components/ui/button'
import { TooltipHint } from '@/components/ui/tooltip'
import { networkLayout } from '@/lib/network-layout'
import { nodeAddress, type AccessKind, type NodeAccess, type TopologyNode } from '@/lib/network-topology'
import { cn } from '@/lib/utils'

const logos = { docker, homeassistant, nginx, postgresql, redis, jait: '/icon.svg' }
const tones = {
  local: 'text-primary',
  node: 'text-emerald-700 dark:text-emerald-400',
  ssh: 'text-cyan-700 dark:text-cyan-300',
  unverified: 'text-amber-700 dark:text-amber-400',
  offline: 'text-muted-foreground',
  resource: 'text-muted-foreground',
}
const badges = { local: Server, node: CheckCircle2, ssh: KeyRound, unverified: CircleDashed, offline: Unplug, resource: Box }
const legend: Array<[AccessKind, string]> = [
  ['node', 'Jait node'], ['ssh', 'Recent SSH'], ['unverified', 'Unverified'], ['offline', 'Offline'],
]

export function NodeGlyph({ node, decorative = false }: { node: TopologyNode; decorative?: boolean }) {
  if (node.type === 'resource' && node.kind === 'container') {
    return <img alt={decorative ? '' : `${node.icon} logo`} src={logos[node.icon] || docker}
      className={cn('size-5 shrink-0', node.icon !== 'jait' && 'dark:invert')} />
  }
  const Icon = node.type === 'gateway' ? Network
    : node.type === 'resource' ? Layers
    : node.type === 'mesh' ? Globe
    : node.type === 'host' && node.isRouter ? Wifi
    : node.platform === 'android' || node.platform === 'ios' ? Smartphone : Monitor
  return <Icon aria-hidden="true" className="size-5 shrink-0" />
}

export function AccessLabel({ access }: { access: NodeAccess }) {
  const Icon = badges[access.kind]
  return <span className={cn('inline-flex min-w-0 items-center gap-1.5 text-xs font-medium', tones[access.kind])}>
    <Icon className="size-icon-sm shrink-0" aria-hidden="true" /><span className="truncate">{access.label}</span>
  </span>
}

interface GraphProps {
  nodes: TopologyNode[]
  access: Map<string, NodeAccess>
  counts: ReadonlyMap<AccessKind, number>
  filter?: AccessKind
  onFilter: (kind: AccessKind) => void
  selected?: string
  onSelect: (id: string) => void
}

export function NetworkGraph({ nodes, access, counts, filter, onFilter, selected, onSelect }: GraphProps) {
  const viewport = useRef<HTMLDivElement>(null)
  const textUnit = useRef<HTMLSpanElement>(null)
  const drag = useRef<{ x: number; y: number } | null>(null)
  const [dimensions, setDimensions] = useState({ width: 0, height: 0, textScale: 1 })
  const [zoom, setZoom] = useState<number | 'fit' | null>(null)
  useLayoutEffect(() => {
    const element = viewport.current!
    const unit = textUnit.current!
    const observer = new ResizeObserver(() => {
      setDimensions({ width: element.clientWidth, height: element.clientHeight, textScale: Math.max(1, unit.offsetWidth / 16) })
    })
    observer.observe(element)
    observer.observe(unit)
    return () => observer.disconnect()
  }, [])

  const { width, height, textScale } = dimensions
  const narrowLegend = width < 290 * textScale
  const layout = useMemo(() => networkLayout(nodes, width, height, textScale), [nodes, width, height, textScale])
  const fit = Math.min(1, width / layout.width, height / layout.height)
  const scale = zoom === 'fit' ? fit : zoom ?? Math.max(0.9, fit)
  const minZoom = Math.min(0.35, fit)

  // Recenter only for a new selection or changed geometry. A fresh timestamp
  // or permission on a background refresh must preserve the user's pan.
  const focus = layout.positions.find(item => item.node.id === selected) ?? layout.positions[0]
  const focusX = focus ? (focus.x - layout.x + focus.width / 2) * scale - width / 2 : 0
  const focusY = focus ? (focus.y - layout.y + focus.height / 2) * scale - height / 2 : 0
  useLayoutEffect(() => {
    const element = viewport.current!
    element.scrollLeft = focusX
    element.scrollTop = focusY
  }, [focusX, focusY, selected])

  function resetZoom() {
    // At 100% a pan alone won't trigger the layout effect.
    if (scale === 1) viewport.current?.scrollTo(focusX, focusY)
    setZoom(1)
  }

  return <div className="flex min-h-0 min-w-0 flex-1 flex-col">
    <div className="relative min-h-0 flex-1">
      <span ref={textUnit} aria-hidden="true" className="invisible absolute size-4" />
      <div ref={viewport} role="group" aria-label="Network graph"
        className="absolute inset-0 flex cursor-grab select-none overflow-auto overscroll-contain active:cursor-grabbing"
        style={{ backgroundImage: 'radial-gradient(hsl(var(--muted-foreground) / 0.18) 1px, transparent 1px)', backgroundSize: '22px 22px' }}
        onPointerDown={event => {
          if (event.pointerType !== 'mouse' || event.button !== 0 || (event.target as Element).closest('button')) return
          const el = event.currentTarget
          el.setPointerCapture(event.pointerId)
          drag.current = { x: event.clientX + el.scrollLeft, y: event.clientY + el.scrollTop }
        }}
        onPointerMove={event => {
          if (!drag.current) return
          event.currentTarget.scrollLeft = drag.current.x - event.clientX
          event.currentTarget.scrollTop = drag.current.y - event.clientY
        }}
        onLostPointerCapture={() => { drag.current = null }}>
        {/* Centering needs the new scroll bounds immediately, even under reduced motion. */}
        {width > 0 && <div className="relative m-auto shrink-0 overflow-hidden transition-none"
          style={{ width: layout.width * scale, height: layout.height * scale }}>
          <div className="absolute origin-top-left transition-none" style={{ width: layout.width, height: layout.height, transform: `scale(${scale})` }}>
            <svg className="pointer-events-none absolute inset-0 size-full" aria-hidden="true"
              viewBox={`${layout.x} ${layout.y} ${layout.width} ${layout.height}`} fill="none">
              {layout.links.map(link => {
                const kind = access.get(link.to)!.kind
                const dim = kind === 'offline' || kind === 'unverified'
                const active = selected === link.to || selected === link.from
                return <path key={link.to} d={link.path} stroke="currentColor" strokeLinecap="round"
                  className={tones[kind]} data-access={kind} strokeWidth={active ? 2.8 : 1.8}
                  opacity={active ? 1 : kind === 'resource' ? 0.45 : 0.78} strokeDasharray={dim ? '5 6' : undefined} />
              })}
            </svg>
            {layout.positions.map(({ node, x, y, width: w, height: h }) => {
              const state = access.get(node.id)!
              const gateway = node.type === 'gateway'
              return <button type="button" key={node.id} aria-pressed={selected === node.id}
                aria-label={`${node.name} · ${state.label}`} data-access={state.kind}
                style={{ left: x - layout.x, top: y - layout.y, width: w, height: h }}
                onClick={() => onSelect(node.id)}
                className={cn('absolute flex cursor-pointer items-center gap-3 rounded-xl border bg-card px-3 text-left shadow-sm transition-colors hover:border-primary focus-visible:z-10 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-offset-2 focus-visible:ring-offset-background',
                  textScale > 1.3 && 'px-[10px]',
                  gateway && 'border-primary/60 ring-4 ring-primary/10',
                  selected === node.id && 'border-primary ring-2 ring-primary/35')}>
                <span className={cn('flex size-9 shrink-0 items-center justify-center rounded-lg bg-muted text-foreground',
                  textScale > 1.3 && w < 205 * textScale && 'hidden',
                  gateway && 'bg-primary text-primary-foreground',
                  state.kind === 'node' && 'bg-emerald-500/10 text-emerald-700 dark:text-emerald-400',
                  state.kind === 'ssh' && 'bg-cyan-500/10 text-cyan-700 dark:text-cyan-300',
                  state.kind === 'offline' && 'text-muted-foreground')}>
                  <NodeGlyph node={node} decorative />
                </span>
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="truncate text-sm font-semibold">{node.name}</span>
                  <span className="truncate text-xs text-muted-foreground">{nodeAddress(node)}</span>
                  <AccessLabel access={state} />
                </span>
              </button>
            })}
          </div>
        </div>}
      </div>
    </div>
    {filter && !counts.get(filter) && <span role="status" className="py-1 text-center text-xs text-muted-foreground">
      No matching machines
    </span>}
    <div className="flex max-h-[36%] shrink-0 flex-wrap items-center justify-between gap-x-3 gap-y-1 overflow-y-auto border-t bg-background px-2 py-1.5">
      <div role="group" aria-label="Access legend" className={cn('flex flex-wrap gap-1',
        width < 510 * textScale && 'grid w-full grid-cols-2')}>
        {legend.map(([kind, label]) => {
          const Icon = badges[kind]
          const count = counts.get(kind) ?? 0
          const active = filter === kind
          return <TooltipHint key={kind} content={active ? 'Show all resources' : `Filter by ${label}`}>
            <Button type="button" size="panel" variant={active ? 'selected' : 'ghost'}
              aria-label={`${label}: ${count}`} aria-pressed={active} disabled={!count && !active}
              onClick={() => onFilter(kind)}
              className={cn('min-w-0 border border-transparent text-muted-foreground [&_svg]:size-icon-sm',
                !narrowLegend && 'justify-start', active && 'border-primary/50 text-foreground')}>
              <Icon className={tones[kind]} aria-hidden="true" />
              {!narrowLegend && <span className="truncate">{label}</span>}
              <span className={cn('rounded bg-muted px-1.5 tabular-nums text-foreground',
                !narrowLegend && 'ml-auto', active && 'bg-primary text-primary-foreground')}>{count}</span>
            </Button>
          </TooltipHint>
        })}
      </div>
      <div className="network-zoom ml-auto flex max-w-full flex-wrap items-center justify-end gap-0.5">
        <TooltipHint content="Zoom out"><Button size="panel-icon" variant="ghost" aria-label="Zoom out"
          disabled={scale <= minZoom} onClick={() => setZoom(Math.max(minZoom, scale / 1.2))}><Minus /></Button></TooltipHint>
        <span aria-label="Zoom level" className="min-w-[5ch] text-center text-xs tabular-nums">
          {Math.round(scale * 100)}%
        </span>
        <TooltipHint content="Zoom in"><Button size="panel-icon" variant="ghost" aria-label="Zoom in"
          disabled={scale >= 2.5} onClick={() => setZoom(Math.min(2.5, scale * 1.2))}><Plus /></Button></TooltipHint>
        <TooltipHint content="Reset zoom to 100%"><Button size="panel" variant="ghost" aria-label="Reset zoom"
          onClick={resetZoom}><RotateCcw />Reset</Button></TooltipHint>
        <TooltipHint content="Fit graph"><Button size="panel-icon" variant="ghost" aria-label="Fit graph"
          onClick={() => setZoom('fit')}><Maximize /></Button></TooltipHint>
      </div>
    </div>
  </div>
}
