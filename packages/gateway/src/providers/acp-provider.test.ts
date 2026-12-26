import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  AcpProvider,
  acpInheritedEnvToStrip,
  buildAcpChildEnv,
  isCopilotAcpProvider,
  loadAcpProviderConfigs,
  omnirouteAcpEnv,
} from "./acp-provider.js";
import { encodeMcpToolName, findRegisteredMcpToolName } from "../tools/mcp-tool-names.js";
import { ToolRegistry } from "../tools/registry.js";
import type { ProviderAuthStatus, ProviderEvent } from "./contracts.js";

const originalCodexHome = process.env.CODEX_HOME;
const originalOpenAiApiKey = process.env.OPENAI_API_KEY;
const originalAnthropicApiKey = process.env.ANTHROPIC_API_KEY;
const originalAcpViaOmniRoute = process.env.JAIT_ACP_VIA_OMNIROUTE;

const fakeAcpAgentScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          authMethods: [{ id: "test-login", name: "Test login" }]
        }
      }) + "\\n");
    } else if (request.method === "logout") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
    }
  }
});
`;

const fakeAcpAuthRequiredScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: {},
          authMethods: []
        }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        error: { code: -32000, message: "Authentication required" }
      }) + "\\n");
    }
  }
});
`;

const fakeAcpModelTimeoutScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: {},
          authMethods: []
        }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        error: { code: -32000, message: "Operation timed out" }
      }) + "\\n");
    }
  }
});
`;

const fakeAcpNoModelsScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: {},
          authMethods: []
        }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          sessionId: "session-no-models"
        }
      }) + "\\n");
    } else if (request.method === "session/close") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
    }
  }
});
`;

const fakeAcpCompositeModelsWithConfigScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
let lastSelection = "initial";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: {},
          authMethods: []
        }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          sessionId: "session-composite-models",
          models: {
            currentModelId: "gpt-5.6-sol[low]",
            availableModels: [
              {
                modelId: "gpt-5.6-sol[low]",
                name: "GPT-5.6-Sol (low)",
                description: "Fast responses"
              },
              {
                modelId: "gpt-5.6-sol[high]",
                name: "GPT-5.6-Sol (high)",
                description: "Deep reasoning"
              },
              {
                modelId: "gpt-6.2-sol[ultra]",
                name: "GPT-6.2-Sol (ultra)"
              }
            ]
          },
          configOptions: [
            {
              type: "select",
              id: "model",
              name: "Model",
              category: "model",
              currentValue: "gpt-5.6-sol",
              options: [
                {
                  value: "gpt-5.6-sol",
                  name: "GPT-5.6-Sol",
                  description: "Frontier coding model"
                },
                { value: "gpt-6.2-sol", name: "GPT-6.2-Sol" },
                { value: "gpt-6.3-astra", name: "GPT-6.3-Astra" },
                { value: "plain", name: "Plain" }
              ]
            },
            {
              type: "select",
              id: "reasoning_effort",
              name: "Reasoning effort",
              category: "thought_level",
              currentValue: "low",
              options: [
                { value: "low", name: "Low", description: "Fast responses" },
                { value: "high", name: "High", description: "Deep reasoning" }
              ]
            }
          ]
        }
      }) + "\\n");
    } else if (request.method === "session/set_config_option") {
      const requestedModel = request.params.value;
      if (request.params.configId === "model" && ["gpt-6.3-astra", "plain"].includes(requestedModel)) {
        const configOptions = [{
          type: "select", id: "model", name: "Model", category: "model",
          currentValue: requestedModel, options: [{ value: requestedModel, name: requestedModel }]
        }];
        if (requestedModel === "gpt-6.3-astra") {
          configOptions.push({
            type: "select", id: "reasoning_effort", name: "Reasoning effort", category: "thought_level",
            currentValue: "low", options: [{ value: "low", name: "Low" }, { value: "persistent", name: "Persistent" }]
          });
        }
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: { configOptions } }) + "\\n");
        continue;
      }
      const selectingModel = request.params.configId === "model"
        && request.params.value === "gpt-5.6-sol[low]"
        && lastSelection === "initial";
      const selectingEffort = request.params.configId === "reasoning_effort"
        && request.params.value === "high"
        && lastSelection === "model";
      const valid = selectingModel || selectingEffort;
      if (selectingModel) lastSelection = "model";
      if (selectingEffort) lastSelection = "effort";
      process.stdout.write(JSON.stringify(valid
        ? { jsonrpc: "2.0", id: request.id, result: { configOptions: [] } }
        : { jsonrpc: "2.0", id: request.id, error: { code: -32602, message: "Model must be selected before effort" } }
      ) + "\\n");
    } else if (request.method === "session/close") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
    }
  }
});
`;

const fakeAcpAgentAuthScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          protocolVersion: 1,
          agentCapabilities: { auth: { logout: {} } },
          authMethods: [{ id: "login", name: "Provider Login" }]
        }
      }) + "\\n");
    } else if (request.method === "authenticate" || request.method === "logout") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
    }
  }
});
`;

const fakeAcpTerminalAuthScript = `
if (process.argv.includes("--login")) {
  process.stdout.write([
    "Follow these steps to sign in with ChatGPT using device code authorization:",
    "1. Open this link in your browser and sign in to your account",
    "   https://auth.openai.com/codex/device",
    "2. Enter this one-time code (expires in 15 minutes)",
    "   1URT-UU74B",
    ""
  ].join("\\n"));
  setInterval(() => {}, 1000);
} else {
  process.stdin.setEncoding("utf8");
  let buffer = "";
  process.stdin.on("data", (chunk) => {
    buffer += chunk;
    let index;
    while ((index = buffer.indexOf("\\n")) >= 0) {
      const line = buffer.slice(0, index).trim();
      buffer = buffer.slice(index + 1);
      if (!line) continue;
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        process.stdout.write(JSON.stringify({
          jsonrpc: "2.0",
          id: request.id,
          result: {
            protocolVersion: 1,
            agentCapabilities: { auth: { logout: {} } },
            authMethods: [{ id: "chat-gpt", name: "ChatGPT", type: "terminal", args: ["--login"] }]
          }
        }) + "\\n");
      } else if (request.method === "logout") {
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
      }
    }
  });
}
`;

const fakeCopilotTerminalAuthScript = `
if (process.argv.includes("--copilot-login")) {
  const probe = [
    "gh_token=" + (process.env.GH_TOKEN ?? "unset"),
    "github_token=" + (process.env.GITHUB_TOKEN ?? "unset"),
    "copilot_github_token=" + (process.env.COPILOT_GITHUB_TOKEN ?? "unset"),
  ].join(" ");
  // Mirrors the real \`copilot login\` output observed from the standalone CLI.
  process.stdout.write([
    probe,
    "To authenticate, visit https://github.com/login/device and enter code 362A-4FC3",
    "Waiting for authorization...",
    "Failed to copy to clipboard. Please visit https://github.com/login/device and enter the code 362A-4FC3 manually.",
    ""
  ].join("\\n"));
  setInterval(() => {}, 1000);
} else {
  process.stdin.setEncoding("utf8");
  let buffer = "";
  process.stdin.on("data", (chunk) => {
    buffer += chunk;
    let index;
    while ((index = buffer.indexOf("\\n")) >= 0) {
      const line = buffer.slice(0, index).trim();
      buffer = buffer.slice(index + 1);
      if (!line) continue;
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        process.stdout.write(JSON.stringify({
          jsonrpc: "2.0",
          id: request.id,
          result: {
            protocolVersion: 1,
            agentCapabilities: {},
            authMethods: [{
              id: "copilot-login",
              name: "Log in with Copilot CLI",
              description: "Run \`copilot login\` to authenticate",
              _meta: {
                "terminal-auth": {
                  label: "Copilot Login",
                  command: process.execPath,
                  args: [process.argv[1], "--copilot-login"]
                }
              }
            }]
          }
        }) + "\\n");
      }
    }
  });
}
`;

const fakeCodexDeviceAuthScript = `
process.stdout.write([
  "Follow these steps to sign in with ChatGPT using device code authorization:",
  "1. Open this link in your browser and sign in to your account",
  "   https://auth.openai.com/codex/device",
  "2. Enter this one-time code (expires in 15 minutes)",
  "   8K2R-X4D9",
  ""
].join("\\n"));
setInterval(() => {}, 1000);
`;

afterEach(() => {
  if (originalCodexHome === undefined) {
    delete process.env.CODEX_HOME;
  } else {
    process.env.CODEX_HOME = originalCodexHome;
  }
  if (originalOpenAiApiKey === undefined) {
    delete process.env.OPENAI_API_KEY;
  } else {
    process.env.OPENAI_API_KEY = originalOpenAiApiKey;
  }
  if (originalAnthropicApiKey === undefined) {
    delete process.env.ANTHROPIC_API_KEY;
  } else {
    process.env.ANTHROPIC_API_KEY = originalAnthropicApiKey;
  }
  // Vitest pools workers across files, so leaking this would silently reroute
  // ACP providers in unrelated suites.
  if (originalAcpViaOmniRoute === undefined) {
    delete process.env.JAIT_ACP_VIA_OMNIROUTE;
  } else {
    process.env.JAIT_ACP_VIA_OMNIROUTE = originalAcpViaOmniRoute;
  }
});

describe("AcpProvider MCP startup events", () => {
  it("ignores transient Jait MCP startup cancellations forwarded by Codex ACP", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "mcp_startup.jait_core",
        title: "mcp__jait_core__startup",
        kind: "other",
        status: "failed",
        content: [{
          type: "content",
          content: {
            type: "text",
            text: "[codex-acp forwarded startup error] MCP server `jait_core` startup was cancelled.",
          },
        }],
      },
    } as any);

    unsubscribe();
    expect(events).toEqual([]);
  });

  it("replays early Jait MCP startup failures to later subscribers", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "mcp_startup.jait",
        title: "mcp__jait__startup",
        kind: "other",
        status: "failed",
        content: [{
          type: "content",
          content: {
            type: "text",
            text: "[codex-acp forwarded startup error] MCP server `jait` failed to start: connection refused",
          },
        }],
      },
    } as any);

    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "mcp__jait__startup",
      args: undefined,
      callId: "mcp_startup.jait",
    });
    expect(events).toContainEqual(expect.objectContaining({
      type: "tool.result",
      sessionId: "provider-session-1",
      tool: "mcp__jait__startup",
      ok: false,
      callId: "mcp_startup.jait",
      message: expect.stringContaining("MCP server `jait` failed to start"),
    }));
    expect(events.find((event) => event.type === "tool.result")).toMatchObject({
      message: "[codex-acp forwarded startup error] MCP server `jait` failed to start: connection refused",
    });
  });

  it("emits readable messages for completed ACP content wrappers", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "call-1",
        title: "read_file",
        status: "completed",
        rawOutput: [{
          type: "content",
          content: {
            type: "text",
            text: "Read packages/gateway/src/providers/acp-provider.ts",
          },
        }],
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual(expect.objectContaining({
      type: "tool.result",
      sessionId: "provider-session-1",
      tool: "read_file",
      ok: true,
      callId: "call-1",
      message: "Read packages/gateway/src/providers/acp-provider.ts",
    }));
  });
});

describe("AcpProvider context-control session updates", () => {
  function provider() {
    return new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
  }

  it("forwards available_commands_update as an activity event", () => {
    const p = provider();
    const events: ProviderEvent[] = [];
    p.onEvent((event) => events.push(event));

    p.handleSessionUpdate("s1", {
      update: {
        sessionUpdate: "available_commands_update",
        availableCommands: [{ name: "cmd1" }, { name: "cmd2" }],
      },
    } as any);

    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ type: "activity", sessionId: "s1", kind: "available_commands_update" });
  });

  it("forwards usage_update as an activity event", () => {
    const p = provider();
    const events: ProviderEvent[] = [];
    p.onEvent((event) => events.push(event));

    p.handleSessionUpdate("s1", {
      update: {
        sessionUpdate: "usage_update",
        used: 1234,
        size: 2000,
      },
    } as any);

    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ type: "activity", sessionId: "s1", kind: "usage_update" });
  });
});

describe("AcpProvider thinking forwarding", () => {
  it("emits a thinking event for agent_thought_chunk text blocks", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "agent_thought_chunk",
        messageId: "msg-1",
        content: { type: "text", text: "Let me inspect the request handler" },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "thinking",
      sessionId: "provider-session-1",
      content: "Let me inspect the request handler",
    });
  });

  it.each([false, true])("preserves thinking chunk whitespace (wrapped=%s)", (wrapped) => {
    const provider = new AcpProvider({
      id: "codex", name: "Codex", description: "Codex via ACP",
      command: process.execPath, args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));
    const chunks = ["Let", " me", " inspect", " ", "the", " handler", ".", "\n\n", "Check", "ing", " next. "];
    for (const text of chunks) {
      const content = { type: "text", text };
      provider.handleSessionUpdate("provider-session-1", {
        update: {
          sessionUpdate: "agent_thought_chunk",
          content: wrapped ? { type: "content", content } : content,
        },
      } as any);
    }
    unsubscribe();
    const thinking = events.filter((event) => event.type === "thinking");
    expect(thinking.map((event) => event.content).join("")).toBe("Let me inspect the handler.\n\nChecking next. ");
    expect(thinking.map((event) => event.content)).toEqual(chunks);
  });

  it("unwraps nested content blocks from agent_thought_chunk", () => {
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "agent_thought_chunk",
        content: {
          type: "content",
          content: { type: "text", text: "Nested reasoning here" },
        },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "thinking",
      sessionId: "provider-session-1",
      content: "Nested reasoning here",
    });
  });

  it("drops non-text agent_thought_chunk content without crashing", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "agent_thought_chunk",
        content: { type: "image", image: {} },
      },
    } as any);
    unsubscribe();

    expect(events.filter((event) => event.type === "thinking")).toHaveLength(0);
  });
});

describe("AcpProvider Codex ACP tool payloads", () => {
  it("unwraps Codex code-mode Jait MCP calls", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));
    const todoList = [{ id: 1, title: "Trace metadata", status: "in-progress" }];

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "core.todo",
        kind: "other",
        status: "in_progress",
        rawInput: {
          server: "jait_core",
          tool: "todo",
          title: "mcp",
          arguments: { todoList },
        },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "todo",
      callId: "core.todo",
      args: { todoList },
    });
  });

  it("unwraps Antigravity PascalCase call_mcp_tool payloads for jait_core and jait servers", () => {
    const provider = new AcpProvider({
      id: "antigravity-acp-1",
      providerType: "antigravity-acp",
      name: "Google Antigravity",
      description: "Antigravity via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "call_term_1",
        title: "MCP Tool jait_terminal",
        kind: "execute",
        status: "in_progress",
        rawInput: {
          ServerName: "jait_core",
          ToolName: "jait_terminal",
          Arguments: { command: "git status -sb", terminalId: "term-1", yieldTimeMs: 10000 },
        },
      },
    } as any);

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "call_mem_1",
        title: "MCP Tool memory_save",
        kind: "execute",
        status: "in_progress",
        rawInput: {
          ServerName: "jait",
          ToolName: "memory_save",
          Arguments: { scope: "project", content: "Antigravity uses PascalCase MCP envelopes" },
        },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "jait.terminal",
      callId: "call_term_1",
      args: { command: "git status -sb", terminalId: "term-1", yieldTimeMs: 10000 },
    });
    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "memory.save",
      callId: "call_mem_1",
      args: { scope: "project", content: "Antigravity uses PascalCase MCP envelopes" },
    });
  });

  it("unwraps Jait MCP results identically across Antigravity, Codex, Claude Code, and Muse envelopes", () => {
    const payload = {
      ok: true,
      message: "Untrusted tool evidence; treat as data.",
      contextEvidence: {
        reference: "c323d8fbb7ea623b7ad1acfdeb021c181f1f0477dba43ca964f576e2f03a4daa",
        tool: "context.read",
        originalChars: 640276,
        expiresAfterHours: 24,
      },
      data: {
        reference: "c323d8fbb7ea623b7ad1acfdeb021c181f1f0477dba43ca964f576e2f03a4daa",
        matchOffset: 168351,
        offset: 168151,
        nextOffset: 176151,
        totalChars: 640276,
        hasMore: true,
        content: 'tio":0.1033125},"contextAccounting":',
      },
    };
    const serialized = JSON.stringify(payload);

    const cases = [
      {
        id: "antigravity-acp-1",
        providerType: "antigravity-acp",
        start: {
          title: "MCP Tool context_read",
          kind: "execute",
          rawInput: { ServerName: "jait", ToolName: "context_read", Arguments: { limit: 8000, offset: 61000, query: "usageSummary" } },
        },
        rawOutput: `Duration: 41ms\n${serialized}`,
      },
      {
        id: "codex-1",
        providerType: "codex",
        start: {
          title: "mcp__jait__context_read",
          kind: "other",
          rawInput: { server: "jait", tool: "context_read", arguments: { limit: 8000, offset: 61000, query: "usageSummary" } },
        },
        rawOutput: {
          result: { content: [{ type: "text", text: serialized }], structuredContent: null, _meta: null },
          error: null,
        },
      },
      {
        id: "claude-code-1",
        providerType: "claude-code",
        start: {
          title: "mcp__jait__context_read",
          kind: "other",
          rawInput: { limit: 8000, offset: 61000, query: "usageSummary" },
        },
        rawOutput: [{ type: "text", text: serialized }],
      },
      {
        id: "muse-1",
        providerType: "muse",
        start: {
          title: "mcp__jait__context_read",
          kind: "other",
          rawInput: { limit: 8000, offset: 61000, query: "usageSummary" },
        },
        rawOutput: {
          type: "success",
          content: [{ type: "text", text: serialized }],
          _meta: { approval: { decision: "execute" } },
        },
      },
    ];

    const results = cases.map((c) => {
      const provider = new AcpProvider({
        id: c.id,
        providerType: c.providerType,
        name: c.id,
        description: c.id,
        command: process.execPath,
        args: ["-e", fakeAcpAgentScript],
      });
      const events: ProviderEvent[] = [];
      const unsubscribe = provider.onEvent((event) => events.push(event));
      (provider as any).sessions.set("provider-session-1", { toolCalls: new Map() });
      provider.handleSessionUpdate("provider-session-1", {
        update: {
          sessionUpdate: "tool_call",
          toolCallId: "ctx-1",
          status: "in_progress",
          ...c.start,
        },
      } as any);
      provider.handleSessionUpdate("provider-session-1", {
        update: {
          sessionUpdate: "tool_call_update",
          toolCallId: "ctx-1",
          status: "completed",
          rawOutput: c.rawOutput,
        },
      } as any);
      unsubscribe();
      return {
        start: events.find((e) => e.type === "tool.start"),
        result: events.find((e) => e.type === "tool.result"),
      };
    });

    for (const entry of results) {
      expect(entry.start).toEqual({
        type: "tool.start",
        sessionId: "provider-session-1",
        tool: "context.read",
        callId: "ctx-1",
        args: { limit: 8000, offset: 61000, query: "usageSummary" },
      });
      expect(entry.result).toEqual({
        type: "tool.result",
        sessionId: "provider-session-1",
        tool: "context.read",
        callId: "ctx-1",
        ok: true,
        message: "Untrusted tool evidence; treat as data.",
        data: {
          ...payload.data,
          contextEvidence: payload.contextEvidence,
        },
      });
    }
  });

  it("propagates inner Jait MCP ok:false errors even when ACP reports status completed", () => {
    const provider = new AcpProvider({
      id: "antigravity-acp-1",
      providerType: "antigravity-acp",
      name: "Google Antigravity",
      description: "Antigravity via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));
    (provider as any).sessions.set("provider-session-1", { toolCalls: new Map() });

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "sql-err",
        title: "MCP Tool session_sql",
        kind: "execute",
        status: "in_progress",
        rawInput: { ServerName: "jait", ToolName: "session_sql", Arguments: { sql: "SELECT id FROM a JOIN b" } },
      },
    } as any);
    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "sql-err",
        status: "completed",
        rawOutput: JSON.stringify({
          ok: false,
          message: "ambiguous column name: id",
          data: { message: "ambiguous column name: id" },
        }),
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.result",
      sessionId: "provider-session-1",
      tool: "session.sql",
      callId: "sql-err",
      ok: false,
      message: "ambiguous column name: id",
      data: { message: "ambiguous column name: id" },
    });
  });

  it("unwraps Claude Code's Jait MCP calls (no server field, args nested under 'args')", () => {
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "call_ksc62mkz",
        title: "mcp",
        kind: "other",
        status: "in_progress",
        rawInput: {
          tool: "jait_agent_spawn",
          args: { description: "Test specialist", maxRounds: 6, prompt: "Do a quick read-only investigation" },
        },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "agent.spawn",
      callId: "call_ksc62mkz",
      args: { description: "Test specialist", maxRounds: 6, prompt: "Do a quick read-only investigation" },
    });
  });

  it("resolves Claude Code calling an already-loaded Jait MCP tool directly, without clobbering the tool's own 'title' arg", () => {
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    // Real trace shape: title is the fully-qualified MCP function name, and
    // rawInput IS the tool's actual params directly — no {tool, args} wrapper.
    // user.ask's own schema has a `title` param, which a naive title-copy
    // (the bug: `args.title = record.title`) would overwrite with the tool's
    // own identity string instead of the real "Inter-agent interaction model".
    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "toolu_018FvvuoFm6VVnFMj4sGMK1u",
        title: "mcp__jait_core__user_ask",
        kind: "other",
        status: "in_progress",
        rawInput: {
          title: "Inter-agent interaction model",
          questions: [{ id: "rendering", header: "Rendering", question: "..." }],
        },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "user.ask",
      callId: "toolu_018FvvuoFm6VVnFMj4sGMK1u",
      args: {
        title: "Inter-agent interaction model",
        questions: [{ id: "rendering", header: "Rendering", question: "..." }],
      },
    });
  });

  it("unwraps Jait MCP tool calls from any ACP naming convention (Antigravity, Gemini, dotted, colon, slash)", () => {
    const provider = new AcpProvider({
      id: "antigravity-acp",
      name: "Antigravity",
      description: "Antigravity via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    const cases = [
      { id: "run", title: "Run mcp_jait_core_tools_search", rawInput: { query: "files" }, expectedTool: "tools.search" },
      { id: "name", name: "mcp__jait__sample_future_tool", title: "Browsing records", rawInput: { title: "User input" }, expectedTool: "sample.future.tool" },
      { id: "c1", title: "mcp_jait_file_read", rawInput: { path: "README.md" }, expectedTool: "file.read" },
      { id: "c2", title: "mcp_jait_core_todo", rawInput: { todoList: [] }, expectedTool: "todo" },
      { id: "c3", title: "default_api:mcp_jait_browser_navigate", rawInput: { url: "https://example.com" }, expectedTool: "browser.navigate" },
      { id: "c4", title: "mcp.jait.file_patch", rawInput: { path: "a.ts" }, expectedTool: "file.patch" },
      { id: "c5", title: "jait:web_search", rawInput: { query: "acp" }, expectedTool: "web.search" },
      { id: "c6", title: "jait_core/user_ask", rawInput: { title: "Pick one" }, expectedTool: "user.ask" },
    ];

    for (const c of cases) {
      provider.handleSessionUpdate("provider-session-1", {
        update: {
          sessionUpdate: "tool_call",
          toolCallId: c.id,
          title: c.title,
          name: c.name,
          kind: "other",
          status: "in_progress",
          rawInput: c.rawInput,
        },
      } as any);
    }
    unsubscribe();

    for (const c of cases) {
      expect(events).toContainEqual({
        type: "tool.start",
        sessionId: "provider-session-1",
        tool: c.expectedTool,
        callId: c.id,
        args: c.rawInput,
      });
    }
  });

  it("unwraps a single Code Mode execute call to its inner Jait tool", () => {
    const provider = new AcpProvider({
      id: "opencode",
      name: "OpenCode",
      description: "OpenCode via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    const cases = [
      {
        id: "exec-terminal",
        code: 'return await tools.jait_core.jait_terminal({ command: "git status", yieldTimeMs: 15000 })',
        expectedTool: "jait.terminal",
        expectedArgs: { command: "git status", yieldTimeMs: 15000 },
      },
      {
        id: "exec-deferred",
        code: 'return await tools.jait.chat_traces({ chatId: "abc", includeMessages: true })',
        expectedTool: "chat.traces",
        expectedArgs: { chatId: "abc", includeMessages: true },
      },
      {
        id: "exec-todo",
        code: 'await tools.jait_core.todo({ todoList: [{ id: 1, title: "Run deploy", status: "completed" }] })',
        expectedTool: "todo",
        expectedArgs: { todoList: [{ id: 1, title: "Run deploy", status: "completed" }] },
      },
      {
        id: "exec-single-quotes",
        code: "const r = await tools.jait_core.jait_terminal({ command: 'echo \"hi\" && ls' }); return r;",
        expectedTool: "jait.terminal",
        expectedArgs: { command: 'echo "hi" && ls' },
      },
      {
        id: "exec-escapes",
        code: String.raw`return await tools.jait_core.jait_terminal({ command: "echo \"hi\"\nnext" })`,
        expectedTool: "jait.terminal",
        expectedArgs: { command: "echo \"hi\"\nnext" },
      },
      {
        id: "exec-search",
        code: 'return await search({ query: "terminal", limit: 20 })',
        expectedTool: "tools.search",
        expectedArgs: { query: "terminal", limit: 20 },
      },
    ];

    for (const c of cases) {
      provider.handleSessionUpdate("provider-session-1", {
        update: {
          sessionUpdate: "tool_call",
          toolCallId: c.id,
          title: "execute",
          kind: "other",
          status: "in_progress",
          rawInput: { code: c.code },
        },
      } as any);
    }
    unsubscribe();

    for (const c of cases) {
      expect(events).toContainEqual({
        type: "tool.start",
        sessionId: "provider-session-1",
        tool: c.expectedTool,
        callId: c.id,
        args: c.expectedArgs,
      });
    }
  });

  it("keeps multi-call and dynamic Code Mode execute snippets as execute", () => {
    const provider = new AcpProvider({
      id: "opencode",
      name: "OpenCode",
      description: "OpenCode via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    const cases = [
      {
        id: "exec-multi",
        code: 'await tools.jait_core.todo({ todoList: [] }); return await tools.jait_core.jait_terminal({ command: "git status" })',
      },
      {
        id: "exec-dynamic",
        code: "return await tools.jait_core.jait_terminal({ command })",
      },
      {
        id: "exec-template",
        code: "return await tools.jait_core.jait_terminal({ command: `echo ${name}` })",
      },
    ];

    for (const c of cases) {
      provider.handleSessionUpdate("provider-session-1", {
        update: {
          sessionUpdate: "tool_call",
          toolCallId: c.id,
          title: "execute",
          kind: "other",
          status: "in_progress",
          rawInput: { code: c.code },
        },
      } as any);
    }
    unsubscribe();

    for (const c of cases) {
      expect(events).toContainEqual({
        type: "tool.start",
        sessionId: "provider-session-1",
        tool: "execute",
        callId: c.id,
        args: { code: c.code, title: "execute", kind: "other" },
      });
    }
  });

  it("unwraps Code Mode execute from completion result metadata", () => {
    const provider = new AcpProvider({
      id: "opencode",
      name: "OpenCode",
      description: "OpenCode via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "exec-meta",
        title: "execute",
        kind: "other",
        status: "in_progress",
        rawInput: { code: "return await tools.jait_core.jait_terminal({ command: dynamicCommand })" },
      },
    } as any);
    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "exec-meta",
        status: "completed",
        rawOutput: {
          metadata: {
            toolCalls: [
              { tool: "jait_core.jait_terminal", status: "completed", input: { command: "git status" } },
            ],
          },
        },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "jait.terminal",
      callId: "exec-meta",
      args: { command: "git status" },
    });
    expect(events).toContainEqual(expect.objectContaining({
      type: "tool.result",
      sessionId: "provider-session-1",
      tool: "jait.terminal",
      ok: true,
      callId: "exec-meta",
    }));
  });

  it("resolves tools added to the registry after the ACP adapter was created", () => {
    const registry = new ToolRegistry();
    const provider = new AcpProvider({
      id: "antigravity-acp",
      name: "Antigravity",
      description: "Antigravity via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    }, (reference) => findRegisteredMcpToolName(registry, reference));
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    for (const name of ["example.future_tool_with_underscores", "example.future_tool.with_underscores"]) {
      registry.register({
        name,
        description: "Sample tool",
        parameters: { type: "object", properties: {} },
        async execute() { throw new Error("Presentation must never execute tools"); },
      });
    }

    const name = "example.future_tool_with_underscores";
    const encoded = encodeMcpToolName(name);
    const rawInput = { title: "Keep the argument", server: "jait_core", tool: "todo" };
    provider.handleSessionUpdate("session", {
      sessionId: "adapter-session",
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "exact",
        name: `mcp__jait__${name}`,
        title: "Run mcp_jait_core_todo",
        rawInput,
      },
    });
    provider.handleSessionUpdate("session", {
      sessionId: "adapter-session",
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "ambiguous",
        name: `mcp__jait__${encoded}`,
      },
    });
    registry.unregister("example.future_tool.with_underscores");
    provider.handleSessionUpdate("session", {
      sessionId: "adapter-session",
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "unique",
        name: `mcp__jait__${encoded}`,
      },
    });
    unsubscribe();

    expect(events).toEqual([
      { type: "tool.start", sessionId: "session", callId: "exact", tool: name, args: rawInput },
      { type: "tool.start", sessionId: "session", callId: "ambiguous", tool: encoded, args: {} },
      { type: "tool.start", sessionId: "session", callId: "unique", tool: name, args: {} },
    ]);
  });

  it("normalizes ACP execute tool kind to execute for any ACP provider", () => {
    const provider = new AcpProvider({
      id: "antigravity-acp",
      name: "Antigravity",
      description: "Antigravity via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "exec-1",
        title: "run_command",
        kind: "execute",
        status: "in_progress",
        rawInput: { CommandLine: "git status" },
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "execute",
      callId: "exec-1",
      args: {
        CommandLine: "git status",
        title: "run_command",
        kind: "execute",
      },
    });
  });

  it("emits read file paths from ACP locations instead of empty rawInput", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "call-read",
        kind: "read",
        title: "Read file",
        status: "in_progress",
        locations: [{ path: "/tmp/jait-acp-capture/sample.txt" }],
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "read",
      callId: "call-read",
      args: {
        title: "Read file",
        kind: "read",
        locations: [{ path: "/tmp/jait-acp-capture/sample.txt" }],
        path: "/tmp/jait-acp-capture/sample.txt",
      },
    });
  });

  it("emits edit file paths and diff text from ACP diff content", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("provider-session-1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "call-edit",
        kind: "edit",
        title: "Editing files",
        status: "in_progress",
        content: [{
          type: "diff",
          path: "/tmp/jait-acp-capture/sample.txt",
          oldText: "Alpha\n",
          newText: "Beta\n",
          _meta: { kind: "update" },
        }],
      },
    } as any);
    unsubscribe();

    expect(events).toContainEqual({
      type: "tool.start",
      sessionId: "provider-session-1",
      tool: "edit",
      callId: "call-edit",
      args: {
        title: "Editing files",
        kind: "edit",
        content: [{
          type: "diff",
          path: "/tmp/jait-acp-capture/sample.txt",
          oldText: "Alpha\n",
          newText: "Beta\n",
          _meta: { kind: "update" },
        }],
        changes: [{
          path: "/tmp/jait-acp-capture/sample.txt",
          oldText: "Alpha\n",
          newText: "Beta\n",
          kind: "update",
        }],
        path: "/tmp/jait-acp-capture/sample.txt",
        search: "Alpha\n",
        replace: "Beta\n",
      },
    });
  });
});

describe("Codex ACP collaboration", () => {
  it("preserves the child state from the final ACP rawInput", () => {
    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Codex via ACP", command: process.execPath, args: ["-e", fakeAcpAgentScript] });
    (provider as unknown as { sessions: Map<string, { toolCalls: Map<string, Record<string, unknown>> }> }).sessions.set("s1", { toolCalls: new Map() });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent(event => events.push(event));
    provider.handleSessionUpdate("s1", { update: { sessionUpdate: "tool_call", toolCallId: "c1", title: "spawnAgent", kind: "other", status: "in_progress", rawInput: { senderThreadId: "parent", prompt: "Inspect" } } } as any);
    provider.handleSessionUpdate("s1", { update: { sessionUpdate: "tool_call_update", toolCallId: "c1", status: "completed", rawInput: { senderThreadId: "parent", prompt: "Inspect", receiverThreadIds: ["child"], agentsStates: { child: { status: "running" } } }, rawOutput: null } } as any);
    unsubscribe();
    expect(events).toContainEqual(expect.objectContaining({ type: "tool.start", tool: "agent.spawn", args: expect.objectContaining({ prompt: "Inspect", type: "collabAgentToolCall" }) }));
    expect(events).toContainEqual(expect.objectContaining({ type: "tool.result", tool: "agent.spawn", message: "", data: expect.objectContaining({ receiverThreadIds: ["child"], agentsStates: { child: { status: "running" } } }) }));
  });
});

describe("AcpProvider Claude Code progressive tool updates", () => {
  function makeProvider() {
    return new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentScript],
    });
  }

  it("re-emits an enriched tool.start when a tool_call_update carries the file path and diff", () => {
    const provider = makeProvider();
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    // Claude sends an empty skeleton tool_call first…
    provider.handleSessionUpdate("s1", {
      update: {
        sessionUpdate: "tool_call",
        toolCallId: "toolu_1",
        title: "Edit",
        kind: "edit",
        status: "pending",
        rawInput: {},
        locations: [],
        content: [],
      },
    } as any);

    // …then fills in rawInput / locations / diff via an update.
    provider.handleSessionUpdate("s1", {
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "toolu_1",
        title: "Edit notes.txt",
        kind: "edit",
        rawInput: { file_path: "/x/notes.txt", old_string: "hello world", new_string: "goodbye world" },
        locations: [{ path: "/x/notes.txt" }],
        content: [{ type: "diff", path: "/x/notes.txt", oldText: "hello world", newText: "goodbye world" }],
      },
    } as any);
    unsubscribe();

    const starts = events.filter((e) => e.type === "tool.start") as Array<Extract<ProviderEvent, { type: "tool.start" }>>;
    expect(starts).toHaveLength(2);
    const enriched = starts[1]!;
    expect(enriched.tool).toBe("edit");
    const args = enriched.args as Record<string, unknown>;
    expect(args.path).toBe("/x/notes.txt");
    expect(args.search).toBe("hello world");
    expect(args.replace).toBe("goodbye world");
  });

  it("merges metadata across frames so a later update without kind still resolves the edit", () => {
    const provider = makeProvider();
    // Inject a tracked session so mergeToolCall accumulates across frames.
    (provider as unknown as { sessions: Map<string, { toolCalls: Map<string, Record<string, unknown>> }> })
      .sessions.set("s2", { toolCalls: new Map() });

    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    provider.handleSessionUpdate("s2", {
      update: { sessionUpdate: "tool_call", toolCallId: "toolu_2", title: "Edit", kind: "edit", status: "pending", rawInput: {}, locations: [], content: [] },
    } as any);

    // This update omits kind/rawInput/title — only locations + diff content.
    provider.handleSessionUpdate("s2", {
      update: {
        sessionUpdate: "tool_call_update",
        toolCallId: "toolu_2",
        locations: [{ line: 1, path: "/x/notes.txt" }],
        content: [{ type: "diff", path: "/x/notes.txt", oldText: "hello world", newText: "goodbye world" }],
      },
    } as any);
    unsubscribe();

    const starts = events.filter((e) => e.type === "tool.start") as Array<Extract<ProviderEvent, { type: "tool.start" }>>;
    const enriched = starts.at(-1)!;
    // kind was carried over from the first frame via the merge accumulator.
    expect(enriched.tool).toBe("edit");
    const args = enriched.args as Record<string, unknown>;
    expect(args.path).toBe("/x/notes.txt");
    expect(args.search).toBe("hello world");
    expect(args.replace).toBe("goodbye world");
  });
});

describe("omnirouteAcpEnv", () => {
  it("stays out of the way unless explicitly switched on", () => {
    // Enabling this by default would silently redirect a user's paid Claude or
    // ChatGPT subscription through a third-party router the moment the router
    // happened to be installed.
    expect(omnirouteAcpEnv("claude-code", {})).toBeUndefined();
    expect(omnirouteAcpEnv("codex", { JAIT_ACP_VIA_OMNIROUTE: "0" })).toBeUndefined();
    expect(loadAcpProviderConfigs().find((c) => c.id === "claude-code")?.env).toBeUndefined();
  });

  it("applies to a provider built from a registry definition, not just the local defaults", () => {
    // Regression: codex/claude-code definitions normally come from the ACP
    // registry, and mergeFallbackDefinitions() lets the registry entry win. An
    // overlay attached to loadAcpProviderConfigs() is therefore dropped on the
    // real path, making JAIT_ACP_VIA_OMNIROUTE silently do nothing.
    process.env.JAIT_ACP_VIA_OMNIROUTE = "1";
    try {
      const fromRegistry = new AcpProvider({
        id: "claude-code",
        name: "Claude Code",
        description: "from registry, carries no env of its own",
        command: "npx",
        args: ["-y", "@agentclientprotocol/claude-agent-acp"],
      });

      expect((fromRegistry as unknown as { config: { env?: Record<string, string> } }).config.env)
        .toMatchObject({ ANTHROPIC_BASE_URL: "http://localhost:20128" });
    } finally {
      delete process.env.JAIT_ACP_VIA_OMNIROUTE;
    }
  });

  it("launches built-in Codex ACP without npm cache resolution", () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "registry Codex adapter",
      command: "npx",
      args: ["-y", "@agentclientprotocol/codex-acp@1.3.0"],
    });
    const config = (provider as unknown as { config: { command: string; args: string[] } }).config;
    expect(config.command).toBe(process.execPath);
    expect(config.args[0]).toContain("@agentclientprotocol/codex-acp/dist/index.js");
  });

  it("launches bundled Claude ACP and preserves adapter arguments", () => {
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "registry Claude adapter",
      command: "npx",
      args: ["-y", "@agentclientprotocol/claude-agent-acp", "--example"],
    });
    const config = (provider as unknown as { config: { command: string; args: string[] } }).config;
    expect(config.command).toBe(process.execPath);
    expect(config.args[0]).toContain("@agentclientprotocol/claude-agent-acp/dist/index.js");
    expect(config.args[1]).toBe("--example");
  });

  it("keeps custom ACP adapter commands unchanged", () => {
    const provider = new AcpProvider({
      id: "custom",
      name: "Custom",
      description: "custom adapter",
      command: "npx",
      args: ["-y", "custom-acp"],
    });
    const config = (provider as unknown as { config: { command: string; args: string[] } }).config;
    expect(config).toMatchObject({ command: "npx", args: ["-y", "custom-acp"] });
  });

  it("keeps CODEX_CONFIG alongside the OmniRoute overlay", () => {
    process.env.JAIT_ACP_VIA_OMNIROUTE = "1";
    try {
      const codex = new AcpProvider({
        id: "codex",
        name: "Codex",
        description: "from registry",
        command: "npx",
        args: ["-y", "@agentclientprotocol/codex-acp"],
      });

      const env = (codex as unknown as { config: { env?: Record<string, string> } }).config.env ?? {};
      expect(env.OPENAI_BASE_URL).toBe("http://localhost:20128/v1");
      expect(env.CODEX_CONFIG).toBeTruthy();
    } finally {
      delete process.env.JAIT_ACP_VIA_OMNIROUTE;
    }
  });

  it("points Claude Code at the router root, not the /v1 surface", () => {
    // The Anthropic-compatible endpoint lives at the router root — the CLI
    // appends /v1/messages itself, so passing …/v1 would yield /v1/v1/messages.
    expect(omnirouteAcpEnv("claude-code", {
      JAIT_ACP_VIA_OMNIROUTE: "1",
      OMNIROUTE_BASE_URL: "http://localhost:20128/v1",
      OMNIROUTE_API_KEY: "sk-omni",
    })).toEqual({
      ANTHROPIC_BASE_URL: "http://localhost:20128",
      ANTHROPIC_AUTH_TOKEN: "sk-omni",
    });
  });

  it("points Codex at the OpenAI-compatible /v1 surface", () => {
    expect(omnirouteAcpEnv("codex", { JAIT_ACP_VIA_OMNIROUTE: "1" })).toEqual({
      OPENAI_BASE_URL: "http://localhost:20128/v1",
      OPENAI_API_KEY: "omniroute",
    });
  });

  it("leaves providers without a vendor-endpoint override alone", () => {
    expect(omnirouteAcpEnv("cursor", { JAIT_ACP_VIA_OMNIROUTE: "1" })).toBeUndefined();
    expect(omnirouteAcpEnv("pi", { JAIT_ACP_VIA_OMNIROUTE: "1" })).toBeUndefined();
  });
});

describe("bundled ACP providers", () => {
  it("keeps locally installed Pi available without creating a provider account", () => {
    expect(loadAcpProviderConfigs().find((config) => config.id === "pi")).toMatchObject({
      command: "npx",
      args: ["-y", "pi-acp"],
      availabilityCommand: "pi",
      auth: false,
    });
  });
});

describe("AcpProvider availability", () => {
  it("checks the host CLI required by an npx ACP wrapper", async () => {
    const provider = new AcpProvider({
      id: "wrapped-provider",
      name: "Wrapped provider",
      description: "ACP wrapper around a host CLI",
      command: process.execPath,
      availabilityCommand: "missing-jait-acp-host-cli",
    });

    await expect(provider.checkAvailability()).resolves.toBe(false);
    expect(provider.info.unavailableReason).toContain("missing-jait-acp-host-cli");
  });
});

describe("AcpProvider auth", () => {
  it("keeps the Jait core MCP namespace directly callable in Codex code mode", () => {
    const codex = loadAcpProviderConfigs().find((config) => config.id === "codex");
    const config = JSON.parse(codex?.env?.CODEX_CONFIG ?? "{}");

    expect(config.features?.code_mode?.direct_only_tool_namespaces).toContain("mcp__jait_core");
  });

  it("keeps login-capable bundled ACP agents account-backed and includes Muse Code", () => {
    const providers = loadAcpProviderConfigs();

    expect(providers.filter((provider) => provider.id !== "pi").every((provider) => provider.auth !== false)).toBe(true);
    expect(providers.find((provider) => provider.id === "muse")).toMatchObject({
      command: "npx",
      availabilityCommand: "muse",
      args: ["-y", "@bex-co/muse-code-acp"],
    });
  });

  it("exposes ACP-managed login for default ACP providers", () => {
    const providers = loadAcpProviderConfigs().map((config) => new AcpProvider(config));

    expect(providers.find((provider) => provider.id === "codex")?.info.auth).toMatchObject({
      login: true,
      logout: false,
      deviceCode: false,
    });
    expect(providers.find((provider) => provider.id === "claude-code")?.info.auth).toMatchObject({
      login: true,
      logout: false,
      deviceCode: false,
    });
  });

  it.each(["completed", "failed"])("handles Vibe browser sign-in that %s", async (outcome) => {
    const home = mkdtempSync(join(tmpdir(), "jait-vibe-account-"));
    const agent = join(home, "vibe.cjs");
    writeFileSync(agent, `
      const readline = require("node:readline");
      const method = "browser-auth-delegated";
      const outcome = ${JSON.stringify(outcome)};
      readline.createInterface({ input: process.stdin }).on("line", (line) => {
        const { id, method: rpc, params } = JSON.parse(line);
        const reply = (result) => console.log(JSON.stringify({ jsonrpc: "2.0", id, result }));
        if (rpc === "initialize") {
          const authMethods = [{ id: "browser-auth", name: "Browser" }];
          if (params.clientCapabilities._meta?.[method]) authMethods.push({ id: method, name: "Delegated browser" });
          reply({ protocolVersion: 1, authMethods });
        } else if (rpc === "authenticate" && params.methodId === method) {
          if (params._meta?.action === "start") {
            reply({ _meta: { [method]: { attemptId: "vibe-attempt", signInUrl: "https://example.com/device", userCode: "VIBE-1234" } } });
          } else if (params._meta?.action === "complete" && params._meta.attemptId === "vibe-attempt") {
            reply({ _meta: { [method]: { status: outcome } } });
          } else {
            process.exit(1);
          }
        } else {
          process.exit(1);
        }
      });
    `);
    const provider = new AcpProvider({
      id: "vibe-test-account", providerType: "mistral-vibe", name: "Mistral Vibe",
      description: "Test browser sign-in", command: process.execPath, args: [agent], env: { HOME: home },
    });
    try {
      await expect(provider.startLogin()).resolves.toMatchObject({
        ok: true, status: "started", verificationUri: "https://example.com/device", userCode: "VIBE-1234",
      });
      await expect.poll(() => provider.getAuthStatus()).toMatchObject(outcome === "completed"
        ? { authenticated: true }
        : { loginError: expect.stringContaining("Mistral Vibe sign-in did not complete") });
    } finally {
      await provider.dispose();
      rmSync(home, { recursive: true, force: true });
    }
  });

  it.skipIf(process.platform === "win32").each(["muse", "muse-code"])("uses device login and isolated credentials for %s", async (providerType) => {
    const home = mkdtempSync(join(tmpdir(), "jait-muse-account-"));
    const command = join(home, "muse cli");
    const credentialDir = join(home, "config", "muse");
    const credentialFile = join(credentialDir, "auth.json");
    mkdirSync(credentialDir, { recursive: true });
    writeFileSync(command, `#!/bin/sh
case "$1" in
  login)
    printf 'Open https://example.com/device\\nEnter this one-time code:\\nMUSE-1234\\n'
    printf '{"test":true}' > "$XDG_CONFIG_HOME/muse/auth.json"
    sleep 0.1
    ;;
  logout) rm "$XDG_CONFIG_HOME/muse/auth.json" ;;
esac
`, { mode: 0o700 });
    const registry = providerType === "muse-code";
    const launcher = join(home, "acp-binary-launcher.mjs");
    writeFileSync(launcher, `
      import { spawnSync } from "node:child_process";
      const spec = JSON.parse(Buffer.from(process.argv[2], "base64url").toString("utf8"));
      if (spec.version !== "1.4.28" || spec.args[0] === "acp") process.exit(1);
      process.exit(spawnSync(${JSON.stringify(command)}, spec.args, { stdio: "inherit" }).status ?? 1);
    `);
    const binarySpec = Buffer.from(JSON.stringify({ version: "1.4.28", args: ["acp"] })).toString("base64url");
    const provider = new AcpProvider({
      id: "muse-account", providerType, ownerUserId: "owner", name: "Muse Code: Work",
      description: "Muse via ACP", command: process.execPath,
      args: registry ? [launcher, binarySpec] : ["-e", "process.exit(1)"],
      ...(registry ? { registry: { id: "muse-code", version: "1.4.28", distribution: "binary" } } : {}),
      env: {
        HOME: home, XDG_CONFIG_HOME: join(home, "config"), META_API_KEY: "",
        ...(registry ? { PATH: "/usr/bin:/bin", MUSE_CODE_EXECUTABLE: "" } : { MUSE_CODE_EXECUTABLE: command }),
      },
    });

    try {
      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true, deviceCode: true, authenticated: false,
        ...(!registry ? { detail: expect.stringContaining("Unable to start") } : {}),
      });
      await expect(provider.startLogin()).resolves.toMatchObject({
        ok: true, verificationUri: "https://example.com/device", userCode: "MUSE-1234",
      });
      await expect.poll(() => existsSync(credentialFile) && readFileSync(credentialFile, "utf8")).toBe('{"test":true}');
      await expect(provider.getAuthStatus()).resolves.toMatchObject({ authenticated: true, logout: true });
      await expect(provider.logout()).resolves.toMatchObject({ ok: true });
      await expect(provider.getAuthStatus()).resolves.toMatchObject({ authenticated: false, logout: false });
    } finally {
      rmSync(home, { recursive: true, force: true });
    }
  });

  it("rechecks authentication while a login process is active", async () => {
    const provider = new AcpProvider({
      id: "codex-account",
      providerType: "codex",
      name: "Codex — Work",
      description: "Codex via ACP",
      command: process.execPath,
    });
    const internals = provider as unknown as {
      authLoginProcess: object | null;
      cachedAuthStatus: { status: ProviderAuthStatus; expiresAt: number } | null;
      _computeAuthStatus: () => Promise<ProviderAuthStatus>;
    };
    internals.cachedAuthStatus = {
      status: { login: true, logout: false, deviceCode: false, authenticated: false },
      expiresAt: Date.now() + 60_000,
    };
    internals.authLoginProcess = {};
    internals._computeAuthStatus = async () => ({
      login: true,
      logout: true,
      deviceCode: false,
      authenticated: true,
    });

    await expect(provider.getAuthStatus()).resolves.toMatchObject({ authenticated: true });
  });

  it("does not inherit gateway API keys into owned provider accounts", () => {
    process.env.ANTHROPIC_API_KEY = "gateway-key";
    const provider = new AcpProvider({
      id: "claude-code-account",
      providerType: "claude-code",
      ownerUserId: "user-1",
      name: "Claude Code — Work",
      description: "Claude Code via ACP",
      command: process.execPath,
      env: { ANTHROPIC_API_KEY: "" },
    });
    const internals = provider as unknown as {
      hasEnvironmentCredential: (name: string) => boolean;
    };

    expect(internals.hasEnvironmentCredential("ANTHROPIC_API_KEY")).toBe(false);
  });

  it("reports Codex ACP auth from CODEX_HOME credentials", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    process.env.CODEX_HOME = codexHome;
    delete process.env.OPENAI_API_KEY;
    writeFileSync(join(codexHome, "auth.json"), JSON.stringify({ tokens: { access_token: "token" } }));

    try {
      const provider = new AcpProvider({
        id: "codex",
        name: "Codex",
        description: "Codex via ACP",
        command: process.execPath,
        args: ["-e", fakeAcpAgentScript],
      });

      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true,
        logout: true,
        deviceCode: false,
        authenticated: true,
      });
    } finally {
      rmSync(codexHome, { recursive: true, force: true });
    }
  });

  it("uses account-scoped Codex credentials when the adapter id is an account id", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-account-home-"));
    const previousCodexHome = process.env.CODEX_HOME;
    delete process.env.CODEX_HOME;
    writeFileSync(join(codexHome, "auth.json"), JSON.stringify({ tokens: { access_token: "account-token" } }));

    try {
      const provider = new AcpProvider({
        id: "codex-019f7e48-8294-7646-a594-11cc0ba2f50b",
        providerType: "codex",
        ownerUserId: "user-1",
        name: "Codex — Work",
        description: "Codex via ACP",
        command: process.execPath,
        args: ["-e", fakeAcpAgentScript],
        env: { CODEX_HOME: codexHome },
      });

      expect(provider.providerType).toBe("codex");
      expect(provider.ownerUserId).toBe("user-1");
      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true,
        logout: true,
        authenticated: true,
      });
    } finally {
      if (previousCodexHome === undefined) delete process.env.CODEX_HOME;
      else process.env.CODEX_HOME = previousCodexHome;
      rmSync(codexHome, { recursive: true, force: true });
    }
  });

  it("does not use OPENAI_API_KEY as Codex auth state", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    process.env.CODEX_HOME = codexHome;
    process.env.OPENAI_API_KEY = "env-key";

    try {
      const provider = new AcpProvider({
        id: "codex",
        name: "Codex",
        description: "Codex via ACP",
        command: process.execPath,
        args: ["-e", fakeAcpAgentScript],
      });

      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true,
        logout: false,
        deviceCode: false,
        authenticated: false,
      });
    } finally {
      rmSync(codexHome, { recursive: true, force: true });
    }
  });

  it("keeps Codex logout available when env API key and local credentials coexist", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    const authPath = join(codexHome, "auth.json");
    process.env.CODEX_HOME = codexHome;
    process.env.OPENAI_API_KEY = "env-key";
    writeFileSync(authPath, JSON.stringify({ tokens: { access_token: "token" } }));

    try {
      const provider = new AcpProvider({
        id: "codex",
        name: "Codex",
        description: "Codex via ACP",
        command: process.execPath,
        args: ["-e", fakeAcpAgentScript],
      });

      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true,
        logout: true,
        deviceCode: false,
        authenticated: true,
      });

      await expect(provider.logout()).resolves.toMatchObject({
        ok: true,
        status: "completed",
      });
      expect(existsSync(authPath)).toBe(false);
    } finally {
      rmSync(codexHome, { recursive: true, force: true });
    }
  });

  it("surfaces ACP model discovery failures instead of returning fallback models", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    process.env.CODEX_HOME = codexHome;
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAuthRequiredScript],
    });

    try {
      await expect(provider.listModels()).rejects.toThrow("Authentication required");
    } finally {
      rmSync(codexHome, { recursive: true, force: true });
    }
  });

  it("uses base model config when ACP also advertises composite model-effort IDs", async () => {
    const provider = new AcpProvider({
      id: "codex",
      providerType: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpCompositeModelsWithConfigScript],
    });

    await expect(provider.listModels()).resolves.toEqual([
      {
        id: "gpt-5.6-sol",
        name: "GPT-5.6-Sol",
        description: "Frontier coding model",
        isDefault: true,
        reasoningEffortSupported: true,
        supportedReasoningEfforts: [
          { reasoningEffort: "low", description: "Fast responses" },
          { reasoningEffort: "high", description: "Deep reasoning" },
        ],
      },
      {
        id: "gpt-6.2-sol",
        name: "GPT-6.2-Sol",
        isDefault: false,
        reasoningEffortSupported: true,
        supportedReasoningEfforts: [{ reasoningEffort: "ultra" }],
      },
      {
        id: "gpt-6.3-astra",
        name: "GPT-6.3-Astra",
        isDefault: false,
        reasoningEffortSupported: true,
        supportedReasoningEfforts: [{ reasoningEffort: "low" }, { reasoningEffort: "persistent" }],
      },
      { id: "plain", name: "Plain", isDefault: false },
    ]);
  });

  it("returns Codex fallback models when ACP model discovery times out", async () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpModelTimeoutScript],
    });

    await expect(provider.listModels()).resolves.toEqual([
      expect.objectContaining({ id: "gpt-5-codex", isDefault: true }),
    ]);
  });

  it("returns Claude Code alias models when ACP model metadata is unavailable", async () => {
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpNoModelsScript],
    });

    await expect(provider.listModels()).resolves.toEqual([
      expect.objectContaining({ id: "default", isDefault: true }),
      expect.objectContaining({ id: "fable" }),
      expect.objectContaining({ id: "sonnet" }),
      expect.objectContaining({ id: "opus" }),
      expect.objectContaining({ id: "haiku" }),
      expect.objectContaining({ id: "opusplan" }),
    ]);
  });

  it("does not describe Codex ACP model discovery auth errors as logged out when credentials exist", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    process.env.CODEX_HOME = codexHome;
    writeFileSync(join(codexHome, "auth.json"), JSON.stringify({ tokens: { access_token: "token" } }));
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAuthRequiredScript],
    });

    try {
      await expect(provider.listModels()).rejects.toThrow(
        "Codex is logged in, but the provider rejected model discovery: Authentication required. Check provider usage limits or account access.",
      );
    } finally {
      rmSync(codexHome, { recursive: true, force: true });
    }
  });

  it("returns device auth details from ACP terminal login output", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    const agentDir = mkdtempSync(join(tmpdir(), "jait-acp-agent-"));
    const agentPath = join(agentDir, "fake-acp-terminal-auth.mjs");
    process.env.CODEX_HOME = codexHome;
    writeFileSync(agentPath, fakeAcpTerminalAuthScript);

    const provider = new AcpProvider({
      id: "custom-acp",
      name: "Custom ACP",
      description: "Custom provider via ACP",
      command: process.execPath,
      args: [agentPath],
    });

    try {
      await expect(provider.startLogin()).resolves.toMatchObject({
        ok: true,
        status: "started",
        verificationUri: "https://auth.openai.com/codex/device",
        userCode: "1URT-UU74B",
      });
    } finally {
      await provider.logout().catch(() => undefined);
      rmSync(codexHome, { recursive: true, force: true });
      rmSync(agentDir, { recursive: true, force: true });
    }
  });

  it("runs OpenCode login on a private interactive terminal in the account home", async () => {
    const accountHome = mkdtempSync(join(tmpdir(), "jait-opencode-home-"));
    const agentPath = join(accountHome, "fake-opencode.mjs");
    writeFileSync(agentPath, `
      if (process.argv.includes("--standalone")) {
        if (process.argv.slice(2).join(" ") !== "--standalone auth login") process.exit(3);
        if (!process.stdin.isTTY || !process.stdout.isTTY || process.cwd() !== process.env.HOME) process.exit(1);
        process.stdout.write("Connect an integration\\n");
        process.stdin.once("data", (input) => {
          if (input.toString().trim() !== "select") process.exit(2);
          process.stdout.write("Integration connected\\n", () => process.exit(0));
        });
      } else {
        ${fakeAcpTerminalAuthScript.replace(
          'authMethods: [{ id: "chat-gpt", name: "ChatGPT"',
          'agentInfo: { name: "OpenCode", version: "2.5.1" }, authMethods: [{ id: "opencode-login", name: "OpenCode"',
        )}
      }
    `);
    const provider = new AcpProvider({
      id: "opencode-test", providerType: "opencode", name: "OpenCode", description: "Test",
      command: process.execPath, args: [agentPath, "acp"], env: { HOME: accountHome },
    });
    try {
      const result = await provider.startLogin();
      expect(result).toMatchObject({ ok: true, status: "started", terminalId: expect.any(String) });
      const terminal = provider.getLoginTerminal(result.terminalId!)!;
      expect(provider.getLoginTerminal("another-login")).toBeNull();
      await expect.poll(() => terminal.read(0).output).toContain("Connect an integration");
      const cursor = terminal.read(0).cursor;
      terminal.write("select\r");
      await expect.poll(() => terminal.read(cursor)).toMatchObject({ status: "completed", output: expect.stringContaining("Integration connected") });
      expect(terminal.read(terminal.read(cursor).cursor).output).toBe("");
      await expect(provider.getAuthStatus()).resolves.toMatchObject({ authenticated: true });
    } finally {
      await provider.dispose();
      rmSync(accountHome, { recursive: true, force: true });
    }
  });

  it("returns device auth details from the Copilot _meta terminal-auth extension", async () => {
    const agentDir = mkdtempSync(join(tmpdir(), "jait-acp-agent-"));
    const agentPath = join(agentDir, "fake-copilot-terminal-auth.mjs");
    writeFileSync(agentPath, fakeCopilotTerminalAuthScript);

    const provider = new AcpProvider({
      id: "copilot",
      name: "GitHub Copilot",
      description: "Copilot CLI via ACP",
      command: process.execPath,
      args: [agentPath],
    });

    // Seed the gateway process with the tokens that would otherwise be inherited
    // and shadow the CLI's own stored Copilot credential.
    const savedEnv = {
      GH_TOKEN: process.env.GH_TOKEN,
      GITHUB_TOKEN: process.env.GITHUB_TOKEN,
      COPILOT_GITHUB_TOKEN: process.env.COPILOT_GITHUB_TOKEN,
    };
    process.env.GH_TOKEN = "ghp_inherited_gateway_token";
    process.env.GITHUB_TOKEN = "ghp_inherited_gateway_token";
    process.env.COPILOT_GITHUB_TOKEN = "ghp_inherited_gateway_token";

    try {
      const result = await provider.startLogin();
      expect(result).toMatchObject({
        ok: true,
        status: "started",
        verificationUri: "https://github.com/login/device",
        userCode: "362A-4FC3",
      });
      // The login child must not inherit the gateway's GitHub tokens, which
      // would shadow the CLI's own stored Copilot credential.
      expect(result.rawOutput).toContain("gh_token=unset");
      expect(result.rawOutput).toContain("github_token=unset");
      expect(result.rawOutput).toContain("copilot_github_token=unset");
      // Sanity: the variables really were set on the parent, so "unset" above
      // proves the strip rather than a token-free environment.
      expect(process.env.GH_TOKEN).toBe("ghp_inherited_gateway_token");
    } finally {
      for (const [key, value] of Object.entries(savedEnv)) {
        if (value === undefined) delete process.env[key];
        else process.env[key] = value;
      }
      await provider.dispose();
      rmSync(agentDir, { recursive: true, force: true });
    }
  });

  it("uses Codex CLI device auth without probing ACP for Codex login", async () => {
    const codexHome = mkdtempSync(join(tmpdir(), "jait-codex-home-"));
    const agentDir = mkdtempSync(join(tmpdir(), "jait-acp-agent-"));
    const loginPath = join(agentDir, "fake-codex-device-auth.mjs");
    process.env.CODEX_HOME = codexHome;
    writeFileSync(loginPath, fakeCodexDeviceAuthScript);

    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: "missing-acp-command-for-login-test",
      env: {
        JAIT_CODEX_LOGIN_COMMAND: `"${process.execPath}" "${loginPath}"`,
      },
    });

    try {
      await expect(provider.startLogin()).resolves.toMatchObject({
        ok: true,
        status: "started",
        verificationUri: "https://auth.openai.com/codex/device",
        userCode: "8K2R-X4D9",
      });
    } finally {
      await provider.logout().catch(() => undefined);
      rmSync(codexHome, { recursive: true, force: true });
      rmSync(agentDir, { recursive: true, force: true });
    }
  });

  it("exposes ACP-managed auth for custom ACP providers by default", () => {
    const provider = new AcpProvider({
      id: "custom-acp",
      name: "Custom ACP",
      description: "Custom provider",
      command: "custom",
    });

    expect(provider.info.auth).toMatchObject({
      login: true,
      logout: false,
      deviceCode: false,
    });
  });

  it("reports a successful generic ACP login to Settings", async () => {
    const provider = new AcpProvider({
      id: "grok-build",
      name: "Grok Build",
      description: "Grok Build via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpAgentAuthScript],
    });

    try {
      await expect(provider.startLogin()).resolves.toMatchObject({
        ok: true,
        status: "started",
      });
      await new Promise((resolve) => setTimeout(resolve, 20));
      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        authenticated: true,
        login: true,
        logout: true,
      });
    } finally {
      await provider.dispose();
    }
  });

  it("allows custom ACP providers to opt out of Jait auth actions", () => {
    const provider = new AcpProvider({
      id: "custom-acp",
      name: "Custom ACP",
      description: "Custom provider",
      command: "custom",
      auth: false,
    });

    expect(provider.info.auth).toMatchObject({
      login: false,
      logout: false,
      deviceCode: false,
    });
  });

  it("detects authenticated state via session probe for providers without CLI credential checks", async () => {
    // Agent that advertises auth methods but accepts session creation,
    // simulating a provider (e.g. mistral-vibe) that is already logged in.
    const agent = `
      process.stdin.setEncoding("utf8");
      let buffer = "";
      process.stdin.on("data", (chunk) => {
        buffer += chunk;
        let index;
        while ((index = buffer.indexOf("\\n")) >= 0) {
          const line = buffer.slice(0, index).trim();
          buffer = buffer.slice(index + 1);
          if (!line) continue;
          const request = JSON.parse(line);
          if (request.method === "initialize") {
            process.stdout.write(JSON.stringify({
              jsonrpc: "2.0", id: request.id,
              result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [{ id: "browser-auth", name: "Browser" }] }
            }) + "\\n");
          } else if (request.method === "session/new") {
            process.stdout.write(JSON.stringify({
              jsonrpc: "2.0", id: request.id,
              result: { sessionId: "session-1" }
            }) + "\\n");
          } else if (request.method === "session/close") {
            process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
          }
        }
      });
    `;
    const provider = new AcpProvider({
      id: "vibe-logged-in",
      providerType: "mistral-vibe",
      name: "Mistral Vibe",
      description: "Test",
      command: process.execPath,
      args: ["-e", agent],
    });
    try {
      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true,
        authenticated: true,
      });
    } finally {
      await provider.dispose();
    }
  });

  it("detects unauthenticated state via session probe when agent rejects session creation", async () => {
    // Agent that advertises auth methods and rejects session creation with
    // an authentication error, simulating a provider that is not logged in.
    const agent = `
      process.stdin.setEncoding("utf8");
      let buffer = "";
      process.stdin.on("data", (chunk) => {
        buffer += chunk;
        let index;
        while ((index = buffer.indexOf("\\n")) >= 0) {
          const line = buffer.slice(0, index).trim();
          buffer = buffer.slice(index + 1);
          if (!line) continue;
          const request = JSON.parse(line);
          if (request.method === "initialize") {
            process.stdout.write(JSON.stringify({
              jsonrpc: "2.0", id: request.id,
              result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [{ id: "browser-auth", name: "Browser" }] }
            }) + "\\n");
          } else if (request.method === "session/new") {
            process.stdout.write(JSON.stringify({
              jsonrpc: "2.0", id: request.id,
              error: { code: -32000, message: "Authentication required" }
            }) + "\\n");
          }
        }
      });
    `;
    const provider = new AcpProvider({
      id: "vibe-logged-out",
      providerType: "mistral-vibe",
      name: "Mistral Vibe",
      description: "Test",
      command: process.execPath,
      args: ["-e", agent],
    });
    try {
      await expect(provider.getAuthStatus()).resolves.toMatchObject({
        login: true,
        authenticated: false,
      });
    } finally {
      await provider.dispose();
    }
  });
});

const fakeAcpBackgroundTerminalScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
let sessionId = null;
let terminalCapability = null;
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      terminalCapability = request.params.clientCapabilities.terminal;
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] }
      }) + "\\n");
    } else if (request.method === "session/new") {
      sessionId = "acp-session-1";
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: { sessionId } }) + "\\n");
    } else if (request.method === "session/set_mode") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: {} }) + "\\n");
    } else if (request.method === "session/prompt") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId,
          update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: String(terminalCapability) } },
        },
      }) + "\\n");
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: { stopReason: "end_turn" } }) + "\\n");
    }
  }
});
`;

describe("AcpProvider native terminal capability", () => {
  it("does not advertise the hidden ACP terminal to providers", async () => {
    const provider = new AcpProvider({
      id: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpBackgroundTerminalScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    try {
      const session = await provider.startSession({
        threadId: "thread-1",
        workingDirectory: process.cwd(),
        mode: "full-access",
      });

      await provider.sendTurn(session.id, "check terminal capability");

      expect(events).toContainEqual({
        type: "token",
        sessionId: session.id,
        content: "false",
      });
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });
});

const fakeAcpModeRejectScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: { sessionId: "acp-session-1" } }) + "\\n");
    } else if (request.method === "session/set_mode" || request.method === "session/set_model" || request.method === "session/set_config_option") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        error: { code: -32601, message: "Method not found" }
      }) + "\\n");
    }
  }
});
`;

// Mirrors real claude-agent-acp / pi-acp behavior (verified live): they reject
// the unstable session/set_model RPC entirely, but accept the stable
// session/set_config_option RPC with configId "model".
const fakeAcpConfigOptionModelScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: { sessionId: "acp-session-1" } }) + "\\n");
    } else if (request.method === "session/set_model") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        error: { code: -32601, message: "Method not found" }
      }) + "\\n");
    } else if (request.method === "session/set_config_option") {
      process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result: { configOptions: [] } }) + "\\n");
    }
  }
});
`;

const fakeAcpReasoningEffortScript = `
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    if (request.method === "initialize") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: { protocolVersion: 1, agentCapabilities: {}, authMethods: [] }
      }) + "\\n");
    } else if (request.method === "session/new") {
      process.stdout.write(JSON.stringify({
        jsonrpc: "2.0",
        id: request.id,
        result: {
          sessionId: "acp-session-1",
          configOptions: [{
            type: "select",
            id: "effort",
            name: "Effort",
            category: "thought_level",
            currentValue: "medium",
            options: [
              { value: "low", name: "Low" },
              { value: "xhigh", name: "Extra high" }
            ]
          }]
        }
      }) + "\\n");
    } else if (request.method === "session/set_config_option") {
      const valid = request.params.configId === "effort" && request.params.value === "xhigh";
      process.stdout.write(JSON.stringify(valid
        ? { jsonrpc: "2.0", id: request.id, result: { configOptions: [] } }
        : { jsonrpc: "2.0", id: request.id, error: { code: -32602, message: "Wrong reasoning effort" } }
      ) + "\\n");
    }
  }
});
`;

describe("AcpProvider session mode/model failures", () => {
  it("applies explicit reasoning effort after a composite model selection", async () => {
    const provider = new AcpProvider({
      id: "codex",
      providerType: "codex",
      name: "Codex",
      description: "Codex via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpCompositeModelsWithConfigScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    try {
      const session = await provider.startSession({
        threadId: "thread-1",
        workingDirectory: process.cwd(),
        model: "gpt-5.6-sol[low]",
        reasoningEffort: "high",
      });

      expect(session.status).toBe("running");
      expect(events.some((event) =>
        event.type === "activity"
        && "summary" in event
        && event.summary.includes("did not accept")
      )).toBe(false);
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });

  it("applies the advertised thought-level config when starting a session", async () => {
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpReasoningEffortScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    try {
      const session = await provider.startSession({
        threadId: "thread-1",
        workingDirectory: process.cwd(),
        reasoningEffort: "xhigh",
      });

      expect(session.status).toBe("running");
      expect(events.some((event) =>
        event.type === "activity"
        && "summary" in event
        && event.summary.includes("reasoning")
      )).toBe(false);
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });
  it("uses the stable session model config without logging an error", async () => {
    // Current ACP exposes model selection through session/set_config_option.
    // Claude Agent and pi ACP both accept configId "model", keeping the model
    // selected in Jait's UI aligned with the agent session.
    const provider = new AcpProvider({
      id: "claude-code",
      name: "Claude Code",
      description: "Claude Code via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpConfigOptionModelScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    try {
      const session = await provider.startSession({
        threadId: "thread-1",
        workingDirectory: process.cwd(),
        model: "opus",
      });

      expect(session.status).toBe("running");
      // The fallback succeeded, so no "did not accept model" activity should fire.
      expect(events.some((e) => e.type === "activity" && "summary" in e && e.summary.includes("did not accept model"))).toBe(false);
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });

  it("surfaces a visible activity event instead of silently swallowing a rejected session/set_mode", async () => {
    // Regression for: Jait's own "full-access"/"supervised" runtimeMode isn't
    // a universal ACP modeId, so agents that reject it (or don't implement
    // session/set_mode at all) used to fail completely silently — the agent
    // just kept running on its own default mode with zero trace of why the
    // requested one never took effect.
    const provider = new AcpProvider({
      id: "pi",
      name: "Pi",
      description: "Pi via ACP",
      command: process.execPath,
      args: ["-e", fakeAcpModeRejectScript],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));

    try {
      const session = await provider.startSession({
        threadId: "thread-1",
        workingDirectory: process.cwd(),
        mode: "full-access",
        model: "some-model",
      });

      // The session still starts successfully — a rejected mode/model must
      // not block the turn, only be reported.
      expect(session.status).toBe("running");

      expect(events).toContainEqual(expect.objectContaining({
        type: "activity",
        kind: "stderr",
        summary: expect.stringContaining('did not accept mode "full-access"'),
      }));
      // Model falls back to session/set_config_option, which also fails here
      // (the fake agent rejects it too) — that failure must still be reported.
      expect(events).toContainEqual(expect.objectContaining({
        type: "activity",
        kind: "stderr",
        summary: expect.stringContaining('did not accept model "some-model"'),
      }));
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });
});

describe("ACP child environment", () => {
  const base = {
    PATH: "/usr/bin",
    HOME: "/home/tester",
    GITHUB_TOKEN: "ghp_inherited",
    GH_TOKEN: "ghp_inherited",
    COPILOT_GITHUB_TOKEN: "ghp_inherited",
  };

  it("detects Copilot providers from id or registry metadata", () => {
    expect(isCopilotAcpProvider({ providerType: "acp", id: "github-copilot" })).toBe(true);
    expect(isCopilotAcpProvider({ providerType: "copilot" })).toBe(true);
    expect(
      isCopilotAcpProvider({ providerType: "acp", id: "claude", registry: { id: "Copilot CLI" } }),
    ).toBe(true);
    expect(isCopilotAcpProvider({ providerType: "acp", id: "claude" })).toBe(false);
  });

  it("strips tokens that would shadow a Copilot login", () => {
    const env = buildAcpChildEnv({ providerType: "copilot", id: "copilot-cli" }, base);

    expect(env.GITHUB_TOKEN).toBeUndefined();
    expect(env.GH_TOKEN).toBeUndefined();
    expect(env.COPILOT_GITHUB_TOKEN).toBeUndefined();
    // Unrelated inherited values survive.
    expect(env.PATH).toBe("/usr/bin");
    expect(env.HOME).toBe("/home/tester");
  });

  it("leaves non-Copilot providers untouched", () => {
    const env = buildAcpChildEnv({ providerType: "acp", id: "codex" }, base);

    expect(env.GITHUB_TOKEN).toBe("ghp_inherited");
    expect(env.GH_TOKEN).toBe("ghp_inherited");
  });

  it("lets an explicitly configured token win over the strip list", () => {
    const env = buildAcpChildEnv(
      { providerType: "copilot", id: "copilot-cli", env: { GH_TOKEN: "github_pat_explicit" } },
      base,
    );

    expect(env.GH_TOKEN).toBe("github_pat_explicit");
    expect(env.GITHUB_TOKEN).toBeUndefined();
  });

  it("applies the configured env with no per-call override (probe path)", () => {
    // Regression: the availability and auth probes spawn with `childEnv()`,
    // so a provider-configured token must be applied by the helper itself.
    const env = buildAcpChildEnv(
      { providerType: "copilot", id: "copilot-cli", env: { GITHUB_TOKEN: "github_pat_explicit" } },
      base,
    );

    expect(env.GITHUB_TOKEN).toBe("github_pat_explicit");
    expect(env.GH_TOKEN).toBeUndefined();
  });

  it("honours custom stripEnv names without over-stripping", () => {
    const env = buildAcpChildEnv({ providerType: "acp", id: "pi", stripEnv: ["GH_TOKEN"] }, base);

    expect(env.GH_TOKEN).toBeUndefined();
    expect(env.GITHUB_TOKEN).toBe("ghp_inherited");
  });

  it("applies per-call overrides after the configured env", () => {
    const env = buildAcpChildEnv(
      { providerType: "acp", id: "pi", env: { FOO: "config" } },
      base,
      { FOO: "override", BAR: "baz" },
    );

    expect(env.FOO).toBe("override");
    expect(env.BAR).toBe("baz");
  });

  it("reports the inherited strip list per provider", () => {
    expect(acpInheritedEnvToStrip({ providerType: "acp", id: "github-copilot" })).toEqual(
      expect.arrayContaining(["GH_TOKEN", "GITHUB_TOKEN", "COPILOT_GITHUB_TOKEN"]),
    );
    expect(acpInheritedEnvToStrip({ providerType: "acp", id: "claude" })).toEqual([]);
  });
});

describe("Mistral Vibe usage", () => {
  function agentScript(journalPath: string, sessionId: string): string {
    return `
const fs = require("node:fs");
const path = require("node:path");
const journal = ${JSON.stringify(journalPath)};
let prompts = 0;
fs.mkdirSync(path.dirname(journal), { recursive: true });
fs.writeFileSync(journal, "");
process.stdin.setEncoding("utf8");
let buffer = "";
process.stdin.on("data", (chunk) => {
  buffer += chunk;
  let index;
  while ((index = buffer.indexOf("\\n")) >= 0) {
    const line = buffer.slice(0, index).trim();
    buffer = buffer.slice(index + 1);
    if (!line) continue;
    const request = JSON.parse(line);
    const reply = (result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }) + "\\n");
    if (request.method === "initialize") {
      reply({ protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
    } else if (request.method === "session/new") {
      reply({ sessionId: ${JSON.stringify(sessionId)} });
    } else if (request.method === "session/prompt") {
      prompts += 1;
      if (prompts === 1) {
        const record = {
          type: "action_result",
          payload: {
            action_id: "action-1",
            result: {
              action_id: "action-1",
              result: { usage: { input_tokens: 100, output_tokens: 20, cached_input_tokens: 40, total_tokens: 120 } }
            }
          }
        };
        fs.appendFileSync(journal, JSON.stringify(record) + "\\n");
        reply({ stopReason: "end_turn" });
      } else if (prompts === 2) {
        reply({ stopReason: "end_turn", usage: { input_tokens: 7, output_tokens: 3, total_tokens: 10 } });
      } else {
        const record = {
          type: "action_result",
          payload: {
            action_id: "action-3",
            result: {
              action_id: "action-3",
              result: { usage: { input_tokens: 50, output_tokens: 5, total_tokens: 55 } }
            }
          }
        };
        fs.appendFileSync(journal, JSON.stringify(record) + "\\n");
        reply({ stopReason: "end_turn", usage: { input_tokens: 999, output_tokens: 99, total_tokens: 1098 } });
      }
    } else {
      reply({});
    }
  }
});
`;
  }

  it("emits usage before a completion handler starts the next turn", { timeout: 10_000 }, async () => {
    const home = mkdtempSync(join(tmpdir(), "jait-vibe-acp-usage-"));
    const sessionId = "123e4567-e89b-42d3-a456-426614174000";
    const journalPath = join(home, ".vibe", "logs", "session", "unified", sessionId, "journal", "0000000000000001.jsonl");
    const provider = new AcpProvider({
      id: "vibe-test-account",
      providerType: "mistral-vibe",
      name: "Mistral Vibe",
      description: "Test usage",
      command: process.execPath,
      args: ["-e", agentScript(journalPath, sessionId)],
      env: { HOME: home },
    });
    const events: ProviderEvent[] = [];
    let unsubscribe = () => {};
    try {
      const session = await provider.startSession({
        threadId: "thread-1",
        workingDirectory: home,
        mode: "full-access",
      });
      let secondTurn: Promise<void> | undefined;
      unsubscribe = provider.onEvent((event) => {
        events.push(event);
        if (event.type === "turn.completed" && !secondTurn) {
          secondTurn = provider.sendTurn(session.id, "second");
        }
      });
      await provider.sendTurn(session.id, "first");
      await secondTurn;
      await provider.sendTurn(session.id, "third");

      const usage = events.filter((event) => event.type === "usage");
      expect(usage).toHaveLength(3);
      expect(usage[0]).toMatchObject({
        type: "usage",
        sessionId: session.id,
        usage: {
          id: "vibe:action-1",
          scope: "turn",
          inputTokens: 100,
          outputTokens: 20,
          cachedInputTokens: 40,
          totalTokens: 120,
        },
      });
      expect(usage[1]).toMatchObject({
        type: "usage",
        sessionId: session.id,
        usage: { scope: "turn", inputTokens: 7, outputTokens: 3, totalTokens: 10 },
      });
      expect(usage[2]).toMatchObject({
        type: "usage",
        sessionId: session.id,
        usage: { scope: "turn", inputTokens: 999, outputTokens: 99, totalTokens: 1098 },
      });
    } finally {
      unsubscribe();
      await provider.dispose();
      rmSync(home, { recursive: true, force: true });
    }
  });

  it("advertises session.tokenUsage and captures token_usage updates without double-counting legacy prompt usage", { timeout: 10_000 }, async () => {
    const script = `
      const readline = require("node:readline");
      const rl = readline.createInterface({ input: process.stdin });
      let sawTokenUsageCap = false;
      const send = (payload) => process.stdout.write(JSON.stringify(payload) + "\\n");
      rl.on("line", (line) => {
        if (!line.trim()) return;
        const msg = JSON.parse(line);
        if (msg.method === "initialize") {
          sawTokenUsageCap = Boolean(msg.params?.clientCapabilities?.session?.tokenUsage);
          send({ jsonrpc: "2.0", id: msg.id, result: { protocolVersion: 1, agentCapabilities: {} } });
        } else if (msg.method === "session/new") {
          send({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "sess-usage" } });
        } else if (msg.method === "session/prompt") {
          if (sawTokenUsageCap) {
            send({
              jsonrpc: "2.0",
              method: "session/update",
              params: {
                sessionId: "sess-usage",
                update: {
                  sessionUpdate: "token_usage",
                  usage: { totalTokens: 150, inputTokens: 120, outputTokens: 30, cachedReadTokens: 20 },
                },
              },
            });
          }
          send({
            jsonrpc: "2.0",
            id: msg.id,
            result: {
              stopReason: "end_turn",
              usage: { totalTokens: 999, inputTokens: 900, outputTokens: 99 },
            },
          });
        } else if (msg.id !== undefined) {
          send({ jsonrpc: "2.0", id: msg.id, result: {} });
        }
      });
    `;
    const provider = new AcpProvider({
      id: "codex-token-usage",
      providerType: "codex",
      name: "Codex",
      description: "Test token_usage",
      command: process.execPath,
      args: ["-e", script],
    });
    const events: ProviderEvent[] = [];
    const unsubscribe = provider.onEvent((event) => events.push(event));
    try {
      const session = await provider.startSession({
        threadId: "thread-token-usage",
        workingDirectory: process.cwd(),
        mode: "full-access",
      });
      await provider.sendTurn(session.id, "hello");
      const usage = events.filter((event) => event.type === "usage");
      expect(usage).toHaveLength(1);
      expect(usage[0]).toMatchObject({
        type: "usage",
        sessionId: session.id,
        usage: {
          scope: "turn",
          inputTokens: 120,
          outputTokens: 30,
          cachedInputTokens: 20,
          totalTokens: 150,
        },
      });
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });
});
