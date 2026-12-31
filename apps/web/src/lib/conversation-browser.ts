import { decodeLegacyJaitMcpToolName, unwrapJaitMcpToolResult } from '@jait/shared'
import { browserUnavailableMessage } from './browser-activity'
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

export interface BrowserActivity {
  data?: Record<string, unknown>
  completedCallId?: string
  historyOnly?: boolean
}

/** Find browser activity, including virtualized/collapsed rows. */
export function findConversationBrowser(
  messages: readonly { toolCalls?: unknown; role?: unknown; kind?: unknown }[],
  sessionId?: string | null,
  includeHistory = false,
): BrowserActivity | null {
  let used = false
  let previous = false
  let completedCallId: string | undefined
  let latestData: Record<string, unknown> | undefined
  for (const message of messages) {
    // A new user turn hides the panel until another browser action occurs.
    // Keep earlier metadata as a hint for actions that do not return it.
    if (message.role === 'user' && message.kind !== 'system-notice') {
      previous ||= used
      used = false
      completedCallId = undefined
    }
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
      const payload = nested ? nested.data : result?.data
      if (browserUnavailableMessage(tool, payload, nested?.message ?? result?.message)) continue
      const data = record(payload)
      if ((tool === 'browser.status' || tool === 'preview.status') && data?.active === false) continue
      const browserSession = record(data?.browserSession)
      // Tool results from another chat must never select that chat's browser.
      if (sessionId && [browserSession?.sessionId, data?.sessionId].some(id => typeof id === 'string' && id !== sessionId)) continue
      if (closing) {
        if (call.status === 'success' || result?.ok === true) {
          used = false
          previous = false
          completedCallId = undefined
          latestData = undefined
        }
        continue
      }
      // Later actions often have no session metadata. Keep the last useful hint;
      // the authenticated session endpoint is the source of current state.
      used = true
      if (typeof call.callId === 'string' && (call.status === 'success' || result?.ok === true)) completedCallId = call.callId
      if (browserSession || data?.sessionId) latestData = data
    }
  }
  if (used) return { data: latestData, completedCallId }
  // Old viewer URLs and controls are never authority to resume a browser.
  return includeHistory && previous ? { historyOnly: true } : null
}
