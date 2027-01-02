import type { NetworkResource, NetworkResourceInventory } from '@jait/shared'
import { groupNetworkResources } from './network-resources'

interface Machine {
  id: string
  name: string
  ip?: string
  platform?: string
  osVersion?: string | null
  providers?: string[]
  lastSeen?: string
}

interface Gateway extends Machine {
  type: 'gateway'
  online: boolean
  version: string
}

interface Device extends Machine {
  type: 'device'
  online: boolean
  version?: string
  registeredAt?: string
  accessMethods?: string[]
}

interface SshCheck {
  name: string
  host: string
  port: number
  checkedAt: number
  expiresAt: number
}

interface Host extends Machine {
  type: 'host'
  ip: string
  mac?: string | null
  isRouter?: boolean
  openPorts?: number[]
  sshReachable?: boolean
  sshVerifiedAt?: string | null
  sshPort?: number
  sshCheck?: SshCheck
  agentStatus?: string
  online: boolean | null
}

interface MeshNode extends Machine {
  type: 'mesh'
  version: string
  online: boolean
}

export type TopologyNode = Gateway | Device | Host | MeshNode | NetworkResource

export interface TopologyResponse {
  gateway: Gateway | null
  devices?: Device[]
  hosts?: Host[]
  sshChecks?: SshCheck[]
  meshNodes?: MeshNode[]
  resources?: NetworkResource[]
  inventory?: Omit<NetworkResourceInventory, 'resources'>
  routerIp?: string | null
  scannedAt?: string | null
}

/** Announcements can supply a missing or non-text hostname. Never let an
 * announcement describe itself as a local gateway or a permitted device. */
export function parseTopology(text: string): TopologyResponse {
  const view = JSON.parse(text) as TopologyResponse
  if (!view || typeof view !== 'object' || Array.isArray(view) ||
    [view.devices, view.hosts, view.meshNodes, view.resources].some(items => items != null && !Array.isArray(items))) {
    throw new Error('Invalid network inventory')
  }
  if (view.meshNodes) {
    view.meshNodes = view.meshNodes.map(node => ({
      id: node.id, type: 'mesh', ip: node.ip, platform: node.platform,
      name: typeof node.name === 'string' && node.name.trim() ? node.name : node.ip || node.id,
      version: node.version, online: node.online === true, lastSeen: node.lastSeen,
    }))
  }
  return view
}

export type AccessKind = 'local' | 'node' | 'ssh' | 'unverified' | 'offline' | 'resource'
export interface NodeAccess {
  kind: AccessKind
  label: string
  detail: string
  expiresAt?: number
}

const capabilities = new Map([
  ['terminal', 'Terminal'], ['filesystem', 'Files'], ['agent', 'Agents'], ['browser', 'Browser'],
  ['screen', 'Screen sharing'], ['voice', 'Voice'], ['update', 'Updates'], ['camera', 'Camera'],
  ['input', 'Input'], ['network', 'Network'],
])

/** Observation, software identity and authentication are independent signals. */
export function nodeAccess(node: TopologyNode, now: number, stale = false): NodeAccess {
  if (stale) return { kind: 'unverified', label: 'Status unknown', detail: 'Refresh to check access.' }
  if (node.type === 'resource') {
    return { kind: 'resource', label: node.status, detail: node.source }
  }
  if (node.online === false) {
    return { kind: 'offline', label: 'Offline', detail: 'This machine is disconnected.' }
  }
  if (node.type === 'gateway') {
    return { kind: 'local', label: 'Local gateway', detail: 'This gateway runs Jait.' }
  }
  if (node.type === 'device') {
    const granted = Array.isArray(node.accessMethods) ? node.accessMethods.flatMap(key => capabilities.get(key) ?? []) : []
    if (node.online === true && granted.length) {
      return { kind: 'node', label: 'Jait node', detail: granted.join(' · ') }
    }
    return node.online && Array.isArray(node.accessMethods)
      ? { kind: 'unverified', label: 'No access', detail: 'Paired and online. No supported actions are permitted.' }
      : { kind: 'unverified', label: 'Unverified', detail: 'The gateway did not report usable permissions.' }
  }
  if (node.type === 'host') {
    const verified = Date.parse(node.sshVerifiedAt ?? '')
    const check = node.sshCheck
    if (check && check.checkedAt <= now && now < check.expiresAt && (!Number.isFinite(verified) || check.checkedAt > verified)) {
      return {
        kind: 'ssh', label: 'Recent SSH', expiresAt: check.expiresAt,
        detail: `SSH health check succeeded on port ${check.port} at ${new Date(check.checkedAt).toLocaleString()}.`,
      }
    }
    const expiresAt = verified + 15 * 60_000
    if (verified <= now && now < expiresAt) {
      return { kind: 'ssh', label: 'Recent SSH', expiresAt, detail: `SSH succeeded on port ${node.sshPort ?? 22} at ${new Date(verified).toLocaleString()}.` }
    }
    if (node.sshReachable || node.openPorts?.includes(22)) {
      return { kind: 'unverified', label: 'SSH unverified', detail: 'The SSH port responded. Login has not been verified.' }
    }
    if (check && !node.lastSeen) {
      return { kind: 'unverified', label: 'Status unknown', detail: 'No current SSH health result is available.' }
    }
    if (node.online == null && !node.isRouter && !node.mac && !node.openPorts?.length && node.name === node.ip) {
      return { kind: 'unverified', label: 'Status unknown', detail: 'No response was confirmed for this address.' }
    }
    return { kind: 'unverified', label: 'Discovered', detail: 'An observed address does not confirm access.' }
  }
  return { kind: 'unverified', label: 'Announced', detail: 'This gateway announced itself. Access is unverified.' }
}

export function nodeType(node: TopologyNode): string {
  switch (node.type) {
    case 'gateway': return 'Gateway'
    case 'device': return 'Paired device'
    case 'mesh': return 'Remote gateway'
    case 'host': return node.isRouter ? 'Router' : 'Network host'
    case 'resource': return node.kind === 'group' ? 'Resource group' : node.category === 'sandbox' ? 'Jait sandbox' : 'Docker container'
  }
}

const platformNames = new Map([
  ['android', 'Android'], ['ios', 'iOS'], ['macos', 'macOS'], ['darwin', 'macOS'],
  ['windows', 'Windows'], ['win32', 'Windows'], ['linux', 'Linux'], ['web', 'Web'],
])

export function nodeAddress(node: TopologyNode) {
  if (node.type === 'resource') return node.addresses?.join(', ') || node.source
  const platform = node.platform && platformNames.get(node.platform.toLowerCase())
  return node.ip && node.ip !== node.name ? node.ip : platform || node.platform || node.osVersion || nodeType(node)
}

// A check belongs to one exact endpoint. Never resolve a name or match by
// display name. A newer observation may describe a different machine.
function mapHosts(topology: TopologyResponse | null): Host[] {
  const hosts = topology?.hosts ?? []
  if (!Array.isArray(topology?.sshChecks) || !topology.sshChecks.length) return hosts
  const excluded = new Set(topology.resources?.flatMap(resource => resource.addresses ?? []))
  const byAddress = new Map(hosts.map(host => [host.ip, host]))
  for (const check of topology.sshChecks) {
    if (!check || typeof check.host !== 'string' || !check.host || typeof check.name !== 'string' ||
      !Number.isInteger(check.port) || check.port < 1 || check.port > 65535 ||
      !Number.isSafeInteger(check.checkedAt) || !Number.isSafeInteger(check.expiresAt) ||
      check.checkedAt <= 0 || check.expiresAt <= check.checkedAt || check.expiresAt - check.checkedAt > 120_000 ||
      check.host === topology.gateway?.ip || excluded.has(check.host)) continue
    const host = byAddress.get(check.host)
    if (Date.parse(host?.lastSeen ?? '') > check.checkedAt || (host?.sshCheck?.checkedAt ?? 0) >= check.checkedAt) continue
    byAddress.set(check.host, {
      ...(host ?? { id: `host-${check.host}`, type: 'host', ip: check.host, name: check.name || check.host, online: null }),
      sshCheck: check,
    })
  }
  return [...byAddress.values()]
}

export function networkMap(topology: TopologyResponse | null, expanded: ReadonlySet<string>) {
  const machines: TopologyNode[] = [
    ...(topology?.gateway ? [topology.gateway] : []),
    ...topology?.devices ?? [], ...mapHosts(topology), ...topology?.meshNodes ?? [],
  ]
  const resources = topology?.resources ?? []
  const grouped = groupNetworkResources(resources, true)
  const members = new Map<string, NetworkResource[]>()
  for (const item of grouped) {
    if (item.kind === 'group') members.set(item.id, [])
  }
  for (const item of grouped) members.get(item.parentId)?.push(item)
  const all = new Map([...machines, ...grouped].map(node => [node.id, node]))
  const visible = [...machines, ...grouped.filter(item => !members.has(item.parentId) || expanded.has(item.parentId))]
  return { all, members, visible, count: machines.length + resources.length }
}
