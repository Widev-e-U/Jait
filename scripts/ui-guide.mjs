// Run with Bun. stdout belongs exclusively to MCP (newline-delimited JSON-RPC).
import { createInterface } from 'node:readline'

const secret = process.env.JAIT_GUIDE_KEY
if (!/^[a-f0-9]{64}$/.test(secret ?? '')) throw Error('Set JAIT_GUIDE_KEY to a fresh 32-byte hex key')
const clients = new Map()
const pending = new Map()
const surfaces = ['web', 'tui']
const actions = {
  inspect: 'List paired page, targets and available actions. No page contents.',
  navigate: 'Open a listed page or return to chat.',
  show: 'Reveal a named control without activating it.',
  activate: 'Operate a listed navigation control. Never submit or approve.',
  move: 'Position floating Web chat with left or right, or use minimize or restore. Respect user pins.',
}
const tools = Object.entries(actions).map(([action, description]) => ({
  name: 'ui.' + action, description,
  inputSchema: {
    type: 'object', additionalProperties: false,
    properties: {
      surface: { type: 'string', enum: surfaces },
      ...(action === 'inspect' ? {} : { target: { type: 'string', pattern: '^[a-z][a-z0-9.-]{0,63}$' } }),
    },
    required: action === 'inspect' ? ['surface'] : ['surface', 'target'],
  },
}))

const server = Bun.serve({
  hostname: '127.0.0.1', port: Number(process.env.JAIT_GUIDE_PORT || 17846),
  fetch(req, server) {
    const surface = new URL(req.url).pathname.slice(1)
    const origin = req.headers.get('origin')
    if (surfaces.includes(surface) && (!origin || /^http:\/\/(localhost|127\.0\.0\.1):\d+$/.test(origin))
      && server.upgrade(req, { data: { surface } })) return
    return new Response('Unavailable', { status: 403 })
  },
  websocket: {
    maxPayloadLength: 8192,
    open(ws) { ws.data.timer = setTimeout(() => ws.close(), 3000) },
    message(ws, raw) {
      const { surface } = ws.data
      if (clients.get(surface) !== ws) {
        if (raw !== secret || clients.has(surface)) return ws.close(1008)
        clearTimeout(ws.data.timer)
        clients.set(surface, ws)
        ws.send('ready')
        return
      }
      try {
        const { id, state, error } = JSON.parse(raw)
        const request = pending.get(surface)
        if (request?.id === id && request) request.finish(error ? { error } : state)
      } catch { ws.close(1008) }
    },
    close(ws) {
      clearTimeout(ws.data.timer)
      const { surface } = ws.data
      if (clients.get(surface) !== ws) return
      clients.delete(surface)
      pending.get(surface)?.finish({ error: 'Client disconnected. Inspect before retrying.' })
    },
  },
})

async function call({ name, arguments: args } = {}) {
  const action = tools.find(t => t.name === name)?.name.slice(3)
  const { surface, target } = args ?? {}
  if (!action || !surfaces.includes(surface) || Object.keys(args).some(k => !['surface','target'].includes(k))
    || (action === 'inspect' ? target !== undefined : typeof target !== 'string' || !/^[a-z][a-z0-9.-]{0,63}$/.test(target)))
    return { error: 'Invalid call. Check tools/list.' }
  const ws = clients.get(surface)
  if (!ws) return { error: 'Pair this client first.' }
  if (pending.has(surface)) return { error: 'Wait for the current step.' }
  return new Promise(resolve => {
    const id = crypto.randomUUID()
    const timer = setTimeout(() => finish({ error: 'No acknowledgement. Inspect before retrying.' }), 4000)
    function finish(result) {
      clearTimeout(timer)
      pending.delete(surface)
      resolve(result ?? { error: 'Missing client state.' })
    }
    pending.set(surface, { id, finish })
    ws.send(JSON.stringify({ id, action, target }))
  })
}

async function respond({ id, method, params }) {
  if (id === undefined) return
  const reply = { jsonrpc: '2.0', id }
  if (method === 'initialize') {
    const versions = ['2025-11-25','2025-06-18','2025-03-26','2024-11-05']
    reply.result = { protocolVersion: versions.includes(params?.protocolVersion) ? params.protocolVersion : versions[0],
      capabilities: { tools: {} }, serverInfo: { name: 'jait-ui-guide', version: '0.1.0' } }
  } else if (method === 'ping') reply.result = {}
  else if (method === 'tools/list') reply.result = { tools }
  else if (method === 'tools/call') {
    const state = await call(params)
    reply.result = { isError: Boolean(state.error), content: [{ type: 'text', text: JSON.stringify(state) }] }
  } else reply.error = { code: -32601, message: 'Unknown method' }
  console.log(JSON.stringify(reply))
}

const input = createInterface({ input: process.stdin })
input.on('line', line => {
  try { void respond(JSON.parse(line)) }
  catch { console.log(JSON.stringify({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Invalid JSON' } })) }
})
input.on('close', () => server.stop(true))
