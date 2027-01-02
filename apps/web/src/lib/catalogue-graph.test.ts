import { describe, it, expect } from 'vitest'
import { buildCatalogueGraph, getCatalogueBranch, getCataloguePath, layoutCatalogueBranch, type CatalogueSkill, type CatalogueTool } from './catalogue-graph'

const tools: CatalogueTool[] = [
  { name: 'agent.profiles', description: 'Manage saved people and teams', page: 'agents' },
  { name: 'agent.profiles.inspect', description: 'Inspect saved profiles', page: 'agents' },
  { name: 'thread.control', description: 'Execute work', page: 'threads' },
  { name: 'custom.new.tool', description: 'A newly registered capability', page: 'agents' },
]
describe('live catalogue graph', () => {
  it('keeps installed skills and their tools together and resolves the native terminal', () => {
    const tools = ['skills.search', 'skills.read', 'terminal.run'].map(name => ({ name, description: name }))
    const graph = buildCatalogueGraph(tools, 'all', '', [
      { id: 'machines', name: 'Machines', source: 'bundled', description: 'Known devices', enabled: true },
    ])
    const branch = 'feature:settings:installed-skills'
    expect(graph.nodes.filter(node => node.label.toLowerCase() === 'installed skills')).toHaveLength(1)
    for (const target of ['skill:machines', 'tool:skills.search', 'tool:skills.read']) {
      expect(graph.links).toContainEqual({ source: branch, target })
    }
    expect(graph.nodes.find(node => node.id === 'tool:terminal.run')?.available).toBe(true)
    expect(graph.nodes.some(node => node.id === 'tool:jait.terminal')).toBe(false)
    expect(buildCatalogueGraph([], 'network', 'Tailscale').nodes.map(n => n.id)).toContain('feature:network:discovery')
  })
  it('matches separate server and tool words without returning unrelated siblings', () => {
    const external = ['list_stacks', 'list_servers'].map(name => ({
      name: `mcp.komodo.${name}`, category: 'external', source: 'mcp', description: 'List resources',
    }))
    const graph = buildCatalogueGraph(external, 'all', 'Stacks KOMODO')
    expect(graph.nodes.filter(node => node.match).map(node => node.label)).toEqual(['mcp.komodo.list_stacks'])
    expect(getCataloguePath(graph, 'tool:mcp.komodo.list_stacks').map(node => node.label))
      .toEqual(['Jait', 'Settings', 'komodo', 'mcp.komodo.list_stacks'])
  })
  it('wraps a large inventory and gives each feature its own position', () => {
    const inventory = Array.from({ length: 100 }, (_, i) => ({ name: `example.${i}`, description: '', page: 'agents' as const }))
    const { nodes } = buildCatalogueGraph(inventory, 'agents')
    layoutCatalogueBranch(nodes)
    expect(new Set(nodes.map(node => `${node.fx},${node.fy}`)).size).toBe(nodes.length)
    expect(Math.max(...nodes.map(node => Math.abs(node.fy!)))).toBeLessThan(900)
  })
  it('groups plugin and MCP tools by integration, searches their names, and removes disconnected tools', () => {
    const external: CatalogueTool[] = [
      { name: 'rea.inspect', description: 'Inspect binaries', category: 'external', source: 'plugin:rea', sourceMetadata: { kind: 'plugin', pluginId: 'rea', pluginDisplayName: 'Reverse Engineer Anything' } },
      { name: 'rea.strings', description: 'Read strings', category: 'external', source: 'plugin:rea', sourceMetadata: { kind: 'plugin', pluginId: 'rea', pluginDisplayName: 'Reverse Engineer Anything' } },
      { name: 'mcp.docs.read', description: 'Read documents', category: 'external', source: 'mcp', sourceMetadata: { kind: 'mcp', serverId: 'docs', serverName: 'Documentation Server' } },
    ]
    const graph = buildCatalogueGraph(external)
    expect(graph.nodes.find(node => node.id === 'integration:settings:plugin:rea')?.label).toBe('Reverse Engineer Anything')
    expect(graph.links).toContainEqual({ source: 'integration:settings:plugin:rea', target: 'tool:rea.inspect' })
    expect(graph.links).toContainEqual({ source: 'integration:settings:mcp:docs', target: 'tool:mcp.docs.read' })
    const search = buildCatalogueGraph(external, 'settings', 'Reverse Engineer Anything')
    expect(search.nodes.filter(node => node.kind === 'tool').map(node => node.label)).toEqual(['rea.inspect', 'rea.strings'])
    expect(buildCatalogueGraph(external, 'agents').nodes.some(node => node.id === 'tool:rea.inspect')).toBe(false)
    expect(buildCatalogueGraph([], 'settings').nodes.some(node => node.id.startsWith('integration:'))).toBe(false)
    expect(new Set(graph.nodes.map(node => node.id)).size).toBe(graph.nodes.length)
  })
  it('supports external tools without metadata and explicit page associations', () => {
    const graph = buildCatalogueGraph([
      { name: 'custom.inspect', description: 'Inspect', category: 'external' },
      { name: 'plugin.inspect', description: 'Inspect', page: 'network', category: 'external', source: 'plugin:scanner' },
    ])
    expect(graph.links).toContainEqual({ source: 'integration:settings:external', target: 'tool:custom.inspect' })
    expect(graph.links).toContainEqual({ source: 'integration:network:plugin:scanner', target: 'tool:plugin.inspect' })
    expect(graph.nodes.some(node => node.id === 'integration:settings:plugin:scanner')).toBe(false)
  })
  it('uses shared page membership, feature refs, and preserves shared tool nodes without duplicates', () => {
    const graph = buildCatalogueGraph(tools)
    expect(new Set(graph.nodes.map((node) => node.id)).size).toBe(graph.nodes.length)
    expect(graph.nodes.filter((node) => node.id === 'tool:thread.control')).toHaveLength(1)
    expect(graph.links).toContainEqual({ source: 'feature:agents:work', target: 'tool:thread.control' })
    expect(graph.links).toContainEqual({ source: 'feature:threads:execution', target: 'tool:thread.control' })
    expect(graph.links).toContainEqual({ source: 'page:agents', target: 'tool:custom.new.tool' })
    for (const link of graph.links) {
      expect(graph.nodes.some((node) => node.id === link.source)).toBe(true)
      expect(graph.nodes.some((node) => node.id === link.target)).toBe(true)
    }
  })
  it('focuses a page and exposes unavailable references without inventing availability', () => {
    const graph = buildCatalogueGraph(tools, 'agents')
    expect(graph.nodes.filter((node) => node.kind === 'page').map((node) => node.pageId)).toEqual(['agents'])
    expect(graph.nodes.find((node) => node.id === 'tool:cron.add')?.available).toBe(false)
    expect(graph.nodes.find((node) => node.id === 'tool:agent.profiles')?.available).toBe(true)
    const removed = buildCatalogueGraph([], 'agents')
    expect(removed.nodes.find((node) => node.id === 'tool:agent.profiles')?.available).toBe(false)
  })
  it('searches new tool names and descriptions and returns a clean empty match', () => {
    const graph = buildCatalogueGraph(tools, 'all', 'newly registered')
    expect(graph.nodes.filter((node) => node.kind === 'page').map((node) => node.pageId)).toEqual(['agents'])
    expect(graph.nodes.find((node) => node.id === 'tool:custom.new.tool')).toBeDefined()
    expect(buildCatalogueGraph(tools, 'all', 'unmatched-query').nodes).toHaveLength(1)
  })
});


describe('catalogue selection paths', () => {
  it('finds installed skills by their metadata and links them under Settings', () => {
    const skills: CatalogueSkill[] = [
      { id: 'my-review', name: 'Review checklist', description: 'Check test coverage', source: 'user', enabled: false },
      { id: 'team-review', name: 'Team review', description: 'Check procedures', source: 'project', enabled: true },
    ]
    const graph = buildCatalogueGraph(tools, 'all', 'test coverage', skills)
    expect(graph.nodes.filter((node) => node.kind === 'skill').map((node) => node.skill)).toEqual([skills[0]])
    expect(getCataloguePath(graph, 'skill:my-review').map((node) => node.id)).toEqual([
      'jait', 'page:settings', 'feature:settings:installed-skills', 'skill:my-review',
    ])
    expect(buildCatalogueGraph([], 'agents', '', skills).nodes.some((node) => node.kind === 'skill')).toBe(false)
  })

  it('keeps only the focused branch, including its path and shared descendants', () => {
    const graph = buildCatalogueGraph(tools)
    const byId = new Map(graph.nodes.map((node) => [node.id, node]))
    graph.links = graph.links.map(({ source, target }) => ({ source: byId.get(String(source))!, target: byId.get(String(target))! }))
    const branch = getCatalogueBranch(graph, 'feature:agents:work')
    expect(new Set(branch.nodes.map(({ id }) => id))).toEqual(new Set([
      'jait', 'page:agents', 'feature:agents:work', 'tool:thread.control', 'tool:cron.add', 'tool:cron.update',
    ]))
    expect(branch.links).toHaveLength(5)
    expect(getCataloguePath(branch, 'tool:thread.control').map(({ id }) => id)).toEqual([
      'jait', 'page:agents', 'feature:agents:work', 'tool:thread.control',
    ])
  })

  it('preserves the chosen parent for a shared tool after the canvas resolves endpoints', () => {
    const graph = buildCatalogueGraph(tools)
    const nodes = new Map(graph.nodes.map((node) => [node.id, node]))
    graph.links = graph.links.map(({ source, target }) => ({ source: nodes.get(String(source))!, target: nodes.get(String(target))! }))
    expect(getCataloguePath(graph, 'tool:thread.control').map((node) => node.id)).toEqual([
      'jait', 'page:threads', 'feature:threads:execution', 'tool:thread.control',
    ])
    expect(getCataloguePath(graph, 'tool:thread.control', 'feature:agents:work').map((node) => node.id)).toEqual([
      'jait', 'page:agents', 'feature:agents:work', 'tool:thread.control',
    ])
  })
})
