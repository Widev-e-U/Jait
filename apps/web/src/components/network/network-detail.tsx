import { useState } from 'react'
import { ChevronRight, ExternalLink, Rocket, X } from 'lucide-react'
import type { NetworkResource } from '@jait/shared'
import { Button } from '@/components/ui/button'
import { Input } from '@/components/ui/input'
import { nodeType, type NodeAccess, type TopologyNode } from '@/lib/network-topology'
import { AccessLabel, NodeGlyph } from './network-graph'

interface DetailProps {
  node: TopologyNode
  access: NodeAccess
  parent?: TopologyNode
  members?: NetworkResource[]
  expanded: boolean
  onToggleGroup: () => void
  onSelect: (id: string) => void
  onClose: () => void
  onDeploy: (ip: string) => void
}

function date(value?: string) {
  return value && Number.isFinite(Date.parse(value)) ? new Date(value).toLocaleString() : undefined
}

function Fact({ label, value }: { label: string; value?: string | null }) {
  if (!value) return null
  return <div className="flex items-baseline justify-between gap-3 text-xs">
    <dt className="shrink-0 text-muted-foreground">{label}</dt>
    <dd className="min-w-0 text-right [overflow-wrap:anywhere]">{value}</dd>
  </div>
}

export function NetworkDetail({ node, access, parent, members, expanded, onToggleGroup, onSelect, onClose, onDeploy }: DetailProps) {
  const [query, setQuery] = useState('')
  const resource = node.type === 'resource'
  const sandbox = resource && node.category === 'sandbox'
  const matches = members?.filter(item => item.name.toLowerCase().includes(query.trim().toLowerCase()))
  return <aside aria-label="Node details"
    className="absolute inset-y-0 right-0 z-10 flex w-full max-w-full flex-col border-l bg-background sm:w-80 lg:static lg:shrink-0">
    <div className="flex shrink-0 items-start gap-3 border-b px-4 py-3">
      <NodeGlyph node={node} />
      <div className="max-h-[25dvh] min-w-0 flex-1 overflow-y-auto">
        <h2 className="text-sm font-semibold [overflow-wrap:anywhere]">{node.name}</h2>
        <p className="text-xs text-muted-foreground">{nodeType(node)}</p>
      </div>
      <Button variant="ghost" size="panel-icon" className="shrink-0" onClick={onClose} aria-label="Close node details"><X /></Button>
    </div>
    <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-4">
      <div className="space-y-1">
        <AccessLabel access={access} />
        <p className="text-sm leading-5 text-muted-foreground [overflow-wrap:anywhere]">{access.detail}</p>
      </div>
      {parent && <Button variant="outline" className="w-full justify-between text-xs" onClick={() => onSelect(parent.id)}>
        <span className="truncate">{parent.type === 'resource' ? 'Group' : 'Host'} · {parent.name}</span><ChevronRight />
      </Button>}
      <dl className="space-y-3 border-t pt-4">
        {resource ? <>
          <Fact label="Addresses" value={node.addresses?.join(', ')} />
          {node.facts?.map(fact => <Fact key={fact.label} label={fact.label} value={fact.value} />)}
          <Fact label="Observed" value={date(node.observedAt)} />
        </> : <>
          <Fact label={node.type === 'host' && node.sshCheck ? 'SSH address' : 'IP address'} value={node.ip} />
          <Fact label="Platform" value={node.platform} />
          {'version' in node && node.version && <Fact label="Version" value={`v${node.version.replace(/^v/, '')}`} />}
          <Fact label="OS" value={node.osVersion} />
          {node.type === 'host' && <>
            <Fact label="MAC address" value={node.mac} />
            <Fact label="Observed ports" value={node.openPorts?.join(', ')} />
            <Fact label="Agent" value={node.agentStatus} />
          </>}
          <Fact label="Providers" value={node.providers?.join(', ')} />
          {node.type === 'device' && <Fact label="Connected" value={date(node.registeredAt)} />}
          <Fact label={node.type === 'host' && node.online == null ? 'Last check' : 'Last seen'} value={date(node.lastSeen)} />
        </>}
      </dl>
      {members && matches && <div className="space-y-2 border-t pt-4">
        <Button size="sm" variant="outline" className="w-full" onClick={onToggleGroup}>
          {expanded ? 'Collapse' : 'Expand'} {sandbox ? 'sandboxes' : 'containers'}
        </Button>
        <Input aria-label={sandbox ? 'Find sandbox' : 'Find container'} placeholder={sandbox ? 'Find sandbox…' : 'Find container…'}
          value={query} onChange={event => setQuery(event.target.value)} />
        <div role="group" aria-label={sandbox ? 'Sandbox resources' : 'Container resources'}>
          {matches.map(item => <button key={item.id} type="button" onClick={() => onSelect(item.id)}
            className="block min-h-11 w-full rounded-md px-2 py-2 text-left hover:bg-accent focus-visible:ring-2 focus-visible:ring-ring">
            <span className="block text-xs font-medium [overflow-wrap:anywhere]">{item.name}</span>
            <span className="block truncate text-xs text-muted-foreground">{item.status} · {item.addresses?.join(', ') || 'No address'}</span>
          </button>)}
          {!matches.length && <p className="py-2 text-xs text-muted-foreground">No matching resources</p>}
        </div>
      </div>}
      {node.type === 'host' && node.agentStatus === 'running' && <Button size="sm" variant="outline" className="w-full" asChild>
        <a href={`http://${node.ip.includes(':') ? '[' + node.ip + ']' : node.ip}:8000`} target="_blank" rel="noopener noreferrer">
          <ExternalLink />Open dashboard
        </a>
      </Button>}
      {node.type === 'host' && node.sshReachable && <Button size="sm" className="w-full" onClick={() => onDeploy(node.ip)}>
        <Rocket />{node.agentStatus === 'running' ? 'Update node' : 'Deploy node'}
      </Button>}
    </div>
  </aside>
}
