import { describe, expect, it } from 'vitest'
import type { ToolCallInfo } from '@/components/chat/tool-call-card'
import { collectCodexSubAgents } from './codex-sub-agents'

const native = { type: 'collabAgentToolCall', senderThreadId: 'parent' }

function operation(call: Pick<ToolCallInfo, 'callId' | 'tool'> & Partial<ToolCallInfo>): ToolCallInfo {
  return { args: native, status: 'success', startedAt: 0, ...call }
}

describe('collectCodexSubAgents', () => {
  it('uses the worker reports in completion order and keeps an earlier message when a later report has none', () => {
    const spawn = operation({
      callId: 'spawn', tool: 'agent.spawn', args: { ...native, prompt: 'Check the fixtures' }, startedAt: 10, completedAt: 15,
      result: { ok: true, message: '', data: { receiverThreadIds: ['worker'] } },
    })
    const wait = operation({
      callId: 'wait', tool: 'agent.wait', startedAt: 20, completedAt: 40,
      result: { ok: true, message: '', data: { agentsStates: { worker: { status: 'completed' } } } },
    })
    const list = operation({
      callId: 'list', tool: 'agent.list', startedAt: 25, completedAt: 30,
      result: { ok: true, message: '', data: { agentsStates: { worker: { status: 'running', message: 'Checked the fixtures.' } } } },
    })

    expect(collectCodexSubAgents([spawn]).agents[0].status).toBeUndefined()
    expect(collectCodexSubAgents([spawn, wait, list]).agents).toEqual([{
      key: 'spawn:0', id: 'worker', task: 'Check the fixtures', status: 'completed', message: 'Checked the fixtures.',
      operations: [spawn, wait, list],
    }])
  })

  it('recognizes replayed ACP titles without treating an ordinary wait as a worker operation', () => {
    const { agents, operationIds } = collectCodexSubAgents([
      operation({ callId: 'old-spawn', tool: 'spawnAgent', args: { senderThreadId: 'parent', prompt: 'Check the fixtures', receiverThreadIds: ['worker'] } }),
      operation({ callId: 'old-wait', tool: 'wait', args: { senderThreadId: 'parent', agentsStates: { worker: { status: 'interrupted' } } } }),
      operation({ callId: 'unidentified-wait', tool: 'wait_agent', args: {} }),
      operation({ callId: 'read', tool: 'file.read', args: {}, result: {
        ok: true, message: '', data: { ...native, receiverThreadIds: ['worker'] },
      } }),
    ])
    expect(agents).toMatchObject([{ id: 'worker', task: 'Check the fixtures', status: 'interrupted' }])
    expect([...operationIds]).toEqual(['old-spawn', 'old-wait'])
  })

  it('leaves explicit tool transcripts and approvals in their normal rendering path', () => {
    const { agents, operationIds } = collectCodexSubAgents([
      operation({ callId: 'outer', tool: 'agent.spawn', args: { ...native, receiverThreadIds: ['worker'] } }),
      operation({ callId: 'inner', tool: 'agent.spawn', parentCallId: 'outer', args: { ...native, receiverThreadIds: ['nested-worker'] } }),
      operation({ callId: 'approved', tool: 'agent.spawn', approvalRequestId: 'approval', status: 'pending' }),
    ])
    expect(agents).toEqual([])
    expect(operationIds.size).toBe(0)
  })
})
