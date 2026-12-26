import Fastify from "fastify";
import { afterEach, describe, expect, it, vi } from "vitest";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { signAuthToken } from "../security/http-auth.js";
import { SessionStateService } from "../services/session-state.js";
import { SessionService } from "../services/sessions.js";
import { UserService } from "../services/users.js";
import { ThreadService } from "../services/threads.js";
import { TeamChatService } from "../services/team-chat.js";
import { createTeamChatTool } from "../tools/team-chat-tools.js";
import type { AppConfig } from "../config.js";
import type { ToolContext } from "../tools/contracts.js";
import { UserQuestionService } from "../services/user-questions.js";
import { createUserAskTool } from "../tools/user-question-tools.js";
import { createTodoTool } from "../tools/core/todo.js";
import { ConsentAwareExecutor } from "../security/consent-executor.js";
import { ConsentManager } from "../security/consent-manager.js";
import { getProfile } from "../security/tool-profiles.js";
import { TrustEngine } from "../security/trust-engine.js";
import { ToolRegistry } from "../tools/registry.js";
import { codeModeTool } from "../tools/code-mode.js";
import { createToolsListTool, createToolsSearchTool } from "../tools/meta-tools.js";
import { ProviderRegistry } from "../providers/registry.js";
import {
  handleMcpRequest,
  listToolsForMcp,
  registerMcpRoutes,
  resolveMcpBaseUrl,
} from "./mcp-server.js";

let appsToClose: Array<ReturnType<typeof Fastify>> = [];

afterEach(async () => {
  await Promise.all(appsToClose.map((app) => app.close()));
  appsToClose = [];
});

describe("mcp-server", () => {
  it.each([false, true])("requires browser calls to bind their chat instead of borrowing last-active (authenticated=%s)", async (authenticated) => {
    const owner = "browser-owner";
    const personal = { id: "personal-chat", userId: owner, projectPath: null };
    const project = { id: "project-chat", userId: owner, projectPath: "/project" };
    let active = project;
    const sessionService = {
      lastActive: vi.fn(() => active),
      getById: vi.fn((id: string) => id === personal.id ? personal : project),
    } as unknown as SessionService;
    const execute = vi.fn(async (_input: unknown, context: ToolContext) => ({
      ok: true, message: "browser opened", data: { sessionId: context.sessionId },
    }));
    const registry = new ToolRegistry();
    for (const name of ["browser.navigate", "browser.handoff", "preview.open", "surfaces.start"]) {
      registry.register({ name, description: "Browser session routing test", tier: "standard",
        category: name === "surfaces.start" ? "surfaces" : "browser", source: "builtin",
        parameters: { type: "object", properties: {} }, execute });
    }
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, { toolRegistry: registry, sessionService,
      config: { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig });
    const headers = authenticated
      ? { authorization: `Bearer ${await signAuthToken({ id: owner, username: owner }, "test-secret")}` } : {};
    for (const endpoint of ["/mcp", "/mcp/sse"]) {
      for (const name of ["browser_navigate", "browser_handoff", "preview_open", "surfaces_start"]) {
        const payload = { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: { type: "browser" } } };
        const unbound = await app.inject({ method: "POST", url: endpoint, headers, payload });
        expect(unbound.json()).toMatchObject({ result: { isError: true } });
        expect(JSON.stringify(unbound.json())).toContain("explicit sessionId");
        expect(execute).not.toHaveBeenCalled();
        // A newer project conversation, or switching the last-active chat, must
        // never move browser actions or their handoff away from this personal chat.
        for (const selected of [project, personal, project]) {
          active = selected;
          const bound = await app.inject({ method: "POST", url: `${endpoint}?sessionId=${personal.id}`, headers, payload });
          expect(bound.json()).toMatchObject({ result: { isError: false } });
          expect(execute.mock.calls.at(-1)?.[1].sessionId).toBe(personal.id);
        }
        execute.mockClear();
      }
    }
  });

  it("keeps a user question resumable across MCP call deadlines", async () => {
    vi.useFakeTimers();
    try {
      const service = new UserQuestionService();
      const registry = new ToolRegistry();
      registry.register(createUserAskTool(service));
      const call = (args: unknown) => handleMcpRequest({
        jsonrpc: "2.0", id: 1, method: "tools/call",
        params: { name: "user_ask", arguments: args },
      }, registry, undefined, { sessionId: "session-1", userId: "user-1" });
      const first = call({ questions: [{ id: "choice", header: "Choice", question: "Which one?" }] });
      await vi.advanceTimersByTimeAsync(60_000);
      const response = await first;
      expect(response).toMatchObject({ result: { isError: false } });
      const [request] = service.listPending();
      expect(JSON.stringify(response)).toContain(request!.id);
      await vi.advanceTimersByTimeAsync(24 * 60 * 60 * 1000);
      expect(service.submit(request!.id, { answers: { choice: { selected: ["yes"], freeText: null, skipped: false } } }, "user-1")).toBe("submitted");
      const answer = await call({ requestId: request!.id });
      expect(answer).toMatchObject({ result: { isError: false } });
      expect(JSON.stringify(answer)).toContain("yes");
      expect(service.listPending()).toHaveLength(0);
      expect(vi.getTimerCount()).toBe(0);
    } finally {
      vi.useRealTimers();
    }
  });

  it("pauses MCP actions until this chat's question is answered or cancelled", async () => {
    const app = Fastify();
    appsToClose.push(app);
    const questions = new UserQuestionService();
    const registry = new ToolRegistry();
    const mutate = vi.fn(async () => ({ ok: true, message: "changed" }));
    registry.register({ name: "file.write", tier: "standard", category: "filesystem", source: "builtin",
      description: "Test mutation", parameters: { type: "object", properties: {} }, execute: mutate });
    registry.register(createUserAskTool(questions));
    registerMcpRoutes(app, { toolRegistry: registry, userQuestionService: questions,
      config: { host: "127.0.0.1", port: 3000 } as AppConfig });
    const call = async (sessionId: string, name: string, args = {}) => (await app.inject({
      method: "POST", url: `/mcp?sessionId=${sessionId}`,
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } },
    })).json();
    const id = questions.startResumable({ sessionId: "waiting-chat", questions: [], requestedBy: "user.ask" });
    const blocked = await call("waiting-chat", "file_write");
    expect(blocked.result.isError).toBe(true);
    expect(JSON.stringify(blocked)).toContain(id);
    expect(mutate).not.toHaveBeenCalled();
    expect((await call("another-chat", "file_write")).result.isError).toBe(false);
    expect(mutate).toHaveBeenCalledTimes(1);
    questions.submit(id, { answers: {} });
    expect((await call("waiting-chat", "user_ask", { requestId: id })).result.isError).toBe(false);
    expect((await call("waiting-chat", "file_write")).result.isError).toBe(false);
    expect(mutate).toHaveBeenCalledTimes(2);
  });

  it("keeps essential tools in a dedicated core MCP catalog", async () => {
    const registry = new ToolRegistry();
    for (const [name, tier] of [
      ["todo", "core"],
      ["user.ask", "core"],
      ["tools.search", "core"],
      ["jait.terminal", "standard"],
      ["terminal.run", "standard"],
    ] as const) {
      registry.register({
        name,
        description: name,
        tier,
        category: tier === "core" ? "meta" : "terminal",
        source: "builtin",
        parameters: { type: "object", properties: {} },
        async execute() {
          return { ok: true, message: "ok" };
        },
      });
    }

    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: { host: "127.0.0.1", port: 3000 } as any,
    });

    const listTools = async (toolSet: string) => {
      const response = await app.inject({
        method: "POST",
        url: `/mcp?toolSet=${toolSet}`,
        payload: { jsonrpc: "2.0", id: 1, method: "tools/list", params: {} },
      });
      return response.json().result.tools.map((tool: { name: string }) => tool.name);
    };

    expect(await listTools("core")).toEqual(["todo", "user_ask", "tools_search", "jait_terminal"]);
    expect(await listTools("deferred")).toEqual(["terminal_run"]);

    const crossCatalogCall = await app.inject({
      method: "POST",
      url: "/mcp?toolSet=core&sessionId=session-1",
      payload: {
        jsonrpc: "2.0",
        id: 2,
        method: "tools/call",
        params: { name: "terminal_run", arguments: {} },
      },
    });
    expect(crossCatalogCall.json()).toMatchObject({
      result: {
        isError: true,
        content: [{ text: "Unknown tool: terminal.run" }],
      },
    });
  });

  it("exposes non-core builtin, plugin and bridged MCP server tools plus allowlisted core tools over MCP", async () => {
    const registry = new ToolRegistry();
    registry.register({
      name: "read",
      description: "Core read tool",
      tier: "core",
      category: "filesystem",
      source: "builtin",
      parameters: { type: "object", properties: {} },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });
    registry.register({
      name: "jait.todos",
      description: "Manage global Jait todo items",
      tier: "core",
      category: "gateway",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          action: { type: "string", enum: ["list", "add", "update", "remove"] },
          todoId: { type: "string" },
        },
        required: ["action"],
      },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });
    registry.register({
      name: "user.ask",
      description: "Ask the user one or more structured questions",
      tier: "core",
      category: "gateway",
      source: "builtin",
      risk: "low",
      parameters: {
        type: "object",
        properties: {
          questions: { type: "array" },
        },
        required: ["questions"],
      },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });
    registry.register({
      name: "cron.add",
      description: "Create a cron job",
      tier: "standard",
      category: "scheduler",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          name: { type: "string" },
        },
        required: ["name"],
      },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });
    registry.register({
      name: "mcp.github.create_issue",
      description: "External MCP tool",
      tier: "external",
      category: "external",
      source: "mcp",
      parameters: { type: "object", properties: {} },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });

    expect(listToolsForMcp(registry).map((tool) => tool.name)).toEqual([
      "jait.todos",
      "user.ask",
      "cron.add",
      "mcp.github.create_issue",
    ]);

    const response = await handleMcpRequest({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/list",
    }, registry);

    expect(response).toEqual({
      jsonrpc: "2.0",
      id: 1,
      result: {
        tools: [
          {
            name: "jait_todos",
            description: "Manage global Jait todo items",
            inputSchema: {
              type: "object",
              properties: {
                action: { type: "string", enum: ["list", "add", "update", "remove"] },
                todoId: { type: "string" },
              },
              required: ["action"],
            },
            annotations: {
              destructiveHint: true,
              readOnlyHint: true,
              idempotentHint: true,
            },
          },
          {
            name: "user_ask",
            description: "Ask the user one or more structured questions",
            inputSchema: {
              type: "object",
              properties: {
                questions: { type: "array" },
              },
              required: ["questions"],
            },
            annotations: {
              readOnlyHint: true,
              idempotentHint: true,
            },
          },
          {
            name: "cron_add",
            description: "Create a cron job",
            inputSchema: {
              type: "object",
              properties: {
                name: { type: "string" },
              },
              required: ["name"],
            },
            annotations: {
              destructiveHint: true,
            },
          },
          {
            name: "mcp_github_create_issue",
            description: "External MCP tool",
            inputSchema: { type: "object", properties: {} },
            annotations: {
              destructiveHint: true,
            },
          },
        ],
      },
    });
  });

  it("calls tools by the provider-safe name clients are shown, even when the real name contains underscores", async () => {
    const registry = new ToolRegistry();
    const executed: string[] = [];
    const register = (name: string, source: "builtin" | "mcp", tier: "core" | "standard" | "external" = "standard") =>
      registry.register({
        name,
        description: name,
        tier,
        category: source === "mcp" ? "external" : "gateway",
        source,
        parameters: { type: "object", properties: {} },
        async execute() {
          executed.push(name);
          return { ok: true, message: `ran ${name}` };
        },
      });
    register("mcp.add_server", "builtin");
    register("project.assign_repository", "builtin");
    register("mcp.opengym.get_workout_history", "mcp", "external");
    register("file.write", "builtin");
    register("core.hidden_tool", "builtin", "core");

    const call = (name: string) =>
      handleMcpRequest(
        { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: {} } },
        registry,
        "2025-03-26",
        { sessionId: "session-1" },
      );

    const realNames = [
      "mcp.add_server",
      "project.assign_repository",
      "mcp.opengym.get_workout_history",
      "file.write",
    ];
    for (const realName of realNames) {
      const advertised = realName.replace(/\./g, "_");
      expect(await call(advertised)).toMatchObject({
        result: { isError: false, content: [{ text: `ran ${realName}` }] },
      });
    }
    expect(executed).toEqual(realNames);

    // The underscore recovery only resolves names that tools/list advertises.
    expect(listToolsForMcp(registry).map((tool) => tool.name)).not.toContain("core.hidden_tool");
    expect(await call("core_hidden_tool")).toMatchObject({
      result: { isError: true, content: [{ text: "Unknown tool: core.hidden.tool" }] },
    });
    expect(executed).toEqual(realNames);
  });

  it("refuses to guess between tools that share a provider-safe name", async () => {
    const registry = new ToolRegistry();
    const executed: string[] = [];
    for (const name of ["team.chat_room", "team_chat.room"]) {
      registry.register({
        name,
        description: name,
        tier: "standard",
        category: "gateway",
        source: "builtin",
        parameters: { type: "object", properties: {} },
        async execute() {
          executed.push(name);
          return { ok: true, message: `ran ${name}` };
        },
      });
    }
    const listing = await handleMcpRequest({ jsonrpc: "2.0", id: 1, method: "tools/list" }, registry);
    expect(listing.result).toMatchObject({ tools: [] });

    const search = await createToolsSearchTool(registry).execute({ query: "team chat room" }, {
      actionId: "search-collisions",
      sessionId: "session-1",
      projectRoot: "/project",
      requestedBy: "mcp-client",
    });
    const matches = (search.data as { matches: Array<{ name: string; mcp?: unknown }> }).matches;
    expect(matches.map(({ name }) => name).sort()).toEqual(["team.chat_room", "team_chat.room"]);
    expect(matches.every(({ mcp }) => !mcp)).toBe(true);

    const call = (name: string) =>
      handleMcpRequest(
        { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: {} } },
        registry,
        "2025-03-26",
        { sessionId: "session-1" },
      );

    const ambiguous = await call("team_chat_room");
    expect(ambiguous).toMatchObject({ result: { isError: true } });
    expect(JSON.stringify(ambiguous)).toContain("Ambiguous tool name team_chat_room");
    expect(JSON.stringify(ambiguous)).toContain("team.chat_room");
    expect(JSON.stringify(ambiguous)).toContain("team_chat.room");
    expect(executed).toEqual([]);

    // The exact registered name is never ambiguous.
    expect(await call("team.chat_room")).toMatchObject({ result: { isError: false } });
    expect(executed).toEqual(["team.chat_room"]);

    registry.register(codeModeTool);
    const script = await handleMcpRequest({
      jsonrpc: "2.0", id: 2, method: "tools/call",
      params: { name: "tools_execute", arguments: { code: 'return await call("team_chat.room")' } },
    }, registry, undefined, { sessionId: "session-1" }, undefined, undefined, "all",
    (name, args, context) => registry.execute(name, args, context));
    expect(script.result).toMatchObject({ isError: false });
    expect(executed).toEqual(["team.chat_room", "team_chat.room"]);
  });

  it("preserves the advertised binding when a tool has a colliding spelling", async () => {
    const registry = new ToolRegistry();
    for (const name of ["fixture.check.status", "fixture.check_status"]) {
      registry.register({
        name,
        description: name,
        tier: "standard",
        parameters: { type: "object", properties: {} },
        async execute() {
          return { ok: true, message: name };
        },
      });
    }
    const list = (disabledTools?: Set<string>) => handleMcpRequest(
      { jsonrpc: "2.0", id: 1, method: "tools/list" }, registry, undefined, { disabledTools },
    );
    const call = (name: string, disabledTools?: Set<string>) => handleMcpRequest(
      { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name } },
      registry, undefined, { sessionId: "session-1", disabledTools },
    );
    const disabled = new Set(["fixture.check.status"]);

    expect((await list()).result).toMatchObject({
      tools: [{ name: "fixture_check_status", description: "fixture.check.status" }],
    });
    expect((await call("fixture_check_status")).result).toMatchObject({
      isError: false, content: [{ text: "fixture.check.status" }],
    });
    expect((await list(disabled)).result).toMatchObject({ tools: [] });
    expect((await call("fixture_check_status", disabled)).result).toMatchObject({ isError: true });
    expect((await call("fixture.check_status", disabled)).result).toMatchObject({
      isError: false, content: [{ text: "fixture.check_status" }],
    });
  });

  it("serves bridged MCP server tools in the deferred catalog and runs them through the tool executor under their real name", async () => {
    const registry = new ToolRegistry();
    const directExecute = vi.fn(async () => ({ ok: true, message: "direct execution" }));
    registry.register({
      name: "mcp.opengym.get_workout_history",
      description: "[MCP: opengym] Get the user's workout history",
      tier: "external",
      category: "external",
      source: "mcp",
      parameters: { type: "object", properties: { days: { type: "number" } } },
      execute: directExecute,
    });
    // The executor is the consent gate: it must be asked about the registered
    // name, not about a name guessed from the provider-safe form.
    const toolExecutor = vi.fn(async () => ({ ok: true, message: "gated execution" }));
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      toolExecutor,
      config: { host: "127.0.0.1", port: 3000 } as any,
    });

    const listTools = async (toolSet: string) => {
      const response = await app.inject({
        method: "POST",
        url: `/mcp?toolSet=${toolSet}`,
        payload: { jsonrpc: "2.0", id: 1, method: "tools/list", params: {} },
      });
      return response.json().result.tools.map((tool: { name: string }) => tool.name);
    };
    expect(await listTools("deferred")).toEqual(["mcp_opengym_get_workout_history"]);
    expect(await listTools("core")).toEqual([]);

    const call = (toolSet: string) =>
      app.inject({
        method: "POST",
        url: `/mcp?toolSet=${toolSet}&sessionId=chat-1`,
        payload: {
          jsonrpc: "2.0",
          id: 2,
          method: "tools/call",
          params: { name: "mcp_opengym_get_workout_history", arguments: { days: 7 } },
        },
      });

    expect((await call("deferred")).json()).toMatchObject({
      result: { content: [{ text: "gated execution" }], isError: false },
    });
    expect(toolExecutor).toHaveBeenCalledWith(
      "mcp.opengym.get_workout_history",
      { days: 7 },
      expect.objectContaining({ sessionId: "chat-1", requestedBy: "mcp-client" }),
    );
    expect(directExecute).not.toHaveBeenCalled();

    // The core catalog never serves deferred tools.
    expect((await call("core")).json()).toMatchObject({ result: { isError: true } });
    expect(toolExecutor).toHaveBeenCalledTimes(1);
  });

  it("advertises human-friendly tool titles to MCP clients", async () => {
    const registry = new ToolRegistry();
    registry.register(createTodoTool());
    registry.register({
      name: "jait.terminal",
      displayName: "Terminal",
      description: "Run a command",
      tier: "standard",
      category: "terminal",
      source: "builtin",
      parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });

    const response = await handleMcpRequest({
      jsonrpc: "2.0",
      id: 1,
      method: "tools/list",
    }, registry);

    expect((response.result as { tools: Array<Record<string, unknown>> }).tools).toEqual(expect.arrayContaining([
      expect.objectContaining({ name: "todo", title: "Todo" }),
      expect.objectContaining({ name: "jait_terminal", title: "Terminal" }),
    ]));
  });

  it("builds the MCP callback base URL from forwarded headers", () => {
    expect(resolveMcpBaseUrl({
      headers: {
        "x-forwarded-proto": "https",
        "x-forwarded-host": "gateway.example.com",
        host: "ignored.local:3000",
      },
      protocol: "http",
      hostname: "ignored.local",
    }, { host: "0.0.0.0", port: 3000 })).toBe("https://gateway.example.com");
  });

  it("falls back to the incoming host header before config defaults", () => {
    expect(resolveMcpBaseUrl({
      headers: {
        host: "127.0.0.1:4111",
      },
      protocol: "http",
      hostname: "127.0.0.1",
    }, { host: "0.0.0.0", port: 3000 })).toBe("http://127.0.0.1:4111");
  });

  it("serves initialize over streamable HTTP MCP", async () => {
    const registry = new ToolRegistry();
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: {
        host: "127.0.0.1",
        port: 3000,
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp",
      headers: {
        "content-type": "application/json",
        "mcp-protocol-version": "2025-03-26",
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: {
          protocolVersion: "2025-03-26",
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.headers["mcp-protocol-version"]).toBe("2025-03-26");
    expect(response.json()).toEqual({
      jsonrpc: "2.0",
      id: 1,
      result: {
        protocolVersion: "2025-03-26",
        capabilities: {
          tools: { listChanged: false },
        },
        serverInfo: {
          name: "jait-gateway",
          version: "1.0.0",
        },
        instructions: expect.stringContaining("Use tools_search"),
      },
    });
  });

  it("serves streamable HTTP initialize on legacy /mcp/sse POST configs", async () => {
    const registry = new ToolRegistry();
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: {
        host: "127.0.0.1",
        port: 3000,
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp/sse",
      headers: {
        "content-type": "application/json",
        "mcp-protocol-version": "2025-03-26",
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "initialize",
        params: {
          protocolVersion: "2025-03-26",
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.json()).toMatchObject({
      jsonrpc: "2.0",
      id: 1,
      result: {
        protocolVersion: "2025-03-26",
        serverInfo: {
          name: "jait-gateway",
        },
      },
    });
  });

  it("streams MCP tool progress over the streamable HTTP response", async () => {
    const registry = new ToolRegistry();
    registry.register({
      name: "jait.terminal",
      description: "Run a command",
      tier: "standard",
      category: "terminal",
      source: "builtin",
      parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] },
      async execute(_input, context) {
        context.onOutputChunk?.("first\n");
        context.onOutputChunk?.("second\n");
        return { ok: true, message: "done" };
      },
    });
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: { host: "127.0.0.1", port: 3000 } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp?sessionId=session-1&projectRoot=%2Ftmp%2Fproject",
      headers: {
        accept: "application/json, text/event-stream",
        "content-type": "application/json",
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "jait_terminal",
          arguments: { command: "bun test" },
          _meta: { progressToken: "progress-1" },
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(response.headers["content-type"]).toContain("text/event-stream");
    expect(response.body).toContain('"method":"notifications/progress"');
    expect(response.body).toContain('"message":"first\\n"');
    expect(response.body).toContain('"message":"second\\n"');
    expect(response.body).toContain('"id":1');
  });

  it("routes MCP terminal calls through the configured tool executor", async () => {
    const registry = new ToolRegistry();
    const directExecute = vi.fn(async () => ({ ok: true, message: "direct execution" }));
    registry.register({
      name: "jait.terminal",
      description: "Run a command",
      tier: "standard",
      category: "terminal",
      source: "builtin",
      parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] },
      execute: directExecute,
    });
    const toolExecutor = vi.fn(async () => ({ ok: true, message: "remote execution" }));
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      toolExecutor,
      config: { host: "127.0.0.1", port: 3000 } as any,
    });

    const projectRoot = "E:\\TimeToAct\\EVN\\FSM.FunctionApps";
    const response = await app.inject({
      method: "POST",
      url: `/mcp?sessionId=remote-session&projectRoot=${encodeURIComponent(projectRoot)}`,
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: { name: "jait_terminal", arguments: { command: "pwd" } },
      },
    });

    expect(response.json()).toMatchObject({
      result: {
        content: [{ text: "remote execution" }],
        isError: false,
      },
    });
    expect(toolExecutor).toHaveBeenCalledWith(
      "jait.terminal",
      { command: "pwd" },
      expect.objectContaining({
        sessionId: "remote-session",
        projectRoot,
        requestedBy: "mcp-client",
      }),
    );
    expect(directExecute).not.toHaveBeenCalled();
  });

  it("accepts initialized notifications over streamable HTTP MCP", async () => {
    const registry = new ToolRegistry();
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: {
        host: "127.0.0.1",
        port: 3000,
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp",
      headers: {
        "content-type": "application/json",
      },
      payload: {
        jsonrpc: "2.0",
        method: "notifications/initialized",
        params: {},
      },
    });

    expect(response.statusCode).toBe(202);
    expect(response.body).toBe("");
  });

  it("passes session, project, and provider overrides into MCP tool context", async () => {
    const registry = new ToolRegistry();
    let capturedContext: {
      sessionId: string;
      projectRoot: string;
      userId?: string;
      providerId?: string;
      model?: string;
      runtimeMode?: string;
    } | null = null;

    registry.register({
      name: "surfaces.list",
      description: "List surfaces",
      tier: "standard",
      category: "surfaces",
      source: "builtin",
      parameters: { type: "object", properties: {} },
      async execute(_input, context) {
        capturedContext = {
          sessionId: context.sessionId,
          projectRoot: context.projectRoot,
          userId: context.userId,
          providerId: context.providerId,
          model: context.model,
          runtimeMode: context.runtimeMode,
        };
        return { ok: true, message: "ok" };
      },
    });

    const response = await handleMcpRequest(
      {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "surfaces.list",
          arguments: {},
        },
      },
      registry,
      "2025-03-26",
      {
        sessionId: "web-session-123",
        projectRoot: "/tmp/project",
        providerId: "codex",
        model: "gpt-5-codex",
        runtimeMode: "supervised",
      },
    );

    expect(response).toEqual({
      jsonrpc: "2.0",
      id: 1,
      result: {
        content: [{ type: "text", text: "ok" }],
        isError: false,
      },
    });
    expect(capturedContext).toEqual({
      sessionId: "web-session-123",
      projectRoot: "/tmp/project",
      userId: undefined,
      providerId: "codex",
      model: "gpt-5-codex",
      runtimeMode: "supervised",
    });
  });

  it("forwards MCP tool output chunks to the request progress callback", async () => {
    const registry = new ToolRegistry();
    const chunks: string[] = [];
    registry.register({
      name: "jait.terminal",
      description: "Run a command",
      tier: "standard",
      category: "terminal",
      source: "builtin",
      parameters: { type: "object", properties: { command: { type: "string" } }, required: ["command"] },
      async execute(_input, context) {
        context.onOutputChunk?.("first\n");
        context.onOutputChunk?.("second\n");
        return { ok: true, message: "done" };
      },
    });

    await handleMcpRequest(
      {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: { name: "jait_terminal", arguments: { command: "bun test" } },
      },
      registry,
      "2025-03-26",
      { sessionId: "session-1", projectRoot: "/tmp/project" },
      undefined,
      (chunk) => chunks.push(chunk),
    );

    expect(chunks).toEqual(["first\n", "second\n"]);
  });

  it("rejects tool calls when no session can be resolved", async () => {
    const registry = new ToolRegistry();
    registry.register({
      name: "surfaces.list",
      description: "List surfaces",
      tier: "standard",
      category: "surfaces",
      source: "builtin",
      parameters: { type: "object", properties: {} },
      async execute() {
        return { ok: true, message: "ok" };
      },
    });

    const response = await handleMcpRequest(
      {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "surfaces.list",
          arguments: {},
        },
      },
      registry,
      "2025-03-26",
      {},
    );

    expect(response).toEqual({
      jsonrpc: "2.0",
      id: 1,
      result: {
        content: [{
          type: "text",
          text: "Tool execution requires a sessionId. Authenticate with an active session or provide x-jait-session-id.",
        }],
        isError: true,
      },
    });
  });

  it("uses the authenticated user's last active session for MCP tool calls", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const registry = new ToolRegistry();
    const userId = "user-123";
    const session = sessionService.create({
      userId,
      name: "Active Session",
      projectPath: "/tmp/current-project",
    });
    const token = await signAuthToken({ id: userId, username: "alice" }, "test-secret");
    let capturedContext: { sessionId: string; projectRoot: string; userId?: string } | null = null;

    registry.register({
      name: "surfaces.start",
      description: "Start a surface",
      tier: "standard",
      category: "surfaces",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          type: { type: "string" },
        },
        required: ["type"],
      },
      async execute(_input, context) {
        capturedContext = {
          sessionId: context.sessionId,
          projectRoot: context.projectRoot,
          userId: context.userId,
        };
        return { ok: true, message: "ok" };
      },
    });

    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      sessionService,
      config: {
        host: "127.0.0.1",
        port: 3000,
        jwtSecret: "test-secret",
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${token}`,
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "surfaces.start",
          arguments: { type: "filesystem" },
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(capturedContext).toEqual({
      sessionId: session.id,
      projectRoot: "/tmp/current-project",
      userId,
    });
  });

  it("passes the authenticated user's saved API keys into MCP tool context", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const sessionService = new SessionService(db);
    const registry = new ToolRegistry();
    const userId = "user-keys";
    sessionService.create({ userId, name: "Keys", projectPath: "/tmp/keys" });
    const token = await signAuthToken({ id: userId, username: "alice" }, "test-secret");
    let captured: Record<string, string> | undefined;
    registry.register({
      name: "surfaces.start", description: "Start a surface", tier: "standard", category: "surfaces", source: "builtin",
      parameters: { type: "object", properties: {} },
      async execute(_input, context) { captured = context.apiKeys; return { ok: true, message: "ok" }; },
    });
    const userService = { getSettings: (id: string) => ({ apiKeys: id === userId ? { JEV_API_KEY: "secret-key" } : {} }) } as unknown as UserService;
    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, { toolRegistry: registry, sessionService, userService, config: { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as any });

    const response = await app.inject({
      method: "POST", url: "/mcp",
      headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
      payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "surfaces.start", arguments: {} } },
    });
    expect(response.statusCode).toBe(200);
    expect(captured).toEqual({ JEV_API_KEY: "secret-key" });
  });

  it("uses the global last active session for unauthenticated local MCP tool calls", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const sessionService = new SessionService(db);
      const registry = new ToolRegistry();
      const session = sessionService.create({
        name: "Local MCP Session",
        projectPath: "/tmp/local-project",
      });
      let capturedContext: { sessionId: string; projectRoot: string; userId?: string } | null = null;

      registry.register({
        name: "memory.search",
        description: "Search memory",
        tier: "standard",
        category: "memory",
        source: "builtin",
        parameters: {
          type: "object",
          properties: {
            query: { type: "string" },
          },
          required: ["query"],
        },
        async execute(_input, context) {
          capturedContext = {
            sessionId: context.sessionId,
            projectRoot: context.projectRoot,
            userId: context.userId,
          };
          return { ok: true, message: "ok" };
        },
      });

      const app = Fastify();
      appsToClose.push(app);
      registerMcpRoutes(app, {
        toolRegistry: registry,
        sessionService,
        config: {
          host: "127.0.0.1",
          port: 3000,
          jwtSecret: "test-secret",
        } as any,
      });

      const response = await app.inject({
        method: "POST",
        url: "/mcp",
        headers: {
          "content-type": "application/json",
        },
        payload: {
          jsonrpc: "2.0",
          id: 1,
          method: "tools/call",
          params: {
            name: "memory.search",
            arguments: { query: "salary consulting" },
          },
        },
      });

      expect(response.statusCode).toBe(200);
      expect(capturedContext).toEqual({
        sessionId: session.id,
        projectRoot: "/tmp/local-project",
        userId: undefined,
      });
    } finally {
      sqlite.close();
    }
  });

  it("passes the authenticated user into MCP tool context when a session override is provided", async () => {
    const registry = new ToolRegistry();
    const token = await signAuthToken({ id: "user-456", username: "alice" }, "test-secret");
    let capturedContext: { sessionId: string; projectRoot: string; userId?: string } | null = null;

    registry.register({
      name: "surfaces.list",
      description: "List surfaces",
      tier: "standard",
      category: "surfaces",
      source: "builtin",
      parameters: { type: "object", properties: {} },
      async execute(_input, context) {
        capturedContext = {
          sessionId: context.sessionId,
          projectRoot: context.projectRoot,
          userId: context.userId,
        };
        return { ok: true, message: "ok" };
      },
    });

    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: {
        host: "127.0.0.1",
        port: 3000,
        jwtSecret: "test-secret",
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp?sessionId=query-session&projectRoot=%2Ftmp%2Fquery-project",
      headers: {
        "content-type": "application/json",
        authorization: `Bearer ${token}`,
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "surfaces.list",
          arguments: {},
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(capturedContext).toEqual({
      sessionId: "query-session",
      projectRoot: "/tmp/query-project",
      userId: "user-456",
    });
  });

  it("uses MCP URL query params as tool context overrides", async () => {
    const registry = new ToolRegistry();
    let capturedContext: {
      sessionId: string;
      projectRoot: string;
      userId?: string;
      providerId?: string;
      model?: string;
      runtimeMode?: string;
    } | null = null;

    registry.register({
      name: "surfaces.list",
      description: "List surfaces",
      tier: "standard",
      category: "surfaces",
      source: "builtin",
      parameters: { type: "object", properties: {} },
      async execute(_input, context) {
        capturedContext = {
          sessionId: context.sessionId,
          projectRoot: context.projectRoot,
          userId: context.userId,
          providerId: context.providerId,
          model: context.model,
          runtimeMode: context.runtimeMode,
        };
        return { ok: true, message: "ok" };
      },
    });

    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: {
        host: "127.0.0.1",
        port: 3000,
        jwtSecret: "test-secret",
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp?sessionId=query-session&projectRoot=%2Ftmp%2Fquery-project&providerId=codex&model=gpt-5-codex&runtimeMode=supervised",
      headers: {
        "content-type": "application/json",
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "surfaces.list",
          arguments: {},
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(capturedContext).toEqual({
      sessionId: "query-session",
      projectRoot: "/tmp/query-project",
      userId: undefined,
      providerId: "codex",
      model: "gpt-5-codex",
      runtimeMode: "supervised",
    });
  });

  it("uses MCP tool arguments as context overrides", async () => {
    const registry = new ToolRegistry();
    let capturedContext: {
      sessionId: string;
      projectRoot: string;
      providerId?: string;
      model?: string;
      runtimeMode?: string;
    } | null = null;

    registry.register({
      name: "memory.save",
      description: "Save memory",
      tier: "standard",
      category: "memory",
      source: "builtin",
      parameters: {
        type: "object",
        properties: {
          content: { type: "string" },
          sessionId: { type: "string" },
          projectRoot: { type: "string" },
          providerId: { type: "string" },
          model: { type: "string" },
          runtimeMode: { type: "string" },
        },
        required: ["content"],
      },
      async execute(_input, context) {
        capturedContext = {
          sessionId: context.sessionId,
          projectRoot: context.projectRoot,
          providerId: context.providerId,
          model: context.model,
          runtimeMode: context.runtimeMode,
        };
        return { ok: true, message: "ok" };
      },
    });

    const app = Fastify();
    appsToClose.push(app);
    registerMcpRoutes(app, {
      toolRegistry: registry,
      config: {
        host: "127.0.0.1",
        port: 3000,
        jwtSecret: "test-secret",
      } as any,
    });

    const response = await app.inject({
      method: "POST",
      url: "/mcp",
      headers: {
        "content-type": "application/json",
      },
      payload: {
        jsonrpc: "2.0",
        id: 1,
        method: "tools/call",
        params: {
          name: "memory.save",
          arguments: {
            content: "remember this",
            sessionId: "argument-session",
            projectRoot: "/tmp/argument-project",
            providerId: "codex",
            model: "gpt-5-codex",
            runtimeMode: "supervised",
          },
        },
      },
    });

    expect(response.statusCode).toBe(200);
    expect(capturedContext).toEqual({
      sessionId: "argument-session",
      projectRoot: "/tmp/argument-project",
      providerId: "codex",
      model: "gpt-5-codex",
      runtimeMode: "supervised",
    });
  });

  it("infers provider, model, and runtime mode from the referenced session state", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const sessionService = new SessionService(db);
      const userService = new UserService(db);
      const sessionState = new SessionStateService(db);
      const user = userService.createUser("codex-owner", "password123");
      // Account-level default is a decoy: autonomous/MCP turns must never
      // inherit it — only the selection the user recorded on this chat counts.
      userService.updateSettings(user.id, { chatProvider: "openrouter" });
      const session = sessionService.create({
        userId: user.id,
        name: "Codex Session",
        projectPath: "/tmp/current-project",
      });
      sessionState.set(session.id, {
        "chat.provider": "codex",
        "chat.providerRuntimeMode": "supervised",
        "chat.cliModels": { codex: "gpt-5-codex", openrouter: "anthropic/claude-sonnet-4" },
      });

      const registry = new ToolRegistry();
      let capturedContext: {
        sessionId: string;
        projectRoot: string;
        userId?: string;
        providerId?: string;
        model?: string;
        runtimeMode?: string;
      } | null = null;

      registry.register({
        name: "surfaces.list",
        description: "List surfaces",
        tier: "standard",
        category: "surfaces",
        source: "builtin",
        parameters: { type: "object", properties: {} },
        async execute(_input, context) {
          capturedContext = {
            sessionId: context.sessionId,
            projectRoot: context.projectRoot,
            userId: context.userId,
            providerId: context.providerId,
            model: context.model,
            runtimeMode: context.runtimeMode,
          };
          return { ok: true, message: "ok" };
        },
      });

      const app = Fastify();
      appsToClose.push(app);
      registerMcpRoutes(app, {
        toolRegistry: registry,
        sessionService,
        userService,
        sessionState,
        config: {
          host: "127.0.0.1",
          port: 3000,
          jwtSecret: "test-secret",
        } as any,
      });

      const response = await app.inject({
        method: "POST",
        url: `/mcp?sessionId=${encodeURIComponent(session.id)}`,
        headers: {
          "content-type": "application/json",
        },
        payload: {
          jsonrpc: "2.0",
          id: 1,
          method: "tools/call",
          params: {
            name: "surfaces.list",
            arguments: {},
          },
        },
      });

      expect(response.statusCode).toBe(200);
      expect(capturedContext).toEqual({
        sessionId: session.id,
        projectRoot: "/tmp/current-project",
        userId: user.id,
        providerId: "codex",
        model: "gpt-5-codex",
        runtimeMode: "supervised",
      });
    } finally {
      sqlite.close();
    }
  });

  it("uses the same discovery and guarded tool calls for Chats and Threads", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const app = Fastify();
    try {
      const sessionService = new SessionService(db);
      const threadService = new ThreadService(db);
      const userService = new UserService(db);
      const user = userService.createUser("tool-parity-owner", "password123");
      const projectRoot = "/project/tool-parity";
      const chat = sessionService.create({ userId: user.id, name: "Tool discovery", projectPath: projectRoot });
      const thread = threadService.create({ userId: user.id, title: "Tool discovery", providerId: "codex", workingDirectory: projectRoot });
      const registry = new ToolRegistry();
      const available = "mcp.fixture.lookup_samples";
      const disabled = "mcp.fixture.lookup_archived_samples";
      userService.updateSettings(user.id, { disabledTools: [disabled] });
      registry.register(createToolsListTool(registry));
      registry.register(createToolsSearchTool(registry));
      registry.register(codeModeTool);
      const lookup = vi.fn(async (_input: unknown, _context: ToolContext) => ({ ok: true, message: "Lookup complete" }));
      for (const name of [available, disabled]) {
        registry.register({ name, description: "Look up fixture samples", source: "mcp", tier: "external",
          parameters: { type: "object", properties: {} }, execute: lookup });
      }
      const config = { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig;
      const executor = vi.fn((name: string, input: unknown, context: ToolContext) => registry.get(name)!.execute(input, context));
      registerMcpRoutes(app, { toolRegistry: registry, sessionService, threadService, userService, config, toolExecutor: executor });
      const providers = new ProviderRegistry();

      for (const session of [chat, thread]) {
        const [core, deferred] = providers.buildJaitMcpServerRefs(config, undefined, { sessionId: session.id, projectRoot });
        const call = async (server: typeof core, name: string, args: Record<string, unknown> = {}) => {
          const url = new URL(server.url);
          const response = await app.inject({ method: "POST", url: url.pathname + url.search,
            payload: { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name, arguments: args } } });
          return response.json().result as { isError: boolean; content: Array<{ text: string }> };
        };

        const search = await call(core, "tools_search", { query: "lookup samples" });
        expect(search.isError).toBe(false);
        expect(search.content[0]?.text).toContain('"mcp":{"server":"jait","name":"mcp_fixture_lookup_samples"}');
        expect(search.content[0]?.text).not.toContain(disabled);
        const list = await call(core, "tools_list");
        expect(list.content[0]?.text).toContain(available);
        expect(list.content[0]?.text).not.toContain(disabled);

        executor.mockClear();
        expect((await call(deferred, "mcp_fixture_lookup_samples")).isError).toBe(false);
        expect((await call(deferred, "tools_execute", { code: `return await call('${available}')` })).isError).toBe(false);
        for (const name of [available, "mcp_fixture_lookup_samples"]) {
          expect((await call(core, "tools_execute", { code: `return await call('${name}')` })).isError).toBe(false);
        }
        expect((await call(deferred, "mcp_fixture_lookup_archived_samples")).isError).toBe(true);
        for (const server of [core, deferred]) {
          expect((await call(server, "tools_execute", { code: `return await call('${disabled}')` })).isError).toBe(true);
        }
        expect(executor).toHaveBeenCalledTimes(4);
        for (const [name, input, context] of executor.mock.calls) {
          expect(name).toBe(available);
          expect(input).toEqual({});
          expect(context).toMatchObject({ sessionId: session.id, userId: user.id, projectRoot, requestedBy: "mcp-client" });
          expect(context.threadId).toBe(session.id === thread.id ? thread.id : undefined);
        }
      }
    } finally {
      await app.close();
      sqlite.close();
    }
  });

  it.each(["/mcp", "/mcp/sse"])("resolves a worker's owner and execution context through %s", async (endpoint) => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const sessionService = new SessionService(db);
      const threadService = new ThreadService(db);
      // The most recent chat belongs to someone else; worker calls must keep
      // their own durable identity rather than adopting global chat defaults.
      sessionService.create({ userId: "other-user", name: "Unrelated chat" });
      const thread = threadService.create({
        userId: "worker-owner",
        personaAgentId: "developer",
        title: "Worker preflight",
        providerId: "codex",
        model: "gpt-5.5",
        workingDirectory: "/project/worker",
      });
      let capturedContext: ToolContext | undefined;
      const registry = new ToolRegistry();
      registry.register({
        name: "agent.github",
        description: "Inspect worker identity",
        parameters: { type: "object", properties: {} },
        async execute(_input, context) {
          capturedContext = context;
          return context.userId
            ? { ok: true, message: "Authenticated worker" }
            : { ok: false, message: "Authenticated user required." };
        },
      });
      registry.register(createTeamChatTool(new TeamChatService(db, sessionService, threadService), sessionService));
      const app = Fastify();
      appsToClose.push(app);
      registerMcpRoutes(app, {
        toolRegistry: registry, sessionService, threadService,
        config: { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig,
      });
      const response = await app.inject({
        method: "POST",
        url: `${endpoint}?sessionId=${thread.id}`,
        payload: {
          jsonrpc: "2.0", id: 1, method: "tools/call",
          params: { name: "agent_github", arguments: {} },
        },
      });
      expect(response.json().result).toMatchObject({ isError: false });
      expect(capturedContext).toMatchObject({
        sessionId: thread.id,
        threadId: thread.id,
        userId: "worker-owner",
        projectRoot: "/project/worker",
        providerId: "codex",
        model: "gpt-5.5",
        runtimeMode: undefined,
      });
      const teamResponse = await app.inject({
        method: "POST",
        url: `${endpoint}?sessionId=${thread.id}`,
        payload: {
          jsonrpc: "2.0", id: 2, method: "tools/call",
          params: { name: "team_chat", arguments: { action: "list" } },
        },
      });
      expect(teamResponse.json().result).toMatchObject({
        isError: false,
        content: [{ text: expect.stringContaining("Persistent team rooms.") }],
      });

      const token = await signAuthToken({ id: "other-user", username: "other" }, "test-secret");
      await app.inject({
        method: "POST",
        url: `${endpoint}?sessionId=${thread.id}`,
        headers: { authorization: `Bearer ${token}` },
        payload: {
          jsonrpc: "2.0", id: 3, method: "tools/call",
          params: { name: "agent_github", arguments: {} },
        },
      });
      expect(capturedContext?.userId).toBe("other-user");
      expect(capturedContext?.threadId).toBeUndefined();
      expect(capturedContext?.providerId).toBeUndefined();
      expect(capturedContext?.projectRoot).not.toBe("/project/worker");
    } finally {
      sqlite.close();
    }
  });

  it("persists and broadcasts todo_list updates for MCP todo calls", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const sessionService = new SessionService(db);
      const sessionState = new SessionStateService(db);
      const userService = new UserService(db);
      const user = userService.createUser("mcp-todo-user", "password123");
      const session = sessionService.create({
        userId: user.id,
        name: "MCP Todo Session",
        projectPath: "/tmp/mcp-project",
      });

      const registry = new ToolRegistry();
      registry.register(createTodoTool());

      const wsEvents: Array<{ type: string; sessionId: string; payload?: unknown }> = [];
      const app = Fastify();
      appsToClose.push(app);
      registerMcpRoutes(app, {
        toolRegistry: registry,
        sessionService,
        userService,
        sessionState,
        ws: {
          broadcast(sessionId, event) {
            wsEvents.push({
              type: event.type,
              sessionId,
              payload: "payload" in event ? event.payload : undefined,
            });
          },
          broadcastAll() {},
        } as any,
        config: {
          host: "127.0.0.1",
          port: 3000,
          jwtSecret: "test-secret",
        } as any,
      });

      const response = await app.inject({
        method: "POST",
        url: `/mcp?sessionId=${encodeURIComponent(session.id)}`,
        headers: {
          "content-type": "application/json",
        },
        payload: {
          jsonrpc: "2.0",
          id: 1,
          method: "tools/call",
          params: {
            name: "todo",
            arguments: {
              todoList: [
                { id: 1, title: "Trace MCP sync", status: "in-progress" },
                { id: 2, title: "Verify todo render", status: "not-started" },
              ],
            },
          },
        },
      });

      expect(response.statusCode).toBe(200);
      expect(sessionState.get(session.id, ["todo_list"])).toEqual({
        todo_list: [
          { id: 1, title: "Trace MCP sync", status: "in-progress" },
          { id: 2, title: "Verify todo render", status: "not-started" },
        ],
      });
      expect(wsEvents).toEqual([
        {
          type: "ui.state-sync",
          sessionId: session.id,
          payload: {
            key: "todo_list",
            value: [
              { id: 1, title: "Trace MCP sync", status: "in-progress" },
              { id: 2, title: "Verify todo render", status: "not-started" },
            ],
          },
        },
      ]);
    } finally {
      sqlite.close();
    }
  });

  it("prefers live session runtimeMode over stale MCP URL query params mid-turn", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    const consentManager = new ConsentManager({ defaultTimeoutMs: 2000 });
    try {
      const sessionService = new SessionService(db);
      const userService = new UserService(db);
      const sessionState = new SessionStateService(db);
      const user = userService.createUser("mode-switcher", "password123");
      const session = sessionService.create({
        userId: user.id,
        name: "Codex Mail Chat",
        projectPath: "/tmp/mail-project",
      });
      sessionState.set(session.id, { "chat.providerRuntimeMode": "supervised" });

      const registry = new ToolRegistry();
      registry.register({
        name: "email_read",
        description: "Read email",
        tier: "standard",
        category: "channels",
        source: "builtin",
        parameters: { type: "object", properties: { id: { type: "string" } } },
        async execute(_input, context) {
          return { ok: true, message: `read:${context.runtimeMode}` };
        },
      });

      const executor = new ConsentAwareExecutor({
        toolRegistry: registry,
        consentManager,
        trustEngine: new TrustEngine(),
        permissions: getProfile("coding"),
        sessionApprovals: new Set(),
      });

      const app = Fastify();
      appsToClose.push(app);
      registerMcpRoutes(app, {
        toolRegistry: registry,
        toolExecutor: (name, input, context) => executor.execute(name, input, context),
        sessionService,
        userService,
        sessionState,
        config: {
          host: "127.0.0.1",
          port: 3000,
          jwtSecret: "test-secret",
        } as AppConfig,
      });

      const callMail = (urlRuntimeMode: "supervised" | "full-access", id: number) =>
        app.inject({
          method: "POST",
          url: `/mcp?sessionId=${encodeURIComponent(session.id)}&runtimeMode=${urlRuntimeMode}`,
          headers: { "content-type": "application/json" },
          payload: {
            jsonrpc: "2.0",
            id,
            method: "tools/call",
            params: { name: "email_read", arguments: { id: `msg-${id}` } },
          },
        });

      // Turn starts in supervised mode: first call prompts for consent.
      const firstCall = callMail("supervised", 1);
      const firstPrompt = await vi.waitFor(() => {
        const pending = consentManager.listPending(session.id)[0];
        expect(pending).toBeDefined();
        return pending!;
      });

      // User switches to Full access mid-turn before resolving the prompt.
      sessionState.set(session.id, { "chat.providerRuntimeMode": "full-access" });
      consentManager.approve(firstPrompt.id);
      expect((await firstCall).json().result).toMatchObject({ isError: false });

      // Next tool call on the SAME stale ?runtimeMode=supervised URL auto-executes without prompting.
      const secondResponse = await callMail("supervised", 2);
      expect(secondResponse.json().result).toMatchObject({
        isError: false,
        content: [{ text: expect.stringContaining("read:full-access") }],
      });
      expect(consentManager.pendingCount).toBe(0);

      // Switching back to Supervised immediately re-enables prompts even on a stale ?runtimeMode=full-access URL.
      sessionState.set(session.id, { "chat.providerRuntimeMode": "supervised" });
      const thirdCall = callMail("full-access", 3);
      const thirdPrompt = await vi.waitFor(() => {
        const pending = consentManager.listPending(session.id)[0];
        expect(pending).toBeDefined();
        return pending!;
      });
      consentManager.reject(thirdPrompt.id);
      expect((await thirdCall).json().result).toMatchObject({ isError: true });
    } finally {
      consentManager.cancelAll();
      sqlite.close();
    }
  });

  it("hides loop tools and profile-disallowed tools from MCP tools/list and tools/call for threads and saved agents", async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    try {
      const sessionService = new SessionService(db);
      const threadService = new ThreadService(db);
      const userService = new UserService(db);
      const user = userService.createUser("mcp-agent-owner", "password123");

      threadService.savePersonaAgent(user.id, {
        id: "scoped-agent",
        name: "Scoped Agent",
        persona: "Read only",
        avatar: "Scoped",
        providerId: "jait",
        model: null,
        repositoryIds: [],
        skillIds: [],
        allowedTools: ["file.read"],
        paused: false,
        schedule: { kind: "adaptive", rules: "" },
        notificationChannels: [],
        notificationEvents: [],
      });

      const humanChat = sessionService.create({ userId: user.id, name: "Human chat" });
      const directAgentChat = sessionService.create({
        userId: user.id,
        name: "Chat with Scoped Agent",
        metadata: { chatPersonaAgentId: "scoped-agent" },
      });
      const agentThread = threadService.create({
        userId: user.id,
        personaAgentId: "scoped-agent",
        title: "Scoped thread",
        providerId: "codex",
        workingDirectory: "/project",
      });
      const unrestrictedThread = threadService.create({
        userId: user.id,
        title: "General thread",
        providerId: "codex",
        workingDirectory: "/project",
      });

      let seenPersonaId: string | undefined;
      const registry = new ToolRegistry();
      for (const name of ["loop.status", "loop.goal", "file.read", "file.write", "team.chat"]) {
        registry.register({
          name,
          description: `Test ${name}`,
          parameters: { type: "object", properties: {} },
          async execute(_input, context) {
            seenPersonaId = context.personaAgentId;
            return { ok: true, message: `ok:${name}` };
          },
        });
      }

      const app = Fastify();
      appsToClose.push(app);
      registerMcpRoutes(app, {
        toolRegistry: registry,
        sessionService,
        threadService,
        userService,
        config: { host: "127.0.0.1", port: 3000, jwtSecret: "test-secret" } as AppConfig,
      });

      const listTools = async (sessionId: string) => {
        const res = await app.inject({
          method: "POST",
          url: `/mcp?sessionId=${encodeURIComponent(sessionId)}`,
          payload: { jsonrpc: "2.0", id: 1, method: "tools/list" },
        });
        return (res.json().result.tools as Array<{ name: string }>).map((tool) => tool.name);
      };

      // Ordinary human chat still sees loop tools and all registered tools.
      expect(await listTools(humanChat.id)).toEqual(expect.arrayContaining(["loop_status", "loop_goal", "file_read", "file_write"]));

      // Unrestricted thread hides loop tools but keeps regular tools.
      const unrestrictedNames = await listTools(unrestrictedThread.id);
      expect(unrestrictedNames).not.toContain("loop_status");
      expect(unrestrictedNames).not.toContain("loop_goal");
      expect(unrestrictedNames).toEqual(expect.arrayContaining(["file_read", "file_write"]));

      // Direct persona chat and persona thread hide both loop tools and tools outside allowedTools.
      for (const sid of [directAgentChat.id, agentThread.id]) {
        const names = await listTools(sid);
        expect(names).not.toContain("loop_status");
        expect(names).not.toContain("file_write");
        expect(names).toEqual(expect.arrayContaining(["file_read", "team_chat"]));
      }

      // Calling a disallowed tool on the scoped thread fails cleanly.
      const denied = await app.inject({
        method: "POST",
        url: `/mcp?sessionId=${encodeURIComponent(agentThread.id)}`,
        payload: { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name: "file_write", arguments: {} } },
      });
      expect(denied.json().result).toMatchObject({
        isError: true,
        content: [{ text: expect.stringContaining("does not allow tool file.write") }],
      });

      // Calling an allowed tool stamps personaAgentId onto ToolContext.
      const allowed = await app.inject({
        method: "POST",
        url: `/mcp?sessionId=${encodeURIComponent(agentThread.id)}`,
        payload: { jsonrpc: "2.0", id: 3, method: "tools/call", params: { name: "file_read", arguments: {} } },
      });
      expect(allowed.json().result).toMatchObject({ isError: false });
      expect(seenPersonaId).toBe("scoped-agent");
    } finally {
      sqlite.close();
    }
  });
});
