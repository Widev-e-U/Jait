import { decodeLegacyJaitMcpToolName, unwrapJaitMcpToolResult } from '@jait/shared'
import { getJaitMcpToolArgs, getStoredJaitMcpWrapper, normalizeToolName } from './tool-call-body'

// Profile settings, saved workflow metadata and web search have no live page.
const viewerTools = new Set([
  'browser.open', 'browser.navigate', 'browser.snapshot', 'browser.inspect', 'browser.check',
  'browser.click', 'browser.type', 'browser.select', 'browser.scroll', 'browser.wait',
  'browser.screenshot', 'browser.record', 'browser.network', 'browser.eval', 'browser.logs',
  'browser.observe', 'browser.extract', 'browser.task', 'browser.handoff', 'browser.workflow.run',
  'browser.status', 'browser.restart', 'browser.sandbox.start',
  'preview.open', 'preview.status', 'preview.restart', 'preview.inspect',
])

function record(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value) ? value as Record<string, unknown> : undefined
}

/** Find a browser used in the current turn, including virtualized/collapsed rows. */
export function findConversationBrowser(
  messages: readonly { toolCalls?: unknown; role?: unknown; kind?: unknown }[],
  sessionId?: string | null,
): { data?: Record<string, unknown> } | null {
  let used = false
  let latestData: Record<string, unknown> | undefined
  for (const message of messages) {
    // A new user turn hides the panel until another browser action occurs.
    // Keep earlier metadata as a hint for actions that do not return it.
    if (message.role === 'user' && message.kind !== 'system-notice') used = false
    if (!Array.isArray(message.toolCalls)) continue
    for (const value of message.toolCalls) {
      const call = record(value)
      if (!call || typeof call.tool !== 'string') continue
      const result = record(call.result)
      if (call.status === 'error' || call.ok === false || result?.ok === false) continue
      const args = record(call.args)
      const wrapper = getStoredJaitMcpWrapper(args)
      const tool = wrapper ? decodeLegacyJaitMcpToolName(wrapper.name) : normalizeToolName(call.tool)
      if (tool === 'browser.record' && args) {
        // Status and stop can report a past recording even after its viewer closed.
        const { action } = getJaitMcpToolArgs(args)
        if (action === 'status' || action === 'stop') continue
      }
      const closing = tool === 'browser.close' || tool === 'preview.stop'
      if (!closing && !viewerTools.has(tool) && !(tool === 'surfaces.start' && args?.type === 'browser')
        && !record(record(result?.data)?.browserSession)) continue
      // Match the envelope handling in the transcript's tool card before
      // inspecting session ownership or acting on a reported success.
      const nested = unwrapJaitMcpToolResult(result?.data) ?? unwrapJaitMcpToolResult(result?.message)
      if (nested?.ok === false) continue
      const data = record(nested ? nested.data : result?.data)
      const browserSession = record(data?.browserSession)
      // Tool results from another chat must never select that chat's browser.
      if (sessionId && [browserSession?.sessionId, data?.sessionId].some(id => typeof id === 'string' && id !== sessionId)) continue
      if (closing) {
        if (call.status === 'success' || result?.ok === true) {
          used = false
          latestData = undefined
        }
        continue
      }
      // Later actions often have no session metadata. Keep the last useful hint;
      // the authenticated session endpoint is the source of current state.
      used = true
      if (browserSession || data?.sessionId) latestData = data
    }
  }
  return used ? { data: latestData } : null
}
