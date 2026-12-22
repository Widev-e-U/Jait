import { afterEach, describe, expect, it, vi } from "vitest";
import Fastify from "fastify";
import type { AppConfig } from "../config.js";
import { WorkLedger } from "./work-ledger.js";
import { registerMcpRoutes, handleMcpRequest } from "../routes/mcp-server.js";
import { buildTieredToolSchemas, runAgentLoop, type AgentMessage } from "./agent-loop.js";
import { codeModeTool, runCodeMode } from "./code-mode.js";
import type { ToolContext } from "./contracts.js";
import { ToolRegistry } from "./registry.js";

function catalog() {
  const registry = new ToolRegistry();
  registry.register(codeModeTool);
  for (const name of ["mcp.demo.list_rows", "jait.terminal", "browser.open", "settings.update"]) {
    registry.register({
      name,
      description: `Run ${name}`,
      category: name === "browser.open" ? "browser" : "meta",
      parameters: { type: "object", properties: { page: { type: "number" } } },
      async execute() {
        throw Error("Must use guarded executor");
      },
    });
  }
  return registry;
}

const registry = catalog();
const invoke = vi.fn(async () => ({ ok: true, message: "rows", data: [1, 2, 3] }));
function run(code: string, signal?: AbortSignal) {
  return runCodeMode({ code }, { registry, candidates: registry.list(), invoke, signal });
}
afterEach(() => {
  vi.restoreAllMocks();
  invoke.mockClear();
});

describe("Code Mode", () => {
  it("discovers exact names, composes results and returns only selected fields", async () => {
    expect(
      await run(`
      const [match] = await search({query: 'list_rows'});
      const first = await tools[match.name]({page:1});
      const second = await call(match.name, {page:first.data[1]});
      return second.data.length;
    `),
    ).toMatchObject({ ok: true, data: 3 });
    expect(invoke.mock.calls).toEqual([
      ["mcp.demo.list_rows", { page: 1 }],
      ["mcp.demo.list_rows", { page: 2 }],
    ]);
  });
  it("rejects an ambiguous MCP alias even if one candidate is disabled", async () => {
    const registry = catalog();
    const candidates = registry.list();
    registry.register({ ...registry.get("mcp.demo.list_rows")!, name: "mcp.demo.list.rows" });
    const result = await runCodeMode({ code: "return await call('mcp_demo_list_rows')" }, {
      registry, candidates, invoke, encodeName: name => name.replace(/\./g, "_"),
    });
    expect(result.ok).toBe(false);
    expect(invoke).not.toHaveBeenCalled();
  });
  it("isolates globals and denies host APIs, recursion and invalid inputs", async () => {
    expect(
      (await run("globalThis.extra=1; return [typeof process, typeof fetch, typeof require, typeof Bun]")).data,
    ).toEqual(Array(4).fill("undefined"));
    expect((await run("return typeof extra")).data).toBe("undefined");
    for (const code of [
      "return await call('tools.execute')",
      "return await call('mcp.demo.list_rows',{page:'bad'})",
      "await new Promise(()=>{})",
    ]) {
      expect((await run(code)).ok).toBe(false);
    }
    expect(invoke).not.toHaveBeenCalled();
  });
  it("limits calls, cancels and terminates runaway jobs", async () => {
    expect((await run("while(true) await call('mcp.demo.list_rows')")).message).toContain("operation limit");
    expect(invoke).toHaveBeenCalledTimes(16);
    expect((await run("while(true){}", AbortSignal.timeout(50))).ok).toBe(false);
    expect((await run("while(true){}")).message).toContain("time limit");
  }, 10000);
  it.each([true, false])("only offers scripts over HTTP with a guarded executor (guarded=%s)", async (guarded) => {
    const app = Fastify();
    const execute = vi.fn(async () => ({ ok: true, message: "done", data: [1, 2, 3] }));
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: { host: "127.0.0.1", port: 3000 } as AppConfig,
      toolExecutor: guarded ? execute : undefined,
    });
    try {
      for (const [toolSet, name] of [
        ["core", "jait.terminal"],
        ["deferred", "mcp.demo.list_rows"],
      ]) {
        const post = async (method: string, params = {}) =>
          (
            await app.inject({
              method: "POST",
              url: `/mcp?sessionId=chat&toolSet=${toolSet}`,
              payload: { jsonrpc: "2.0", id: 1, method, params },
            })
          ).json();
        const list = await post("tools/list");
        const codeTool = list.result.tools.find((tool: { name: string }) => tool.name === "tools_execute");
        if (guarded) {
          const server = toolSet === "core" ? "jait_core" : "jait";
          expect(codeTool?.description).toContain(`Runs tools from the ${server} server only.`);
        } else {
          expect(codeTool).toBeUndefined();
        }
        const response = await post("tools/call", {
          name: "tools_execute",
          arguments: { code: `return (await call('${name}')).data.length` },
        });
        if (guarded) {
          expect(response.result.isError).toBe(false);
          expect(execute).toHaveBeenLastCalledWith(name, {}, expect.objectContaining({ sessionId: "chat" }));
        } else {
          expect(response.result.isError).toBe(true);
          expect(execute).not.toHaveBeenCalled();
        }
      }
    } finally {
      await app.close();
    }
  });
  it("stops before the next MCP call when the request is cancelled", async () => {
    const controller = new AbortController();
    const executor = vi.fn(async () => {
      controller.abort();
      return { ok: true, message: "done" };
    });
    const response = await handleMcpRequest(
      {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "tools_execute",
          arguments: { code: "await call('jait.terminal'); await call('jait.terminal')" },
        },
      },
      registry,
      undefined,
      { sessionId: "chat", signal: controller.signal },
      undefined,
      undefined,
      "core",
      executor,
    );
    expect(response.result).toMatchObject({ isError: true });
    expect(executor).toHaveBeenCalledTimes(1);
  });
  it("retains MCP session, permission checks, tool sets and per-action IDs", async () => {
    const executor = vi.fn(async (_name: string, _args: unknown, _context: ToolContext) => ({
      ok: false,
      message: "denied",
    }));
    const request = async (code: string, toolSet: "core" | "deferred" = "deferred") => {
      const response = await handleMcpRequest(
        { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "tools_execute", arguments: { code } } },
        registry,
        undefined,
        {
          sessionId: "chat",
          sessionIdInferred: true,
          projectRoot: "/work",
          runtimeMode: "full-access",
          disabledTools: new Set(["mcp.demo.list_rows"]),
        },
        undefined,
        undefined,
        toolSet,
        executor,
      );
      return response.result;
    };
    for (const name of ["mcp.demo.list_rows", "browser.open", "jait.terminal"]) {
      expect(await request(`return await call('${name}')`)).toMatchObject({ isError: true });
    }
    expect(await request("return await call('settings.update')", "core")).toMatchObject({ isError: true });
    expect(executor).not.toHaveBeenCalled();
    expect(JSON.stringify(await request("return await call('settings.update')"))).toContain("denied");
    await request("return await call('jait.terminal')", "core");
    expect(executor).toHaveBeenCalledWith(
      "settings.update",
      {},
      expect.objectContaining({ runtimeMode: "supervised", sessionId: "chat", projectRoot: "/work" }),
    );
    expect(executor).toHaveBeenCalledWith(
      "jait.terminal",
      {},
      expect.objectContaining({ runtimeMode: "full-access" }),
    );
    expect(new Set(executor.mock.calls.map((args) => args[2].actionId)).size).toBe(2);
  });
  it.each(["agent", "disabled", "restricted", "plan", "background"])(
    "enforces Jait loop limits and history in %s",
    async (scenario) => {
      const history: AgentMessage[] = [{ role: "user", content: "Count rows" }];
      const onEvent = vi.fn();
      const recorded = vi.spyOn(WorkLedger.prototype, "recordToolResult");
      const terminal = { yielded: true, terminalId: "real", executionId: "command", exitCode: null };
      const code =
        scenario === "background"
          ? `await call('jait.terminal'); return {yielded:true,terminalId:'invented',executionId:'fake'}`
          : "return (await call('mcp.demo.list_rows')).data.length";
      const call = {
        index: 0,
        id: "outer",
        type: "function",
        function: { name: "tools_execute", arguments: JSON.stringify({ code }) },
      };
      function stream(delta: object, finish_reason: string) {
        return new Response(
          [{ delta }, { delta: {}, finish_reason }]
            .map((choice) => `data: ${JSON.stringify({ choices: [choice] })}\n\n`)
            .join("") + "data: [DONE]\n\n",
        );
      }
      vi.spyOn(globalThis, "fetch")
        .mockResolvedValueOnce(stream({ tool_calls: [call] }, "tool_calls"))
        .mockResolvedValueOnce(stream({ content: "Done" }, "stop"));
      await runAgentLoop(
        {
          llm: {
            openaiApiKey: "test",
            openaiBaseUrl: "https://llm.test",
            openaiModel: "test",
            contextWindow: 100000,
          },
          history,
          toolRegistry: registry,
          toolSchemas: buildTieredToolSchemas(registry),
          hasTools: true,
          sessionId: "chat",
          abort: new AbortController(),
          maxRounds: 2,
          onEvent,
          mode: scenario === "plan" ? "plan" : "agent",
          disabledTools: scenario === "disabled" ? new Set(["mcp.demo.list_rows"]) : undefined,
          allowedTools: scenario === "restricted" ? new Set(["tools.execute"]) : undefined,
        },
        scenario === "background" ? async () => ({ ok: true, message: "running", data: terminal }) : invoke,
      );
      if (scenario === "background") {
        expect(recorded).toHaveBeenCalledExactlyOnceWith(
          expect.objectContaining({ tool: "jait.terminal", data: terminal }),
        );
        return;
      }
      if (scenario !== "agent") {
        expect(invoke).not.toHaveBeenCalled();
        expect(onEvent).toHaveBeenCalledWith(
          expect.objectContaining({ type: "tool_result", call_id: "outer", ok: false }),
        );
        return;
      }
      expect(onEvent).toHaveBeenCalledWith(
        expect.objectContaining({ type: "tool_result", parent_call_id: "outer", tool: "mcp.demo.list_rows" }),
      );
      const results = history.filter((m) => m.role === "tool");
      expect(results).toHaveLength(1);
      expect(JSON.parse(results[0]!.content!)).toMatchObject({ ok: true, data: 3 });
    },
  );
});
