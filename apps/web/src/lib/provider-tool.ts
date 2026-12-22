import { parseJaitMcpToolReference } from '@jait/shared'
import { humanizeToolName } from './tool-call-body'

// Providers can report the same MCP invocation as an execute event or a qualified name.
export function providerTool(tool: string, args: Record<string, unknown>) {
  const wrapped = ['execute', 'mcp-tool', 'mcp.call', 'mcp'].includes(tool)
  if (wrapped && (args.command || args.code)) return null
  const title = wrapped ? args.recipient_name ?? args.title : tool
  if (parseJaitMcpToolReference(title)) return null
  const match = typeof title === 'string' ? /^(?:functions\.)?mcp(?:__([\w-]+?)__|\.([\w-]+)\.)([\w.-]+)$/.exec(title) : null
  const server = wrapped && typeof args.server === 'string'
    ? args.server
    : wrapped && typeof args.ServerName === 'string'
      ? args.ServerName
      : match?.[1] ?? match?.[2]
  const name = wrapped && typeof args.tool === 'string'
    ? args.tool
    : wrapped && typeof args.ToolName === 'string'
      ? args.ToolName
      : match?.[3]
  if (!server || !name || /^(jait|jait_core)$/i.test(server)) return null
  if (tool === 'execute' && !match && !('arguments' in args) && !('Arguments' in args)) return null
  const parts = name.split(/\.|__/)
  const action = parts.pop()
  if (!action) return null
  const service = parts.join(' ').replace(/^group_custom_mcp_/, '') || server
  return { service: humanizeToolName(service), action: humanizeToolName(action), identity: `${server}.${name}` }
}

export function providerRows(output: string) {
  if (!output || !/^\s*[[{]/.test(output)) return null
  try {
    const parsed = JSON.parse(output)
    const data = parsed?.data ?? parsed
    const items: unknown = Array.isArray(data) ? data : data?.items
    if (!Array.isArray(items)) return null
    const rows = []
    for (const item of items) {
      const name = item?.displayName ?? item?.name ?? item?.title
      if (typeof name !== 'string' || !name.trim()) return null
      rows.push({ name, description: typeof item.description === 'string' ? item.description : '' })
    }
    return rows
  } catch {
    return null
  }
}
