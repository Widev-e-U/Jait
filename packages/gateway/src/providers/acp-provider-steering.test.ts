import { describe, expect, it } from "vitest";
import { AcpProvider } from "./acp-provider.js";

// Exercise negotiation and turn ownership through the real SDK/JSON-RPC boundary.
function agentScript(supported: boolean, outcome: string, expectImage = false): string {
  return `
    const readline = require("node:readline");
    const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
    let pending;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const request = JSON.parse(line);
      if (request.method === "initialize") {
        send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [], _meta: { steering: { supported: ${supported} } } });
      } else if (request.method === "session/new") {
        send(request.id, { sessionId: "fake-session" });
      } else if (request.method === "session/prompt") {
        pending = request.id;
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "ready" } } } }) + "\\n");
      } else if (request.method === "_session/steering") {
        const valid = request.params.sessionId === "fake-session"
          && request.params.prompt[0].text === "steer message"
          && request.params._meta.steering.idleBehavior === "promptRequired"
          && (${expectImage} ? request.params.prompt.length === 2
            && request.params.prompt[1].type === "image"
            && request.params.prompt[1].mimeType === "image/png"
            && request.params.prompt[1].data === "AAAA" : request.params.prompt.length === 1);
        send(request.id, { outcome: valid ? ${JSON.stringify(outcome)} : "invalid-payload" });
        send(pending, { stopReason: "end_turn" });
      } else if (request.method === "session/cancel") {
        if (pending !== undefined) send(pending, { stopReason: "cancelled" });
      } else { send(request.id, {}); }
    });
  `;
}

describe("ACP steering negotiation", () => {
  it.each(["injected", "startedNewTurn", "promptRequired", "unknown"])("handles %s while retaining prompt ownership", async outcome => {
    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, outcome)] });
    try {
      const session = await provider.startSession({ threadId: "steering-test", workingDirectory: process.cwd() });
      expect(await provider.steerTurn(session.id, "steer message")).toBe(false);
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const steering = provider.steerTurn(session.id, "steer message");
        if (outcome === "unknown") await expect(steering).rejects.toThrow("unknown outcome");
        else expect(await steering).toBe(outcome !== "promptRequired");
        await turn;
        expect(await provider.steerTurn(session.id, "steer message")).toBe(false);
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  });

  it("sends image attachments as ACP image prompt parts and skips path-only attachments", async () => {
    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", agentScript(true, "injected", true)] });
    try {
      const session = await provider.startSession({ threadId: "steering-image", workingDirectory: process.cwd() });
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const unsubscribe = provider.onEvent(event => { if (event.type === "token") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      try {
        await started;
        const accepted = await provider.steerTurn(session.id, "steer message", undefined, [
          { name: "shot.png", mimeType: "image/png", data: "AAAA" },
          "/tmp/ignored-path.png",
        ]);
        expect(accepted).toBe(true);
        await turn;
      } finally { unsubscribe(); }
    } finally { await provider.dispose(); }
  });

  it("probes an unadvertised agent once, then falls back for a busy-rejecting agent", async () => {
    // Models mistral-vibe / muse-code-acp 0.1.x: no steering advertisement,
    // and a concurrent prompt is rejected while a turn is running.
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let attempts = 0;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, { protocolVersion: 1, agentInfo: { name: "vibe-acp", version: "3.2.4" }, agentCapabilities: {}, authMethods: [] });
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === "session/prompt") {
          attempts += 1;
          token("attempts:" + attempts);
          write({ id: request.id, error: { code: -31010, message: "A prompt is already running in this session. Wait for it to finish or cancel it, then send your message again." } });
          setTimeout(() => send(original, { stopReason: "end_turn" }), 30);
        } else if (request.method === "session/cancel") {
          if (original !== undefined) send(original, { stopReason: "cancelled" });
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({ id: "mistral-vibe", name: "Mistral Vibe", description: "Test", command: process.execPath, args: ["-e", script] });
    try {
      const session = await provider.startSession({ threadId: "busy-steering", workingDirectory: process.cwd() });
      const tokens: string[] = [];
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      provider.onEvent(event => {
        if (event.type === "token") {
          tokens.push(event.content);
          if (event.content === "ready") ready();
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      await expect(provider.steerTurn(session.id, "steer message")).rejects.toThrow(/already running/i);
      // Downgraded: later steers take the follow-up path without re-probing.
      expect(await provider.steerTurn(session.id, "second steer")).toBe(false);
      await turn;
      expect(tokens).toEqual(["ready", "attempts:1"]);
    } finally { await provider.dispose(); }
  });

  it("replays a late busy rejection once on the owned connection", async () => {
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let originalSettled = false;
      let steerAttempts = 0;
      const settleOriginal = () => {
        if (originalSettled || original === undefined) return;
        originalSettled = true;
        send(original, { stopReason: "end_turn" });
      };
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, { protocolVersion: 1, agentInfo: { name: "vibe-acp", version: "3.2.4" }, agentCapabilities: {}, authMethods: [] });
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === "session/prompt") {
          steerAttempts += 1;
          token("steer:" + steerAttempts);
          if (steerAttempts === 1) {
            // The acknowledgment window is 50ms. Reject after it with only the
            // busy code, so message-based classification cannot hide a regression.
            setTimeout(() => write({ id: request.id, error: { code: -31010, message: "Request rejected" } }), 100);
            setTimeout(settleOriginal, 140);
          } else {
            send(request.id, { stopReason: "end_turn" });
            settleOriginal();
          }
        } else if (request.method === "session/cancel") {
          if (original !== undefined) send(original, { stopReason: "cancelled" });
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({ id: "mistral-vibe", name: "Mistral Vibe", description: "Test", command: process.execPath, args: ["-e", script] });
    const tokens: string[] = [];
    let unsubscribe = () => {};
    try {
      const session = await provider.startSession({ threadId: "late-busy-steering", workingDirectory: process.cwd() });
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      unsubscribe = provider.onEvent(event => {
        if (event.type === "token") {
          tokens.push(event.content);
          if (event.content === "ready") ready();
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      expect(await provider.steerTurn(session.id, "steer message")).toBe(true);
      await turn;
      expect(tokens).toEqual(["ready", "steer:1", "steer:2"]);
    } finally {
      unsubscribe();
      await provider.dispose();
    }
  });

  it("steers an unadvertised queueing agent (native muse acp) via a concurrent prompt", async () => {
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, { protocolVersion: 1, agentInfo: { name: "muse", version: "1.5.0" }, agentCapabilities: {}, authMethods: [] });
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt") {
          const text = request.params.prompt[0].text;
          if (text === "original message") {
            original = request.id;
            token("ready");
          } else {
            token("saw:" + text);
            setTimeout(() => {
              send(original, { stopReason: "end_turn" });
              send(request.id, { stopReason: "end_turn" });
            }, 80);
          }
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id: "muse-code-1",
      providerType: "muse-code",
      name: "Muse Code",
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
    });
    try {
      const session = await provider.startSession({ threadId: "queueing-steer", workingDirectory: process.cwd() });
      const events: string[] = [];
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      expect(await provider.steerTurn(session.id, "steer message")).toBe(true);
      expect(events).not.toContain("turn.completed");
      await turn;
      expect(events).toEqual(["ready", "saw:steer message", "turn.completed"]);
    } finally { await provider.dispose(); }
  });

  it.each([
    { id: "codex", agentName: "codex-acp", extension: true },
    { id: "claude-code", agentName: "claude-agent-acp", extension: true },
    { id: "custom-extension", agentName: "Custom agent", extension: true, concurrentPromptSteering: true },
    { id: "custom-concurrent", agentName: "Custom agent", extension: false, concurrentPromptSteering: true },
    { id: "custom-agy-account", agentName: "Antigravity ACP Server", extension: false },
  ])("keeps the turn open for $id until steering settles", async ({ id, agentName, extension, concurrentPromptSteering }) => {
    const steeringMethod = extension ? "_session/steering" : "session/prompt";
    const steeringResult = extension ? { outcome: "injected" } : { stopReason: "end_turn" };
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      let steer;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, ${JSON.stringify({
            protocolVersion: 1,
            agentInfo: { name: agentName, version: "1.0.0" },
            ...(extension ? { _meta: { steering: { supported: true } } } : {}),
          })});
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt" && request.params.prompt[0].text === "original message") {
          original = request.id;
          token("ready");
        } else if (request.method === ${JSON.stringify(steeringMethod)} && original !== undefined && steer === undefined
          && request.params.sessionId === "fake-session" && request.params.prompt[0].text === "steer message"
          && request.params.prompt[1]?.type === "image" && request.params.prompt[1].data === "AAAA") {
          steer = request.id;
          send(original, { stopReason: "end_turn" });
          write({ id: "permission", method: "session/request_permission", params: {
            sessionId: "fake-session", toolCall: { toolCallId: "checkpoint", title: "Wait before responding" },
            options: [{ optionId: "allow", name: "Allow", kind: "allow_once" }],
          } });
        } else if (request.id === "permission" && request.result?.outcome?.optionId === "allow") {
          token("steered output");
          send(steer, ${JSON.stringify(steeringResult)});
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id,
      name: agentName,
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
      concurrentPromptSteering,
    });
    try {
      const session = await provider.startSession({ threadId: "concurrent-steering", workingDirectory: process.cwd() });
      expect(await provider.steerTurn(session.id, "steer message")).toBe(false);
      let ready!: () => void;
      let approve!: (requestId: string) => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      const approval = new Promise<string>(resolve => { approve = resolve; });
      const events: string[] = [];
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "tool.approval-required") {
          approve(event.requestId);
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;
      const steered = provider.steerTurn(session.id, "steer message", undefined, [
        { name: "shot.png", mimeType: "image/png", data: "AAAA" },
      ]);
      const requestId = await approval;
      await new Promise<void>(resolve => setImmediate(resolve));
      expect(events).toEqual(["ready"]);
      if (extension) {
        expect(await provider.steerTurn(session.id, "extra message")).toBe(false);
      } else {
        // Concurrent-prompt steering (Antigravity ACP Server) acknowledges as
        // soon as the prompt is accepted, without waiting for the whole turn to finish.
        expect(await steered).toBe(true);
        expect(events).toEqual(["ready"]);
      }
      await provider.respondToApproval(session.id, requestId, true);
      expect(await steered).toBe(true);
      await turn;
      expect(events).toEqual(["ready", "steered output", "turn.completed"]);
      expect(await provider.steerTurn(session.id, "steer message")).toBe(false);
    } finally { await provider.dispose(); }
  });

  it("acknowledges multiple concurrent-prompt steers mid-turn for Antigravity while keeping the turn open", async () => {
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      const steers = [];
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, { protocolVersion: 1, agentInfo: { name: "Antigravity ACP Server", version: "1.5.32" }, agentCapabilities: {}, authMethods: [] });
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt") {
          const text = request.params.prompt[0].text;
          if (text === "original message") {
            original = request.id;
            token("ready");
          } else {
            steers.push({ id: request.id, text });
            token("saw:" + text);
            if (steers.length === 2) {
              setTimeout(() => {
                send(original, { stopReason: "end_turn" });
                for (const entry of steers) send(entry.id, { stopReason: "end_turn" });
              }, 80);
            }
          }
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id: "antigravity-acp-1",
      providerType: "antigravity-acp",
      name: "Google Antigravity",
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
    });
    try {
      const session = await provider.startSession({ threadId: "agy-multi-steer", workingDirectory: process.cwd() });
      const events: string[] = [];
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      provider.onEvent(event => {
        if (event.type === "token") {
          events.push(event.content);
          if (event.content === "ready") ready();
        } else if (event.type === "turn.completed") {
          events.push(event.type);
        }
      });
      const turn = provider.sendTurn(session.id, "original message");
      await started;

      // Both steers must resolve true while the original turn is still running.
      expect(await provider.steerTurn(session.id, "first steer")).toBe(true);
      expect(events).not.toContain("turn.completed");
      expect(await provider.steerTurn(session.id, "second steer")).toBe(true);

      await turn;
      expect(events).toEqual(["ready", "saw:first steer", "saw:second steer", "turn.completed"]);
    } finally { await provider.dispose(); }
  });

  it("propagates immediate concurrent-prompt rejections without poisoning the active turn", async () => {
    const script = `
      const readline = require("node:readline");
      const write = (value) => console.log(JSON.stringify({ jsonrpc: "2.0", ...value }));
      const send = (id, result) => write({ id, result });
      const token = (text) => write({ method: "session/update", params: {
        sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text } },
      } });
      let original;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, { protocolVersion: 1, agentInfo: { name: "Antigravity ACP Server", version: "1.5.32" }, agentCapabilities: {}, authMethods: [] });
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt") {
          if (request.params.prompt[0].text === "original message") {
            original = request.id;
            token("ready");
          } else {
            write({ id: request.id, error: { code: -32603, message: "Session busy" } });
            setTimeout(() => send(original, { stopReason: "end_turn" }), 20);
          }
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({
      id: "antigravity-acp-2",
      providerType: "antigravity-acp",
      name: "Google Antigravity",
      description: "Test",
      command: process.execPath,
      args: ["-e", script],
    });
    try {
      const session = await provider.startSession({ threadId: "agy-busy-steer", workingDirectory: process.cwd() });
      let ready!: () => void;
      const started = new Promise<void>(resolve => { ready = resolve; });
      provider.onEvent(event => { if (event.type === "token" && event.content === "ready") ready(); });
      const turn = provider.sendTurn(session.id, "original message");
      await started;

      await expect(provider.steerTurn(session.id, "rejected steer")).rejects.toThrow(/Session busy/i);
      await expect(turn).resolves.toBeUndefined();
    } finally { await provider.dispose(); }
  });
  it("keeps the prompt slot owned by a continuation started from turn.completed", async () => {
    const script = `
      const readline = require("node:readline");
      const send = (id, result) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, result }) + "\\n");
      let prompts = 0;
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        if (request.method === "initialize") {
          send(request.id, { protocolVersion: 1, agentCapabilities: {}, authMethods: [] });
        } else if (request.method === "session/new") {
          send(request.id, { sessionId: "fake-session" });
        } else if (request.method === "session/prompt") {
          prompts += 1;
          const respond = () => send(request.id, { stopReason: "end_turn" });
          if (prompts === 1) respond(); else setTimeout(respond, 300);
        } else { send(request.id, {}); }
      });
    `;
    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", script] });
    try {
      const session = await provider.startSession({ threadId: "continuation-test", workingDirectory: process.cwd() });
      const stateOf = () => (provider as unknown as { sessions: Map<string, { promptInFlight?: boolean }> }).sessions.get(session.id);
      expect(stateOf()?.promptInFlight).toBeFalsy();
      let completions = 0;
      let continuation: Promise<void> | undefined;
      provider.onEvent(event => {
        if (event.type === "turn.completed" && ++completions === 1) {
          continuation = provider.sendTurn(session.id, "continue");
        }
      });
      await provider.sendTurn(session.id, "original message");
      // The first turn's finally has run; the continuation it flushed is
      // still awaiting the agent, so it must still own the prompt slot.
      expect(stateOf()?.promptInFlight).toBe(true);
      await continuation;
      expect(completions).toBe(2);
      expect(stateOf()?.promptInFlight).toBeFalsy();
    } finally { await provider.dispose(); }
  });
});

describe("ACP MCP transport configuration", () => {
  it("preserves stdio environment and remote headers across the SDK boundary", async () => {
    const expected = [
      { name: "local", command: "fixture-command", args: ["--fixture"], env: [{ name: "FIXTURE", value: "value" }] },
      { type: "http", name: "http", url: "https://http.invalid/mcp", headers: [{ name: "X-Fixture", value: "http" }] },
      { type: "sse", name: "sse", url: "https://sse.invalid/events", headers: [{ name: "X-Fixture", value: "sse" }] },
    ];
    const script = `
      const readline = require("node:readline");
      const expected = ${JSON.stringify(expected)};
      readline.createInterface({ input: process.stdin }).on("line", line => {
        const request = JSON.parse(line);
        let result = {};
        if (request.method === "initialize") result = { protocolVersion: 1, agentCapabilities: {}, authMethods: [] };
        if (request.method === "session/new") {
          if (JSON.stringify(request.params.mcpServers) !== JSON.stringify(expected)) {
            process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, error: { code: -32602, message: "MCP configuration was changed" } }) + "\\n");
            return;
          }
          result = { sessionId: "mcp-fixture" };
        }
        process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: request.id, result }) + "\\n");
      });
    `;
    const provider = new AcpProvider({ id: "codex", name: "Codex", description: "Test", command: process.execPath, args: ["-e", script] });
    try {
      const session = await provider.startSession({ threadId: "mcp-test", workingDirectory: process.cwd(), mode: "default", mcpServers: [
        { name: "local", transport: "stdio", command: "fixture-command", args: ["--fixture"], env: { FIXTURE: "value" } },
        { name: "http", transport: "http", url: "https://http.invalid/mcp", headers: { "X-Fixture": "http" } },
        { name: "sse", transport: "sse", url: "https://sse.invalid/events", headers: { "X-Fixture": "sse" } },
      ] });
      expect(session.status).toBe("running");
    } finally { await provider.dispose(); }
  });
});
