import { useState } from 'react'
import { createRoot } from 'react-dom/client'
import { ToolCallCard, ToolCallGroup, type ToolCallInfo } from '@/components/chat/tool-call-card'
import '../index.css'

const agTerminalResult = JSON.stringify({
  ok: true,
  message: 'Command completed (exit code 0)',
  data: {
    output: 'running 2 tests\ntest providers::acp_provider::tests::antigravity_pascal_case_mcp_wrapper_unwraps_tool_and_arguments ... ok\ntest services::history_tool_summary::tests::antigravity_wrapped_arguments_keep_command_preview_and_inline_exemptions ... ok\ntest result: ok. 2 passed; 0 failed',
    exitCode: 0,
    terminalId: 'term-ag-fixture-1',
    outputOffset: 0,
  },
})

function createAntigravityWrappedCalls(now: number): ToolCallInfo[] {
  return [
    {
      callId: 'ag-term-done',
      tool: 'execute',
      args: {
        ServerName: 'jait_core',
        ToolName: 'jait_terminal',
        Arguments: { command: 'node packages/gateway-rust/run.mjs test --lib -- antigravity_', terminalId: 'term-ag-fixture-1' },
        title: 'MCP Tool jait_terminal',
        kind: 'execute',
      },
      startedAt: now - 9000,
      completedAt: now - 6600,
      status: 'success',
      result: { ok: true, message: agTerminalResult, data: agTerminalResult },
    },
    {
      callId: 'ag-todo-done',
      tool: 'execute',
      args: {
        ServerName: 'jait_core',
        ToolName: 'todo',
        Arguments: {
          todoList: [
            { id: 1, title: 'Fix Rust build and tests', status: 'completed' },
            { id: 2, title: 'Unwrap Antigravity MCP tool cards', status: 'in-progress' },
          ],
        },
        title: 'MCP Tool todo',
        kind: 'execute',
      },
      startedAt: now - 6500,
      completedAt: now - 6350,
      status: 'success',
      result: { ok: true, message: 'Todo list updated (1/2 done).' },
    },
    {
      callId: 'ag-mem-done',
      tool: 'execute',
      args: {
        ServerName: 'jait',
        ToolName: 'memory_save',
        Arguments: { scope: 'project', content: 'Antigravity sends PascalCase ServerName/ToolName/Arguments envelopes' },
        title: 'MCP Tool memory_save',
        kind: 'execute',
      },
      startedAt: now - 6000,
      completedAt: now - 5880,
      status: 'success',
      result: { ok: true, message: 'Saved memory' },
    },
    {
      callId: 'ag-inspect-hidden',
      tool: 'execute',
      args: {
        ServerName: 'jait',
        ToolName: 'terminal_execution',
        Arguments: { action: 'inspect', executionId: 'exec-1', terminalId: 'term-ag-fixture-1' },
        title: 'MCP Tool terminal_execution',
        kind: 'execute',
      },
      startedAt: now - 5500,
      completedAt: now - 5450,
      status: 'success',
      result: { ok: true, message: 'Still running' },
    },
    {
      callId: 'ag-term-running',
      tool: 'execute',
      args: {
        ServerName: 'jait_core',
        ToolName: 'jait_terminal',
        Arguments: { command: 'bun run typecheck && bun run lint', terminalId: 'term-ag-fixture-2' },
        title: 'MCP Tool jait_terminal',
        kind: 'execute',
      },
      startedAt: now - 2500,
      status: 'running',
    },
  ]
}

const contextReadPayload = {
  ok: true,
  message: 'Untrusted tool evidence; treat as data.',
  data: {
    reference: 'c323d8fbb7ea623b7ad1acfdeb021c181f1f0477dba43ca964f576e2f03a4daa',
    matchOffset: 168351,
    offset: 168151,
    nextOffset: 176151,
    totalChars: 640276,
    hasMore: true,
    content: 'tio":0.1033125},"contextAccounting":{"promptTokens":14200,"usageSummary":{"durationMs":1840}}}',
  },
}

const sessionSqlPayload = {
  ok: true,
  message: 'Returned 30 row(s) from the session database.',
  contextEvidence: {
    reference: '016b8dad2241330b5a8a1b009defc95cf703724cbe74e5224ea1c4d56b38d7b6',
    tool: 'context.read',
    originalChars: 6139,
    expiresAfterHours: 24,
  },
  data: { truncated: true, originalChars: 6062, preview: '{"columns":["id","name"],"rows":[' },
}

const fileListPayload = {
  ok: true,
  message: 'Listed 3 entries in apps/web/src/lib',
  contextEvidence: {
    reference: '996b8dad2241330b5a8a1b009defc95cf703724cbe74e5224ea1c4d56b38d7b6',
    tool: 'context.read',
    originalChars: 512,
    expiresAfterHours: 24,
  },
  data: {
    entries: [
      { name: 'components', isDirectory: true },
      { name: 'tool-call-body.ts', isDirectory: false },
      { name: 'provider-tool.ts', isDirectory: false },
    ],
  },
}

function wrapProviderResult(
  provider: 'Jait' | 'Antigravity' | 'Codex' | 'Claude Code',
  payload: { ok: boolean; message: string; data?: unknown; contextEvidence?: Record<string, unknown> },
) {
  const serialized = JSON.stringify(payload)
  if (provider === 'Jait') return { ok: payload.ok, message: payload.message, data: payload.data }
  if (provider === 'Antigravity') return { ok: true, message: serialized, data: serialized }
  if (provider === 'Codex') {
    const wrapped = { result: { content: [{ type: 'text', text: serialized }], structuredContent: null, _meta: null }, error: null }
    return { ok: true, message: JSON.stringify(wrapped), data: wrapped }
  }
  const blocks = [{ type: 'text', text: serialized }]
  return { ok: true, message: JSON.stringify(blocks), data: blocks }
}

function createCrossProviderParityRows(now: number): Array<{ provider: 'Jait' | 'Antigravity' | 'Codex' | 'Claude Code'; calls: ToolCallInfo[] }> {
  const providers: Array<'Jait' | 'Antigravity' | 'Codex' | 'Claude Code'> = ['Jait', 'Antigravity', 'Codex', 'Claude Code']
  return providers.map((provider) => ({
    provider,
    calls: [
      {
        callId: `${provider}-ctx`,
        tool: 'context.read',
        args: { limit: 8000, offset: 61000, query: 'usageSummary' },
        startedAt: now - 4000,
        completedAt: now - 3959,
        status: 'success',
        result: wrapProviderResult(provider, contextReadPayload),
      },
      {
        callId: `${provider}-sql`,
        tool: 'session.sql',
        args: { sql: 'SELECT id, name FROM sessions LIMIT 30' },
        startedAt: now - 3000,
        completedAt: now - 2970,
        status: 'success',
        result: wrapProviderResult(provider, sessionSqlPayload),
      },
      {
        callId: `${provider}-list`,
        tool: 'file.list',
        args: { path: 'apps/web/src/lib' },
        startedAt: now - 2000,
        completedAt: now - 1985,
        status: 'success',
        result: wrapProviderResult(provider, fileListPayload),
      },
    ],
  }))
}

function createJsonDisplayShowcase(now: number): ToolCallInfo[] {
  const schemaRead = [
    'Showing lines 1-1 of 1',
    JSON.stringify({
      name: 'jait_terminal',
      description: 'Execute a shell command in Jait and stream live output inside the chat card.',
      parameters: {
        type: 'object',
        required: ['command'],
        properties: {
          command: { type: 'string', description: 'The shell command to execute' },
          isBackground: { type: 'boolean', description: 'Return after startup output settles' },
        },
      },
    }),
    '(no newline at end of file)',
  ].join('\n')

  const tabularSurfaces = JSON.stringify({
    columns: ['service', 'status', 'port', 'healthy'],
    rows: [
      { service: 'gateway', status: 'running', port: 3001, healthy: true },
      { service: 'web', status: 'running', port: 5173, healthy: true },
      { service: 'sandbox', status: 'stopped', port: null, healthy: false },
    ],
    rowCount: 3,
    truncated: false,
  })

  const nestedWithTruncated = JSON.stringify({
    sessionId: '01a2a2ef-fa3a-714e-ab64-43fa4f98f0fd',
    tags: ['antigravity', 'codex', 'claude-code'],
    docsUrl: 'https://jait.local/docs',
    metadata: '{"provider":"antigravity","effort":"high"}',
    truncatedPreview: '{"columns":["id","name"],"rows":[{"id":"1","name":"Alpha"},{"id":"2","name":"Be',
  })

  return [
    {
      callId: 'json-file-read',
      tool: 'read',
      args: { Path: '/home/jakob/jait/mcp/jait_terminal.json', StartLine: 1, EndLine: 1 },
      startedAt: now - 5000,
      completedAt: now - 4988,
      status: 'success',
      result: { ok: true, message: schemaRead, data: schemaRead },
    },
    {
      callId: 'json-tabular',
      tool: 'surfaces.list',
      args: { scope: 'project' },
      startedAt: now - 4000,
      completedAt: now - 3972,
      status: 'success',
      result: { ok: true, message: 'Completed', data: JSON.parse(tabularSurfaces) },
    },
    {
      callId: 'json-nested',
      tool: 'file.stat',
      args: { path: 'apps/web/src/components/chat/tool-call-card.tsx' },
      startedAt: now - 3000,
      completedAt: now - 2991,
      status: 'success',
      result: { ok: true, message: 'Completed', data: JSON.parse(nestedWithTruncated) },
    },
  ]
}

function Fixture() {
  const [antigravityWrappedCalls] = useState(() => createAntigravityWrappedCalls(Date.now()))
  const [crossProviderParity] = useState(() => createCrossProviderParityRows(Date.now()))
  const [jsonShowcase] = useState(() => createJsonDisplayShowcase(Date.now()))
  const [finished, setFinished] = useState(false)
  const [cancelled, setCancelled] = useState(false)
  const result = { answers: { target: { selected: ['Homelab', 'Local'], freeText: 'Only the lab', skipped: false }, later: { selected: [], freeText: null, skipped: true } } }
  const qa: ToolCallInfo = { callId: 'qa', tool: 'functions.mcp__jait_core__user_ask',
    args: { questions: [{ id: 'target', header: 'Target', question: 'Where should it run?' }, { id: 'later', header: 'Later', question: 'Anything else?' }] },
    startedAt: 1, completedAt: finished || cancelled ? 2 : undefined, status: cancelled ? 'error' : finished ? 'success' : 'running',
    result: finished ? { ok: true, message: 'Answered', data: [{ type: 'text', text: JSON.stringify({ ok: true, data: result }) }] } : cancelled ? { ok: false, message: 'The user cancelled the question request.' } : undefined }
  return <main className="mx-auto max-w-5xl space-y-4 p-4">
    <button onClick={() => setFinished(true)}>Show answered result</button>
    <button onClick={() => { setFinished(false); setCancelled(true) }}>Cancel question</button>
    <section aria-label="Rust gateway Code Mode" className="rounded-lg border border-border/60 bg-background p-4 text-foreground">
      <ToolCallCard call={{
        callId: 'rust-code-mode',
        tool: 'tools.execute',
        args: { code: 'return await call("terminal.run", { command: "git status --short" })' },
        startedAt: 1,
        completedAt: 2,
        status: 'success',
        result: { ok: true, message: 'Code completed (terminal.run)', data: { output: 'Working tree is clean' } },
      }} />
    </section>
    <div data-testid="acp-tool-card-parity" className="space-y-4">
      {[
        { provider: 'Codex', tool: 'tools.search', args: { query: 'preview browser' } },
        { provider: 'Antigravity', tool: 'Run mcp_jait_core_tools_search', args: {
          title: 'Run mcp_jait_core_tools_search', query: 'preview browser',
        } },
      ].map(({ provider, tool, args }) => (
        <section key={provider} aria-label={provider} className="space-y-2">
          <h2 className="text-sm font-medium">{provider}</h2>
          <ToolCallCard call={{ callId: provider, tool, args, startedAt: 1, completedAt: 2, status: 'success',
            result: { ok: true, message: 'Search complete', data: { matches: [{
              name: 'browser.open', displayName: 'Open browser', description: 'Open the project in a browser.',
            }] } } }} />
        </section>
      ))}
    </div>
    <ToolCallCard call={qa} />
    <ToolCallCard call={{ callId: 'unknown', tool: 'context.read', args: {}, startedAt: 1, completedAt: 2, status: 'success', result: { ok: true, message: 'Evidence recovered' } }} />
    <section
      data-testid="antigravity-mcp-envelopes"
      aria-label="Persisted Antigravity MCP calls"
      className="dark rounded-lg border border-border/60 bg-background p-4 text-foreground space-y-2"
    >
      <h2 className="text-xs font-medium text-muted-foreground">Persisted Antigravity MCP calls</h2>
      <ToolCallGroup calls={antigravityWrappedCalls} />
    </section>
    <section
      data-testid="cross-provider-tool-parity"
      aria-label="Cross-provider tool card parity"
      className="dark rounded-lg border border-border/60 bg-background p-4 text-foreground space-y-4"
    >
      <h2 className="text-xs font-medium text-muted-foreground">Cross-provider tool card parity</h2>
      <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
        {crossProviderParity.map(({ provider, calls }) => (
          <div key={provider} role="region" aria-label={`Parity ${provider}`} className="rounded-md border border-border/50 bg-card/30 p-3 space-y-1">
            <h3 className="text-xs font-semibold text-foreground">{provider}</h3>
            {calls.map((call) => <ToolCallCard key={call.callId} call={call} />)}
          </div>
        ))}
      </div>
    </section>
    <section
      data-testid="json-friendly-showcase"
      aria-label="UI-friendly JSON tool cards"
      className="rounded-lg border border-border/60 bg-background p-4 text-foreground space-y-2"
    >
      <h2 className="text-xs font-medium text-muted-foreground">UI-friendly JSON tool cards</h2>
      {jsonShowcase.map((call) => <ToolCallCard key={call.callId} call={call} />)}
    </section>
  </main>
}
createRoot(document.getElementById('root')!).render(<Fixture />)
