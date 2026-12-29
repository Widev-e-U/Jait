import {mergeJaitCodexConfig,JAIT_CORE_MCP_SERVER_NAME,JAIT_DEFERRED_MCP_SERVER_NAME,JAIT_CORE_CODE_MODE_NAMESPACE,OMNIROUTE_MCP_SERVER_NAME} from '../../../packages/gateway/src/providers/jait-mcp.ts';
export async function dispatch(call:any) {
 if (call.op === 'nativemcp.toolCalls') {
  const { handleMcpRequest } = await import('../../../packages/gateway/src/routes/mcp-server.ts');
  const { ToolRegistry } = await import('../../../packages/gateway/src/tools/registry.ts');
  const registry = new ToolRegistry();
  const executed: string[] = [];
  for (const { name, hidden } of call.tools) {
   registry.register({
    name, description: name, source: 'builtin', tier: hidden ? 'core' : 'standard',
    category: 'gateway', parameters: { type: 'object', properties: {} },
    async execute() {
     executed.push(name);
     return { ok: true, message: name };
    },
   });
  }
  const results = [];
  for (const { name, set, disabled } of call.requests) {
   const response = await handleMcpRequest(
    { jsonrpc: '2.0', id: 1, method: name ? 'tools/call' : 'tools/list', params: { name, arguments: {} } },
    registry, '2025-03-26', { sessionId: 'fixture', disabledTools: new Set<string>(disabled ? [disabled] : []) },
    undefined, undefined, set,
   );
   if (!name) {
    const listing = response.result as { tools: { name: string; description: string }[] };
    results.push(listing.tools.map(tool => [tool.name, tool.description]));
   } else {
    results.push(response && 'result' in response ? response.result : response);
   }
  }
  return { results, executed };
 }
 if (call.op === 'nativemcp.acpToolNames') {
  const { AcpProvider } = await import('../../../packages/gateway/src/providers/acp-provider.ts');
  const { findRegisteredMcpToolName } = await import('../../../packages/gateway/src/tools/mcp-tool-names.ts');
  const { ToolRegistry } = await import('../../../packages/gateway/src/tools/registry.ts');
  const registry = new ToolRegistry();
  const provider = new AcpProvider({
    id: 'mcp-fixture', name: 'ACP fixture', description: 'Mapping only',
    command: process.execPath, args: [],
  }, reference => findRegisteredMcpToolName(registry, reference));
  for (const name of call.tools) {
   registry.register({
    name, description: name, parameters: { type: 'object', properties: {} },
    async execute() { throw new Error('Presentation must never execute tools'); },
   });
  }
  const events: unknown[] = [];
  const unsubscribe = provider.onEvent(event => {
   if (event.type === 'tool.start') {
    events.push({ type: event.type, callId: event.callId, tool: event.tool, args: event.args ?? null });
   } else if (event.type === 'tool.result') {
    events.push({ type: event.type, callId: event.callId, tool: event.tool, ok: event.ok });
   }
  });
  try {
   const mapped = provider as unknown as {
    handleSessionUpdate(sessionId: string, notice: { sessionId: string; update: unknown }): void;
    sessions: Map<string, { toolCalls: Map<string, Record<string, unknown>> }>;
   };
   mapped.sessions.set('session', { toolCalls: new Map() });
   for (const step of call.steps) {
    if ('remove' in step) registry.unregister(step.remove);
    else mapped.handleSessionUpdate('session', { sessionId: 'provider-session', update: step.update });
   }
   return events;
  } finally { unsubscribe(); }
 }
 if(call.op==='nativemcp.binding'){
  const {providerMcpBinding}=await import('../fixtures/provider-mcp-binding.ts');
  return providerMcpBinding(call.providerType);
 }
 if(call.op==='nativemcp.constants')return [JAIT_CORE_MCP_SERVER_NAME,JAIT_DEFERRED_MCP_SERVER_NAME,JAIT_CORE_CODE_MODE_NAMESPACE,OMNIROUTE_MCP_SERVER_NAME];
 return mergeJaitCodexConfig(call.raw);
}
