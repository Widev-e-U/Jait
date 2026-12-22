import { describe, expect, it } from 'vitest'
import { providerRows, providerTool } from './provider-tool'

describe('provider results', () => {
  it('keeps names and descriptions and distinguishes empty lists', () => {
    expect(providerRows('{"data":{"items":[{"displayName":"Design","description":"Reviews"}]}}')).toEqual([
      { name: 'Design', description: 'Reviews' },
    ])
    expect(providerRows('[]')).toEqual([])
  })

  it('leaves mixed, incomplete and plain text results to the standard output viewer', () => {
    expect(providerRows('[{"name":"One"},{"id":2}]')).toBeNull()
    expect(providerRows('{"items":[')).toBeNull()
    expect(providerRows('Access denied')).toBeNull()
  })

  it('ignores unrelated arguments and built-in tools', () => {
    expect(providerTool('example.lookup', { server: 'example', tool: 'search', arguments: {} })).toBeNull()
    expect(providerTool('execute', { code: 'return 1', server: 'example', tool: 'search', arguments: {} })).toBeNull()
    expect(providerTool('mcp__jait__file_read', {})).toBeNull()
    expect(providerTool('execute', { ServerName: 'jait_core', ToolName: 'jait_terminal', Arguments: { command: 'pwd' } })).toBeNull()
    expect(providerTool('execute', { ServerName: 'jait', ToolName: 'memory_save', Arguments: { content: 'hi' } })).toBeNull()
  })

  it('recognizes external Antigravity PascalCase MCP envelopes', () => {
    expect(providerTool('execute', {
      ServerName: 'github',
      ToolName: 'list_issues',
      Arguments: { repo: 'jait' },
      title: 'MCP Tool list_issues',
    })).toEqual({
      service: 'GitHub',
      action: 'List Issues',
      identity: 'github.list_issues',
    })
  })
})
