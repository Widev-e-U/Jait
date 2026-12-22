import { decodeLegacyJaitMcpToolName, readJaitMcpToolWrapper } from '@jait/shared'
import type { ToolCallInfo } from './tool-call-card'
import { normalizeToolName } from '@/lib/tool-call-body'
import { questionResultData } from './user-question-result'

function unwrapToolCallArgs(args: Record<string, unknown>): Record<string, unknown> {
  const wrapped = args.arguments ?? args.Arguments ?? args.args ?? args.input
  if (wrapped && typeof wrapped === 'object' && !Array.isArray(wrapped)) {
    return wrapped as Record<string, unknown>
  }
  return args
}

/** Presentation only: retain every executed call in the persisted trace. */
export function coalesceQuestionCalls(calls: ToolCallInfo[]): ToolCallInfo[] {
  const visible: ToolCallInfo[] = []
  const requests = new Map<string, number>()
  for (const call of calls) {
    const wrapped = readJaitMcpToolWrapper(call.args)
    const effectiveTool = wrapped ? decodeLegacyJaitMcpToolName(wrapped.name) : normalizeToolName(call.tool)
    if (effectiveTool !== 'user.ask') {
      visible.push(call)
      continue
    }
    const effectiveArgs = wrapped ? unwrapToolCallArgs(call.args) : call.args
    const result = questionResultData(call.result?.data) ?? questionResultData(call.result?.message)
    const requestId = typeof effectiveArgs.requestId === 'string' ? effectiveArgs.requestId
      : typeof result?.requestId === 'string' ? result.requestId : undefined
    // A successful polling transport call is still an unanswered question.
    const display = result?.status === 'pending' && call.status === 'success'
      ? { ...call, status: 'running' as const, completedAt: undefined }
      : result?.ok === false
        ? { ...call, status: 'error' as const, result: { ok: false, message: String(result.message), data: call.result?.data } }
        : call
    const key = requestId ? JSON.stringify([call.parentCallId ?? null, requestId]) : undefined
    const index = key ? requests.get(key) : undefined
    if (index === undefined) {
      if (key) requests.set(key, visible.length)
      visible.push(display)
    } else {
      const original = visible[index]
      visible[index] = {
        ...display,
        callId: original.callId,
        args: original.args,
        startedAt: original.startedAt,
      }
    }
  }
  return visible
}
