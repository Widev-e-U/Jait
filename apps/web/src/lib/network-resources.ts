import type { NetworkResource } from '@jait/shared'

export const SANDBOX_GROUP_ID = 'group-jait-sandboxes'
export const CONTAINER_GROUP_ID = 'group-docker-containers'

// Group only siblings. A container on another machine must never appear under
// the local gateway, even when both machines report the same category.
export function groupNetworkResources(resources: NetworkResource[], expanded: boolean): NetworkResource[] {
  const buckets = new Map<string, NetworkResource[]>()
  const parents = new Set(resources.map(resource => resource.parentId))
  for (const resource of resources) {
    if (resource.kind !== 'container' || parents.has(resource.id)) continue
    const base = resource.category === 'sandbox' ? SANDBOX_GROUP_ID : CONTAINER_GROUP_ID
    const id = resource.parentId === 'gateway' ? base : `${base}:${resource.parentId}`
    const siblings = buckets.get(id) ?? []
    siblings.push(resource)
    buckets.set(id, siblings)
  }
  const groups: NetworkResource[] = []
  const grouped = new Map<string, string>()
  for (const [id, siblings] of buckets) {
    const first = siblings[0]!
    const sandbox = first.category === 'sandbox'
    if (siblings.length < (sandbox ? 2 : 7)) continue
    const running = siblings.filter(item => item.online).length
    groups.push({
      id, type: 'resource', kind: 'group', name: `${sandbox ? 'Jait sandboxes' : 'Containers'} · ${siblings.length}`,
      parentId: first.parentId, icon: sandbox ? 'jait' : 'docker', online: running > 0, status: `${running} running`,
      source: first.source, observedAt: first.observedAt, addresses: [], category: first.category,
      facts: [{ label: 'Resources', value: String(siblings.length) }, { label: 'Running', value: String(running) }],
    })
    for (const item of siblings) grouped.set(item.id, id)
  }
  return [...groups, ...resources.flatMap(item => {
    const parentId = grouped.get(item.id)
    return parentId ? (expanded ? [{ ...item, parentId }] : []) : [item]
  })]
}
