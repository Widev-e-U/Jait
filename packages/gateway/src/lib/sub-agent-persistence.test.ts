import { describe, expect, it, vi } from "vitest";
import { createCheckpointSerializer, serializePersistedToolCalls } from "./persisted-tool-calls.js";
import { extractSubAgentPayloads, prepareCheckpointCalls, stripSubAgentPayloads } from "./sub-agent-persistence.js";

const fullSubAgentData = {
  subAgentId: "sub-1",
  content: "full body text",
  performative: "delegation",
  rounds: 3,
  durationMs: 1200,
  segments: [{ type: "text", text: "hello" }],
  toolCalls: [{ callId: "call-1", tool: "file.read" }],
};

describe("extractSubAgentPayloads", () => {
  it("returns [] for empty, null, or invalid JSON", () => {
    expect(extractSubAgentPayloads(undefined)).toEqual([]);
    expect(extractSubAgentPayloads(null)).toEqual([]);
    expect(extractSubAgentPayloads("")).toEqual([]);
    expect(extractSubAgentPayloads("not-json")).toEqual([]);
  });

  it("extracts a sub-agent payload from an array of tool calls", () => {
    const toolCalls = JSON.stringify([
      { callId: "call-1", tool: "file.read", data: { path: "a.ts" } },
      { callId: "call-2", tool: "agent", data: fullSubAgentData },
    ]);

    const payloads = extractSubAgentPayloads(toolCalls);
    expect(payloads).toHaveLength(1);
    expect(payloads[0]).toEqual({
      subAgentId: "sub-1",
      content: "full body text",
      performative: "delegation",
      rounds: 3,
      durationMs: 1200,
      segments: fullSubAgentData.segments,
      toolCalls: fullSubAgentData.toolCalls,
    });
  });

  it("falls back to partialContent when content is absent", () => {
    const toolCalls = JSON.stringify([
      { callId: "call-1", tool: "agent", data: { subAgentId: "sub-2", partialContent: "partial body" } },
    ]);

    const payloads = extractSubAgentPayloads(toolCalls);
    expect(payloads[0]?.content).toBe("partial body");
  });

  it("handles a single (non-array) tool-call object", () => {
    const toolCalls = JSON.stringify({ callId: "call-1", tool: "agent", data: fullSubAgentData });

    const payloads = extractSubAgentPayloads(toolCalls);
    expect(payloads).toHaveLength(1);
    expect(payloads[0]?.subAgentId).toBe("sub-1");
  });

  it("skips entries without a subAgentId", () => {
    const toolCalls = JSON.stringify([
      { callId: "call-1", tool: "file.read", data: { path: "a.ts" } },
      { callId: "call-2", tool: "agent", data: { subAgentId: "sub-1" } },
    ]);

    const payloads = extractSubAgentPayloads(toolCalls);
    expect(payloads).toHaveLength(1);
    expect(payloads[0]?.subAgentId).toBe("sub-1");
  });

  it("ignores non-object entries and non-object data", () => {
    const toolCalls = JSON.stringify([
      "plain-string",
      { callId: "call-1", tool: "agent", data: "not-an-object" },
      { callId: "call-2", tool: "agent", data: { subAgentId: "sub-1" } },
    ]);

    const payloads = extractSubAgentPayloads(toolCalls);
    expect(payloads).toHaveLength(1);
    expect(payloads[0]?.subAgentId).toBe("sub-1");
  });
});

describe("stripSubAgentPayloads", () => {
  it("returns undefined for empty, null, or invalid JSON", () => {
    expect(stripSubAgentPayloads(undefined)).toBeUndefined();
    expect(stripSubAgentPayloads(null)).toBeUndefined();
    expect(stripSubAgentPayloads("")).toBeUndefined();
    expect(stripSubAgentPayloads("not-json")).toBeUndefined();
  });

  it("replaces full sub-agent data with a lightweight stub", () => {
    const toolCalls = JSON.stringify([
      { callId: "call-1", tool: "file.read", data: { path: "a.ts" } },
      { callId: "call-2", tool: "agent", data: fullSubAgentData },
    ]);

    const stripped = stripSubAgentPayloads(toolCalls)!;
    const parsed = JSON.parse(stripped) as Array<Record<string, unknown>>;

    expect(parsed).toHaveLength(2);
    // Non-sub-agent entry is untouched.
    expect(parsed[0]).toEqual({ callId: "call-1", tool: "file.read", data: { path: "a.ts" } });
    // Sub-agent entry keeps only the stub fields.
    expect(parsed[1]).toEqual({
      callId: "call-2",
      tool: "agent",
      data: { subAgentId: "sub-1", performative: "delegation", rounds: 3, durationMs: 1200 },
    });
  });

  it("keeps only the subAgentId when optional fields are absent", () => {
    const toolCalls = JSON.stringify([
      { callId: "call-1", tool: "agent", data: { subAgentId: "sub-1", content: "body" } },
    ]);

    const parsed = JSON.parse(stripSubAgentPayloads(toolCalls)!) as Array<Record<string, unknown>>;
    expect(parsed[0]?.data).toEqual({ subAgentId: "sub-1" });
  });

  it("handles a single (non-array) tool-call object", () => {
    const toolCalls = JSON.stringify({ callId: "call-1", tool: "agent", data: fullSubAgentData });

    const parsed = JSON.parse(stripSubAgentPayloads(toolCalls)!) as Record<string, unknown>;
    expect(parsed["data"]).toEqual({
      subAgentId: "sub-1",
      performative: "delegation",
      rounds: 3,
      durationMs: 1200,
    });
  });

  it("leaves entries without a subAgentId unchanged", () => {
    const toolCalls = JSON.stringify([
      { callId: "call-1", tool: "file.read", data: { path: "a.ts" } },
    ]);

    expect(stripSubAgentPayloads(toolCalls)).toBe(toolCalls);
  });
});

describe("assistant checkpoint reuse", () => {
  it("matches fresh compaction after edits, reordering, growth and shrinking", () => {
    const serialize = createCheckpointSerializer();
    const calls = Array.from({ length: 140 }, (_, i) => ({
      callId: `call-${i}`, tool: "read", args: { path: "original" }, ok: true,
      message: "α".repeat(3_000), data: { output: "x".repeat(5_000) },
    }));
    const agent = { callId: "nested", tool: "agent", data: { ...fullSubAgentData } };
    function check() {
      const json = JSON.stringify([agent, ...calls]);
      expect(prepareCheckpointCalls(json, serialize)).toEqual({
        toolCalls: serializePersistedToolCalls(stripSubAgentPayloads(json)),
        payloads: extractSubAgentPayloads(json),
      });
    }
    check();
    // A repeat should parse just the checkpoint, never reparse bounded fields.
    const repeated = JSON.stringify([agent, ...calls]);
    const parse = vi.spyOn(JSON, "parse");
    try {
      prepareCheckpointCalls(repeated, serialize);
      expect(parse).toHaveBeenCalledTimes(1);
    } finally {
      parse.mockRestore();
    }
    agent.data.content = "changed body, same stub";
    calls[0]!.args.path = "changed";
    calls[12]!.data.output = "new result";
    calls.push({ ...calls[1]!, callId: "appended" });
    check();
    calls.reverse();
    check();
    calls.length = 1;
    check();
  });

  it("keeps calls after an entry that exceeds the checkpoint cache budget", () => {
    const serialize = createCheckpointSerializer();
    const calls = [
      { callId: "large", tool: "read", output: "x".repeat(8 * 1024 * 1024) },
      { callId: "last", tool: "list", ok: true },
    ];
    const saved = serialize(calls);
    expect(saved).toBe(serializePersistedToolCalls(JSON.stringify(calls)));
    expect(JSON.parse(saved).map((call: { callId: string }) => call.callId)).toEqual(["large", "last"]);
  });

  it("handles malformed and legacy checkpoints without losing agent history", () => {
    const serialize = createCheckpointSerializer();
    expect(prepareCheckpointCalls("{", serialize)).toEqual({ toolCalls: null, payloads: [] });
    expect(prepareCheckpointCalls("[null]", serialize)).toEqual({ toolCalls: "[null]", payloads: [] });
    const legacy = JSON.stringify({ tool: "agent", data: fullSubAgentData });
    expect(prepareCheckpointCalls(legacy, serialize)).toEqual({ toolCalls: "[]", payloads: [fullSubAgentData] });
  });
});
