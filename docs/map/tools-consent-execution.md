# Tools, consent, and execution

## Tool discovery and dispatch

- Start with the tool definition and [ToolRegistry](../../packages/gateway/src/tools/registry.ts). The [gateway entry point](../../packages/gateway/src/index.ts) registers built-in tools. Check the [MCP route](../../packages/gateway/src/routes/mcp-server.ts) for provider-facing discovery and invocation, or [MCP server tools](../../packages/gateway/src/tools/mcp-server-tools.ts) for registering tools from an external server.
- If you change a name, schema, or visibility rule, check discovery and invocation for the affected providers. Use the [tool testing guide](../tool-testing.md) and [MCP route tests](../../packages/gateway/src/routes/mcp-server.test.ts).

## Consent

- Follow [ConsentAwareExecutor](../../packages/gateway/src/security/consent-executor.ts), [ConsentManager](../../packages/gateway/src/security/consent-manager.ts), and the [consent routes](../../packages/gateway/src/routes/consent.ts) when changing execution policy or interactive approvals.
- If the change alters which calls wait for consent, check how the original call resumes or cancels and where the effect executes. Start with the [executor tests](../../packages/gateway/src/security/consent-executor.test.ts) and [consent workflow tests](../../packages/gateway/src/routes/consent-workflow.test.ts).

## Tracked terminal commands

- [Terminal behavior](../terminal-execution.md) defines the user-facing contract. Start with `createJaitTerminalTool` and `createTerminalRunTool` in [terminal-tools.ts](../../packages/gateway/src/tools/terminal-tools.ts). The defaults and bounds for `yieldTimeMs` are in [command-wait.ts](../../packages/gateway/src/lib/command-wait.ts).
- Follow a yielded command to the [background command monitor](../../packages/gateway/src/services/background-command-monitor.ts) for completion, and to [terminal.execution](../../packages/gateway/src/tools/terminal-execution.ts) for inspect and cancel. Check the [terminal surface](../../packages/gateway/src/surfaces/terminal.ts) when the process lifecycle or terminal reuse changes.
- A wait-policy change affects the tool schema, returned running state, and completion behavior. Check [terminal tool tests](../../packages/gateway/src/tools/terminal-tools.test.ts) and the [cross-gateway terminal contract](../../tests/contract/tests/gateway_rust_terminal_execution.rs) when changing shared behavior.
