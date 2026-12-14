// A permission round trip only. Never run commands or persist MCP credentials.
import { createInterface } from 'node:readline'
const sessionId = 'acp-smoke'
const send = message => console.log(JSON.stringify({ jsonrpc: '2.0', ...message }))
let prompt
for await (const line of createInterface({ input: process.stdin })) {
  const { id, method, result } = JSON.parse(line)
  if (method === 'initialize') send({ id, result: { protocolVersion: 1 } })
  else if (method === 'session/new') send({ id, result: { sessionId } })
  else if (method === 'session/set_config_option') send({ id, result: {} })
  else if (method === 'session/prompt') {
    prompt = id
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
