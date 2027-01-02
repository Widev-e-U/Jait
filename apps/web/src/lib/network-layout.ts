import type { TopologyNode } from './network-topology'

export interface MapPosition {
  node: TopologyNode
  x: number
  y: number
  width: number
  height: number
}

interface MapLink {
  from: string
  to: string
  path: string
}

interface Branch {
  node: TopologyNode
  children: Branch[]
  leaves: number
}

// The gateway is the observation point. Only inventory records supply a
// hosting relationship. An unknown parent stays disconnected.
function branches(nodes: TopologyNode[]) {
  const gateway = nodes.find(node => node.type === 'gateway')
  const ids = new Set(nodes.map(node => node.id))
  const children = new Map<string, TopologyNode[]>()
  const roots: TopologyNode[] = []
  for (const node of nodes) {
    const parent = node.type === 'resource' ? node.parentId : gateway?.id
    if (!parent || !ids.has(parent) || node.id === parent) {
      roots.push(node)
      continue
    }
    const siblings = children.get(parent) ?? []
    siblings.push(node)
    children.set(parent, siblings)
  }
  const seen = new Set<string>()
  const visit = (node: TopologyNode): Branch => {
    seen.add(node.id)
    const nested = (children.get(node.id) ?? []).filter(child => !seen.has(child.id)).map(visit)
    return { node, children: nested, leaves: nested.reduce((sum, child) => sum + child.leaves, 0) || 1 }
  }
  const result = roots.map(visit)
  // Malformed cycles have no roots. Keep such resources selectable in isolation.
  for (const node of nodes) if (!seen.has(node.id)) result.push({ node, children: [], leaves: 1 })
  return result
}

export function networkLayout(nodes: TopologyNode[], width: number, height: number, textScale = 1) {
  const positions: MapPosition[] = []
  const links: MapLink[] = []
  const roots = branches(nodes)
  const gateway = roots.find(root => root.node.type === 'gateway')
  const compact = width < 730 * textScale || !gateway
  if (compact) {
    const cardWidth = Math.max(212, Math.min(330 * textScale, width - 64))
    const cardHeight = 72 * textScale
    const addRow = (branch: Branch, depth: number, parent?: MapPosition) => {
      const item = { node: branch.node, x: depth * 30, y: positions.length * (cardHeight + 14), width: cardWidth, height: cardHeight }
      positions.push(item)
      if (parent) {
        const x = parent.x + 12
        const y = item.y + item.height / 2
        links.push({
          from: parent.node.id, to: item.node.id,
          path: `M${x} ${parent.y + parent.height} V${y - 10} Q${x} ${y} ${x + 10} ${y} H${item.x}`,
        })
      }
      for (const child of branch.children) addRow(child, depth + 1, item)
    }
    for (const root of roots) addRow(root, 0)
  } else {
    const cardWidth = 224 * textScale
    const cardHeight = 88 * textScale
    const spanX = cardWidth + Math.max(72, Math.min(152, (width - 3 * cardWidth - 80) / 2))
    const left: Branch[] = []
    const right: Branch[] = []
    let leftSize = 0
    let rightSize = 0
    for (const branch of [...gateway.children, ...roots.filter(root => root !== gateway)]) {
      if (leftSize <= rightSize) {
        left.push(branch)
        leftSize += branch.leaves
      } else {
        right.push(branch)
        rightSize += branch.leaves
      }
    }
    const spanY = Math.max(cardHeight + 22, Math.min(154 * textScale, (height - 72) / Math.max(1, leftSize, rightSize)))
    const place = (node: TopologyNode, x: number, y: number) => {
      const item = { node, x, y, width: cardWidth, height: cardHeight }
      positions.push(item)
      return item
    }
    const origin = place(gateway.node, 0, 0)
    const addWing = (items: Branch[], parent: MapPosition, direction: number, size: number) => {
      let top = parent.y - size * spanY / 2
      for (const branch of items) {
        const space = branch.leaves * spanY
        const item = place(branch.node, parent.x + direction * spanX, top + space / 2)
        top += space
        if (!roots.includes(branch)) {
          const start = parent.x + (direction > 0 ? cardWidth : 0)
          const end = item.x + (direction > 0 ? 0 : cardWidth)
          const mid = (start + end) / 2
          const y1 = parent.y + cardHeight / 2
          const y2 = item.y + cardHeight / 2
          links.push({ from: parent.node.id, to: item.node.id, path: `M${start} ${y1} C${mid} ${y1},${mid} ${y2},${end} ${y2}` })
        }
        addWing(branch.children, item, direction, branch.leaves)
      }
    }
    addWing(left, origin, -1, leftSize)
    addWing(right, origin, 1, rightSize)
  }
  const padding = compact ? 14 : 32
  const x = Math.min(0, ...positions.map(item => item.x)) - padding
  const y = Math.min(0, ...positions.map(item => item.y)) - padding
  return {
    positions, links, x, y, compact,
    width: Math.max(0, ...positions.map(item => item.x + item.width)) + padding - x,
    height: Math.max(0, ...positions.map(item => item.y + item.height)) + padding - y,
  }
}
