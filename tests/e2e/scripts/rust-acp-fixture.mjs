// Only fixed fixture commands go through Jait. Never persist MCP credentials.
import { existsSync } from 'node:fs'
import { setTimeout as delay } from 'node:timers/promises'
import { createInterface } from 'node:readline'
const sessionId = 'acp-smoke'
const send = message => console.log(JSON.stringify({ jsonrpc: '2.0', ...message }))
let servers
async function scopedTerminal() {
  let terminal
  const names = new Set()
  for (const server of servers) {
    const rpc = async (method, params) => {
      const response = await fetch(server.url, {
        method: 'POST', redirect: 'error', signal: AbortSignal.timeout(45_000),
        headers: { Authorization: server.headers[0].value, 'Content-Type': 'application/json' },
        body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
      })
      return (await response.json()).result
    }
    const { tools } = await rpc('tools/list', {})
    for (const { name, inputSchema } of tools) {
      if (!['user_ask', 'terminal_run'].includes(name) || names.has(name)) {
        throw new Error('Unrelated or duplicate tool exposed on scoped ACP server')
      }
      names.add(name)
      if (name === 'terminal_run') {
        if (inputSchema?.type !== 'object' || inputSchema.additionalProperties !== false
          || Object.keys(inputSchema.properties ?? {}).length !== 1
          || inputSchema.properties?.command?.type !== 'string'
          || !Array.isArray(inputSchema.required) || inputSchema.required.length !== 1
          || inputSchema.required[0] !== 'command') {
          throw new Error('Scoped terminal must advertise only a required command')
        }
        terminal = rpc
      }
    }
  }
  if (!names.has('user_ask')) throw new Error('Missing scoped question tool')
  return terminal
}
async function terminalDecision(cancel) {
  const rpc = await scopedTerminal()
  if (rpc) {
    const command = cancel ? 'echo started > started.txt && sleep 4 && echo leaked > leaked.txt' : 'echo approved > approved.txt && cat approved.txt'
    const call = args => rpc('tools/call', { name: 'terminal_run', arguments: args })
    if (!(await call({ command, terminalId: 'other' })).isError) return 'unsafe target'
    const pending = call({ command })
    if (cancel) {
      void pending.catch(() => {})
      for (let i = 0; i < 600; i++) {
        if (existsSync('started.txt')) return 'ending turn'
        await delay(50)
      }
      return 'start timeout'
    }
    const result = await pending
    if (!result.isError) return 'approved'
    return JSON.parse(result.content[0].text).data?.consentRejected ? 'rejected' : 'failed'
  }
  return 'terminal unavailable'
}
let prompt
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, result, params } = JSON.parse(line)
  if (method === 'initialize') send({ id, result: { protocolVersion: 1 } })
  else if (method === 'session/new') {
    servers = params.mcpServers
    send({ id, result: { sessionId } })
  }
  else if (method === 'session/set_config_option') send({ id, result: {} })
  else if (method === 'session/prompt') {
    prompt = id
    const text = JSON.stringify(params.prompt)
    if (text.includes('Request fixture terminal')) {
      const decision = await terminalDecision(text.includes('end early'))
      for (const chunk of ['Fixture terminal ', decision]) {
        send({ method: 'session/update', params: { sessionId, update: {
          sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: chunk },
        } } })
      }
      send({ id, result: { stopReason: 'end_turn' } })
      continue
    }
    if (await scopedTerminal()) throw new Error('Terminal exposed without a project')
    send({ id: 'permission', method: 'session/request_permission', params: {
      sessionId, toolCall: { toolCallId: 'inspect', title: 'Inspect smoke fixture' },
      options: [{ optionId: 'approved', kind: 'allow_once', name: 'Allow' },
        { optionId: 'rejected', kind: 'reject_once', name: 'Reject' }],
    } })
  } else if (id === 'permission') {
    for (const text of ['Fixture decision ', result.outcome.optionId]) {
      send({ method: 'session/update', params: { sessionId, update: {
        sessionUpdate: 'agent_message_chunk', content: { type: 'text', text },
      } } })
    }
    send({ id: prompt, result: { stopReason: 'end_turn' } })
  }
}
