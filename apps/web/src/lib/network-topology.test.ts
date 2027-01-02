import { describe, expect, it } from 'vitest'
import type { NetworkResource } from '@jait/shared'
import { networkLayout } from './network-layout'
import { networkMap, nodeAccess, parseTopology, type TopologyNode } from './network-topology'
import { CONTAINER_GROUP_ID } from './network-resources'

const now = Date.parse('2026-10-12T13:00:00Z')
const gateway = { id: 'gateway', name: 'Local', type: 'gateway', version: '1', online: true } as const
const laptop = { id: 'a', name: 'Laptop', type: 'device', online: true } as const
const host = { id: 'b', name: 'Server', ip: '192.0.2.3', type: 'host', online: true } as const

describe('access evidence', () => {
  it('requires an online device with at least one usable grant', () => {
    expect(nodeAccess(laptop, now).kind).toBe('unverified')
    expect(nodeAccess({ ...laptop, accessMethods: ['unknown'] }, now).kind).toBe('unverified')
    const granted = { ...laptop, accessMethods: ['terminal', 'filesystem'] }
    expect(nodeAccess(granted, now)).toMatchObject({ kind: 'node', detail: 'Terminal · Files' })
    expect(nodeAccess({ ...granted, online: false }, now).kind).toBe('offline')
    expect(nodeAccess(granted, now, true).kind).toBe('unverified')
  })
  it('an open port, agent, or announcement cannot verify a login', () => {
    expect(nodeAccess({ ...host, sshReachable: true, agentStatus: 'running' }, now).kind).toBe('unverified')
    expect(nodeAccess({ ...host, openPorts: [22] }, now).kind).toBe('unverified')
    expect(nodeAccess({ ...host, type: 'mesh', version: '2' }, now).kind).toBe('unverified')
  })
  it('keeps inconclusive checks and malformed announcements unverified', () => {
    const unknown = { ...host, name: host.ip, online: null, openPorts: [] }
    expect(nodeAccess(unknown, now).label).toBe('Status unknown')
    const body = { gateway: null, meshNodes: [{ ...laptop, ip: host.ip, name: {}, accessMethods: ['terminal'] }] }
    const node = parseTopology(JSON.stringify(body)).meshNodes![0]!
    expect(node.name).toBe(host.ip)
    expect(nodeAccess(node, now).label).toBe('Announced')
    expect(() => parseTopology('{"hosts":true}')).toThrow('Invalid network inventory')
  })
  it('uses the newest enrolled SSH check for an exact address, and expires it independently of discovery', () => {
    const check = { host: host.ip, name: 'Build worker', port: 2222, checkedAt: now, expiresAt: now + 120_000 }
    const observed = { ...host, openPorts: [22] }
    const older = { ...check, port: 22, checkedAt: now - 1_000, expiresAt: now + 119_000 }
    const map = networkMap({ gateway, hosts: [observed], sshChecks: [check, older, { ...check, host: 'worker.example' }] }, new Set())
    expect(map.count).toBe(3)
    const existing = map.all.get(host.id)!
    expect(nodeAccess(existing, now)).toMatchObject({ kind: 'ssh', detail: expect.stringContaining('health check succeeded on port 2222') })
    expect(nodeAccess(existing, now + 120_000).label).toBe('SSH unverified')
    expect(nodeAccess(existing, now, true).kind).toBe('unverified')
    const named = map.all.get('host-worker.example')!
    expect(nodeAccess(named, now).kind).toBe('ssh')
    expect(nodeAccess(named, now + 120_000).label).toBe('Status unknown')
    expect(observed).not.toHaveProperty('sshCheck')
  })

  it('ignores mismatched, expired, malformed and superseded machine evidence', () => {
    const check = { host: host.ip, name: 'Worker', port: 22, checkedAt: now, expiresAt: now + 120_000 }
    const map = networkMap({
      gateway: { ...gateway, ip: '192.0.2.1' },
      resources: [{ ...container(1), addresses: ['192.0.2.2'] }],
      hosts: [{ ...host, lastSeen: new Date(now + 1).toISOString() }],
      sshChecks: [check, { ...check, host: '192.0.2.1' }, { ...check, host: '192.0.2.2' },
        { ...check, host: 'bad-port', port: 0 }, { ...check, host: 'bad-date', expiresAt: now + 999_999 }],
    }, new Set())
    expect(map.count).toBe(3)
    expect(nodeAccess(map.all.get(host.id)!, now + 2).kind).toBe('unverified')
  })

  it('only accepts recent SSH evidence and drops stale claims on a failed refresh', () => {
    const ssh = { ...host, sshVerifiedAt: new Date(now).toISOString(), sshPort: 2222 }
    expect(nodeAccess(ssh, now)).toMatchObject({ kind: 'ssh', detail: expect.stringContaining('2222') })
    expect(nodeAccess(ssh, now - 1).kind).toBe('unverified')
    expect(nodeAccess(ssh, now + 15 * 60_000).kind).toBe('unverified')
    expect(nodeAccess(ssh, now, true).kind).toBe('unverified')
    expect(nodeAccess({ ...ssh, sshVerifiedAt: 'bad-date' }, now).kind).toBe('unverified')
  })
})

function container(index: number, parentId = 'gateway'): NetworkResource {
  return { type: 'resource', kind: 'container', category: 'application', icon: 'docker', name: 'Web ' + index,
    id: 'app-' + index, parentId, online: true, observedAt: 'now', addresses: [], status: 'running', facts: [], source: 'Docker' }
}

describe('network graph', () => {
  it('keeps large sibling sets searchable and preserves their real hosts', () => {
    const resources = Array.from({ length: 512 }, (_, index) => container(index, index === 0 ? 'a' : 'gateway'))
    const response = { gateway, devices: [laptop], hosts: [host], resources }
    const map = networkMap(response, new Set())
    expect(map.count).toBe(515)
    expect(map.visible).toHaveLength(5)
    expect(map.members.get(CONTAINER_GROUP_ID)).toHaveLength(511)
    expect(map.all.get('app-511')).toMatchObject({ name: 'Web 511', parentId: CONTAINER_GROUP_ID })
    expect(map.all.get('app-0')).toMatchObject({ parentId: 'a' })
    const expanded = networkMap(response, new Set([CONTAINER_GROUP_ID]))
    expect(expanded.visible.length).toBe(516)
    expect(resources[1]?.parentId).toBe('gateway')
  })

  it('excludes missing gateways from counts and avoids dangling or fabricated links', () => {
    const map = networkMap({ gateway: null, hosts: [host], resources: [container(1, 'missing')] }, new Set())
    expect(map.count).toBe(2)
    expect(networkLayout(map.visible, 1200, 800).links).toEqual([])
    const nodes = [gateway, container(1, 'missing'), container(2, 'app-3'), container(3, 'app-2')]
    const layout = networkLayout(nodes, 1280, 800)
    expect(layout.positions).toHaveLength(nodes.length)
    expect(layout.links).toHaveLength(0)
  })

  it.each([320, 390, 740, 1280])('preserves ownership without overlapping cards at %i px', width => {
    const nodes: TopologyNode[] = [gateway, laptop, host, container(1), container(2, 'a'), container(3, 'a')]
    const layout = networkLayout(nodes, width, 700)
    expect(layout.positions).toHaveLength(nodes.length)
    expect(layout.links).toHaveLength(nodes.length - 1)
    expect(layout.links).toContainEqual(expect.objectContaining({ from: 'a', to: 'app-2' }))
    for (const [i, a] of layout.positions.entries()) {
      for (const b of layout.positions.slice(i + 1)) {
        expect(Math.abs(a.x - b.x) >= a.width || Math.abs(a.y - b.y) >= a.height).toBe(true)
      }
    }
  })
})
