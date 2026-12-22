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

function Fixture() {
  const [antigravityWrappedCalls] = useState(() => createAntigravityWrappedCalls(Date.now()))
  const [finished, setFinished] = useState(false)
  const [cancelled, setCancelled] = useState(false)
  const result = { answers: { target: { selected: ['Homelab', 'Local'], freeText: 'Only the lab', skipped: false }, later: { selected: [], freeText: null, skipped: true } } }
  const qa: ToolCallInfo = { callId: 'qa', tool: 'functions.mcp__jait_core__user_ask',
    args: { questions: [{ id: 'target', header: 'Target', question: 'Where should it run?' }, { id: 'later', header: 'Later', question: 'Anything else?' }] },
    startedAt: 1, completedAt: finished || cancelled ? 2 : undefined, status: cancelled ? 'error' : finished ? 'success' : 'running',
    result: finished ? { ok: true, message: 'Answered', data: [{ type: 'text', text: JSON.stringify({ ok: true, data: result }) }] } : cancelled ? { ok: false, message: 'The user cancelled the question request.' } : undefined }
  return <main className="mx-auto max-w-2xl space-y-4 p-4">
    <button onClick={() => setFinished(true)}>Show answered result</button>
    <button onClick={() => { setFinished(false); setCancelled(true) }}>Cancel question</button>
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
  </main>
}
createRoot(document.getElementById('root')!).render(<Fixture />)
