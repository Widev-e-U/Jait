import { reportDigest } from '../../../../scripts/verify-report.mjs'
import type { RunReview } from '@jait/shared'
import type { ChatMessage } from '@/hooks/useChat'
import type { TodoItem } from '@/components/chat/todo-list'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'

function evidence(call: ToolCallInfo) {
  const data = call.result?.data as Record<string, unknown> | undefined
  const execution = typeof data?.executionId === 'string' ? data.executionId : undefined
  const exit = typeof data?.exitCode === 'number' ? data.exitCode : undefined
  const outcome = data?.timedOut || ['failed', 'cancelled', 'timed_out'].includes(String(data?.status)) || call.status === 'error' || call.result?.ok === false || (exit !== undefined && exit !== 0)
    ? 'Failed' : call.status === 'running' || call.status === 'pending' || (exit === undefined && (data?.yielded || data?.isBackground || data?.status === 'running'))
      ? 'Outstanding' : call.detailsDeferred || !call.result || (execution && exit === undefined && data?.status !== 'completed')
        ? 'Unverified' : 'Succeeded'
  return { id: call.callId, tool: call.tool, outcome, execution, exit, summary: call.result?.message?.slice(0, 1000) }
}

// A successful call records an observation. Relevance to an answer is a separate judgment.
export function checkpoint(messages: ChatMessage[], todos: TodoItem[], recovery?: RunReview['recovery']) {
  const start = messages.findLastIndex(m => m.role === 'user' && !m.kind && !m.steered)
  const turn = messages.slice(Math.max(start, 0))
  const saved = new Map(recovery?.records.map(item => [item.id, item]))
  const observations = new Map<string, ReturnType<typeof evidence>>()
  for (const message of turn) {
    for (const call of message.toolCalls ?? []) {
      const record = evidence(call)
      const known = saved.get(record.id)
      if (known && known.tool === record.tool && (call.detailsDeferred || !call.result)) {
        record.outcome = known.outcome
        record.execution = known.execution ?? record.execution
        record.exit = known.exit ?? record.exit
      }
      observations.set(record.id, record)
    }
  }
  const records = [...observations.values()]
  const tasks = todos.length ? todos.map(t => ({ title: t.title, done: t.status === 'completed' })) : recovery?.todos ?? []
  const unfinished = tasks.filter(t => !t.done).map(t => t.title)
  const completed = tasks.filter(t => t.done).map(t => t.title)
  // Keep each observation in the report. An inspection can settle an earlier
  // launch even when only the launch is in the loaded page of the transcript.
  const executions = new Map(recovery?.records.filter(r => r.execution).map(r => [r.execution, r]))
  const latest = new Map<string, { tool: string; execution?: string | null; outcome: string }>()
  for (const record of records) {
    const savedResult = record.execution && executions.get(record.execution)
    const settled = savedResult && (savedResult.outcome === 'Succeeded' || savedResult.outcome === 'Failed')
    latest.set(record.execution ? `execution:${record.execution}` : `call:${record.id}`,
      settled && (record.outcome === 'Outstanding' || record.outcome === 'Unverified') ? savedResult : record)
  }
  const operations = [...latest.values()]
  const outstanding = operations.filter(r => r.outcome === 'Outstanding')
  const gaps = operations.filter(r => r.outcome === 'Failed' || r.outcome === 'Unverified')
  const answer = turn.findLast(m => m.role === 'assistant' && m.content.trim())
  const next = outstanding.length ? `Check ${outstanding[0].execution ?? outstanding[0].tool} before starting another operation.`
    : gaps.length ? `Inspect the result of ${gaps[0].tool} and verify the outcome.`
    : !records.length && recovery?.records.length ? recovery.next
    : unfinished[0] ?? (answer ? 'Check the answer against the recorded results.' : 'Review the latest request and resume from the last confirmed step.')
  return { task: turn[0]?.role === 'user' ? turn[0].displayContent || turn[0].content : undefined,
    answer: answer?.content, answerId: answer?.id, records, completed, unfinished, next }
}

export async function makeReport(kind: 'run' | 'assessment', report: unknown, evidence: unknown[]) {
  const entries = [report, ...evidence]
  const sha256 = await Promise.all(entries.map(reportDigest))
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
