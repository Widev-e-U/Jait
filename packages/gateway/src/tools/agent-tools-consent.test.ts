import { afterEach, describe, expect, it, vi } from "vitest";
import { createAgentSpawnTool } from "./agent-tools.js";
import type { ToolContext, ToolResult } from "./contracts.js";
import type { ToolRegistry } from "./registry.js";

const baseContext: ToolContext = {
  sessionId: "chat-1",
  actionId: "action-1",
  projectRoot: "/repo",
  requestedBy: "chat",
  userId: "user-1",
  providerId: "jait",
};

function stream(chunks: string[]): Response {
  return new Response(new ReadableStream<Uint8Array>({
    start(controller) {
      const encoder = new TextEncoder();
      for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
      controller.close();
    },
  }), { status: 200 });
}

function stubModelWithOneToolCall(): void {
  let round = 0;
  vi.spyOn(globalThis, "fetch").mockImplementation(async () => stream(round++ === 0
    ? [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{\\"path\\":\\"a.txt\\"}"}}]}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
      "data: [DONE]\n\n",
    ]
    : [
      'data: {"choices":[{"delta":{"content":"[INFORM] read it"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ]));
}

const fileReadDef = { name: "file.read", description: "Read a file", parameters: { type: "object", properties: { path: { type: "string" } } } };

function registry(execute: (...args: unknown[]) => Promise<ToolResult>): ToolRegistry {
  return { has: () => true, get: () => fileReadDef, list: () => [fileReadDef], execute } as unknown as ToolRegistry;
}

const llm = () => ({ openaiApiKey: "k", openaiBaseUrl: "https://llm.test", openaiModel: "m", contextWindow: 100_000 });

describe("ordinary sub-agents and consent", () => {
  afterEach(() => vi.restoreAllMocks());

  it("route their tool calls through the consent-aware executor, in the parent chat's session", async () => {
    stubModelWithOneToolCall();
    const direct = vi.fn(async () => ({ ok: true, message: "direct" }));
    const consent = vi.fn(async (_name: string, _input: unknown, _context: ToolContext) => ({ ok: true, message: "file contents" }));
    const tool = createAgentSpawnTool({ toolRegistry: registry(direct), getLLMConfig: llm, consentExecuteTool: consent });
    const result = await tool.execute({ prompt: "read a.txt", description: "Reader", allowedTools: "file.read" }, baseContext);
    expect(result.ok).toBe(true);
    expect(direct).not.toHaveBeenCalled();
    expect(consent).toHaveBeenCalledTimes(1);
    const [name, input, context] = consent.mock.calls[0]!;
    expect(name).toBe("file.read");
    expect(input).toEqual({ path: "a.txt" });
    // The sub-agent keeps its own session for execution and asks in the parent chat.
    expect(context.sessionId).toMatch(/^chat-1:sub:/);
    expect(context.consentSessionId).toBe("chat-1");
    expect(context.requestedBy).toMatch(/^sub-agent:/);
  });

  it("keep a scheduled job's unattended rule for its sub-agents", async () => {
    stubModelWithOneToolCall();
    const consent = vi.fn(async () => ({ ok: true, message: "ok" }));
    const tool = createAgentSpawnTool({ toolRegistry: registry(vi.fn()), getLLMConfig: llm, consentExecuteTool: consent });
    await tool.execute({ prompt: "read a.txt", description: "Reader", allowedTools: "file.read" }, { ...baseContext, requestedBy: "scheduler" });
    expect((consent.mock.calls[0] as unknown[] | undefined)?.[2]).toMatchObject({ requestedBy: "scheduler" });
  });

  it("still call the registry directly when no consent executor is bound", async () => {
    stubModelWithOneToolCall();
    const direct = vi.fn(async () => ({ ok: true, message: "direct" }));
    const tool = createAgentSpawnTool({ toolRegistry: registry(direct), getLLMConfig: llm });
    await tool.execute({ prompt: "read a.txt", description: "Reader", allowedTools: "file.read" }, baseContext);
    expect(direct).toHaveBeenCalledTimes(1);
  });
});
