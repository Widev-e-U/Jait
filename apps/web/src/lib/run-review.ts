import type { ChatMessage } from '@/hooks/useChat'
import type { TodoItem } from '@/components/chat/todo-list'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'

function evidence(call: ToolCallInfo) {
  const data = call.result?.data as Record<string, unknown> | undefined
  const execution = typeof data?.executionId === 'string' ? data.executionId : undefined
  const exit = typeof data?.exitCode === 'number' ? data.exitCode : undefined
  const outcome = call.status === 'error' || call.result?.ok === false || (exit !== undefined && exit !== 0)
    ? 'Failed' : call.status === 'running' || call.status === 'pending' || data?.yielded || data?.isBackground || data?.status === 'running'
      ? 'Outstanding' : call.detailsDeferred || !call.result || (execution && exit === undefined)
        ? 'Unverified' : 'Succeeded'
  return { id: call.callId, tool: call.tool, outcome, execution, exit, summary: call.result?.message?.slice(0, 1000) }
}

// A successful call records an observation. Relevance to an answer is a separate judgment.
export function checkpoint(messages: ChatMessage[], todos: TodoItem[]) {
  const start = messages.findLastIndex(m => m.role === 'user' && !m.kind && !m.steered)
  const turn = messages.slice(Math.max(start, 0))
  const records = turn.flatMap(m => m.toolCalls ?? []).map(evidence)
  const unfinished = todos.filter(t => t.status !== 'completed').map(t => t.title)
  const completed = todos.filter(t => t.status === 'completed').map(t => t.title)
  const outstanding = records.filter(r => r.outcome === 'Outstanding')
  const gaps = records.filter(r => r.outcome === 'Failed' || r.outcome === 'Unverified')
  const answer = turn.findLast(m => m.role === 'assistant' && m.content.trim())
  const next = outstanding.length ? `Check ${outstanding[0].execution ?? outstanding[0].tool} before starting another operation.`
    : gaps.length ? `Inspect the result of ${gaps[0].tool} and verify the outcome.`
    : unfinished[0] ?? (answer ? 'Check the answer against the recorded results.' : 'Review the latest request and resume from the last confirmed step.')
  return { task: turn[0]?.role === 'user' ? turn[0].displayContent || turn[0].content : undefined,
    answer: answer?.content, answerId: answer?.id, records, completed, unfinished, next }
}

export async function makeReport(kind: 'run' | 'assessment', report: unknown, evidence: unknown[]) {
  const entries = [report, ...evidence].map(value => JSON.stringify(value))
  const sha256 = await Promise.all(entries.map(async entry => {
    const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(entry))
    return Array.from(new Uint8Array(digest), b => b.toString(16).padStart(2, '0')).join('')
  }))
  return { format: 'jait-evidence-v1', kind, manifest: { count: entries.length, sha256 }, entries }
}

export function downloadJson(value: unknown, name: string) {
  const url = URL.createObjectURL(new Blob([JSON.stringify(value, null, 2)], { type: 'application/json' }))
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
