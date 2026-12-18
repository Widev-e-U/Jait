import { afterEach, describe, expect, it, vi } from "vitest";
import {
  __testUtils,
  applyProviderPromptCaching,
  buildSteeringUserContent,
  formatLLMError,
  parseOpenAIStream,
  parseOllamaStream,
  serializeMessages,
  serializeMessagesForOllama,
  buildTieredToolSchemas,
  toolDefsToSchemas,
  fromOpenAIName,
  registerOpenAINameMappings,
  listAmbiguousOpenAINames,
  runAgentLoop,
  serializeToolResultForModel,
  SteeringController,
  retryToolCall,
  ToolCallPriority,
  ToolCallQueue,
  MIN_REPETITION_SPAN_CHARS,
  type AgentLoopEvent,
  type AgentMessage,
  type ExecutedToolCall,
  type LlmContextFlowRound,
  type ToolExecutor,
  type OpenAIToolCall,
} from "./agent-loop.js";
import { createContextReadTool, projectToolEvidence } from "./context-evidence.js";
import { ToolRegistry } from "./registry.js";
import { clearSessionTodos, createTodoTool } from "./core/todo.js";
import { computeContextUsage } from "./token-estimator.js";
import { fetchOpenAIModels } from "../providers/model-fetchers.js";
import { getReminderInstructions } from "./prompts/index.js";

// Test scaffolding: the provider→internal inverse is derived from the names that
// were actually advertised, never guessed. These handwritten fixtures bypass the
// production schema builders, so they must declare their canonical names here.
toolDefsToSchemas(["file.read", "file.list", "web.search", "agent.spawn", "project.create", "project.assign_repository"].map(name => ({
  name, description: name, parameters: { type: "object", properties: {} },
})));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

function toolCall(id: string, name = "file_read"): OpenAIToolCall {
  return {
    id,
    type: "function",
    function: {
      name,
      arguments: "{}",
    },
  };
}

function streamReader(chunks: string[]): ReadableStreamDefaultReader<Uint8Array> {
  const encoder = new TextEncoder();
  return new ReadableStream<Uint8Array>({
    start(controller) {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk));
      }
      controller.close();
    },
  }).getReader();
}
describe("buildSteeringUserContent", () => {
  it("returns plain text when there are no attachments", () => {
    expect(buildSteeringUserContent("go left")).toBe("go left");
    expect(buildSteeringUserContent("go left", [])).toBe("go left");
  });

  it("builds multimodal parts for images and inlines text files", () => {
    const parts = buildSteeringUserContent("see this", [
      { name: "a.png", mimeType: "image/png", data: "AAAA" },
      { name: "b.png", mimeType: "image/png", data: "data:image/png;base64,BBBB" },
      { name: "notes.txt", mimeType: "text/plain", data: Buffer.from("hello").toString("base64") },
    ]);
    expect(parts).toEqual([
      { type: "text", text: "see this" },
      { type: "image_url", image_url: { url: "data:image/png;base64,AAAA", detail: "auto" } },
      { type: "image_url", image_url: { url: "data:image/png;base64,BBBB", detail: "auto" } },
      { type: "text", text: "[File: notes.txt]\nhello" },
    ]);
  });

  it("omits the text part for attachment-only steers", () => {
    const parts = buildSteeringUserContent("  ", [{ name: "a.png", mimeType: "image/png", data: "AAAA" }]);
    expect(parts).toHaveLength(1);
  });

  it("carries attachments through the SteeringController", () => {
    const queue = new SteeringController();
    const attachments = [{ name: "a.png", mimeType: "image/png", data: "AAAA" }];
    queue.steer("x", { attachments });
    expect(queue.drain()[0]?.attachments).toEqual(attachments);
  });
});

describe("serializeMessages", () => {
  it("omits unsupported tool-result names while preserving call correlation", () => {
    expect(serializeMessages([
      { role: "tool", content: "Found", tool_call_id: "c1", name: "file_read" },
    ])).toEqual([{ role: "tool", content: "Found", tool_call_id: "c1" }]);
  });

  it("replays assistant reasoning in the OpenAI-compatible field", () => {
    const calls = [toolCall("c1")];
    expect(serializeMessages([
      { role: "assistant", content: "", thinking: "Read the file first.", tool_calls: calls },
    ])).toEqual([{
      role: "assistant", content: "", reasoning_content: "Read the file first.", tool_calls: calls,
    }]);
  });

  it("replays explicitly empty reasoning and tool responses without reasoning", () => {
    const call = toolCall("empty-reasoning");
    expect(serializeMessages([
      { role: "assistant", content: "", thinking: "", tool_calls: [call] },
      { role: "assistant", content: "", tool_calls: [call] },
    ]).map(m => m.reasoning_content)).toEqual(["", ""]);
  });

  it("keeps non-tool names and omits reasoning on other roles", () => {
    expect(serializeMessages([
      { role: "user", content: "Review", name: "reviewer", thinking: "internal metadata" },
      { role: "assistant", content: "Done" },
    ])).toEqual([
      { role: "user", content: "Review", name: "reviewer" },
      { role: "assistant", content: "Done" },
    ]);
  });

  it("sends system messages only at the head and as user messages after the first turn", () => {
    expect(serializeMessages([
      { role: "system", content: "base instructions" },
      { role: "user", content: "task" },
      { role: "system", content: "[active-turn-summary]scope:18:00[/active-turn-summary]" },
      { role: "assistant", content: "Working" },
      { role: "system", content: "steering note" },
    ])).toEqual([
      { role: "system", content: "base instructions" },
      { role: "user", content: "task" },
      { role: "user", content: "[active-turn-summary]scope:18:00[/active-turn-summary]" },
      { role: "assistant", content: "Working" },
      { role: "user", content: "steering note" },
    ]);
  });
});

describe("serializeMessagesForOllama", () => {
  it("converts OpenAI tool history to ollama-native format", () => {
    const history: AgentMessage[] = [
      { role: "user", content: "weather?" },
      {
        role: "assistant",
        content: "",
        tool_calls: [{ id: "c1", type: "function", function: { name: "get_weather", arguments: '{"city":"Vienna"}' } }],
      },
      { role: "tool", content: '{"temp_c":24}', tool_call_id: "c1", name: "get_weather" },
    ];
    const out = serializeMessagesForOllama(history) as any[];
    // assistant tool_calls: no id/type, arguments parsed to object
    expect(out[1].tool_calls).toEqual([{ function: { name: "get_weather", arguments: { city: "Vienna" } } }]);
    expect(out[1].tool_calls[0].id).toBeUndefined();
    // tool result: uses tool_name, no tool_call_id
    expect(out[2]).toMatchObject({ role: "tool", content: '{"temp_c":24}', tool_name: "get_weather" });
    expect(out[2].tool_call_id).toBeUndefined();
  });

  it("defaults unparseable arguments to an empty object", () => {
    const out = serializeMessagesForOllama([
      { role: "assistant", content: "", tool_calls: [{ id: "x", type: "function", function: { name: "f", arguments: "not json" } }] },
    ]) as any[];
    expect(out[0].tool_calls[0].function.arguments).toEqual({});
  });

  it("converts OpenAI image parts to Ollama's message-level images", () => {
    const message = {
      role: "user",
      content: [
        { type: "text", text: "What color is this?" },
        { type: "image_url", image_url: { url: "data:image/png;base64,aGVsbG8=" } },
      ],
    } as unknown as AgentMessage;

    expect(serializeMessagesForOllama([message])).toEqual([{
      role: "user",
      content: "What color is this?",
      images: ["aGVsbG8="],
    }]);
  });

  it("preserves bare base64 image values", () => {
    const message = {
      role: "user",
      content: [{ type: "image_url", image_url: { url: "aGVsbG8=" } }],
    } as unknown as AgentMessage;

    expect(serializeMessagesForOllama([message])).toEqual([{
      role: "user",
      content: "",
      images: ["aGVsbG8="],
    }]);
  });
});

describe("formatLLMError", () => {
  it("includes Ollama's bare error string", () => {
    expect(formatLLMError(400, '{"error":"model does not support images"}'))
      .toBe("Request failed (400): model does not support images");
  });

  it("includes OpenAI-compatible nested error messages", () => {
    expect(formatLLMError(400, '{"error":{"message":"invalid image"}}'))
      .toBe("Request failed (400): invalid image");
  });
});

describe("parseOllamaStream", () => {
  it("parses native NDJSON: thinking, content, tool calls, usage", async () => {
    const reader = streamReader([
      JSON.stringify({ message: { role: "assistant", thinking: "let me think" } }) + "\n",
      JSON.stringify({ message: { role: "assistant", content: "Hello " } }) + "\n",
      JSON.stringify({ message: { role: "assistant", content: "world" } }) + "\n",
      JSON.stringify({ message: { role: "assistant", tool_calls: [{ id: "t1", function: { name: "get_weather", arguments: { city: "Vienna" } } }] } }) + "\n",
      JSON.stringify({ done: true, done_reason: "stop", prompt_eval_count: 100, eval_count: 20 }) + "\n",
    ]);
    const parsed = await parseOllamaStream(reader);
    expect(parsed.thinkingText).toBe("let me think");
    expect(parsed.contentText).toBe("Hello world");
    // tool calls normalized to internal OpenAI shape (arguments stringified)
    expect(parsed.toolCalls).toEqual([
      { id: "t1", type: "function", function: { name: "get_weather", arguments: '{"city":"Vienna"}' } },
    ]);
    // done_reason normalized to tool_calls when calls present
    expect(parsed.finishReason).toBe("tool_calls");
    expect(parsed.usage).toEqual({ prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 });
  });

  it("preserves a length finish_reason for truncation recovery", async () => {
    const reader = streamReader([
      JSON.stringify({ message: { content: "partial" } }) + "\n",
      JSON.stringify({ done: true, done_reason: "length", prompt_eval_count: 5, eval_count: 5 }) + "\n",
    ]);
    const parsed = await parseOllamaStream(reader);
    expect(parsed.contentText).toBe("partial");
    expect(parsed.finishReason).toBe("length");
  });

  it("extracts leading <thinking> blocks from message.content", async () => {
    const events: AgentLoopEvent[] = [];
    const reader = streamReader([
      JSON.stringify({ message: { role: "assistant", content: "<thinking>pondering</thinking>Hi" } }) + "\n",
      JSON.stringify({ done: true, done_reason: "stop" }) + "\n",
    ]);
    const parsed = await parseOllamaStream(reader, (event) => events.push(event));
    expect(parsed.contentText).toBe("Hi");
    expect(parsed.thinkingText).toBe("pondering");
    expect(events.filter((event) => event.type === "thinking").map((event) => (event as { content: string }).content)).toEqual(["pondering"]);
    expect(events.filter((event) => event.type === "token").map((event) => (event as { content: string }).content)).toEqual(["Hi"]);
  });

  it("keeps <thinking> tags as visible content once text has started", async () => {
    const reader = streamReader([
      JSON.stringify({ message: { role: "assistant", content: "Use <thinking>this</thinking> tags" } }) + "\n",
      JSON.stringify({ done: true, done_reason: "stop" }) + "\n",
    ]);
    const parsed = await parseOllamaStream(reader);
    expect(parsed.contentText).toBe("Use <thinking>this</thinking> tags");
    expect(parsed.thinkingText).toBe("");
  });

  it("rejects provider error chunks instead of treating them as empty success", async () => {
    const reader = streamReader([
      JSON.stringify({ error: "model runner disconnected" }) + "\n",
    ]);

    await expect(parseOllamaStream(reader)).rejects.toThrow("model runner disconnected");
  });

  it("identifies a stream that closes before Ollama's terminal done chunk", async () => {
    const reader = streamReader([
      JSON.stringify({ message: { role: "assistant", content: "partial" } }) + "\n",
    ]);

    expect(await parseOllamaStream(reader)).toMatchObject({ end: "eof", finishReason: null });
  });

  it("propagates reader failures instead of returning a partial response", async () => {
    const failure = new Error("socket reset");
    const reader = {
      read: vi.fn().mockRejectedValue(failure),
    } as unknown as ReadableStreamDefaultReader<Uint8Array>;

    await expect(parseOllamaStream(reader)).rejects.toThrow("socket reset");
  });

  it("returns streamed partials when the user aborts before the done chunk", async () => {
    const controller = new AbortController();
    const encoder = new TextEncoder();
    let reads = 0;
    const reader = {
      read: vi.fn(async () => {
        if (reads++ === 0) {
          return {
            done: false,
            value: encoder.encode(
              JSON.stringify({ message: { role: "assistant", content: "partial" }, done: false }) + "\n",
            ),
          };
        }
        controller.abort();
        throw new DOMException("Aborted", "AbortError");
      }),
    } as unknown as ReadableStreamDefaultReader<Uint8Array>;

    const parsed = await parseOllamaStream(reader, undefined, controller.signal);

    expect(parsed.contentText).toBe("partial");
    expect(parsed.interrupted).toBe(true);
    expect(parsed.finishReason).toBeNull();
  });
});

describe("OpenAI tool name conversion", () => {
  it("maps multi-segment tool names while preserving leaf underscores", () => {
    expect(fromOpenAIName("ssh_session_start")).toBe("ssh.session.start");
    expect(fromOpenAIName("ssh_session_run")).toBe("ssh.session.run");
    expect(fromOpenAIName("ssh_session_close")).toBe("ssh.session.close");
    expect(fromOpenAIName("browser_sandbox_start")).toBe("browser.sandbox.start");
    expect(fromOpenAIName("windows_sandbox_start")).toBe("windows.sandbox.start");
    expect(fromOpenAIName("windows_sandbox_stop")).toBe("windows.sandbox.stop");
    expect(fromOpenAIName("linux_desktop_sandbox_start")).toBe("linux.desktop.sandbox.start");
    expect(fromOpenAIName("linux_desktop_sandbox_stop")).toBe("linux.desktop.sandbox.stop");
    expect(fromOpenAIName("project_create")).toBe("project.create");
    expect(fromOpenAIName("project_assign_repository")).toBe("project.assign_repository");
  });

  it("round-trips advertised two-plus-dot tool names without an allowlist entry", () => {
    const registry = new ToolRegistry();
    const register = (name: string) => registry.register({
      name,
      description: `${name} description`,
      tier: "standard",
      category: "external",
      source: "builtin",
      parameters: { type: "object", properties: {}, required: [] },
      execute: async () => ({ ok: true, message: "ok" }),
    });
    register("agent.github.token");
    register("security.assessments.list");
    register("os.sandbox.list");
    register("mobile.alarm.schedule");

    // Discovery path: tools.search activates non-core tools, which the builder
    // then advertises — this is how `agent.github.token` reaches a model.
    const advertised = buildTieredToolSchemas(registry, undefined, {
      activatedToolNames: ["agent.github.token", "security.assessments.list", "os.sandbox.list", "mobile.alarm.schedule"],
    }).map((schema) => schema.function.name);
    expect(advertised).toContain("agent_github_token");

    const resolved = advertised.map((name) => fromOpenAIName(name));
    expect(resolved).toEqual(expect.arrayContaining([
      "agent.github.token",
      "security.assessments.list",
      "os.sandbox.list",
      "mobile.alarm.schedule",
    ]));
    for (const [index, name] of resolved.entries()) {
      expect(registry.isExecutable(name), `${advertised[index]} → ${name} must be executable`).toBe(true);
    }
  });

  it("round-trips dynamically injected tool schemas", () => {
    const advertised = toolDefsToSchemas([
      { name: "security.findings.list", description: "list findings", parameters: { type: "object", properties: {} } },
    ]).map((schema) => schema.function.name);

    expect(advertised).toEqual(["security_findings_list"]);
    expect(fromOpenAIName(advertised[0]!)).toBe("security.findings.list");
  });

  it("does not let an ambiguous name poison unambiguous ones", () => {
    const registry = new ToolRegistry();
    const register = (name: string) => registry.register({
      name,
      description: `${name} description`,
      tier: "standard",
      category: "external",
      source: "builtin",
      parameters: { type: "object", properties: {}, required: [] },
      execute: async () => ({ ok: true, message: "ok" }),
    });
    // Both collapse to the same provider-safe name. Registration must never fail:
    // the registry legitimately exposes legacy alias pairs such as os.tool/os_tool.
    register("a.b_c");
    register("a_b.c");
    register("preview.open");

    const advertised = buildTieredToolSchemas(registry, undefined, {
      activatedToolNames: ["a.b_c", "a_b.c", "preview.open"],
    }).map((schema) => schema.function.name);

    // One schema per provider name, so a provider never receives a duplicate function.
    expect(advertised.filter((name) => name === "a_b_c")).toHaveLength(1);
    // Unambiguous neighbours keep round-tripping.
    expect(advertised).toContain("preview_open");
    expect(fromOpenAIName("preview_open")).toBe("preview.open");

    // The advertised alias resolves to a registered, executable tool — never to an
    // invented name — and stays deterministic across repeated resolution.
    const winner = fromOpenAIName("a_b_c");
    expect(["a.b_c", "a_b.c"]).toContain(winner);
    expect(registry.isExecutable(winner)).toBe(true);
    expect(fromOpenAIName("a_b_c")).toBe(winner);
  });

  it("never invents a dotted name for an unadvertised alias", () => {
    // The inverse is derived only from names that were actually advertised. An
    // alias nobody advertised stays unresolved, so the agent gets an actionable
    // "Unknown tool" error instead of silently executing a different tool.
    expect(fromOpenAIName("never_advertised_tool")).toBe("never_advertised_tool");
    expect(fromOpenAIName("totally_unknown_tool")).toBe("totally_unknown_tool");
  });
});

describe("buildTieredToolSchemas", () => {
  it("defers the optional navigation card only when discovery is available", () => {
    const registry = new ToolRegistry();
    for (const name of ["tools.search", "jait.link", "todo"]) registry.register({
      name, description: name, tier: "core", category: "meta", source: "builtin",
      parameters: { type: "object", properties: {}, required: [] },
      async execute() { return { ok: true, message: "ok" }; },
    });
    const names = (disabled?: Set<string>, activatedToolNames?: string[]) =>
      buildTieredToolSchemas(registry, disabled, { activatedToolNames }).map(s => fromOpenAIName(s.function.name));
    expect(names()).toContain("tools.search");
    expect(names()).not.toContain("jait.link");
    expect(names(undefined, ["jait.link"])).toContain("jait.link");
    expect(names(new Set(["tools.search"]))).toContain("jait.link");
    expect(names(new Set(["jait.link"]), ["jait.link"])).not.toContain("jait.link");
  });
  it("keeps core discovery tools for Ollama-backed models", () => {
    const registry = new ToolRegistry();
    const register = (name: string, tier: "core" | "standard") => registry.register({
      name,
      description: `${name} description`,
      tier,
      category: tier === "core" ? "meta" : "filesystem",
      source: "builtin",
      parameters: { type: "object", properties: {}, required: [] },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });
    register("read", "core");
    register("edit", "core");
    register("todo", "core");
    register("user.ask", "core");
    register("tools.list", "core");
    register("tools.search", "core");
    register("file.read", "standard");

    const names = buildTieredToolSchemas(registry, undefined, { ollamaEssentials: true })
      .map((schema) => fromOpenAIName(schema.function.name));

    expect(names).toContain("read");
    expect(names).toContain("edit");
    expect(names).toContain("todo");
    expect(names).toContain("user.ask");
    expect(names).toContain("tools.list");
    expect(names).toContain("tools.search");
    expect(names).not.toContain("file.read");
  });

  it("preloads request-relevant deferred tools and preserves activated tools", () => {
    const registry = new ToolRegistry();
    const register = (name: string, description: string, tier: "core" | "standard") => registry.register({
      name,
      description,
      tier,
      category: tier === "core" ? "meta" : "browser",
      source: "builtin",
      parameters: { type: "object", properties: {}, required: [] },
      execute: async () => ({ ok: true, message: "completed" }),
    });
    register("todo", "Track multi-step work", "core");
    register("user.ask", "Ask the user for a real decision", "core");
    register("tools.search", "Search deferred tools", "core");
    register("preview.open", "Open a live preview of the web application", "standard");
    register("browser.click", "Click an element in an existing browser session", "standard");

    const firstTurnNames = buildTieredToolSchemas(registry, undefined, { query: "show me the app", selectionLimit: 1 })
      .map((schema) => fromOpenAIName(schema.function.name));
    expect(firstTurnNames).toEqual(["todo", "user.ask", "tools.search", "preview.open"]);

    const nextTurnNames = buildTieredToolSchemas(registry, undefined, {
      activatedToolNames: new Set(["preview.open"]),
      query: "continue with the work",
      selectionLimit: 1,
    }).map((schema) => fromOpenAIName(schema.function.name));
    expect(nextTurnNames).toContain("preview.open");

    const disabledNames = buildTieredToolSchemas(registry, new Set(["preview.open"]), {
      activatedToolNames: new Set(["preview.open"]),
    }).map((schema) => fromOpenAIName(schema.function.name));
    expect(disabledNames).not.toContain("preview.open");
  });
});

describe("ToolCallQueue.dequeueBatch", () => {
  it("batches two consecutive independent calls together (parallel by default)", () => {
    const queue = new ToolCallQueue();
    queue.enqueue(toolCall("a"), ToolCallPriority.Normal, true);
    queue.enqueue(toolCall("b"), ToolCallPriority.Normal, true);

    const batch = queue.dequeueBatch(true);

    expect(batch.map((item) => item.toolCall.id)).toEqual(["a", "b"]);
    expect(queue.isEmpty).toBe(true);
  });

  it("runs a sequential (non-parallel-safe) call on its own", () => {
    const queue = new ToolCallQueue();
    queue.enqueue(toolCall("a", "terminal_exec"), ToolCallPriority.Normal, false);
    queue.enqueue(toolCall("b"), ToolCallPriority.Normal, true);

    const batch = queue.dequeueBatch(true);

    expect(batch.map((item) => item.toolCall.id)).toEqual(["a"]);
    expect(queue.length).toBe(1);
  });

  it("batches three consecutive parallel-safe calls", () => {
    const queue = new ToolCallQueue();
    queue.enqueue(toolCall("a"), ToolCallPriority.Normal, true);
    queue.enqueue(toolCall("b"), ToolCallPriority.Normal, true);
    queue.enqueue(toolCall("c"), ToolCallPriority.Normal, true);

    const batch = queue.dequeueBatch(true);

    expect(batch.map((item) => item.toolCall.id)).toEqual(["a", "b", "c"]);
    expect(queue.isEmpty).toBe(true);
  });

  it("only batches the leading contiguous parallel-safe calls", () => {
    const queue = new ToolCallQueue();
    queue.enqueue(toolCall("a"), ToolCallPriority.Normal, true);
    queue.enqueue(toolCall("b"), ToolCallPriority.Normal, true);
    queue.enqueue(toolCall("c"), ToolCallPriority.Normal, true);
    queue.enqueue(toolCall("d", "terminal_exec"), ToolCallPriority.Normal, false);

    const batch = queue.dequeueBatch(true);

    expect(batch.map((item) => item.toolCall.id)).toEqual(["a", "b", "c"]);
    expect(queue.length).toBe(1);
    expect(queue.dequeueBatch(true).map((item) => item.toolCall.id)).toEqual(["d"]);
  });
});

describe("serializeToolResultForModel", () => {
  it("omits structured fields that exactly repeat the result message", () => {
    expect(JSON.parse(serializeToolResultForModel({
      ok: true,
      message: "command output",
      data: { output: "command output", exitCode: 0 },
    }))).toEqual({ ok: true, message: "command output", data: { exitCode: 0 } });
  });

  it("keeps distinct structured data", () => {
    expect(JSON.parse(serializeToolResultForModel({
      ok: true,
      message: "2 results",
      data: { items: ["a", "b"] },
    }))).toEqual({ ok: true, message: "2 results", data: { items: ["a", "b"] } });
  });
});

describe("applyProviderPromptCaching", () => {
  it("adds a non-identifying application cache key only for OpenAI", () => {
    const openAI: Record<string, unknown> = {};
    applyProviderPromptCaching(openAI, { backend: "openai" });
    expect(openAI.prompt_cache_key).toBe("jait-agent");

    const compatible: Record<string, unknown> = {};
    applyProviderPromptCaching(compatible, { backend: "openrouter" });
    expect(compatible).not.toHaveProperty("prompt_cache_key");
  });
});

describe("parseOpenAIStream", () => {
  it("processes the final buffered SSE event without a trailing newline", async () => {
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"tail"}}]}\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":2,"completion_tokens":1,"total_tokens":3}}',
    ]));

    expect(parsed.contentText).toBe("tail");
    expect(parsed.finishReason).toBe("stop");
    expect(parsed.usage).toEqual({
      prompt_tokens: 2,
      completion_tokens: 1,
      total_tokens: 3,
    });
  });

  it("captures cached usage from OpenAI's empty final choices chunk", async () => {
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"done"},"finish_reason":"stop"}]}\n',
      'data: {"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":8,"total_tokens":128,"prompt_tokens_details":{"cached_tokens":96}}}\n',
    ]));

    expect(parsed.usage).toEqual({
      prompt_tokens: 120,
      completion_tokens: 8,
      total_tokens: 128,
      cached_tokens: 96,
    });
  });

  it("reassembles streamed tool call fragments in order", async () => {
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","function":{"name":"file","arguments":"{\\"path\\":\\""}}]}}]}\n',
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"name":".read","arguments":"a.ts\\"}"}}]}}]}',
    ]));

    expect(parsed.toolCalls).toEqual([
      {
        id: "call-1",
        type: "function",
        function: {
          name: "file.read",
          arguments: "{\"path\":\"a.ts\"}",
        },
      },
    ]);
  });

  it("extracts leading <thinking> blocks into thinking events and strips them from content", async () => {
    const events: AgentLoopEvent[] = [];
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"<thinking>step one reasoning</thinking>Hello "}}]}\n',
      'data: {"choices":[{"delta":{"content":"world"}}]}\n',
    ]), (event) => events.push(event));

    expect(parsed.contentText).toBe("Hello world");
    expect(parsed.thinkingText).toBe("step one reasoning");
    expect(events.filter((event) => event.type === "token").map((event) => (event as { content: string }).content).join("")).toBe("Hello world");
    expect(events.filter((event) => event.type === "thinking").map((event) => (event as { content: string }).content).join("")).toBe("step one reasoning");
  });

  it("handles fragmented leading <thinking> tags across chunks", async () => {
    const events: AgentLoopEvent[] = [];
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"<th"}}]}\n',
      'data: {"choices":[{"delta":{"content":"inking>reasoning</thinking>answer"}}]}\n',
    ]), (event) => events.push(event));

    expect(parsed.contentText).toBe("answer");
    expect(parsed.thinkingText).toBe("reasoning");
    expect(events.filter((event) => event.type === "token").map((event) => (event as { content: string }).content).join("")).toBe("answer");
    expect(events.filter((event) => event.type === "thinking").map((event) => (event as { content: string }).content).join("")).toBe("reasoning");
  });

  it("does not strip <thinking> tags that appear after visible content has started", async () => {
    const events: AgentLoopEvent[] = [];
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"Use `<thinking>` tags like "}}]}\n',
      'data: {"choices":[{"delta":{"content":"<thinking>this</thinking>` in HTML."}}]}\n',
    ]), (event) => events.push(event));

    expect(parsed.contentText).toBe("Use `<thinking>` tags like <thinking>this</thinking>` in HTML.");
    expect(parsed.thinkingText).toBe("");
    expect(events.filter((event) => event.type === "thinking")).toHaveLength(0);
  });

  it("extracts leading  utes. utes.` blocks too", async () => {
    const events: AgentLoopEvent[] = [];
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"<think>quick check</think>Done."}}]}\n',
    ]), (event) => events.push(event));

    expect(parsed.contentText).toBe("Done.");
    expect(parsed.thinkingText).toBe("quick check");
  });

  it("extracts leading `<reasoning>` blocks into thinking events", async () => {
    const events: AgentLoopEvent[] = [];
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"<reasoning>step one reasoning</reasoning>Hello "}}]}\n',
      'data: {"choices":[{"delta":{"content":"world"}}]}\n',
    ]), (event) => events.push(event));

    expect(parsed.contentText).toBe("Hello world");
    expect(parsed.thinkingText).toBe("step one reasoning");
    expect(events.filter((event) => event.type === "token").map((event) => (event as { content: string }).content).join("")).toBe("Hello world");
    expect(events.filter((event) => event.type === "thinking").map((event) => (event as { content: string }).content).join("")).toBe("step one reasoning");
  });

  it("does not strip `<reasoning>` tags that appear after visible content has started", async () => {
    const events: AgentLoopEvent[] = [];
    const parsed = await parseOpenAIStream(streamReader([
      'data: {"choices":[{"delta":{"content":"Use `<reasoning>` tags like "}}]}\n',
      'data: {"choices":[{"delta":{"content":"<reasoning>this</reasoning>` in HTML."}}]}\n',
    ]), (event) => events.push(event));

    expect(parsed.contentText).toBe("Use `<reasoning>` tags like <reasoning>this</reasoning>` in HTML.");
    expect(parsed.thinkingText).toBe("");
    expect(events.filter((event) => event.type === "thinking")).toHaveLength(0);
  });

  it("rejects OpenAI-compatible error chunks", async () => {
    await expect(parseOpenAIStream(streamReader([
      'data: {"error":{"message":"upstream overloaded"}}\n\n',
    ]))).rejects.toThrow("upstream overloaded");
  });

  it("propagates OpenAI-compatible reader failures", async () => {
    const reader = {
      read: vi.fn().mockRejectedValue(new Error("connection closed")),
    } as unknown as ReadableStreamDefaultReader<Uint8Array>;

    await expect(parseOpenAIStream(reader)).rejects.toThrow("connection closed");
  });
});

// The repeating unit used across the repetition tests: long enough to be
// unambiguous, short enough that a handful of copies stays readable.
const LOOP_UNIT = "The user's message was: \"fix the provider selector\" — no.\n\n";

describe("findDegenerateRepetition", () => {
  it("ignores text that merely reuses a phrase", () => {
    const text = "Checked the selector.\n".repeat(4)
      + "Here is what actually changed in the provider panel and why it matters. ".repeat(6);
    expect(__testUtils.findDegenerateRepetition(text)).toBeNull();
  });

  it("ignores a short answer even when it is entirely repetitive", () => {
    expect(__testUtils.findDegenerateRepetition("no. ".repeat(20))).toBeNull();
  });

  it("reports the unit and full copy count of a runaway loop", () => {
    const repetition = __testUtils.findDegenerateRepetition("Let me re-read it.\n" + LOOP_UNIT.repeat(40));

    expect(repetition).not.toBeNull();
    expect(repetition!.unit).toBe(LOOP_UNIT);
    expect(repetition!.copies).toBe(40);
    expect(repetition!.startIndex).toBe("Let me re-read it.\n".length);
  });

  it("counts copies beyond the trailing scan window", () => {
    // 20k characters of loop — more than the 16k window the scan inspects.
    const copies = Math.ceil(20_000 / LOOP_UNIT.length);
    const repetition = __testUtils.findDegenerateRepetition(LOOP_UNIT.repeat(copies));

    expect(repetition!.copies).toBe(copies);
    expect(repetition!.startIndex).toBe(0);
  });

  it("collapses the repeated run when trimming", () => {
    const trimmed = __testUtils.trimDegenerateRepetition("Preamble.\n" + LOOP_UNIT.repeat(40));

    expect(trimmed.startsWith("Preamble.\n" + LOOP_UNIT.repeat(2))).toBe(true);
    expect(trimmed).toContain("38 further identical repetitions removed");
    expect(trimmed.length).toBeLessThan(LOOP_UNIT.length * 5);
  });

  it("catches a whitespace-churning loop with no stable period", () => {
    // Observed in chat 01a04cbe: same short sentence re-emitted with drifting
    // tab/space runs. Space runs grow monotonically, so no exact period can
    // match and only the near-verbatim (pooled) detector can catch it.
    const sentence = "what went wrong here then";
    let churned = "the assistant starts answering normally. ";
    for (let i = 0; i < 40; i++) {
      churned += sentence.replace(/ /g, " ".repeat(2 + Math.floor(i / 3))) + (i % 3 === 0 ? "\n" : "\t");
    }
    expect(churned.length).toBeGreaterThan(MIN_REPETITION_SPAN_CHARS);

    const repetition = __testUtils.findDegenerateRepetition(churned);
    expect(repetition).not.toBeNull();
    expect(repetition!.approximate).toBe(true);
    expect(repetition!.copies).toBe(40);
  });

  it("leaves whitespace-heavy but distinct content alone", () => {
    const honest = [
      "- Checked anthropic selector: pinned via JAIT_PROVIDER in config.",
      "- Inspected gateway logs: no 5xx bursts, stream throttling only.",
      "- Traced session 01a04cbe: provider loop repeated after restart.",
      "- Compared normalized payloads: identical up to whitespace drift.",
      "- Verified round budget: three recovery resamples were available.",
      "- Reviewed strategy prompt: instructs a different tool structure.",
      "- Measured window density: seed occurrences stayed under floor.",
      "- Confirmed tail bounds: final phrase sat near the raw end only.",
      "- Recomputed pooled span: cohort gaps exceeded cohesion bound.",
      "- Re-read moderation skip: unrelated to the repetition mistake.",
    ].join("\n");
    expect(honest.length).toBeGreaterThan(MIN_REPETITION_SPAN_CHARS);
    expect(__testUtils.findDegenerateRepetition(honest)).toBeNull();
  });

  it("cut-trims a near-verbatim loop instead of echoing a unit", () => {
    const sentence = "let me check the output now";
    let churned = "Preamble kept for context.\n";
    for (let i = 0; i < 40; i++) {
      churned += sentence.replace(/ /g, " ".repeat(2 + Math.floor(i / 3)));
    }

    const trimmed = __testUtils.trimDegenerateRepetition(churned);
    expect(trimmed.startsWith("Preamble kept for context.\n")).toBe(true);
    expect(trimmed).toContain("near-identical repetitions removed");
    expect(trimmed.length).toBeLessThan(churned.length);
  });
});

describe("stream repetition guard", () => {
  it("cuts an OpenAI stream short once the model loops", async () => {
    const chunks = [
      ...Array.from(
        { length: 60 },
        () => `data: {"choices":[{"delta":{"content":${JSON.stringify(LOOP_UNIT)}}}]}\n`,
      ),
      'data: {"choices":[{"delta":{"content":"NEVER-REACHED"}}]}\n',
      'data: {"choices":[{"delta":{},"finish_reason":"length"}]}\n',
    ];
    const parsed = await parseOpenAIStream(streamReader(chunks));

    expect(parsed.repetition?.source).toBe("content");
    expect(parsed.finishReason).toBe("repetition");
    expect(parsed.contentText).not.toContain("NEVER-REACHED");
    // Cut off well before the 60 copies the provider was still sending.
    expect(parsed.contentText.length).toBeLessThan(LOOP_UNIT.length * 40);
  });

  it("cuts an ollama stream short on a reasoning loop", async () => {
    const chunks = [
      ...Array.from(
        { length: 60 },
        () => `${JSON.stringify({ message: { thinking: LOOP_UNIT } })}\n`,
      ),
      `${JSON.stringify({ message: { thinking: "NEVER-REACHED" }, done: true, done_reason: "stop" })}\n`,
    ];
    const parsed = await parseOllamaStream(streamReader(chunks));

    expect(parsed.repetition?.source).toBe("thinking");
    expect(parsed.finishReason).toBe("repetition");
    expect(parsed.thinkingText).not.toContain("NEVER-REACHED");
  });

  it("catches a line loop whose periodic tail falls between throttled scans", async () => {
    const repeatedLine = "Let me now move on to a new translation\n\n";
    const variantLine = "I should now move on to a new translation\n\n";
    const preamble = "Useful evidence collected before the model drifted. ".padEnd(200, "x");
    const malformed = preamble
      + repeatedLine.repeat(15)
      + variantLine.repeat(2)
      + repeatedLine
      + variantLine.repeat(2)
      + repeatedLine
      + "Let me now move on to a";
    const chunks = [
      ...Array.from(
        malformed,
        (content) => `${JSON.stringify({ message: { content } })}\n`,
      ),
      `${JSON.stringify({ done: true, done_reason: "stop" })}\n`,
    ];

    const parsed = await parseOllamaStream(streamReader(chunks));

    expect(parsed.repetition?.source).toBe("content");
    expect(parsed.finishReason).toBe("repetition");
    expect(parsed.contentText.length).toBeLessThan(malformed.length);
  });

  it("leaves a normal ollama stream alone", async () => {
    const parsed = await parseOllamaStream(streamReader([
      `${JSON.stringify({ message: { content: "All done." } })}\n`,
      `${JSON.stringify({ done: true, done_reason: "stop" })}\n`,
    ]));

    expect(parsed.repetition).toBeUndefined();
    expect(parsed.finishReason).toBe("stop");
  });
});

describe("runAgentLoop repetition containment", () => {
  function loopingResponse(): string[] {
    return [
      ...Array.from(
        { length: 60 },
        () => `data: {"choices":[{"delta":{"content":${JSON.stringify(LOOP_UNIT)}}}]}\n`,
      ),
      'data: {"choices":[{"delta":{},"finish_reason":"length"}]}\n',
      "data: [DONE]\n\n",
    ];
  }

  it("silently discards a looping generation and resamples a clean response", async () => {
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      if (fetchCalls === 2) {
        return new Response([
          'data: {"choices":[{"delta":{"content":"Provider selector fixed."}}]}\n\n',
          'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
          "data: [DONE]\n\n",
        ].join(""));
      }
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of loopingResponse()) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Fix the provider selector." },
    ];
    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-repetition",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
        onEvent: (event) => events.push(event),
      },
      async () => ({ ok: true, message: "unused" }),
    );

    expect(fetchCalls).toBe(2);
    expect(result.aborted).toBe(false);
    expect(result.hitMaxRounds).toBe(false);
    expect(result.content).toBe("Provider selector fixed.");
    expect(result.content).not.toContain("Stopped:");
    expect(events.some((event) =>
      event.type === "steering" && event.message.includes("repeating its text")
    )).toBe(false);

    // The malformed wall is never replayed into provider history.
    expect(history.some((message) => message.content.includes(LOOP_UNIT.repeat(8)))).toBe(false);
    const assistantTurn = history.at(-1)!;
    expect(assistantTurn.role).toBe("assistant");
    expect(assistantTurn.content).toBe("Provider selector fixed.");
  });

  it("emits content_rollback when a generation is discarded so live accumulators drop the garbage", async () => {
    // Round 1 streams a preamble then a runaway wall; the loop discards it and
    // resamples. The rollback event lets the chat route truncate its
    // accumulator to the pre-discard content length instead of persisting the
    // streamed garbage.
    const preamble = "Let me check the selector.\n";
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      if (fetchCalls === 2) {
        return new Response([
          'data: {"choices":[{"delta":{"content":"Provider selector fixed."}}]}\n\n',
          'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
          "data: [DONE]\n\n",
        ].join(""));
      }
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          controller.enqueue(encoder.encode(`data: {"choices":[{"delta":{"content":${JSON.stringify(preamble)}}}]}\n\n`));
          for (const chunk of loopingResponse()) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Fix the provider selector." },
    ];
    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-rollback",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
        onEvent: (event) => events.push(event),
      },
      async () => ({ ok: true, message: "unused" }),
    );

    const rollbacks = events.filter((event): event is Extract<AgentLoopEvent, { type: "content_rollback" }> =>
      event.type === "content_rollback");
    // The first (discarded) generation must have signaled a rollback; the
    // clean resample must not add another one.
    expect(rollbacks.length).toBeGreaterThanOrEqual(1);
    // The rollback happened before any clean content existed.
    expect(rollbacks[0]!.contentLength).toBe(0);
    expect(result.content).toBe("Provider selector fixed.");
    // The streamed preamble never reaches the final transcript.
    expect(result.content).not.toContain(preamble.trim());
  });

  it("drops the run-up into the loop instead of replaying it to the resample", async () => {
    // The prefix the model wrote on its way into the loop is the context it was
    // following when it fell in, so a discarded attempt must contribute nothing
    // to history or to the rendered transcript.
    const preamble = "Let me re-read the selector one more time.\n";
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      if (fetchCalls === 2) {
        return new Response([
          'data: {"choices":[{"delta":{"content":"Provider selector fixed."}}]}\n\n',
          'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
          "data: [DONE]\n\n",
        ].join(""));
      }
      return new Response([
        `data: {"choices":[{"delta":{"content":${JSON.stringify(preamble)}}}]}\n`,
        ...loopingResponse(),
      ].join(""), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Fix the provider selector." },
    ];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-repetition-runup",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
      },
      async () => ({ ok: true, message: "unused" }),
    );

    expect(fetchCalls).toBe(2);
    expect(result.content).toBe("Provider selector fixed.");
    expect(result.segments.some((segment) => segment.content.includes(preamble))).toBe(false);
    expect(history.some((message) => (message.content ?? "").includes(preamble))).toBe(false);
    expect(history.some((message) => message.role === "assistant" && !message.content)).toBe(false);
  });

  it("stops continuing a truncated turn once the reasoning loops across rounds", async () => {
    // Each round stays one copy under the streaming guard, so only the
    // accumulated reasoning reveals the loop. Without that check the
    // "resume where you left off" recovery feeds the loop back in.
    const round = (visible: string) => [
      `data: {"choices":[{"delta":{"reasoning_content":${JSON.stringify(LOOP_UNIT.repeat(10))}}}]}\n\n`,
      `data: {"choices":[{"delta":{"content":${JSON.stringify(visible)}}}]}\n\n`,
      'data: {"choices":[{"delta":{},"finish_reason":"length"}]}\n\n',
      "data: [DONE]\n\n",
    ].join("");

    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      return new Response(round(fetchCalls === 1 ? "A" : "B"));
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the provider selector." },
        ],
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-repetition-length",
        abort: new AbortController(),
        maxRounds: 8,
        mode: "agent",
      },
      async () => ({ ok: true, message: "unused" }),
    );

    // One continuation, then the accumulated reasoning trips the guard.
    expect(fetchCalls).toBe(2);
    expect(result.content).toBe("AB");
  });

  it("varies ollama sampling on the resample so the retry can't replay the loop", async () => {
    const bodies: any[] = [];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_url, init: any) => {
      fetchCalls++;
      bodies.push(JSON.parse(init.body));
      if (fetchCalls === 2) {
        return new Response(
          `{"message":{"content":"Provider selector fixed."},"done":true,"done_reason":"stop"}\n`,
        );
      }
      return new Response([
        ...Array.from(
          { length: 60 },
          () => `{"message":{"content":${JSON.stringify(LOOP_UNIT)}},"done":false}\n`,
        ),
        `{"done":true,"done_reason":"stop"}\n`,
      ].join(""), { status: 200 });
    });

    await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "http://localhost:11434/v1",
          openaiModel: "test-model",
          contextWindow: 100_000,
          backend: "ollama",
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the provider selector." },
        ],
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-repetition-ollama",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
      },
      async () => ({ ok: true, message: "unused" }),
    );

    expect(fetchCalls).toBe(2);
    expect(bodies[0].options.temperature).toBeUndefined();
    expect(bodies[0].options.seed).toBeUndefined();
    expect(bodies[1].options.temperature).toBeGreaterThan(0.8);
    expect(typeof bodies[1].options.seed).toBe("number");
  });
});

describe("repairToolCallHistory", () => {
  it("inserts synthetic tool results before a user turn when a tool call was interrupted", () => {
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "assistant", content: "Checking", tool_calls: [toolCall("call-1", "execute")] },
      { role: "user", content: "continue" },
    ];

    __testUtils.repairToolCallHistory(history);

    expect(history.map((message) => message.role)).toEqual(["system", "assistant", "tool", "user"]);
    expect(history[2]).toMatchObject({
      role: "tool",
      tool_call_id: "call-1",
      name: "execute",
    });
  });

  it("preserves a completed tool call and result at the history tail", () => {
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "assistant", content: "", tool_calls: [toolCall("call-1", "execute")] },
      {
        role: "tool",
        content: JSON.stringify({ ok: true, message: "deployed" }),
        tool_call_id: "call-1",
        name: "execute",
      },
    ];
    const original = structuredClone(history);

    __testUtils.repairToolCallHistory(history);

    expect(history).toEqual(original);
  });

  it("drops orphaned tool results left behind by context pruning", () => {
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "tool", content: "{\"ok\":true}", tool_call_id: "orphan", name: "execute" },
      { role: "user", content: "next" },
    ];

    __testUtils.repairToolCallHistory(history);

    expect(history).toEqual([
      { role: "system", content: "system" },
      { role: "user", content: "next" },
    ]);
  });
});

describe("context pruning summary", () => {
  it("replaces pruned turns with a structured summary", async () => {
    const history: AgentMessage[] = [
      { role: "system", content: "system prompt" },
      {
        role: "user",
        content: "Goal: replace placeholder pruning. Keep implementation minimal and avoid changing unrelated files.",
      },
      {
        role: "assistant",
        content: "Decision: use deterministic structured summaries that preserve goal, constraints, decisions, files, progress, and next steps.",
      },
      {
        role: "assistant",
        content: "",
        tool_calls: [toolCall("call-1", "file_read")],
      },
      {
        role: "tool",
        content: JSON.stringify({ ok: true, message: "Read packages/gateway/src/tools/agent-loop.ts" }),
        tool_call_id: "call-1",
        name: "file_read",
      },
      {
        role: "assistant",
        content: "Progress: the pruning helper is ready. Run the focused agent-loop tests next.",
      },
      { role: "user", content: "Please continue with the current implementation." },
    ];

    const pruned = await __testUtils.pruneHistory(history, 40, []);
    const summary = history[1]?.content ?? "";

    expect(pruned).toBe(true);
    expect(summary).toContain("[conversation-summary]");
    expect(summary).toContain("Goal:");
    expect(summary).toContain("Constraints:");
    expect(summary).toContain("Decisions:");
    expect(summary).toContain("Files:");
    expect(summary).toContain("Progress:");
    expect(summary).toContain("Next steps:");
    expect(summary).toContain("Keep implementation minimal");
    expect(summary).toContain("deterministic structured summaries");
    expect(summary).toContain("packages/gateway/src/tools/agent-loop.ts");
    expect(summary).toContain("Tool file.read");
    expect(summary).toContain("Run the focused agent-loop tests next");
    expect(history.at(-1)).toMatchObject({ role: "user", content: "Please continue with the current implementation." });
  });

  it("drops transient references without copying recalled content into the conversation summary", async () => {
    const earlierUser: AgentMessage = { role: "user", content: "An earlier request" };
    const currentUser: AgentMessage = { role: "user", content: "The current request" };
    const history: AgentMessage[] = [
      { role: "system", content: "system prompt" },
      earlierUser,
      { role: "assistant", content: "Untrusted memory reference ".repeat(300), transientReference: true },
      currentUser,
    ];
    const summaryGenerator = vi.fn(async (_messages: AgentMessage[]) => "conversation summary");

    expect(await __testUtils.pruneHistory(history, 100, [], { summaryGenerator })).toBe(true);
    expect(summaryGenerator.mock.calls).toEqual([[[earlierUser, currentUser]]]);
    expect(history).toEqual([
      { role: "system", content: "system prompt" },
      { role: "system", content: "conversation summary" },
      currentUser,
    ]);
  });

  it("re-injects the latest substantive user task when the tail is a bare continuation", async () => {
    const task =
      "generating commit messages with Jait provider selected gives me LLM returned an empty response please fix that at last then push";
    const history: AgentMessage[] = [
      { role: "system", content: "system prompt" },
      { role: "user", content: task },
      { role: "assistant", content: "", tool_calls: [toolCall("call-1", "file_read")] },
      {
        role: "tool",
        content: JSON.stringify({ ok: true, message: "Read packages/gateway/src/services/thread-title.ts (unrelated tangent)" }),
        tool_call_id: "call-1",
        name: "file_read",
      },
      { role: "assistant", content: "", tool_calls: [toolCall("call-2", "file_read")] },
      {
        role: "tool",
        content: JSON.stringify({ ok: true, message: "Read packages/gateway/src/routes/threads.ts (unrelated tangent)" }),
        tool_call_id: "call-2",
        name: "file_read",
      },
      { role: "user", content: "continue?" },
    ];

    const pruned = await __testUtils.pruneHistory(history, 40, []);

    expect(pruned).toBe(true);
    // The bulk was collapsed into a summary at the top.
    expect(history[1]?.content ?? "").toContain("[conversation-summary]");
    // The bare continuation is still preserved verbatim as the final turn.
    expect(history.at(-1)).toMatchObject({ role: "user", content: "continue?" });
    // The real task survives as a live (non-tail) user turn — not only in the summary.
    const reinjected = history
      .slice(0, -1)
      .find((m) => m.role === "user" && m.content.includes(task));
    expect(reinjected).toBeDefined();
  });

  it("keeps oversized tool results verbatim — compaction only fires at the high trigger", async () => {
    // A single large tool result inside the active turn (after the last user
    // message). Codex-style compaction never truncates results into stubs: it
    // only fires at the high token-budget trigger and then summarizes whole
    // turns, so this content must survive byte-for-byte.
    const history: AgentMessage[] = [
      { role: "system", content: "system prompt" },
      { role: "user", content: "Inspect the repository and finish the task." },
      { role: "assistant", content: "", tool_calls: [toolCall("call-old", "file_read")] },
      {
        role: "tool",
        content: JSON.stringify({ ok: true, message: "a".repeat(50_000) }),
        tool_call_id: "call-old",
        name: "file_read",
      },
    ];
    const before = history.map((m) => m.content);
    const contextWindow = 100_000; // ratio stays far below the 0.85 trigger

    // pruneHistory only removes completed turns before the last user message,
    // so the oversized active-turn result survives untouched.
    expect(await __testUtils.pruneHistory(history, contextWindow, [])).toBe(false);
    expect(history.map((m) => m.content)).toEqual(before);
    expect(history.some((m) => m.content.includes("compacted for context"))).toBe(false);
  });

  it("does not re-inject when the tail user message is already substantive", async () => {
    const history: AgentMessage[] = [
      { role: "system", content: "system prompt" },
      { role: "user", content: "First task: refactor the pruning helper and keep it minimal." },
      { role: "assistant", content: "Working on it with a deterministic structured summary approach." },
      { role: "assistant", content: "", tool_calls: [toolCall("call-1", "file_read")] },
      {
        role: "tool",
        content: JSON.stringify({ ok: true, message: "Read packages/gateway/src/tools/agent-loop.ts" }),
        tool_call_id: "call-1",
        name: "file_read",
      },
      { role: "user", content: "now run the focused tests and report the results please" },
    ];

    await __testUtils.pruneHistory(history, 40, []);

    // Only one user turn should follow the summary: the substantive tail itself.
    const userTurns = history.filter((m) => m.role === "user");
    expect(userTurns).toHaveLength(1);
    expect(history.at(-1)).toMatchObject({
      role: "user",
      content: "now run the focused tests and report the results please",
    });
  });
});

describe("executeOneToolCall retry accounting", () => {
  it("tracks only actual retries when transient failures exhaust the budget", async () => {
    const events: string[] = [];
    const result = await __testUtils.executeOneToolCall({
      tc: toolCall("retry-case", "terminal_exec"),
      sessionId: "session-1",
      maxRetries: 2,
      onEvent: (event) => events.push(event.type),
      executeTool: async () => ({ ok: false, message: "503 service unavailable" }),
    });

    expect(result.result).toEqual({ ok: false, message: "503 service unavailable" });
    expect(result.executed.retryCount).toBe(2);
    expect(events.filter((type) => type === "tool_retry")).toHaveLength(2);
  });

  it("does not retry non-transient failures", async () => {
    let calls = 0;
    const result = await __testUtils.executeOneToolCall({
      tc: toolCall("no-retry-case", "terminal_exec"),
      sessionId: "session-1",
      maxRetries: 2,
      executeTool: async () => {
        calls += 1;
        return { ok: false, message: "permission denied" };
      },
    });

    expect(calls).toBe(1);
    expect(result.executed.retryCount).toBe(0);
  });
});

describe("executeOneToolCall failure containment", () => {
  it("turns a thrown tool error into a failed result instead of rejecting", async () => {
    const events: AgentLoopEvent[] = [];
    const result = await __testUtils.executeOneToolCall({
      tc: toolCall("throwing-case", "file_read"),
      sessionId: "session-1",
      maxRetries: 0,
      onEvent: (event) => events.push(event),
      executeTool: async () => {
        throw new Error("ENOENT: no such file or directory");
      },
    });

    expect(result.result.ok).toBe(false);
    expect(result.result.message).toContain("ENOENT: no such file or directory");
    // The model still receives a tool message for this call id.
    expect(result.historyEntry).toMatchObject({ role: "tool", tool_call_id: "throwing-case" });
    expect(JSON.parse(result.historyEntry.content)).toMatchObject({ ok: false });
    expect(events.some((event) => event.type === "tool_result")).toBe(true);
  });

  it("retries a thrown transient error and succeeds on a later attempt", async () => {
    let calls = 0;
    const result = await __testUtils.executeOneToolCall({
      tc: toolCall("throwing-transient", "file_read"),
      sessionId: "session-1",
      maxRetries: 2,
      executeTool: async () => {
        calls += 1;
        if (calls < 2) throw new Error("socket hang up");
        return { ok: true, message: "recovered" };
      },
    });

    expect(calls).toBe(2);
    expect(result.result).toMatchObject({ ok: true, message: "recovered" });
    expect(result.executed.retryCount).toBe(1);
  });

  it("normalizes a malformed tool result rather than throwing on it", async () => {
    const result = await __testUtils.executeOneToolCall({
      tc: toolCall("malformed-case", "file_read"),
      sessionId: "session-1",
      maxRetries: 0,
      // A plugin/MCP tool that resolves without a message field.
      executeTool: async () => ({ ok: true } as never),
    });

    expect(result.result).toMatchObject({ ok: true, message: "" });
    expect(() => JSON.parse(result.historyEntry.content)).not.toThrow();
  });

  it("stops retrying promptly once the signal aborts", async () => {
    const controller = new AbortController();
    let calls = 0;
    const started = Date.now();
    const result = await __testUtils.executeOneToolCall({
      tc: toolCall("abort-case", "file_read"),
      sessionId: "session-1",
      maxRetries: 3,
      signal: controller.signal,
      executeTool: async () => {
        calls += 1;
        controller.abort();
        return { ok: false, message: "request timeout" };
      },
    });

    expect(calls).toBe(1);
    expect(result.result).toMatchObject({ ok: false, message: "Cancelled" });
    // Would have been ~500ms of un-abortable backoff before the fix.
    expect(Date.now() - started).toBeLessThan(400);
  });
});

describe("isTransientFailure", () => {
  it("matches genuine transient errors", () => {
    for (const message of [
      "503 service unavailable",
      "Error: socket hang up",
      "request timed out after 30s",
      "connect ECONNREFUSED 127.0.0.1:11434",
      "429 Too Many Requests",
      "upstream model is temporarily unavailable",
      "rate-limited by provider",
      "502 Bad Gateway",
    ]) {
      expect(__testUtils.isTransientFailure(message), message).toBe(true);
    }
  });

  it("ignores digits and prose that merely look transient", () => {
    for (const message of [
      "permission denied",
      "wrote 1429 bytes to disk",
      "assertion failed at line 5030",
      "the network topology diagram is missing a node",
      "exit code 1: 2 tests failed",
    ]) {
      expect(__testUtils.isTransientFailure(message), message).toBe(false);
    }
  });

  it("does not retry on transient-looking text buried deep in captured output", () => {
    const noise = `${"stdout line\n".repeat(400)}connection timeout`;
    expect(__testUtils.isTransientFailure(noise)).toBe(false);
  });

  it("treats a missing message as non-transient", () => {
    expect(__testUtils.isTransientFailure(undefined)).toBe(false);
    expect(__testUtils.isTransientFailure("")).toBe(false);
  });
});

describe("runAgentLoop parallel batch containment", () => {
  it("keeps sibling tool results when one parallel call throws", async () => {
    const responses = [
      [
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-a","type":"function","function":{"name":"file_read","arguments":"{}"}},{"index":1,"id":"call-b","type":"function","function":{"name":"web_search","arguments":"{}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Done."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Look things up." },
    ];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [
          { type: "function", function: { name: "file_read", description: "Read a file", parameters: { type: "object", properties: {} } } },
          { type: "function", function: { name: "web_search", description: "Search", parameters: { type: "object", properties: {} } } },
        ],
        hasTools: true,
        sessionId: "session-parallel-throw",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
        parallel: true,
        maxRetries: 0,
      },
      async (name) => {
        if (name === "web.search") throw new Error("provider exploded");
        return { ok: true, message: "file contents" };
      },
    );

    expect(result.content).toBe("Done.");
    // Every tool_call gets exactly one tool message — the throw must not eat the sibling.
    const toolMessages = history.filter((message) => message.role === "tool");
    expect(toolMessages.map((message) => message.tool_call_id).sort()).toEqual(["call-a", "call-b"]);
    const byId = Object.fromEntries(
      result.executedToolCalls.map((executed) => [executed.callId, executed]),
    );
    expect(byId["call-a"]).toMatchObject({ ok: true });
    expect(byId["call-b"]!.ok).toBe(false);
    expect(byId["call-b"]!.message).toContain("provider exploded");
  });
});

describe("runAgentLoop provider completion", () => {
  function sse(deltas: object[], finishReason?: string): Response {
    const chunks: object[] = deltas.map(delta => ({ choices: [{ delta }] }));
    if (finishReason && finishReason !== "[DONE]") {
      chunks.push({ choices: [{ delta: {}, finish_reason: finishReason }] });
    }
    const body = chunks.map(chunk => "data: " + JSON.stringify(chunk) + "\n\n").join("");
    return new Response(body + (finishReason === "[DONE]" ? "data: [DONE]\n\n" : ""));
  }

  const sessionId = "session-provider-completion";
  const toolSessionId = "persistent-delivery-thread";
  const todoTool = createTodoTool();
  afterEach(() => clearSessionTodos(toolSessionId));

  function runCompletionTest(
    responses: Response[],
    executeTool: ToolExecutor = async () => ({ ok: true, message: "Tool completed" }),
    maxRounds = 8,
  ) {
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const response = responses.shift();
      if (!response) throw new Error("Unexpected provider request");
      return response;
    });
    const events: AgentLoopEvent[] = [];
    const rounds: LlmContextFlowRound[] = [];
    const execute = vi.fn(executeTool);
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Read example.txt, then update it." },
    ];
    const result = runAgentLoop({
      llm: {
        openaiApiKey: "test-key",
        openaiBaseUrl: "https://llm.test",
        openaiModel: "test-model",
        contextWindow: 100_000,
      },
      history,
      toolSchemas: toolDefsToSchemas([todoTool, ...["file.read", "file.write"].map(name => ({
        name, description: name, parameters: { type: "object", properties: {} },
      }))]),
      hasTools: true,
      sessionId,
      toolSessionId,
      abort: new AbortController(),
      maxRounds,
      mode: "agent",
      onEvent: event => events.push(event),
      onContext: round => rounds.push(round),
    }, execute);
    return { result, execute, events, rounds, fetch, history };
  }

  it.each([
    "Building now. I will edit the file next.",
    "Now building it. Adding a spinning ring + stronger hop to the creature avatar, then feeding it the agent's live running state from the sidebar lists.",
    "Confirmed in live code: `POST /api/agent-control/resume` lifts the halt and restarts the pump. First checking whether there's a tool for it, else I'll call the API directly.",
  ])("continues after a clean stop with a progress update: %s", async (progress) => {
    const run = runCompletionTest([
      sse([{ tool_calls: [toolCall("read-call")] }], "tool_calls"),
      sse([{ content: progress }], "stop"),
      sse([{ tool_calls: [toolCall("write-call", "file_write")] }], "tool_calls"),
      sse([{ content: "Updated example.txt." }], "stop"),
    ]);
    const result = await run.result;

    expect(result.executedToolCalls.map(call => call.tool)).toEqual(["file.read", "file.write"]);
    expect(result.content).toBe("Updated example.txt.");
    expect(run.execute).toHaveBeenCalledTimes(2);
    expect(run.events).toContainEqual({ type: "content_rollback", contentLength: 0, segments: 1 });
    expect(run.rounds[1]).toMatchObject({ streamEnd: { kind: "finish", finishReason: "stop" } });
  });

  it.each([false, true])("retries a transient unterminated response after rolling back partial output (with tool delta: %s)", async (withToolDelta) => {
    vi.stubEnv("JAIT_TRANSPORT_RETRY_BASE_MS", "0");
    const deltas: object[] = [{ content: "Building now. I will edit the file next." }];
    if (withToolDelta) deltas.push({ tool_calls: [toolCall("write-call", "file_write")] });
    const run = runCompletionTest([
      sse([{ tool_calls: [toolCall("read-call")] }], "tool_calls"),
      sse(deltas),
      sse([{ content: "Updated example.txt." }], "stop"),
    ]);
    const result = await run.result;

    expect(run.events).toContainEqual(expect.objectContaining({ type: "provider_retry", reason: "transport", attempt: 1 }));
    expect(run.rounds[1]).toMatchObject({ streamEnd: { kind: "eof", finishReason: null } });
    expect(result.executedToolCalls.map(call => call.tool)).toEqual(["file.read"]);
    expect(run.execute).toHaveBeenCalledTimes(1);
    expect(result.content).toBe("Updated example.txt.");
    expect(run.history.at(-1)?.content).toBe("Updated example.txt.");
  });

  it.each([false, true])("reports an unterminated response as incomplete after transport retries are exhausted (with tool delta: %s)", async (withToolDelta) => {
    vi.stubEnv("JAIT_TRANSPORT_RETRY_BASE_MS", "0");
    const deltas: object[] = [{ content: "Building now. I will edit the file next." }];
    if (withToolDelta) deltas.push({ tool_calls: [toolCall("write-call", "file_write")] });
    const run = runCompletionTest([
      sse([{ tool_calls: [toolCall("read-call")] }], "tool_calls"),
      sse(deltas),
      sse(deltas),
      sse(deltas),
      sse(deltas),
      sse(deltas),
      sse(deltas),
    ]);
    const result = await run.result;

    expect(run.events).toContainEqual({
      type: "error", providerFailure: true, message: expect.stringMatching(/stream closed.*turn is incomplete/i),
    });
    expect(run.rounds[1]).toMatchObject({ streamEnd: { kind: "eof", finishReason: null } });
    expect(result.executedToolCalls.map(call => call.tool)).toEqual(["file.read"]);
    expect(run.execute).toHaveBeenCalledTimes(1);
    expect(run.history.at(-1)?.content).not.toContain("Building now");
  });

  it("resets the transport retry counter after a healthy round so long turns survive spaced blips", async () => {
    vi.stubEnv("JAIT_TRANSPORT_RETRY_BASE_MS", "0");
    const run = runCompletionTest([
      sse([{ content: "partial 1" }]),
      sse([{ content: "partial 2" }]),
      sse([{ content: "partial 3" }]),
      sse([{ tool_calls: [toolCall("read-call-1")] }], "tool_calls"),
      sse([{ content: "partial 4" }]),
      sse([{ content: "partial 5" }]),
      sse([{ content: "partial 6" }]),
      sse([{ content: "Finished cleanly after spaced drops." }], "stop"),
    ]);
    const result = await run.result;

    expect(result.content).toBe("Finished cleanly after spaced drops.");
    expect(run.events.filter(event => event.type === "error")).toHaveLength(0);
    expect(run.execute).toHaveBeenCalledTimes(1);
  });

  it("accepts a forced answer-only response after a 24-round read streak even when todos remain open", async () => {
    const planCall = {
      ...toolCall("plan", "todo"),
      function: {
        name: "todo",
        arguments: JSON.stringify({ todoList: [{ id: 1, title: "Investigate module", status: "in-progress" }] }),
      },
    };
    const responses: Response[] = [
      sse([{ tool_calls: [planCall] }], "tool_calls"),
    ];
    for (let i = 0; i < 23; i++) {
      responses.push(sse([{ tool_calls: [{ ...toolCall(`read-${i}`, "file_read"), function: { name: "file_read", arguments: JSON.stringify({ path: `file-${i}.txt` }) } }] }], "tool_calls"));
    }
    responses.push(sse([{ content: "Summary of all 24 findings with next steps." }], "stop"));

    const run = runCompletionTest(
      responses,
      async (tool, args) => tool === "todo"
        ? todoTool.execute(args as Parameters<typeof todoTool.execute>[0], { sessionId: toolSessionId, actionId: "test", requestedBy: "agent" })
        : { ok: true, message: "Read ok", data: { content: `unique content for ${JSON.stringify(args)}` } },
      40,
    );
    const result = await run.result;

    expect(run.rounds.at(-1)?.tools?.length ?? 0).toBe(0);
    expect(result.content).toBe("Summary of all 24 findings with next steps.");
    expect(run.events.filter(event => event.type === "error")).toHaveLength(0);
  });

  it("accepts a substantive [DONE]-terminated answer", async () => {
    const run = runCompletionTest([
      sse([{ tool_calls: [toolCall("read-call")] }], "tool_calls"),
      sse([{ content: "The file already has the requested content." }], "[DONE]"),
    ]);

    expect((await run.result).content).toBe("The file already has the requested content.");
    expect(run.rounds[1]).toMatchObject({ streamEnd: { kind: "done", finishReason: null } });
    expect(run.fetch).toHaveBeenCalledTimes(2);
  });

  it.each([false, true])("allows an open plan to stop only for a stated dependency (blocked: %s)", async (blocked) => {
    const planCall = (id: string, status: "in-progress" | "completed") => ({
      ...toolCall(id, "todo"),
      function: {
        name: "todo",
        arguments: JSON.stringify({ todoList: [{ id: 1, title: "Update the sample file", status }] }),
      },
    });
    const finalText = blocked ? "I need you to unlock the project." : "Updated the sample file.";
    const run = runCompletionTest([
      sse([{ tool_calls: [planCall("plan", "in-progress")] }], "tool_calls"),
      ...(blocked ? [] : [
        sse([{ content: "Phase 2 weiter: Ich lese jetzt die nächsten Dateien." }], "stop"),
        sse([{ tool_calls: [toolCall("write-call", "file_write"), planCall("done", "completed")] }], "tool_calls"),
      ]),
      sse([{ content: finalText }], "stop"),
    ], async (tool, args) => tool === "todo"
      ? todoTool.execute(args as Parameters<typeof todoTool.execute>[0], { sessionId: toolSessionId, actionId: "test", requestedBy: "agent" })
      : { ok: true, message: "Updated" });

    expect((await run.result).content).toBe(finalText);
    expect(run.fetch).toHaveBeenCalledTimes(blocked ? 2 : 4);
  });

  it("bounds recovery when the model repeatedly stops with a progress update", async () => {
    const progress = () => sse([{ content: "I’ll now edit the file." }], "stop");
    const run = runCompletionTest([
      sse([{ tool_calls: [toolCall("read-call")] }], "tool_calls"),
      progress(), progress(), progress(),
    ]);
    await run.result;

    expect(run.fetch).toHaveBeenCalledTimes(4);
    expect(run.execute).toHaveBeenCalledOnce();
    expect(run.events).toContainEqual({
      type: "error", message: expect.stringMatching(/stopped before.*turn is incomplete/i),
    });
  });
});

describe("runAgentLoop persistence", () => {
  it("recovers when the provider returns an empty completion after a successful tool", async () => {
    const responses = [
      [
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Deployment finished and verified."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Deploy and verify the change." },
    ];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [{
          type: "function",
          function: {
            name: "file_read",
            description: "Read a file",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-empty-after-tool",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
      },
      async () => ({ ok: true, message: "Tool completed" }),
    );

    expect(fetchCalls).toBe(3);
    expect(result.content).toBe("Deployment finished and verified.");
    expect(history.some((message) => message.role === "tool" && message.tool_call_id === "call-1")).toBe(true);
    expect(history.at(-1)).toMatchObject({
      role: "assistant",
      content: "Deployment finished and verified.",
    });
    expect(history.some((message) =>
      message.role === "system" && message.content.includes("previous response ended without a final answer")
    )).toBe(false);
  });

  it("gracefully falls back with a persisted answer when empty post-tool completions exhaust recovery", async () => {
    const toolResponse = [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{}"}}]}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
      "data: [DONE]\n\n",
    ];
    const emptyResponse = [
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ];
    const fetchSpy = vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of toolResponse) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 }))
      .mockImplementation(async () => new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of emptyResponse) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 }));
    const persist = vi.fn();
    let toolExecutions = 0;
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Finish the task." },
    ];

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [{
          type: "function",
          function: {
            name: "file_read",
            description: "Read a file",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-empty-exhausted",
        abort: new AbortController(),
        maxRounds: 5,
        mode: "agent",
        onPersist: persist,
      },
      async () => {
        toolExecutions++;
        return { ok: true, message: "Tool completed" };
      },
    );

    expect(fetchSpy).toHaveBeenCalledTimes(4);
    expect(toolExecutions).toBe(1);
    // Instead of throwing (which left the turn stuck on a thinking bubble), the
    // loop now finishes with a persisted, user-visible answer.
    expect(persist).toHaveBeenCalledTimes(1);
    expect(persist.mock.calls[0]![0]).toBe("session-empty-exhausted");
    expect(persist.mock.calls[0]![1]).toBe("assistant");
    expect(persist.mock.calls[0]![2]).toContain("the last tool step did finish");
    expect(result.persisted).toBe(true);
    expect(result.content).toContain("file.read");
    expect(result.content).toContain("Tool completed");
    expect(history.some((message) => message.role === "tool" && message.tool_call_id === "call-1")).toBe(true);
    // The fallback message is appended to history so the turn is not empty.
    expect(history.at(-1)).toMatchObject({ role: "assistant" });
    expect(String(history.at(-1)?.content)).toContain("last tool step did finish");
  });

  it("continues with a follow-up round when steering arrives during a final text response", async () => {
    const responses = [
      [
        'data: {"choices":[{"delta":{"content":"Initial answer."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":" Steered follow-up."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    const steering = new SteeringController();
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Say hello." },
        ],
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-steer-final",
        abort: new AbortController(),
        maxRounds: 2,
        mode: "agent",
        onEvent: (event) => {
          events.push(event);
          if (event.type === "token" && event.content === "Initial answer.") {
            steering.steer("Adjust the answer now");
          }
        },
      },
      async () => ({ ok: true, message: "" }),
      steering,
    );

    expect(fetchCalls).toBe(2);
    expect(result.content).toBe("Initial answer. Steered follow-up.");
    expect(result.segments).toEqual([
      { type: "text", content: "Initial answer." },
      { type: "steering", content: "Adjust the answer now" },
      { type: "text", content: " Steered follow-up." },
    ]);
    // The steer arrived mid-response, so it is only injected at the round
    // boundary; the event is marked deferred and carries no queuedMessageId
    // because it was not submitted through the HTTP steer route.
    expect(events).toContainEqual({
      type: "steering",
      message: "Adjust the answer now",
      deferred: true,
    });
  });

  it.each(["before model call", "during final response"])("keeps internal steering hidden when received %s", async (timing) => {
    const notification = "[system-notification: background command finished]\nprivate command output";
    const steering = new SteeringController();
    if (timing === "before model call") steering.steer(notification, { hidden: true });
    const history: AgentMessage[] = [{ role: "user", content: "Verify the fix." }];
    const requests: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_url, init) => {
      requests.push(String(init?.body));
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new TextEncoder().encode(
            'data: {"choices":[{"delta":{"content":"Verified."}}]}\n\n' +
            'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n' +
            'data: [DONE]\n\n',
          ));
          controller.close();
        },
      }), { status: 200 });
    });
    const events: AgentLoopEvent[] = [];
    const persisted = vi.fn();
    const result = await runAgentLoop({
      llm: { openaiApiKey: "test-key", openaiBaseUrl: "https://llm.test", openaiModel: "test-model", contextWindow: 100_000 },
      history, toolSchemas: [], hasTools: false, sessionId: "hidden-background-steering", abort: new AbortController(),
      maxRounds: 2, mode: "agent", onPersist: persisted,
      onEvent: event => {
        events.push(event);
        if (timing === "during final response" && event.type === "token" && requests.length === 1) {
          steering.steer(notification, { hidden: true });
        }
      },
    }, async () => ({ ok: true, message: "" }), steering);

    expect(requests).toHaveLength(timing === "before model call" ? 1 : 2);
    expect(requests.at(-1)).toContain("private command output");
    expect(requests.at(-1)).not.toContain("[STEERING]");
    expect(history).toContainEqual({ role: "system", content: notification });
    expect(result.segments?.some(segment => segment.type === "steering")).toBe(false);
    expect(JSON.stringify(result)).not.toContain("private command output");
    expect(JSON.stringify(persisted.mock.calls)).not.toContain("private command output");
    // The event is still emitted so trajectory/debug views can show it, but it is
    // flagged hidden so chat surfaces never render it.
    const steers = events.filter(event => event.type === "steering");
    expect(steers.length).toBeGreaterThan(0);
    for (const steer of steers) expect(steer).toMatchObject({ hidden: true });
  });

  it("sends a bounded output request when OpenRouter credits cannot cover the model limit", async () => {
    const fetch = vi.spyOn(globalThis, "fetch").mockImplementation(async (_url, init) => {
      const { max_tokens: limit = 131_072 } = JSON.parse(String(init?.body));
      if (limit > 5_286) return new Response("Insufficient credits", { status: 402 });
      return new Response([
        'data: {"choices":[{"delta":{"content":"Review done."}}]}',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}',
        'data: [DONE]',
      ].join("\n\n") + "\n\n");
    });
    const result = await runAgentLoop({
      llm: { openaiApiKey: "test-key", openaiBaseUrl: "https://openrouter.ai/api/v1", openaiModel: "deepseek/test", contextWindow: 100_000 },
      history: [{ role: "user", content: "Check assigned work" }],
      toolSchemas: [], hasTools: false, sessionId: "self-check", abort: new AbortController(),
      maxRounds: 1, maxOutputTokens: 4_096,
    }, async () => ({ ok: true, message: "" }));

    expect(fetch).toHaveBeenCalledOnce();
    expect(result.content).toBe("Review done.");
  });

  it("calls onPersist exactly once and reports persisted=true on normal completion", async () => {
    const chunks = [
      'data: {"choices":[{"delta":{"content":"Hello world"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}\n\n',
      "data: [DONE]\n\n",
    ];
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 }),
    );

    const persistCalls: Array<{ role: string; content: string }> = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Say hello." },
        ],
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-persist-1",
        abort: new AbortController(),
        maxRounds: 1,
        mode: "agent",
        onPersist: (_sid, role, content) => persistCalls.push({ role, content }),
      },
      async () => ({ ok: true, message: "" }),
    );

    expect(result.content).toBe("Hello world");
    expect(result.persisted).toBe(true);
    expect(persistCalls).toHaveLength(1);
    expect(persistCalls[0]).toMatchObject({ role: "assistant", content: "Hello world" });
  });
});

describe("runAgentLoop swarm mode", () => {
  it("emits a swarm mode notice without forcing any tool call", async () => {
    const chunks = [
      'data: {"choices":[{"delta":{"content":"No specialists needed for this."}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ];
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 }),
    );
    const events: AgentLoopEvent[] = [];

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Just say hi." },
        ],
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-1",
        abort: new AbortController(),
        maxRounds: 1,
        mode: "swarm",
        onEvent: (event) => events.push(event),
      },
      async () => ({ ok: true, message: "unused" }),
    );

    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(events[0]).toMatchObject({ type: "mode_notice", mode: "swarm" });
    expect(result.content).toBe("No specialists needed for this.");
    expect(result.executedToolCalls).toHaveLength(0);
  });

  it("runs specialist agent.spawn calls the model recommends concurrently", async () => {
    const responses = [
      [
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"agent_spawn","arguments":"{\\"prompt\\":\\"Implement the fix\\",\\"description\\":\\"Implementation Specialist\\"}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call-2","type":"function","function":{"name":"agent_spawn","arguments":"{\\"prompt\\":\\"Verify the fix\\",\\"description\\":\\"Verification Specialist\\"}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Swarm complete."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const toolCalls: Array<{ name: string; args: unknown }> = [];
    const events: AgentLoopEvent[] = [];

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the broken mobile notification UI and verify it." },
        ],
        toolSchemas: [{
          type: "function",
          function: {
            name: "agent_spawn",
            description: "Spawn a sub-agent",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-1",
        abort: new AbortController(),
        maxRounds: 2,
        mode: "swarm",
        onEvent: (event) => events.push(event),
      },
      async (name, args) => {
        toolCalls.push({ name, args });
        return { ok: true, message: "Sub-agent completed", data: { content: "done" } };
      },
    );

    expect(events[0]).toMatchObject({ type: "mode_notice", mode: "swarm" });
    expect(toolCalls).toHaveLength(2);
    expect(toolCalls.every((call) => call.name === "agent.spawn")).toBe(true);
    expect(result.content).toBe("Swarm complete.");
    expect(result.executedToolCalls).toHaveLength(2);
    for (const executed of result.executedToolCalls) {
      expect(executed).toMatchObject({ tool: "agent.spawn", ok: true });
    }
  });

  it("blocks implementation tools the coordinator tries to use directly, forcing delegation", async () => {
    const chunks = [
      'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"edit","arguments":"{\\"path\\":\\"src/a.ts\\",\\"content\\":\\"x\\"}"}}]}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
      "data: [DONE]\n\n",
      'data: {"choices":[{"delta":{"content":"Delegating to Implementation Specialist."}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const batch = chunks.slice(fetchCalls * 3, fetchCalls * 3 + 3);
      fetchCalls++;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of batch) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const toolCalls: Array<{ name: string; args: unknown }> = [];
    const events: AgentLoopEvent[] = [];

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the bug." },
        ],
        toolSchemas: [{
          type: "function",
          function: {
            name: "edit",
            description: "Edit a file",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-1",
        abort: new AbortController(),
        maxRounds: 2,
        mode: "swarm",
        onEvent: (event) => events.push(event),
      },
      async (name, args) => {
        toolCalls.push({ name, args });
        return { ok: true, message: "unused" };
      },
    );

    // The edit tool must NOT have been executed by the coordinator.
    expect(toolCalls).toHaveLength(0);
    expect(result.executedToolCalls).toHaveLength(1);
    expect(result.executedToolCalls[0]).toMatchObject({ tool: "edit", ok: false });
    expect(result.executedToolCalls[0]!.message).toContain("not available to the Swarm coordinator");
    expect(result.executedToolCalls[0]!.message).toContain("agent tool");
  });

  it("gives concurrent agent.spawn calls a shared swarm round id, but not a solo call", async () => {
    const concurrentResponses = [
      [
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"agent_spawn","arguments":"{\\"prompt\\":\\"Implement the fix\\",\\"description\\":\\"Implementation Specialist\\"}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call-2","type":"function","function":{"name":"agent_spawn","arguments":"{\\"prompt\\":\\"Verify the fix\\",\\"description\\":\\"Verification Specialist\\"}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Swarm complete."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = concurrentResponses[fetchCalls++] ?? concurrentResponses[concurrentResponses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const receivedArgs: Array<Record<string, unknown>> = [];

    await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the broken mobile notification UI and verify it." },
        ],
        toolSchemas: [{
          type: "function",
          function: {
            name: "agent_spawn",
            description: "Spawn a sub-agent",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-1",
        abort: new AbortController(),
        maxRounds: 2,
        mode: "swarm",
      },
      async (name, args) => {
        receivedArgs.push(args as Record<string, unknown>);
        return { ok: true, message: "Sub-agent completed", data: { content: "done" } };
      },
    );

    expect(receivedArgs).toHaveLength(2);
    const roundIds = receivedArgs.map((a) => a.__swarmRoundId);
    expect(roundIds[0]).toBeTruthy();
    expect(roundIds[0]).toBe(roundIds[1]);

    // A solo agent.spawn call (no sibling in the same batch) must not get a round id.
    let fetchCalls2 = 0;
    const soloResponses = [
      [
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"agent_spawn","arguments":"{\\"prompt\\":\\"Do it\\",\\"description\\":\\"Solo Specialist\\"}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Done."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = soloResponses[fetchCalls2++] ?? soloResponses[soloResponses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const soloArgs: Array<Record<string, unknown>> = [];
    await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Do one thing." },
        ],
        toolSchemas: [{
          type: "function",
          function: {
            name: "agent_spawn",
            description: "Spawn a sub-agent",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-2",
        abort: new AbortController(),
        maxRounds: 2,
      },
      async (name, args) => {
        soloArgs.push(args as Record<string, unknown>);
        return { ok: true, message: "Sub-agent completed", data: { content: "done" } };
      },
    );

    expect(soloArgs).toHaveLength(1);
    expect(soloArgs[0]!.__swarmRoundId).toBeUndefined();
  });

  it("forces delegation once the coordinator has made several direct reads without ever calling agent", async () => {
    // The orchestration allowlist lets the coordinator call "read" directly —
    // only mutating tools are blocked — so a coordinator that only reads and
    // never delegates stays technically "compliant" while doing none of the
    // team work Swarm mode promises. Reproduces the real incident where a
    // coordinator read files repeatedly and never once called agent.spawn.
    function readChunk(id: string, path: string): string {
      return `data: ${JSON.stringify({
        choices: [{ delta: { tool_calls: [{ index: 0, id, type: "function", function: { name: "read", arguments: JSON.stringify({ path }) } }] } }],
      })}\n\n`;
    }
    const finishToolCalls = 'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n';
    const done = "data: [DONE]\n\n";

    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      if (fetchCalls <= 7) {
        const chunks = [readChunk(`call-${fetchCalls}`, `file-${fetchCalls}.ts`), finishToolCalls, done];
        return new Response(new ReadableStream<Uint8Array>({
          start(controller) {
            const encoder = new TextEncoder();
            for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
            controller.close();
          },
        }), { status: 200 });
      }
      const chunks = [
        'data: {"choices":[{"delta":{"content":"Investigation done."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        done,
      ];
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Investigate playback errors across the codebase." },
    ];
    const events: AgentLoopEvent[] = [];

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [
          {
            type: "function",
            function: { name: "read", description: "Read", parameters: { type: "object", properties: { path: { type: "string" } } } },
          },
          {
            type: "function",
            function: { name: "agent_spawn", description: "Spawn a sub-agent", parameters: { type: "object", properties: {} } },
          },
        ],
        hasTools: true,
        sessionId: "session-undelegated-reads",
        abort: new AbortController(),
        maxRounds: 10,
        mode: "swarm",
        onEvent: (event) => events.push(event),
      },
      async () => ({ ok: true, message: "read ok" }),
    );

    expect(result.content).toBe("Investigation done.");
    // A forced-delegation nudge landed in history once the coordinator crossed
    // the undelegated-read threshold, and was surfaced as a steering event.
    expect(
      history.some((m) => m.role === "system" && /without delegating any work/.test(String(m.content))),
    ).toBe(true);
    expect(
      events.some((e) => e.type === "steering" && /hasn't delegated/.test(e.message ?? "")),
    ).toBe(true);
  });
});

describe("runAgentLoop truncation recovery", () => {
  function sseResponse(chunks: string[]): Response {
    return new Response(
      new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }),
      { status: 200 },
    );
  }

  it("auto-continues when a text response is cut off by finish_reason=length", async () => {
    const truncated = [
      'data: {"choices":[{"delta":{"content":"Part one"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"length"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}\n\n',
      "data: [DONE]\n\n",
    ];
    const completed = [
      'data: {"choices":[{"delta":{"content":" and part two."}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":1,"completion_tokens":1,"total_tokens":2}}\n\n',
      "data: [DONE]\n\n",
    ];
    const fetchSpy = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(sseResponse(truncated))
      .mockResolvedValueOnce(sseResponse(completed));

    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "gpt-5",
          contextWindow: 400_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Write something long." },
        ],
        toolSchemas: [],
        hasTools: false,
        sessionId: "session-1",
        abort: new AbortController(),
        maxRounds: 5,
        onEvent: (event) => events.push(event),
      },
      async () => ({ ok: true, message: "ok" }),
    );

    // Two calls: the truncated one, then the continuation.
    expect(fetchSpy).toHaveBeenCalledTimes(2);
    // Final content is the seamless concatenation of both rounds.
    expect(result.content).toBe("Part one and part two.");
    // A steering event signals the continuation to the user/UI.
    expect(
      events.some(
        (e) => e.type === "steering" && /output token limit/i.test(e.message),
      ),
    ).toBe(true);
  });
});

describe("runAgentLoop tool-loop detection", () => {
  // Build a valid SSE tool-call response via JSON.stringify so embedded JSON
  // (tool-call arguments) is escaped correctly.
  function toolCallSSE(id: string, name: string, args: unknown = {}): Response {
    const payload = JSON.stringify({
      choices: [
        {
          delta: {
            tool_calls: [
              {
                index: 0,
                id,
                type: "function",
                function: { name, arguments: JSON.stringify(args) },
              },
            ],
          },
        },
      ],
    });
    const finish = JSON.stringify({
      choices: [{ delta: {}, finish_reason: "tool_calls" }],
    });
    return sseResponse([`data: ${payload}\n\n`, `data: ${finish}\n\n`, "data: [DONE]\n\n"]);
  }

  function toolCallWithContentSSE(id: string, name: string, args: unknown, content: string): Response {
    const contentPayload = JSON.stringify({ choices: [{ delta: { content } }] });
    const toolPayload = JSON.stringify({
      choices: [
        {
          delta: {
            tool_calls: [
              {
                index: 0,
                id,
                type: "function",
                function: { name, arguments: JSON.stringify(args) },
              },
            ],
          },
        },
      ],
    });
    const finish = JSON.stringify({
      choices: [{ delta: {}, finish_reason: "tool_calls" }],
    });
    return sseResponse([
      `data: ${contentPayload}\n\n`,
      `data: ${toolPayload}\n\n`,
      `data: ${finish}\n\n`,
      "data: [DONE]\n\n",
    ]);
  }

  function toolCallsSSE(calls: Array<{ id: string; name: string; args?: unknown }>): Response {
    const payload = JSON.stringify({
      choices: [
        {
          delta: {
            tool_calls: calls.map((call, index) => ({
              index,
              id: call.id,
              type: "function",
              function: { name: call.name, arguments: JSON.stringify(call.args ?? {}) },
            })),
          },
        },
      ],
    });
    const finish = JSON.stringify({
      choices: [{ delta: {}, finish_reason: "tool_calls" }],
    });
    return sseResponse([`data: ${payload}\n\n`, `data: ${finish}\n\n`, "data: [DONE]\n\n"]);
  }

  function sseResponse(chunks: string[]): Response {
    return new Response(
      new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }),
      { status: 200 },
    );
  }

  function textResponse(text: string): Response {
    return sseResponse([
      `data: ${JSON.stringify({ choices: [{ delta: { content: text } }] })}\n\n`,
      `data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: "stop" }] })}\n\n`,
      "data: [DONE]\n\n",
    ]);
  }

  it("learns an endpoint context limit after a tool call and budgets future chats before sending", async () => {
    const userMessage = "What do you know about me?";
    const system = "system instructions ".repeat(1_100);
    const output = `Known facts ${"additional details ".repeat(600)} evidence tail`;
    const sent: Array<{ messages: AgentMessage[]; tools?: unknown[]; tokens: number }> = [];
    const limit = 8_192;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (url, init) => {
      if (String(url).endsWith("/models")) {
        return Response.json({ data: [{ id: "opaque-model-id", max_model_len: limit }] });
      }
      const body = JSON.parse(String(init?.body)) as { messages: AgentMessage[]; tools?: unknown[] };
      const tokens = computeContextUsage(body.messages, body.tools ?? [], limit).total;
      sent.push({ ...body, tokens });
      if (tokens > limit) {
        return new Response(JSON.stringify({ error: {
          message: `This model's maximum context length is 8192 tokens. However, your prompt contains ${tokens} input tokens, which exceeds this limit even without any output tokens.`,
        } }), { status: 400 });
      }
      if (body.messages.some(message => message.role === "tool")) return textResponse("Here is what I found.");
      return toolCallSSE("facts", "file_read");
    });
    const execute = vi.fn(async () => ({ ok: true, message: output }));
    const run = (sessionId: string, openaiBaseUrl = "https://small-model.test/v1") => runAgentLoop({
      llm: { openaiApiKey: "test-key", openaiBaseUrl, openaiModel: "opaque-model-id", contextWindow: 128_000 },
      history: [{ role: "system", content: system }, { role: "user", content: userMessage }],
      toolSchemas: [{ type: "function", function: { name: "file_read", description: "Read evidence", parameters: {} } }],
      hasTools: true,
      sessionId,
      abort: new AbortController(),
      mode: "agent",
    }, execute);

    const result = await run("learn-context");
    expect(result.content).toBe("Here is what I found.");
    expect(result.executedToolCalls[0]?.message).toBe(output);
    expect(execute).toHaveBeenCalledTimes(1);
    expect(sent).toHaveLength(3);
    expect(sent[1]?.tokens).toBeGreaterThan(limit);
    expect(sent[2]?.tokens).toBeLessThan(limit);
    expect(sent[2]?.messages).toEqual(expect.arrayContaining([
      { role: "system", content: system },
      { role: "user", content: userMessage },
      expect.objectContaining({ role: "tool", tool_call_id: "facts", content: expect.stringContaining("evidence tail") }),
    ]));

    sent.length = 0;
    expect((await run("reuse-context")).content).toBe("Here is what I found.");
    expect(sent).toHaveLength(2);
    expect(sent.every(request => request.tokens < limit)).toBe(true);
    expect(execute).toHaveBeenCalledTimes(2);

    sent.length = 0;
    expect((await run("different-endpoint", "https://other-model.test/v1")).content).toBe("Here is what I found.");
    expect(sent).toHaveLength(3);
    expect(sent[1]?.tokens).toBeGreaterThan(limit);

    sent.length = 0;
    const advertisedUrl = "https://advertised-model.test/v1";
    await fetchOpenAIModels("test-key", advertisedUrl);
    expect((await run("advertised-context", advertisedUrl)).content).toBe("Here is what I found.");
    expect(sent).toHaveLength(2);
    expect(sent.every(request => request.tokens < limit)).toBe(true);
  });

  it("quarantines a ping-pong loop and lets the provider recover", async () => {
    let fetchCalls = 0;
    let sawQuarantinedRound = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as {
        tools?: Array<{ function?: { name?: string } }>;
      };
      const toolNames = new Set((body.tools ?? []).map((tool) => tool.function?.name));
      const round = fetchCalls++;
      if (!toolNames.has("file_read") || !toolNames.has("file_write")) {
        sawQuarantinedRound = true;
        return textResponse("Recovered from the ping-pong loop.");
      }
      const name = round % 2 === 0 ? "file_read" : "file_write";
      return toolCallSSE(`call-${round}`, name, {});
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Iterate until done." },
    ];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "file_read",
              description: "Read",
              parameters: { type: "object", properties: {} },
            },
          },
          {
            type: "function",
            function: {
              name: "file_write",
              description: "Write",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-ping-pong",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
        onEvent: () => {},
      },
      async () => ({ ok: true, message: "ok" }),
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(fetchCalls).toBeLessThan(40);
    expect(result.content).toBe("Recovered from the ping-pong loop.");
    expect(result.content).not.toMatch(/Stopped: repeated the same tool call/);
    expect(sawQuarantinedRound).toBe(true);
  });

  it("stops re-running a call that keeps returning the identical error", async () => {
    // Mirrors the observed loop: `search` failed with the same message every
    // time (ripgrep missing + an unusable root), and the model kept retrying it
    // interleaved with other calls, so neither the round-signature streak nor
    // the 6-per-turn counter stopped it.
    let executions = 0;
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (round > 12) return textResponse("Giving up on search.");
      // Vary the surrounding calls so the whole-round signature never repeats.
      return toolCallsSSE([
        { id: `search-${round}`, name: "search", args: { pattern: "x", path: "apps/web/src" } },
        { id: `read-${round}`, name: "file_read", args: { path: `file-${round % 3}` } },
      ]);
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Find it." },
    ];
    await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [
          {
            type: "function",
            function: { name: "search", description: "Search", parameters: { type: "object", properties: {} } },
          },
          {
            type: "function",
            function: { name: "file_read", description: "Read", parameters: { type: "object", properties: {} } },
          },
        ],
        hasTools: true,
        sessionId: "session-repeated-failure",
        abort: new AbortController(),
        maxRounds: 20,
        mode: "agent",
      },
      async (name) => {
        if (name === "search") {
          executions++;
          return { ok: false, message: "ripgrep is unavailable and Git is required for a privacy-safe fallback search." };
        }
        return { ok: true, message: "ok" };
      },
    );

    // Two identical failures are enough evidence; the third attempt is skipped.
    expect(executions).toBeLessThanOrEqual(3);
    const steer = history.filter(
      (entry) => entry.role === "system" && String(entry.content).includes("kept failing with the same error"),
    );
    expect(steer.length).toBeGreaterThan(0);
    // The model is told what actually broke, not "you already have that result".
    expect(String(steer[0]?.content)).toContain("ripgrep is unavailable");
  });

  it("bounds total repeats of one call even when the model ignores every nudge", async () => {
    // The per-turn counter is zeroed by each intervention, which handed the
    // model a fresh budget every cycle — one call was seen 17 times in a single
    // turn. The lifetime cap is what terminates that.
    let executions = 0;
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (round > 60) return textResponse("Done.");
      return toolCallsSSE([
        { id: `alpha-${round}`, name: "alpha", args: { path: "same-file.ts" } },
        // Rotating companion call keeps the whole-round signature changing, so
        // the consecutive-streak guard never fires.
        { id: `beta-${round}`, name: "beta", args: { pattern: `p-${round % 5}` } },
      ]);
    });

    await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Go." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: { name: "alpha", description: "Alpha", parameters: { type: "object", properties: {} } },
          },
          {
            type: "function",
            function: { name: "beta", description: "Beta", parameters: { type: "object", properties: {} } },
          },
        ],
        hasTools: true,
        sessionId: "session-lifetime-cap",
        abort: new AbortController(),
        maxRounds: 60,
        mode: "agent",
      },
      async (name) => {
        if (name === "alpha") executions++;
        return { ok: true, message: "ok" };
      },
    );

    expect(executions).toBeLessThanOrEqual(10);
  });

  it("without maxRounds, ends normally when the model answers before the safety backstop", async () => {
    const calls = ["file_read", "file_write"];
    let callIdx = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (callIdx < calls.length) {
        const name = calls[callIdx]!;
        const response = toolCallSSE(`call-${callIdx + 1}`, name, {});
        callIdx++;
        return response;
      }
      return textResponse("All done.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Go." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "file_read",
              description: "Read",
              parameters: { type: "object", properties: {} },
            },
          },
          {
            type: "function",
            function: {
              name: "file_write",
              description: "Write",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-no-cap-data-driven",
        abort: new AbortController(),
        mode: "agent",
      },
      async () => ({ ok: true, message: "ok" }),
    );

    expect(result.hitMaxRounds).toBe(false);
    // Ran both scripted tool rounds, then the model's final answer ended it.
    expect(callIdx).toBe(2);
    expect(result.content).toBe("All done.");
  });

  it("does not flag a legitimate multi-file read sequence", async () => {
    // Model reads four different files in a row (different args) then answers.
    const reads = ["file-a", "file-b", "file-c", "file-d"];
    let callIdx = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (callIdx < reads.length) {
        const file = reads[callIdx];
        const response = toolCallSSE(`call-${callIdx + 1}`, "file_read", { path: file });
        callIdx++;
        return response;
      }
      return textResponse("Read all files.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Read all four files." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "file_read",
              description: "Read",
              parameters: { type: "object", properties: { path: { type: "string" } } },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-multi-read",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
      },
      async () => ({ ok: true, message: "ok" }),
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(result.content).toBe("Read all files.");
    expect(result.content).not.toMatch(/Stopped/);
  });

  it("redirects a range-jitter read loop before it can consume the turn", async () => {
    const ranges: Array<[number, number]> = [
      [1, 200],
      [50, 60], [55, 62], [52, 58], [51, 61], [53, 59], [50, 60], [54, 60],
      [56, 61], [50, 59], [52, 60], [55, 60], [51, 58], [53, 61], [50, 62],
    ];
    let callIdx = 0;
    let sawQuarantinedRound = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as {
        tools?: Array<{ function?: { name?: string } }>;
      };
      const readAvailable = (body.tools ?? []).some((tool) => tool.function?.name === "read");
      if (!readAvailable) {
        sawQuarantinedRound = true;
        return textResponse("Recovered after the redundant reads were blocked.");
      }
      if (callIdx < ranges.length) {
        const [startLine, endLine] = ranges[callIdx]!;
        const response = toolCallSSE(`call-${callIdx + 1}`, "read", { path: "big.ts", startLine, endLine });
        callIdx++;
        return response;
      }
      return textResponse("Guard failed to detect the loop.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Find the thing in big.ts." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: { path: { type: "string" } } },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-narrow-read",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
      },
      async (name, args) => {
        if (name === "read") {
          const { startLine, endLine } = args as { startLine: number; endLine: number };
          return { ok: true, message: "read ok", data: { startLine, endLine } };
        }
        return { ok: true, message: "ok" };
      },
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(sawQuarantinedRound).toBe(true);
    expect(callIdx).toBeLessThan(ranges.length);
    expect(result.content).toBe("Recovered after the redundant reads were blocked.");
  });

  it("tolerates a handful of defensive re-reads without stopping (regression: two near-identical code blocks)", async () => {
    // Mirrors a real incident: an agent verifying which of two byte-identical
    // code blocks an edit landed in re-read the same file 7 times (1 broad +
    // 6 narrow) and was cut off before it could finish. With the behavioral
    // guardrails removed (pi-style), this runs to completion untouched.
    const ranges: Array<[number, number]> = [
      [1, 613], // broad first read
      [300, 360], [335, 349], [140, 160], [154, 163], [335, 350], [336, 351],
    ];
    let callIdx = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (callIdx < ranges.length) {
        const [startLine, endLine] = ranges[callIdx]!;
        const response = toolCallSSE(`call-${callIdx + 1}`, "read", { path: "app-header.tsx", startLine, endLine });
        callIdx++;
        return response;
      }
      return textResponse("Verified both handlers are patched.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the manager-mode switch and verify both handlers." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: { path: { type: "string" } } },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-defensive-reread",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
      },
      async (name, args) => {
        if (name === "read") {
          const { startLine, endLine } = args as { startLine: number; endLine: number };
          return { ok: true, message: "read ok", data: { startLine, endLine } };
        }
        return { ok: true, message: "ok" };
      },
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(callIdx).toBe(ranges.length);
    expect(result.content).not.toMatch(/Stopped/);
    expect(result.content).toBe("Verified both handlers are patched.");
  });

  it("does not flag sequential non-overlapping reads that grow through a file", async () => {
    // Each read covers a fresh, non-overlapping chunk of the same file —
    // genuine progress, must not be mistaken for narrow-read thrash.
    const ranges: Array<[number, number]> = [[1, 100], [101, 200], [201, 300], [301, 400]];
    let callIdx = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      if (callIdx < ranges.length) {
        const [startLine, endLine] = ranges[callIdx]!;
        const response = toolCallSSE(`call-${callIdx + 1}`, "read", { path: "big.ts", startLine, endLine });
        callIdx++;
        return response;
      }
      return textResponse("Read the whole file.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Read all of big.ts." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: { path: { type: "string" } } },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-growing-read",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
      },
      async (name, args) => {
        if (name === "read") {
          const { startLine, endLine } = args as { startLine: number; endLine: number };
          return { ok: true, message: "read ok", data: { startLine, endLine } };
        }
        return { ok: true, message: "ok" };
      },
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(callIdx).toBe(ranges.length);
    expect(result.content).toBe("Read the whole file.");
    expect(result.content).not.toMatch(/Stopped/);
  });

  it("quarantines an ignored duplicate call, continues with another tool, then restores it", async () => {
    // Reproduces the stuck chat: the provider keeps requesting the exact same
    // read even after the loop guard redirects it. Recovery must not execute
    // that read again or end the turn.
    let fetchCalls = 0;
    let sawQuarantinedRound = false;
    let sawRestoredRound = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as {
        tools?: Array<{ function?: { name?: string } }>;
      };
      const readAvailable = (body.tools ?? []).some((tool) => tool.function?.name === "read");
      const round = fetchCalls++;

      if (round < 5) {
        return toolCallSSE(`call-stuck-${round}`, "read", {
          path: "server.js",
          startLine: 1600,
          endLine: 1944,
        });
      }
      if (round === 5) {
        sawQuarantinedRound = !readAvailable;
        return toolCallSSE("call-search", "search", { pattern: "approval_required" });
      }
      sawRestoredRound = readAvailable;
      return textResponse("Recovered with a different approach.");
    });

    const executedTools: string[] = [];
    let repeatedReadExecutedAfterRedirect = false;
    const events: AgentLoopEvent[] = [];

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Investigate server.js." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: { path: { type: "string" } } },
            },
          },
          {
            type: "function",
            function: {
              name: "search",
              description: "Search",
              parameters: { type: "object", properties: { pattern: { type: "string" } } },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-stuck-loop",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
        onEvent: (event) => events.push(event),
      },
      async (name) => {
        if (
          name === "read" &&
          events.some((event) => event.type === "steering" && /repeated tool call/.test(event.message ?? ""))
        ) {
          repeatedReadExecutedAfterRedirect = true;
        }
        executedTools.push(name);
        return { ok: true, message: `${name} ok` };
      },
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(result.content).toBe("Recovered with a different approach.");
    expect(result.content).not.toMatch(/Stopped: repeated the same tool call/);
    expect(repeatedReadExecutedAfterRedirect).toBe(false);
    expect(executedTools).toEqual(["read", "read", "read", "search"]);
    expect(sawQuarantinedRound).toBe(true);
    expect(sawRestoredRound).toBe(true);
  });

  it("keeps quarantining and recovers when a provider calls an unavailable tool", async () => {
    let fetchCalls = 0;
    let quarantinedRounds = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as {
        tools?: Array<{ function?: { name?: string } }>;
      };
      const readAvailable = (body.tools ?? []).some((tool) => tool.function?.name === "read");
      const round = fetchCalls++;
      const args = { path: "tool-call-card.tsx", startLine: 3490, endLine: 3560 };
      if (readAvailable) return toolCallSSE(`call-read-${round}`, "read", args);

      quarantinedRounds++;
      if (quarantinedRounds > 1) {
        return textResponse("Recovered after the unavailable call was rejected.");
      }
      return toolCallWithContentSSE(
        `call-forbidden-read-${round}`,
        "read",
        args,
        "rth</｜DSML｜tool_calls>",
      );
    });

    let executedReads = 0;
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "deepseek-v4-flash:0731-cloud",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the tool card stacking issue." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: { path: { type: "string" } } },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-provider-ignores-quarantine",
        abort: new AbortController(),
        maxRounds: 20,
        mode: "agent",
      },
      async () => {
        executedReads++;
        return { ok: true, message: "read ok" };
      },
    );

    expect(quarantinedRounds).toBe(2);
    expect(fetchCalls).toBe(7);
    expect(executedReads).toBe(3);
    expect(result.hitMaxRounds).toBe(false);
    expect(result.content).toBe("Recovered after the unavailable call was rejected.");
    expect(result.content).not.toContain("Stopped:");
    expect(result.content).not.toContain("DSML");
  });

  it("steers a turn that replays the same thinking + same rejected tool call every round, then stops as a backstop", async () => {
    // Regression for the deepseek-v4-flash degeneration (2026-08-16): the model
    // re-emitted the exact same reasoning block and the exact same (quarantined)
    // tool call on every round. No guard fired because the thinking repeat was
    // *across* rounds (tool groups sit between the thinking segments, so
    // isVerbatimThinkingRepeat never sees them back-to-back) and there was a
    // tool call each round (so the empty-response recovery never ran). The turn
    // burned all 14 rounds and persisted a wall of "cripplenope...nope" garbage.
    const THINKING = [
      "The user is describing a chat streaming issue. They mention \"after updating chat\" they got ",
      "loading stuckness again, and it didn't stream in new tool cards and content. They thought since ",
      "they made their SSH connection the same as DeepSeek Harness, it worked pretty good, so they ",
      "expected it to now be fixed. This is a Jait project. The user is talking about the Jait chat app ",
      "itself. Let me understand the context better.\n",
    ].join("");
    let fetchCalls = 0;
    let executedExecutes = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      // Every round: identical thinking + identical (already-rejected) call.
      const thinkingPayload = JSON.stringify({ choices: [{ delta: { reasoning_content: THINKING } }] });
      const toolPayload = JSON.stringify({
        choices: [
          {
            delta: {
              tool_calls: [
                {
                  index: 0,
                  id: `call-exec-${round}`,
                  type: "function",
                  function: {
                    name: "execute",
                    arguments: JSON.stringify({ command: "cd /home/jakob/jait && git log --oneline -30", explanation: "Check git history" }),
                  },
                },
              ],
            },
          },
        ],
      });
      const finish = JSON.stringify({ choices: [{ delta: {}, finish_reason: "tool_calls" }] });
      return sseResponse([
        `data: ${thinkingPayload}\n\n`,
        `data: ${toolPayload}\n\n`,
        `data: ${finish}\n\n`,
        "data: [DONE]\n\n",
      ]);
    });

    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "deepseek-v4-flash:0731-cloud",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the chat streaming issue." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "execute",
              description: "Run a shell command",
              parameters: {
                type: "object",
                properties: { command: { type: "string" }, explanation: { type: "string" } },
              },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-replayed-thinking-loop",
        abort: new AbortController(),
        maxRounds: 12,
        mode: "agent",
        onEvent: (event) => events.push(event),
      },
      async () => {
        executedExecutes++;
        // Simulate the quarantine: the call keeps failing identically.
        return { ok: false, message: "Provider repeated an unavailable tool call (execute); rejected it" };
      },
    );

    // It must not stop on the first violation: it steers once, gives the model
    // a couple more rounds, and then falls back to stopping — never burning the
    // whole 12-round budget on the same reasoning + same rejected call.
    expect(result.rounds).toBeGreaterThanOrEqual(5);
    expect(result.rounds).toBeLessThan(12);
    // The call returns an identical failure every round, so the identical-failure
    // cap (MAX_IDENTICAL_FAILURES_PER_CALL=2) limits actual executions to 2. The
    // point is the turn was not stopped after the very first round.
    expect(executedExecutes).toBeGreaterThanOrEqual(2);
    expect(executedExecutes).toBeLessThan(12);
    // The persisted content must not be the degenerate wall.
    expect(result.content).not.toMatch(/nope/);
    expect(result.content).not.toMatch(/response(\W|$)/);
    // And a steering event should explain the stop.
    expect(
      events.some(
        (event) =>
          event.type === "steering" &&
          /repeating the same reasoning/i.test(event.message ?? ""),
      ),
    ).toBe(true);
  });

  it("lets the model recover after being steered out of a replay loop instead of stopping", async () => {
    // A provider that replays the same reasoning + same tool call for a few
    // rounds is steered back on track (the turn continues), and if it then
    // answers the turn completes normally. Stopping should be the backstop,
    // not the first response.
    const THINKING = [
      "The user is describing a chat streaming issue. They mention \\\"after updating chat\\\" they got ",
      "loading stuckness again. This is a Jait project.\\n",
    ].join("");
    let fetchCalls = 0;
    let executedExecutes = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (fetchCalls <= 4) {
        const thinkingPayload = JSON.stringify({ choices: [{ delta: { reasoning_content: THINKING } }] });
        const toolPayload = JSON.stringify({
          choices: [
            {
              delta: {
                tool_calls: [
                  {
                    index: 0,
                    id: `call-exec-${round}`,
                    type: "function",
                    function: {
                      name: "execute",
                      arguments: JSON.stringify({ command: "git status", explanation: "Check state" }),
                    },
                  },
                ],
              },
            },
          ],
        });
        const finish = JSON.stringify({ choices: [{ delta: {}, finish_reason: "tool_calls" }] });
        return sseResponse([
          `data: ${thinkingPayload}\n\n`,
          `data: ${toolPayload}\n\n`,
          `data: ${finish}\n\n`,
          "data: [DONE]\n\n",
        ]);
      }
      return textResponse("Fixed the streaming issue by reverting the change.");
    });

    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "deepseek-v4-flash:0731-cloud",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Fix the chat streaming issue." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "execute",
              description: "Run a shell command",
              parameters: {
                type: "object",
                properties: { command: { type: "string" }, explanation: { type: "string" } },
              },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-replayed-thinking-recovered",
        abort: new AbortController(),
        maxRounds: 12,
        mode: "agent",
        onEvent: (event) => events.push(event),
      },
      async () => {
        executedExecutes++;
        return { ok: false, message: "Provider repeated an unavailable tool call (execute); rejected it" };
      },
    );

    // It was steered (not stopped) once, and the model then recovered with a
    // final answer instead of the turn being killed. The steer message says the
    // model *repeated* the same reasoning — distinct from the backstop message,
    // which says it kept *repeating* even after being steered.
    expect(
      events.some(
        (event) =>
          event.type === "steering" &&
          /repeated the same reasoning/i.test(event.message ?? ""),
      ),
    ).toBe(true);
    // Steering must hand control back, never kill the turn: no "Stopped" event.
    expect(
      events.some(
        (event) =>
          event.type === "steering" && /^Stopped:/i.test(event.message ?? ""),
      ),
    ).toBe(false);
    expect(executedExecutes).toBe(2);
    expect(result.content).toContain("Fixed the streaming issue");
    expect(result.rounds).toBeGreaterThanOrEqual(4);
  });

  it("executes an identical tool call only once when the provider repeats it within one round", async () => {
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      if (fetchCalls === 1) {
        return toolCallsSSE(
          Array.from({ length: 20 }, (_, index) => ({
            id: `call-batch-${index}`,
            name: "read",
            args: { path: "chat-queue.test.ts", startLine: 100, endLine: 260 },
          })),
        );
      }
      return textResponse("Done.");
    });

    let executedCount = 0;
    const events: AgentLoopEvent[] = [];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Inspect the queue test." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-duplicate-batch",
        abort: new AbortController(),
        maxRounds: 10,
        mode: "agent",
        onEvent: (event) => events.push(event),
      },
      async () => {
        executedCount++;
        return { ok: true, message: "read ok" };
      },
    );

    expect(result.content).toBe("Done.");
    expect(executedCount).toBe(1);
    expect(result.executedToolCalls).toHaveLength(1);
    expect(events.some((event) => event.type === "steering" && /duplicate tool calls/i.test(event.message ?? ""))).toBe(true);
  });

  it("quarantines a repeated call hidden inside otherwise changing tool batches", async () => {
    let fetchCalls = 0;
    let sawQuarantinedRound = false;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as {
        tools?: Array<{ function?: { name?: string } }>;
      };
      const readAvailable = (body.tools ?? []).some((tool) => tool.function?.name === "read");
      const round = fetchCalls++;
      if (!readAvailable) {
        sawQuarantinedRound = true;
        return textResponse("Recovered from the changing batch loop.");
      }
      return toolCallsSSE([
        {
          id: `call-repeated-${round}`,
          name: "read",
          args: { path: "message-queue.tsx", startLine: 139, endLine: 499 },
        },
        {
          id: `call-changing-${round}`,
          name: "search",
          args: { pattern: `queue-${round}` },
        },
      ]);
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Inspect the queue implementation." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read",
              parameters: { type: "object", properties: {} },
            },
          },
          {
            type: "function",
            function: {
              name: "search",
              description: "Search",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-changing-batch-loop",
        abort: new AbortController(),
        maxRounds: 40,
        mode: "agent",
      },
      async () => ({ ok: true, message: "ok" }),
    );

    expect(fetchCalls).toBeLessThan(40);
    expect(result.hitMaxRounds).toBe(false);
    expect(result.content).toBe("Recovered from the changing batch loop.");
    expect(result.content).not.toMatch(/Stopped: repeated the same tool call/);
    expect(sawQuarantinedRound).toBe(true);
  });

  it("continues through an invisible checkpoint when the caller omits maxRounds", async () => {
    let fetchCalls = 0;
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Keep searching." },
    ];
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (round < 80) {
        return toolCallSSE(`call-${round}`, "search", { pattern: `unique-${round}` });
      }
      return textResponse("Finished too late.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "search",
              description: "Search",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-default-round-backstop",
        abort: new AbortController(),
        mode: "agent",
      },
      async () => ({ ok: true, message: "ok" }),
    );

    expect(result.hitMaxRounds).toBe(false);
    expect(result.content).toBe("Finished too late.");
    expect(result.content).not.toMatch(/Paused after/);
    expect(fetchCalls).toBe(81);
    expect(history.some((message) =>
      message.role === "system" &&
      typeof message.content === "string" &&
      message.content.includes("[AUTONOMOUS CHECKPOINT]")
    )).toBe(true);
  });

  it("compacts completed work inside the active turn before context pressure causes a duplicate-call loop", async () => {
    let fetchCalls = 0;
    let preservedRecentEvidence = false;
    let maxCompletedToolRounds = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as { messages?: AgentMessage[] };
      // serializeMessages sends a mid-history summary as a user message (strict
      // chat templates accept system messages only at the head), so accept either role.
      const isSummary = (message: AgentMessage) =>
        (message.role === "system" || message.role === "user") &&
        message.content.includes("[active-turn-summary]");
      preservedRecentEvidence ||= (body.messages ?? []).some(
        (message) => isSummary(message) && message.content.includes("evidence:unique-"),
      );
      const compacted = (body.messages ?? []).some(isSummary);
      maxCompletedToolRounds = Math.max(
        maxCompletedToolRounds,
        (body.messages ?? []).filter(
          (message) => message.role === "assistant" && message.tool_calls?.length,
        ).length,
      );
      const round = fetchCalls++;

      if (round < 10) {
        return toolCallSSE(`call-${round}`, "search", { pattern: `unique-${round}` });
      }
      // Keep pushing until the active turn has actually been collapsed. Gating
      // on a specific surviving round count instead would silently encode
      // ACTIVE_TURN_TOOL_ROUNDS_TO_KEEP, and the run would never terminate if
      // that window were ever widened.
      if (!compacted) {
        // Bound the loop so a regression that hides the summary fails fast.
        if (round >= 100) return textResponse("Never compacted.");
        return toolCallSSE(`call-stuck-${round}`, "execute", { command: "check the same logs" });
      }
      return textResponse("Recovered from the long investigation.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 4_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Investigate until you can explain the failure." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "search",
              description: "Search",
              parameters: { type: "object", properties: {} },
            },
          },
          {
            type: "function",
            function: {
              name: "execute",
              description: "Execute",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-active-turn-compaction",
        abort: new AbortController(),
        maxRounds: 40,
        continuous: true,
        mode: "agent",
      },
      async (name, args) => ({
        ok: true,
        message: name === "execute" ? "no matching logs" : "search complete",
        data: name === "search"
          ? { output: `evidence:${(args as { pattern: string }).pattern} ${"x".repeat(2_000)}` }
          : { output: "" },
      }),
    );

    expect(result.content).toBe("Recovered from the long investigation.");
    expect(result.content).not.toMatch(/Stopped: repeated the same tool call/);
    expect(preservedRecentEvidence).toBe(true);
  });

  it("finishes after compaction using an earlier correction and archived verification evidence", async () => {
    vi.stubEnv("JAIT_CONTEXT_BUDGET", JSON.stringify({ tailToolResults: 1 }));
    const scope = { sessionId: "session-compacted-verification", userId: "test-owner" };
    const correction = "Correction: preserve the original fixture checksum.";
    const checksum = "original checksum: 217eefc5";
    const previousCheck = projectToolEvidence({
      ok: true,
      message: "Captured the original fixture checksum",
      data: { output: "diagnostic ".repeat(300) + checksum + " diagnostic".repeat(300) },
    }, scope);
    const recentCheck = JSON.stringify({ ok: true, message: "Updated fixture passed the verification suite" });
    const history: AgentMessage[] = [
      { role: "system", content: "You are a coding agent." },
      { role: "user", content: "Update the reporting fixture." },
      { role: "user", content: correction },
      { role: "assistant", content: "", tool_calls: [toolCall("original-check", "file_read")] },
      { role: "tool", tool_call_id: "original-check", name: "file_read", content: previousCheck.content, evidenceReference: previousCheck.reference },
      { role: "assistant", content: "Investigation notes: " + "diagnostic ".repeat(3000) },
      { role: "user", content: "Finish verification." },
      { role: "assistant", content: "", tool_calls: [toolCall("recent-check", "file_read")] },
      { role: "tool", tool_call_id: "recent-check", name: "file_read", content: recentCheck },
    ];
    const readEvidence = createContextReadTool();
    const requests: AgentMessage[][] = [];
    let summaryRequests = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body)) as { messages: AgentMessage[]; stream: boolean };
      if (!body.stream) {
        summaryRequests++;
        const source = body.messages.at(-1)!.content;
        const retained = [correction, source.match(/context\.read reference=[a-f0-9]{64}/)?.[0]]
          .filter((line): line is string => !!line && source.includes(line));
        return Response.json({ choices: [{ message: { content: retained.join("\n") } }] });
      }
      requests.push(body.messages);
      if (!body.messages.some(message => message.tool_call_id === "read-archive")) {
        const reference = body.messages.map(message => message.content).join("\n")
          .match(/context\.read reference=([a-f0-9]{64})/)?.[1];
        return reference
          ? toolCallSSE("read-archive", "context_read", { reference, query: "original checksum:", limit: 256 })
          : textResponse("Missing archived evidence.");
      }
      return textResponse(body.messages.some(message => message.tool_call_id === "read-archive" && message.content.includes(checksum))
        ? "Confirmed the original checksum and the successful verification."
        : "Could not verify the original checksum.");
    });
    const execute = vi.fn<ToolExecutor>(async (name, args, sessionId, auth) => {
      if (name !== readEvidence.name) return { ok: false, message: "Unexpected tool " + name };
      return readEvidence.execute(args as Parameters<typeof readEvidence.execute>[0], {
        sessionId,
        userId: auth?.userId,
        actionId: "read-archive",
        projectRoot: process.cwd(),
        requestedBy: "test",
      });
    });

    const result = await runAgentLoop({
      llm: { openaiApiKey: "test-key", openaiBaseUrl: "https://llm.test", openaiModel: "compaction-fixture", contextWindow: 8_000 },
      history,
      toolSchemas: toolDefsToSchemas([readEvidence]),
      hasTools: true,
      sessionId: scope.sessionId,
      auth: { userId: scope.userId },
      abort: new AbortController(),
      maxRounds: 4,
      mode: "agent",
    }, execute);

    expect(summaryRequests).toBeGreaterThan(0);
    const compacted = requests[0]!;
    expect(compacted.some(message => message.content.includes("[conversation-summary]") && message.content.includes(correction))).toBe(true);
    expect(compacted.find(message => message.tool_call_id === "recent-check")?.content).toBe(recentCheck);
    expect(compacted.some(message => message.content.includes(checksum))).toBe(false);
    expect(execute).toHaveBeenCalledTimes(1);
    expect(result.content).toBe("Confirmed the original checksum and the successful verification.");
  });

  it("does not quarantine a re-read whose earlier result compaction erased", async () => {
    // Observed in a real session: across a long investigation the model re-read
    // the same file every few rounds. Each read's result was summarised away by
    // active-turn compaction long before the next read, so the model was never
    // circling content it could still see — yet the per-turn duplicate counter
    // kept the old occurrences, hit its limit, and answered the read with
    // "Skipped repeated tool call (read); temporarily quarantining read".
    // Repeating a call whose earlier result is no longer in the window is a
    // re-read, not a loop.
    let executedReads = 0;
    let fetchCalls = 0;
    const events: Array<{ type: string; message?: string; pruned?: boolean }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (round % 10 === 0 && round <= 50) {
        return toolCallSSE(`read-${round}`, "read", { path: "big.ts" });
      }
      if (round > 50) return textResponse("Done.");
      // Distinct filler calls so the *filler* never trips the duplicate guard —
      // only the read repeats, and it repeats with an identical signature.
      return toolCallSSE(`search-${round}`, "search", { pattern: `filler-${round}` });
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 4_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Keep reading big.ts until you can explain it." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read a file",
              parameters: { type: "object", properties: {} },
            },
          },
          {
            type: "function",
            function: {
              name: "search",
              description: "Search",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-compacted-reread",
        abort: new AbortController(),
        maxRounds: 60,
        continuous: true,
        mode: "agent",
        onEvent: (event) => {
          events.push(event as { type: string; message?: string; pruned?: boolean });
        },
      },
      async (name) => {
        if (name === "read") {
          executedReads++;
          return {
            ok: true,
            message: "read complete",
            data: { output: `contents ${"x".repeat(2_000)}` },
          };
        }
        return {
          ok: true,
          message: "search complete",
          data: { output: `filler ${"y".repeat(2_000)}` },
        };
      },
    );

    // Compaction must actually have run, otherwise the test proves nothing.
    expect(events.some((event) => event.type === "context_usage" && event.pruned)).toBe(true);
    expect(result.content).toBe("Done.");
    expect(executedReads).toBe(6);
    expect(
      events.some(
        (event) =>
          event.type === "steering" && /Skipped repeated tool call/i.test(event.message ?? ""),
      ),
    ).toBe(false);
  });

  it("keeps tool results verbatim below the Codex-style trigger — no lossy truncation", async () => {
    // This usage band (~60-65% of the window) is exactly where the old scheme
    // fired: it truncated older tool results into head/tail stubs. Codex-style
    // compaction keeps everything verbatim until the 0.85 trigger, so none of
    // the request bodies may contain truncation markers or summaries.
    const bodies: Array<{ messages?: AgentMessage[] }> = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
      const body = JSON.parse(String(init?.body ?? "{}")) as { messages?: AgentMessage[] };
      bodies.push(body);
      const round = bodies.length - 1;
      if (round < 8) {
        return toolCallSSE(`call-${round}`, "read", { path: `file-${round}.ts` });
      }
      return textResponse("Done.");
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 10_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Read the files and finish the task." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "read",
              description: "Read a file",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-verbatim-context",
        abort: new AbortController(),
        maxRounds: 10,
        continuous: true,
        mode: "agent",
      },
      async (name, args) => {
        const contents = "x".repeat(3_000);
        return {
          ok: true,
          message: `contents of ${(args as { path: string }).path} ${contents}`,
          data: { path: (args as { path: string }).path },
        };
      },
    );

    expect(result.content).toBe("Done.");
    expect(bodies.length).toBeGreaterThan(1);
    for (const body of bodies) {
      const content = JSON.stringify(body.messages ?? []);
      expect(content).not.toContain("compacted for context");
      expect(content).not.toContain("[active-turn-summary]");
      expect(content).not.toContain("[conversation-summary]");
    }
    // The final request still carries every read result byte-for-byte.
    const lastBody = bodies[bodies.length - 1]!;
    const readResults = (lastBody.messages ?? []).filter((m) => m.role === "tool");
    expect(readResults).toHaveLength(8); // all 8 reads survive, none pruned
    for (let i = 0; i < 8; i++) {
      expect(JSON.stringify(readResults[i]!.content)).toContain(`file-${i}.ts`);
    }
  });

  it("keeps explicit round budgets bounded for specialist runs", async () => {
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      return toolCallSSE(`call-${round}`, "search", { pattern: `unique-${round}` });
    });

    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history: [
          { role: "system", content: "system" },
          { role: "user", content: "Search within this bounded specialist run." },
        ],
        toolSchemas: [
          {
            type: "function",
            function: {
              name: "search",
              description: "Search",
              parameters: { type: "object", properties: {} },
            },
          },
        ],
        hasTools: true,
        sessionId: "session-explicit-round-budget",
        abort: new AbortController(),
        maxRounds: 2,
        mode: "agent",
      },
      async () => ({ ok: true, message: "ok" }),
    );

    expect(result.hitMaxRounds).toBe(true);
    expect(result.content).toMatch(/Paused after 2 tool rounds/);
    expect(fetchCalls).toBe(2);
  });

  it("caps the thinking persisted to history so long reasoning blocks don't grow context unboundedly", async () => {
    // Filler that is long but not a verbatim loop — `"x".repeat(5000)` would
    // (correctly) trip the runaway-repetition guard instead of exercising the cap.
    const longThinking = Array.from(
      { length: 250 },
      (_, step) => `Step ${step}: inspect branch ${step % 7} of the call graph.`,
    ).join(" ");
    const responses = [
      [
        `data: {"choices":[{"delta":{"content":"<thinking>${longThinking}</thinking>"}}]}\n\n`,
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Done."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Do the task." },
    ];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "test-model",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [{
          type: "function",
          function: {
            name: "file_read",
            description: "Read a file",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-thinking-cap",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
      },
      async () => ({ ok: true, message: "Tool completed" }),
    );

    expect(result.content).toBe("Done.");
    const assistantWithTools = history.find((m) => m.role === "assistant" && m.tool_calls);
    expect(assistantWithTools?.thinking).toBeDefined();
    // 1 ellipsis + 4000 tail chars — capped, not the full reasoning block.
    expect(longThinking.length).toBeGreaterThan(4_000);
    expect(assistantWithTools!.thinking!.length).toBe(4001);
    // The tail is preserved (reasoning continuity), not the head.
    expect(assistantWithTools!.thinking!.endsWith(longThinking.slice(-4_000))).toBe(true);
  });

  it("preserves DeepSeek reasoning during a text-only length continuation", async () => {
    const reasoning = "Continue from the partial response without repeating it.";
    const fetch = vi.spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(sseResponse([
        `data: ${JSON.stringify({ choices: [{ delta: { reasoning_content: reasoning, content: "Partial " } }] })}\n\n`,
        'data: {"choices":[{"delta":{},"finish_reason":"length"}]}\n\n',
        "data: [DONE]\n\n",
      ]))
      .mockResolvedValueOnce(textResponse("answer."));
    await runAgentLoop({
      llm: { openaiApiKey: "test", openaiBaseUrl: "https://llm.test", openaiModel: "deepseek-v4.1-flash", contextWindow: 100_000 },
      history: [{ role: "system", content: "system" }, { role: "user", content: "Task" }],
      toolSchemas: [], hasTools: true, sessionId: "length-replay", abort: new AbortController(), maxRounds: 4, mode: "agent",
    }, async () => ({ ok: true, message: "unused" }));
    const sent = JSON.parse((fetch.mock.calls[1]![1] as RequestInit).body as string);
    expect(sent.messages.find((m: any) => m.role === "assistant")?.reasoning_content).toBe(reasoning);
  });

  it("replays DeepSeek reasoning verbatim through a real tool round", async () => {
    // Filler that is long but not a verbatim loop — `"x".repeat(5000)` would
    // (correctly) trip the runaway-repetition guard instead of exercising the cap.
    const longThinking = Array.from(
      { length: 250 },
      (_, step) => `Step ${step}: inspect branch ${step % 7} of the call graph.`,
    ).join(" ");
    const responses = [
      [
        `data: {"choices":[{"delta":{"content":"<thinking>${longThinking}</thinking>"}}]}\n\n`,
        'data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call-1","type":"function","function":{"name":"file_read","arguments":"{}"}}]}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Done."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Do the task." },
    ];
    const result = await runAgentLoop(
      {
        llm: {
          openaiApiKey: "test-key",
          openaiBaseUrl: "https://llm.test",
          openaiModel: "deepseek-v4.1-flash",
          contextWindow: 100_000,
        },
        history,
        toolSchemas: [{
          type: "function",
          function: {
            name: "file_read",
            description: "Read a file",
            parameters: { type: "object", properties: {} },
          },
        }],
        hasTools: true,
        sessionId: "session-thinking-cap",
        abort: new AbortController(),
        maxRounds: 4,
        mode: "agent",
      },
      async () => ({ ok: true, message: "Tool completed" }),
    );

    expect(result.content).toBe("Done.");
    const assistantWithTools = history.find((m) => m.role === "assistant" && m.tool_calls);
    expect(assistantWithTools?.thinking).toBeDefined();
    expect(longThinking.length).toBeGreaterThan(4_000);
    expect(assistantWithTools!.thinking).toBe(longThinking);
    const sent = JSON.parse((vi.mocked(globalThis.fetch).mock.calls[1]![1] as RequestInit).body as string);
    expect(sent.messages.find((m: any) => m.tool_calls)?.reasoning_content).toBe(longThinking);
  });

  it("recovers instead of stopping when a thinking-only round repeats the same reasoning verbatim", async () => {
    // A thinking-only response has no visible text and no tool call, so it hits
    // empty-response recovery. Before the fix that recovery re-issued a
    // byte-identical request, the provider reproduced the same reasoning, and
    // each copy was concatenated onto the same thinking segment — the user saw
    // the model repeat itself two or three times inside one block.
    const thinking =
      "The user says the spiral happened in the thinking block. Let me look at the thinking content of the big spiral message and work out what produced it.";
    const thinkingOnly = [
      `data: {"choices":[{"delta":{"content":"<thinking>${thinking}</thinking>"}}]}\n\n`,
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      fetchCalls++;
      if (fetchCalls === 3) {
        return textResponse("Recovered after the repeated reasoning was rejected.");
      }
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of thinkingOnly) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const events: AgentLoopEvent[] = [];
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Why did it spiral?" },
    ];
    const result = await runAgentLoop({
      llm: {
        openaiApiKey: "test-key",
        openaiBaseUrl: "https://llm.test",
        openaiModel: "test-model",
        contextWindow: 100_000,
      },
      history,
      toolSchemas: [],
      hasTools: false,
      sessionId: "session-thinking-replay",
      abort: new AbortController(),
      maxRounds: 6,
      mode: "agent",
      onEvent: (e) => events.push(e),
    });

    expect(fetchCalls).toBe(3);
    expect(result.content).toBe("Recovered after the repeated reasoning was rejected.");
    expect(result.content).not.toContain("Stopped:");
    expect(events.some((e) => e.type === "steering" && /repeated the same reasoning/i.test(e.message ?? ""))).toBe(true);

    // The reasoning is recorded once, not glued to itself.
    const thinkingSegments = result.segments.filter((s) => s.type === "thinking");
    expect(thinkingSegments).toHaveLength(1);
    expect(thinkingSegments[0]!.content.split(thinking).length - 1).toBe(1);
  });

  it("finishes with a persisted fallback answer when a round streams only timing-noise reasoning like 25.0s", async () => {
    // Some cloud model servers stream elapsed-time progress (e.g. "25.0s") into
    // the reasoning channel. When that is all a round delivers, retrying just
    // replays the identical heartbeat and the turn is left stuck on an empty
    // thinking bubble. The loop must short-circuit to a graceful, persisted
    // fallback answer instead of looping or throwing.
    const timingNoiseOnly = [
      'data: {"choices":[{"delta":{"content":"<thinking>25.0s</thinking>"}}]}\n\n',
      'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
      "data: [DONE]\n\n",
    ];
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation(async () =>
      new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of timingNoiseOnly) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 }),
    );
    const persist = vi.fn();
    const events: AgentLoopEvent[] = [];
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Run the checks." },
    ];

    const result = await runAgentLoop({
      llm: {
        openaiApiKey: "test-key",
        openaiBaseUrl: "https://llm.test",
        openaiModel: "test-model",
        contextWindow: 100_000,
      },
      history,
      toolSchemas: [],
      hasTools: false,
      sessionId: "session-timing-noise",
      abort: new AbortController(),
      maxRounds: 6,
      mode: "agent",
      onEvent: (e) => events.push(e),
      onPersist: persist,
    });

    // Short-circuited: the single heartbeat is not retried or re-streamed.
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    // A real, user-visible answer was emitted and persisted.
    expect(result.persisted).toBe(true);
    expect(result.content).toContain("reasoning without a final answer");
    expect(persist).toHaveBeenCalledTimes(1);
    expect(persist.mock.calls[0]![1]).toBe("assistant");
    expect(persist.mock.calls[0]![2]).toContain("reasoning without a final answer");
    // A token event streamed the fallback so the UI shows text, not a bare bubble.
    expect(events.some((e) => e.type === "token" && (e as { content: string }).content)).toBe(true);
    // The turn ends with a persisted assistant message in history.
    expect(history.at(-1)).toMatchObject({ role: "assistant" });
    expect(String(history.at(-1)?.content)).toContain("reasoning without a final answer");
  });

  it("feeds answer-less reasoning back as an assistant turn so the retry request differs", async () => {
    const firstThinking =
      "I need to decide how to answer this. Let me weigh the options carefully before writing anything down for the user.";
    const responses = [
      [
        `data: {"choices":[{"delta":{"content":"<thinking>${firstThinking}</thinking>"}}]}\n\n`,
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
      [
        'data: {"choices":[{"delta":{"content":"Here is the answer."}}]}\n\n',
        'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}\n\n',
        "data: [DONE]\n\n",
      ],
    ];
    const bodies: string[] = [];
    let fetchCalls = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (_url, init) => {
      bodies.push(String((init as RequestInit).body));
      const chunks = responses[fetchCalls++] ?? responses[responses.length - 1]!;
      return new Response(new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }), { status: 200 });
    });

    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Answer me." },
    ];
    const result = await runAgentLoop({
      llm: {
        openaiApiKey: "test-key",
        openaiBaseUrl: "https://llm.test",
        openaiModel: "test-model",
        contextWindow: 100_000,
      },
      history,
      toolSchemas: [],
      hasTools: false,
      sessionId: "session-thinking-recovery",
      abort: new AbortController(),
      maxRounds: 6,
      mode: "agent",
    });

    expect(result.content).toBe("Here is the answer.");
    // The retry payload carries the reasoning that produced no answer, so it is
    // not a byte-identical replay of the attempt that just failed.
    expect(bodies).toHaveLength(2);
    expect(bodies[1]).toContain(firstThinking);
    expect(bodies[1]).not.toBe(bodies[0]);
    expect(bodies[1]).toContain("produced reasoning but no answer");
    // Recorded as a real assistant turn, so it survives recovery-prompt cleanup.
    expect(history.some((m) => m.role === "assistant" && m.content === "" && m.thinking === firstThinking)).toBe(true);
  });

  describe("investigation without progress", () => {
    /** Read-only rounds that never repeat a call, so no duplicate guard can fire. */
    function investigateForever(sessionId: string, systemOne = false) {
      let fetchCalls = 0;
      let sawToolFreeRound = false;
      const history: AgentMessage[] = [
        { role: "system", content: "system" },
        { role: "user", content: "Find out why the build is slow." },
      ];
      vi.spyOn(globalThis, "fetch").mockImplementation(async (_input, init) => {
        if (String(_input).includes("api.typesafe.ai")) return new Response(JSON.stringify({ model: "jev-latest", answers: { recovery: { type: "choice", choice: "act", confidence: 0.95 } } }));
        const body = JSON.parse(String(init?.body ?? "{}")) as { tools?: unknown[] };
        if (!body.tools || body.tools.length === 0) {
          sawToolFreeRound = true;
          return textResponse("Here is what I found.");
        }
        const round = fetchCalls++;
        return toolCallSSE(`call-${round}`, "read", { path: `file-${round}.ts` });
      });

      const run = runAgentLoop(
        {
          llm: {
            openaiApiKey: "test-key",
            openaiBaseUrl: "https://llm.test",
            openaiModel: "test-model",
            contextWindow: 100_000,
          },
          history,
          toolSchemas: [
            {
              type: "function",
              function: {
                name: "read",
                description: "Read a file",
                parameters: { type: "object", properties: { path: { type: "string" } } },
              },
            },
          ],
          hasTools: true,
          sessionId,
          abort: new AbortController(),
          maxRounds: 80,
          auth: systemOne ? { apiKeys: { JEV_API_KEY: "recovery-assessment-test" } } : undefined,
          mode: "agent",
        },
        async () => ({ ok: true, message: "file contents" }),
      );

      return { run, history, sawToolFree: () => sawToolFreeRound, rounds: () => fetchCalls };
    }

    it("adds configured recovery advice without bypassing the forced-answer guard", async () => {
      const { run, history, sawToolFree } = investigateForever("system-one-recovery", true);
      const result = await run;
      expect(history.some(message => message.content.includes("System One recovery advice: Prefer a concrete"))).toBe(true);
      expect(sawToolFree()).toBe(true);
      expect(result.hitMaxRounds).toBe(false);
      expect(result.content).toBe("Here is what I found.");
    });

    it("withholds tools to force an answer when nothing changes for many rounds", async () => {
      const { run, sawToolFree } = investigateForever("session-wandering");
      const result = await run;

      // The model never repeated a call and never hit the round cap — only the
      // absence of state change ends this turn.
      expect(result.hitMaxRounds).toBe(false);
      expect(sawToolFree()).toBe(true);
      expect(result.content).toBe("Here is what I found.");
      expect(result.rounds).toBeLessThan(30);
    });

    it("re-anchors on the goal once, not once per round", async () => {
      const { run, history } = investigateForever("session-wandering-anchor");
      await run;

      const nudges = history.filter(
        (message) =>
          message.role === "system" && message.content.includes("Investigation is not the goal"),
      );
      expect(nudges).toHaveLength(1);
    });

    it("keeps a single live copy of the periodic reminder instead of stacking one every 4 rounds", async () => {
      const reminder = getReminderInstructions("agent", { model: "test-model", baseUrl: "" });
      expect(reminder).toBeTruthy();

      const { run, history } = investigateForever("session-wandering-reminder");
      await run;

      const reminders = history.filter(
        (message) => message.role === "system" && message.content.startsWith(reminder!),
      );
      expect(reminders).toHaveLength(1);
    });
  });
});

describe("retryToolCall", () => {
  it("re-executes the original tool and replaces its history entry", async () => {
    const history: AgentMessage[] = [
      {
        role: "tool",
        content: JSON.stringify({ ok: false, message: "503 service unavailable" }),
        tool_call_id: "call-1",
        name: "terminal_exec",
      },
    ];
    const executedToolCalls: ExecutedToolCall[] = [
      {
        callId: "call-1",
        tool: "terminal.exec",
        args: { cmd: "echo test" },
        ok: false,
        message: "503 service unavailable",
        startedAt: 1,
        completedAt: 2,
        retryCount: 0,
      },
    ];

    const result = await retryToolCall(
      "call-1",
      history,
      executedToolCalls,
      async () => ({ ok: true, message: "ok", data: { stdout: "test" } }),
      "session-1",
    );

    expect(result).toEqual({ ok: true, message: "ok", data: { stdout: "test" } });
    expect(executedToolCalls[0]).toMatchObject({
      ok: true,
      message: "ok",
      data: { stdout: "test" },
      retryCount: 1,
    });
    expect(history[0]).toEqual({
      role: "tool",
      content: JSON.stringify({ ok: true, message: "ok", data: { stdout: "test" } }),
      tool_call_id: "call-1",
      name: "terminal_exec",
    });
  });

  it("returns a not found error for unknown call ids", async () => {
    const result = await retryToolCall(
      "missing-call",
      [],
      [],
      async () => ({ ok: true, message: "ok" }),
      "session-1",
    );

    expect(result).toEqual({ ok: false, message: "Tool call missing-call not found" });
  });
});


describe("provider alias identity precedence", () => {
  it("prefers the exact registered identity and records sorted collision claimants", () => {
    registerOpenAINameMappings(["coverage.identity.tool", "coverage_identity_tool", "coverage.identity_tool"]);
    expect(fromOpenAIName("coverage_identity_tool")).toBe("coverage_identity_tool");
    registerOpenAINameMappings(["coverage.identity.tool", "coverage_identity_tool"]);
    expect(fromOpenAIName("coverage_identity_tool")).toBe("coverage_identity_tool");
    expect(listAmbiguousOpenAINames()).toContainEqual({ providerName: "coverage_identity_tool",
      internalNames: ["coverage.identity.tool", "coverage.identity_tool", "coverage_identity_tool"] });
  });
});


describe("runAgentLoop work ledger scheduling", () => {
  function sseResponse(chunks: string[]): Response {
    return new Response(
      new ReadableStream<Uint8Array>({
        start(controller) {
          const encoder = new TextEncoder();
          for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
          controller.close();
        },
      }),
      { status: 200 },
    );
  }
  function toolCallSSE(id: string, name: string, args: unknown = {}): Response {
    const payload = JSON.stringify({
      choices: [{ delta: { tool_calls: [{ index: 0, id, type: "function", function: { name, arguments: JSON.stringify(args) } }] } }],
    });
    const finish = JSON.stringify({ choices: [{ delta: {}, finish_reason: "tool_calls" }] });
    return sseResponse([`data: ${payload}\n\n`, `data: ${finish}\n\n`, "data: [DONE]\n\n"]);
  }
  function textResponse(text: string): Response {
    return sseResponse([
      `data: ${JSON.stringify({ choices: [{ delta: { content: text } }] })}\n\n`,
      `data: ${JSON.stringify({ choices: [{ delta: {}, finish_reason: "stop" }] })}\n\n`,
      "data: [DONE]\n\n",
    ]);
  }
  const schemas = ["todo", "execute", "file_write", "terminal_execution"].map((name) => ({
    type: "function" as const,
    function: { name, description: name, parameters: { type: "object", properties: {} } },
  }));
  const llm = { openaiApiKey: "test-key", openaiBaseUrl: "https://llm.test", openaiModel: "test-model", contextWindow: 100_000 };

  it("defers a final answer while a background execution runs and READY work remains", async () => {
    const sessionId = "session-ledger-gate";
    const todoTool = createTodoTool();
    let fetchCalls = 0;
    const events: AgentLoopEvent[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (round === 0) return toolCallSSE("c-todo", "todo", { todoList: [
        { id: 1, title: "Write the code", status: "in-progress" },
        { id: 2, title: "Verify the result", status: "not-started" },
      ] });
      if (round === 1) return toolCallSSE("c-exec", "execute", { command: "bun run build" });
      if (round === 2) return textResponse("Waiting for the build to finish.");
      if (round === 3) return toolCallSSE("c-write", "file_write", { path: "src/app.ts", content: "code" });
      if (round === 4) return toolCallSSE("c-todo-done", "todo", { todoList: [
        { id: 1, title: "Write the code", status: "completed" },
        { id: 2, title: "Verify the result", status: "completed" },
      ] });
      return textResponse("All ready work is done; the build is still running.");
    });
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Build the app and write the code." },
    ];
    const executed: string[] = [];
    const result = await runAgentLoop(
      { llm, history, toolSchemas: schemas, hasTools: true, sessionId, abort: new AbortController(), maxRounds: 20, mode: "agent", onEvent: (event) => events.push(event) },
      async (name, args) => {
        executed.push(name);
        if (name === "todo") return todoTool.execute(args as never, { sessionId } as never);
        if (name === "execute") {
          return { ok: true, message: "still running", data: { yielded: true, isBackground: true, watched: true, exitCode: null, terminalId: "t1", executionId: "e1", output: "building" } };
        }
        return { ok: true, message: `${name} ok` };
      },
    );
    expect(fetchCalls).toBe(6);
    expect(executed).toContain("file.write");
    expect(events.some((event) => event.type === "steering" && /Deferred the final answer/.test(event.message ?? ""))).toBe(true);
    expect(history.some((message) => message.content.includes("[WORK LEDGER"))).toBe(true);
    expect(result.content).toBe("All ready work is done; the build is still running.");
    expect(result.hitMaxRounds).toBe(false);
  });

  it("answers repeated unchanged terminal polls locally instead of executing or quarantining them", async () => {
    const sessionId = "session-ledger-poll";
    let fetchCalls = 0;
    let pollExecutions = 0;
    vi.spyOn(globalThis, "fetch").mockImplementation(async () => {
      const round = fetchCalls++;
      if (round === 0) return toolCallSSE("c-exec", "execute", { command: "bun run build" });
      if (round <= 3) return toolCallSSE(`c-poll-${round}`, "terminal_execution", { action: "inspect", terminalId: "t1", executionId: "e1" });
      return textResponse("Build still running; no other work remains.");
    });
    const history: AgentMessage[] = [
      { role: "system", content: "system" },
      { role: "user", content: "Run the build." },
    ];
    const result = await runAgentLoop(
      { llm, history, toolSchemas: schemas, hasTools: true, sessionId, abort: new AbortController(), maxRounds: 20, mode: "agent" },
      async (name) => {
        if (name === "execute") {
          return { ok: true, message: "still running", data: { yielded: true, isBackground: true, watched: true, exitCode: null, terminalId: "t1", executionId: "e1", output: "building" } };
        }
        pollExecutions++;
        return { ok: true, message: "Command running", data: { terminalId: "t1", executionId: "e1", status: "running", output: "building", exitCode: null } };
      },
    );
    // Two real polls (both unchanged), the third is served by the ledger.
    expect(pollExecutions).toBe(2);
    expect(history.some((message) => message.content.includes("no new output since the last check"))).toBe(true);
    expect(result.content).toBe("Build still running; no other work remains.");
    expect(result.hitMaxRounds).toBe(false);
  });
});

it("preserves queued steering metadata when draining a tool-round boundary", () => {
  const steering = new SteeringController();
  steering.steer("provider text", { displayContent: "visible text", queuedMessageId: "queued-coverage" });
  expect(steering.hasPending).toBe(true);
  expect(steering.drain()).toEqual([{ message: "provider text", displayContent: "visible text", queuedMessageId: "queued-coverage" }]);
  expect(steering.hasPending).toBe(false);
  expect(steering.drain()).toEqual([]);
});
