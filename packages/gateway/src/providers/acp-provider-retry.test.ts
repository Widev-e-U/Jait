import { describe, expect, it } from "vitest";
import { AcpProvider } from "./acp-provider.js";
import type { ProviderEvent } from "./contracts.js";

const rateLimitError = "rate_limit_error: Rate limit exceeded. Please try again later.";

/** Fake ACP agent: the first N prompts fail with a rate-limit _meta and no output; then it recovers. */
function agentScript(failuresBeforeSuccess: number): string {
  return `
    const readline = require("node:readline");
    const failures = ${failuresBeforeSuccess};
    const meta = { jetbrains: { air: { version: 1, sessionFailure: { id: "turn:error", severity: "error", title: ${JSON.stringify(rateLimitError)} } } } };
    const send = (value) => process.stdout.write(JSON.stringify(value) + "\\n");
    let prompts = 0;
    readline.createInterface({ input: process.stdin }).on("line", (line) => {
      const request = JSON.parse(line);
      let result = {};
      if (request.method === "initialize") {
        result = { protocolVersion: 1, agentCapabilities: {}, authMethods: [] };
      } else if (request.method === "session/new") {
        result = { sessionId: "fake-session" };
      } else if (request.method === "session/prompt") {
        prompts++;
        if (prompts <= failures) {
          result = { stopReason: "end_turn", _meta: meta };
        } else {
          send({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "fake-session", update: { sessionUpdate: "agent_message_chunk", messageId: "reply", content: { type: "text", text: "Recovered." } } } });
          result = { stopReason: "end_turn" };
        }
      }
      send({ jsonrpc: "2.0", id: request.id, result });
    });
  `;
}

function provider(failuresBeforeSuccess: number): AcpProvider {
  return new AcpProvider({
    id: "opencode",
    name: "OpenCode",
    description: "Test",
    command: process.execPath,
    args: ["-e", agentScript(failuresBeforeSuccess)],
    providerRetryDelayMs: () => 0,
  });
}

describe("ACP provider retry", () => {
  it("retries a prompt that rate-limits before producing output, then completes", async () => {
    const acp = provider(2);
    const events: ProviderEvent[] = [];
    const unsubscribe = acp.onEvent((event) => events.push(event));
    try {
      const session = await acp.startSession({ threadId: "retry-repro", workingDirectory: process.cwd() });
      await acp.sendTurn(session.id, "hi");
      const retries = events.filter((event) => event.type === "provider_retry");
      expect(retries.map((event) => event.attempt)).toEqual([1, 2]);
      expect(events.some((event) => event.type === "session.error")).toBe(false);
      expect(events.some((event) => event.type === "turn.completed")).toBe(true);
      expect(events.filter((event) => event.type === "token").map((event) => event.content).join("")).toBe("Recovered.");
    } finally { unsubscribe(); await acp.dispose(); }
  });

  it("gives up after the bounded attempts and surfaces the last error", async () => {
    const acp = provider(99);
    const events: ProviderEvent[] = [];
    const unsubscribe = acp.onEvent((event) => events.push(event));
    try {
      const session = await acp.startSession({ threadId: "retry-repro", workingDirectory: process.cwd() });
      await expect(acp.sendTurn(session.id, "hi")).rejects.toThrow("Rate limit exceeded");
      expect(events.filter((event) => event.type === "provider_retry")).toHaveLength(5);
      expect(events.filter((event) => event.type === "session.error")).toHaveLength(1);
    } finally { unsubscribe(); await acp.dispose(); }
  });
});
