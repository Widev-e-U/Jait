import type { ToolCallInfo } from '@/components/chat/tool-call-card'
import { normalizeToolName } from './tool-call-body'

interface AgentReport {
  status?: string
  message?: string
}

export interface CodexSubAgent extends AgentReport {
  key: string
  id?: string
  task?: string
  operations: ToolCallInfo[]
}

export interface CodexSubAgentActivity {
  agents: CodexSubAgent[]
  operationIds: ReadonlySet<string>
}

// Older ACP runs kept the provider's raw title and input on the tool call.
const acpOperations = new Map([
  ['spawnAgent', 'agent.spawn'],
  ['wait', 'agent.wait'],
  ['sendInput', 'agent.send'],
  ['sendMessage', 'agent.send'],
  ['followupTask', 'agent.send'],
  ['interruptAgent', 'agent.interrupt'],
  ['closeAgent', 'agent.close'],
  ['resumeAgent', 'agent.resume'],
  ['listAgents', 'agent.list'],
])
const collaborationTools = new Set(['agent', ...acpOperations.values()])

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, unknown> : undefined
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value.trim() : undefined
}

export function isCodexCollaboration(data: Record<string, unknown> | undefined): boolean {
  return data?.type === 'collabAgentToolCall' || data?.type === 'collab_agent_tool_call'
}

function collaborationTool(call: ToolCallInfo, result: Record<string, unknown> | undefined): string | undefined {
  if (isCodexCollaboration(call.args) || isCodexCollaboration(result)) {
    const tool = acpOperations.get(call.tool) ?? normalizeToolName(call.tool)
    return collaborationTools.has(tool) ? tool : undefined
  }
  if (typeof call.args.senderThreadId === 'string') return acpOperations.get(call.tool)
}

export function isCodexCollaborationCall(call: ToolCallInfo): boolean {
  return collaborationTool(call, asRecord(call.result?.data)) !== undefined
}

export function getCodexAgentStates(...sources: Array<Record<string, unknown> | undefined>): Map<string, AgentReport> {
  const agents = new Map<string, AgentReport>()
  for (const data of sources) {
    const receivers = data?.receiverThreadIds ?? data?.receiver_thread_ids
    if (Array.isArray(receivers)) {
      for (const id of receivers) {
        if (typeof id === 'string' && id && !agents.has(id)) agents.set(id, {})
      }
    }
    const states = asRecord(data?.agentsStates ?? data?.agents_states)
    for (const [id, value] of Object.entries(states ?? {})) {
      if (!id) continue
      const state = asRecord(value)
      const previous = agents.get(id)
      agents.set(id, {
        status: text(state?.status) ?? previous?.status,
        message: text(state?.message) ?? previous?.message,
      })
    }
  }
  return agents
}

/** Group the operations in an assistant reply by provider worker ID. Operation
 * completion and worker completion are separate events in Codex. */
export function collectCodexSubAgents(calls: ToolCallInfo[]): CodexSubAgentActivity {
  const agents: CodexSubAgent[] = []
  const byId = new Map<string, CodexSubAgent>()
  const operationIds = new Set<string>()
  const parentIds = new Set(calls.flatMap(call => call.parentCallId ? [call.parentCallId] : []))
  const callIds = new Set(calls.map(call => call.callId))
  const reports: Array<{ agent: CodexSubAgent; report: AgentReport; at: number }> = []

  for (const call of calls) {
    // Leave tool approvals and explicit child transcripts with their own cards.
    if (call.detailsDeferred || call.approvalRequestId || parentIds.has(call.callId)
      || (call.parentCallId && callIds.has(call.parentCallId))) continue
    const result = asRecord(call.result?.data)
    const tool = collaborationTool(call, result)
    if (!tool) continue

    const states = getCodexAgentStates(call.args, result)
    const operation = tool === call.tool ? call : { ...call, tool }
    const task = tool === 'agent.spawn' ? text(result?.prompt) ?? text(call.args.prompt) : undefined
    if (!states.size) {
      if (tool !== 'agent.spawn' || call.status === 'success') continue
      agents.push({
        key: `${call.callId}:0`, task,
        status: call.status === 'error' ? 'startFailed' : 'pendingInit',
        operations: [operation],
      })
    }

    let index = 0
    for (const [id, report] of states) {
      let agent = byId.get(id)
      if (!agent) {
        agent = { key: `${call.callId}:${index}`, id, operations: [] }
        byId.set(id, agent)
        agents.push(agent)
      }
      if (task) agent.task = task
      agent.operations.push(operation)
      reports.push({ agent, report, at: call.completedAt ?? call.startedAt })
      index += 1
    }
    operationIds.add(call.callId)
  }

  // Calls are displayed in start order. Concurrent operations can report
  // their results in a different order.
  for (const { agent, report } of reports.sort((a, b) => a.at - b.at)) {
    if (report.status) agent.status = report.status
    if (report.message) agent.message = report.message
  }
  return { agents, operationIds }
}
