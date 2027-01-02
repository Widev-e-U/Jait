import { useEffect, useId, useRef, useState } from 'react'
import { Check, ChevronsUpDown, Search } from 'lucide-react'
import { guideTarget } from '@/components/app-shell/guide-targets'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover'
import { nodeAddress, nodeType, type NodeAccess, type TopologyNode } from '@/lib/network-topology'
import { cn } from '@/lib/utils'
import { NodeGlyph } from './network-graph'

interface ResourcePickerProps {
  nodes: Map<string, TopologyNode>
  access: Map<string, NodeAccess>
  selected?: string
  onSelect: (id: string) => void
}

export function ResourcePicker({ nodes, access, selected, onSelect }: ResourcePickerProps) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [active, setActive] = useState(0)
  const listId = useId()
  const input = useRef<HTMLInputElement>(null)
  const current = selected ? nodes.get(selected) : undefined
  const term = query.trim().toLowerCase()
  const results = Array.from(nodes.values()).filter(node => {
    const state = access.get(node.id)!
    return [node.name, nodeAddress(node), nodeType(node), state.label, state.detail]
      .some(value => value?.toLowerCase().includes(term))
  })
  const index = Math.min(active, results.length - 1)
  const activeId = open && index >= 0 ? `${listId}-${index}` : undefined
  // A fast reopen can reuse the exiting Radix content before it unmounts.
  useEffect(() => {
    if (open) input.current?.focus({ preventScroll: true })
  }, [open])
  useEffect(() => {
    if (activeId) document.getElementById(activeId)?.scrollIntoView({ block: 'nearest' })
  }, [activeId])
  function choose(node: TopologyNode) {
    onSelect(node.id)
    setOpen(false)
  }
  return <Popover open={open} onOpenChange={next => {
    setOpen(next)
    if (next) {
      setQuery('')
      setActive(current ? Array.from(nodes.keys()).indexOf(current.id) : 0)
    }
  }}>
    <PopoverTrigger asChild>
      <Button {...guideTarget('network', 'resource')} variant="outline" size="panel" disabled={!nodes.size}
        className="network-inspect min-w-0 max-w-48 justify-between gap-2" aria-label="Inspect resource">
        <span className="truncate">{current?.name || <>Inspect<span className="network-label-tail"> resource</span></>}</span><ChevronsUpDown aria-hidden="true" />
      </Button>
    </PopoverTrigger>
    <PopoverContent align="start" collisionPadding={8} sideOffset={6} aria-label="Inspect resource"
      className="flex max-h-[min(26rem,var(--radix-popover-content-available-height))] w-[min(23rem,calc(100vw-1rem))] flex-col overflow-hidden rounded-xl p-0 shadow-lg"
      onOpenAutoFocus={event => { event.preventDefault(); input.current?.focus() }}
      onCloseAutoFocus={event => { if (input.current?.isConnected) event.preventDefault() }}>
      <div className="flex shrink-0 items-center gap-2 border-b px-3">
        <Search aria-hidden="true" className="size-icon-md shrink-0 text-muted-foreground" />
        <Input ref={input} role="combobox" aria-label="Find a resource" autoComplete="off" aria-controls={listId}
          aria-expanded={open} aria-activedescendant={activeId} aria-autocomplete="list"
          placeholder="Search name, address or access" value={query} onChange={event => { setQuery(event.target.value); setActive(0) }}
          className="h-11 min-w-0 border-0 bg-transparent px-0 shadow-none focus-visible:ring-0 focus-visible:ring-offset-0"
          onKeyDown={event => {
            if (event.nativeEvent.isComposing || !results.length) return
            if (event.key === 'Enter') {
              event.preventDefault()
              choose(results[index]!)
            } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
              event.preventDefault()
              setActive((index + (event.key === 'ArrowDown' ? 1 : -1) + results.length) % results.length)
            }
          }} />
        <span className="text-xs tabular-nums text-muted-foreground">{results.length}</span>
      </div>
      <div id={listId} role="listbox" aria-label="Network resources" className="min-h-0 overflow-y-auto overscroll-contain p-1">
        {results.map((node, i) => <div key={node.id} id={`${listId}-${i}`} role="option"
          aria-selected={node.id === selected} onClick={() => choose(node)}
          onPointerMove={event => { if (event.pointerType === 'mouse') setActive(i) }}
          className={cn('flex min-h-11 cursor-pointer items-center gap-2.5 rounded-lg px-2.5 py-2',
            index === i && 'bg-accent text-accent-foreground')}>
          <NodeGlyph node={node} decorative />
          <div className="min-w-0 flex-1">
            <div className="text-sm font-medium leading-5 [overflow-wrap:anywhere]">{node.name}</div>
            <div className="truncate text-xs text-muted-foreground">{nodeAddress(node)} · {access.get(node.id)!.label}</div>
          </div>
          {node.id === selected && <Check aria-hidden="true" className="size-icon-md shrink-0 text-primary" />}
        </div>)}
      </div>
      {!results.length && <div role="status" className="px-3 pb-4 pt-2 text-center text-sm text-muted-foreground">No matching resources</div>}
    </PopoverContent>
  </Popover>
}
