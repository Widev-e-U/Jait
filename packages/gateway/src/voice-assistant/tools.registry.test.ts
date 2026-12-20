import { describe, expect, it, vi } from "vitest";
import { getVoiceToolSchemas, executeVoiceTool, getVoiceToolImage, getVoiceToolCallStatus } from "./tools.js";
import type { ToolRegistry } from "../tools/registry.js";
import type { ToolDefinition, ToolResult } from "../tools/contracts.js";
import { createSurfacesStartTool } from "../tools/surface-tools.js";
import { validateToolInput } from "../tools/validate.js";
import type { SurfaceRegistry } from "../surfaces/registry.js";

function fakeTool(name: string, tier: "core" | "standard" | "external"): ToolDefinition {
  return {
    name,
    description: `desc for ${name}`,
    parameters: { type: "object", properties: {} },
    tier,
    execute: async () => ({ ok: true, message: "ok" }),
  };
}

function fakeRegistry(tools: ToolDefinition[]): ToolRegistry {
  return { list: () => tools } as unknown as ToolRegistry;
}

describe("getVoiceToolSchemas registry merge", () => {
  it("includes built-in voice tools plus registry tools, excluding external tier", () => {
    const registry = fakeRegistry([
      fakeTool("file.read", "core"),
      fakeTool("terminal.run", "standard"),
      fakeTool("mcp.external", "external"),
    ]);

    const schemas = getVoiceToolSchemas(registry);
    const names = schemas.map((s) => s.name);

    expect(names.filter((name) => !/^[a-zA-Z0-9_-]+$/.test(name))).toEqual([]);

    // Built-in voice tools present
    expect(names).toContain("get_time_and_date");
    expect(names).toContain("select_project");
    expect(names).toContain("stop_voice");
    expect(names).toContain("list_background_tasks");
    expect(names).toContain("cancel_background_task");

    // Registry tools present (non-external)
    expect(names).toContain("file_read");
    expect(names).toContain("terminal_run");

    // External tier excluded
    expect(names).not.toContain("mcp_external");
  });

  it("exports the surface start schema without unsupported root composition", () => {
    const tool = createSurfacesStartTool({} as SurfaceRegistry);
    const schema = getVoiceToolSchemas(fakeRegistry([tool])).find(({ name }) => name === "surfaces_start");

    expect(schema?.parameters).toMatchObject({ type: "object", required: ["type"] });
    expect(schema?.parameters).not.toHaveProperty("allOf");
    expect(validateToolInput(tool.parameters, { type: "browser" }).valid).toBe(false);
  });

  it("caps deeply nested registry schemas before they reach the realtime provider", () => {
    let deep: Record<string, unknown> = { type: "string", description: "leaf" };
    for (let i = 0; i < 20; i++) deep = { type: "object", properties: { child: deep } };
    const tool = { ...fakeTool("deep.tool", "core"), parameters: { type: "object", properties: { child: deep } } };
    const schema = getVoiceToolSchemas(fakeRegistry([tool])).find(({ name }) => name === "deep_tool");
    const depth = (value: unknown): number => Array.isArray(value)
      ? 1 + Math.max(0, ...value.map(depth))
      : value !== null && typeof value === "object"
        ? 1 + Math.max(0, ...Object.values(value).map(depth))
        : 0;
    expect(schema).toBeDefined();
    expect(depth(schema!.parameters)).toBeLessThanOrEqual(10);
  });

  it("built-in voice tools win on name collisions with registry tools", () => {
    const registry = fakeRegistry([fakeTool("get_time_and_date", "core")]);
    const schemas = getVoiceToolSchemas(registry);
    const matches = schemas.filter((s) => s.name === "get_time_and_date");
    expect(matches).toHaveLength(1);
  });

  it("maps aliases to the original tools without shadowing valid names or built-ins", () => {
    const registry = fakeRegistry([
      fakeTool("file.read", "core"),
      fakeTool("file/read", "core"),
      fakeTool("file_read", "core"),
      fakeTool("stop.voice", "core"),
      fakeTool("mcp.external", "external"),
    ]);
    const canonicalNames = new Map<string, string>();
    getVoiceToolSchemas(registry, canonicalNames);

    expect(canonicalNames.get("file_read")).toBe("file_read");
    expect(canonicalNames.get("file_read_2")).toBe("file.read");
    expect(canonicalNames.get("file_read_3")).toBe("file/read");
    expect(canonicalNames.get("stop_voice")).toBe("stop_voice");
    expect(canonicalNames.get("stop_voice_2")).toBe("stop.voice");
    expect(canonicalNames.has("mcp_external")).toBe(false);
  });

  it("returns only built-ins when no registry is provided", () => {
    const schemas = getVoiceToolSchemas();
    expect(schemas.length).toBeGreaterThan(0);
    expect(schemas.every((s) => s.type === "function")).toBe(true);
    const names = schemas.map((s) => s.name);
    expect(names).toContain("list_background_tasks");
    expect(names).toContain("cancel_background_task");
  });
});

describe("voice tool visual results", () => {
  it("keeps screenshot bytes out of text and exposes them separately", async () => {
    const structured: ToolResult = {
      ok: true,
      message: "Desktop captured.",
      data: { pngBase64: "cG5nLWJ5dGVz", width: 1920, height: 1080 },
    };
    const onToolResult = vi.fn();
    const result = await executeVoiceTool("screen.share", { action: "observe" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => structured),
      onToolResult,
    });

    expect(result).toContain("Desktop captured.");
    expect(result).toContain('"width":1920');
    expect(result).not.toContain("cG5nLWJ5dGVz");
    expect(onToolResult).toHaveBeenCalledWith("screen.share", structured);
    expect(getVoiceToolImage(structured)).toEqual({ base64: "cG5nLWJ5dGVz", mimeType: "image/png" });
  });

  it("supports nested screenshots and non-enumerable model images", () => {
    const nested: ToolResult = {
      ok: true,
      message: "Captured",
      data: { screenshot: { pngBase64: "bmVzdGVk", width: 10, height: 20 } },
    };
    expect(getVoiceToolImage(nested)).toEqual({ base64: "bmVzdGVk", mimeType: "image/png" });

    const modelImage: ToolResult = {
      ok: true, message: "Image", data: { base64: "bW9kZWw=", mimeType: "image/png", inline: true },
    };
    Object.defineProperty(modelImage, "modelImage", {
      value: { base64: "bW9kZWw=", mimeType: "image/png" },
      enumerable: false,
    });
    expect(getVoiceToolImage(modelImage)).toEqual({ base64: "bW9kZWw=", mimeType: "image/png" });
  });

  it("retains image detection and strips bytes after a remote JSON round-trip", async () => {
    const local: ToolResult = {
      ok: true, message: "Image", data: { base64: "cmVtb3Rl", mimeType: "image/png", inline: true },
    };
    Object.defineProperty(local, "modelImage", {
      value: { base64: "cmVtb3Rl", mimeType: "image/png" }, enumerable: false,
    });
    const remote = JSON.parse(JSON.stringify(local)) as ToolResult;
    expect(remote.modelImage).toBeUndefined();
    expect(getVoiceToolImage(remote)).toEqual({ base64: "cmVtb3Rl", mimeType: "image/png" });
    const output = await executeVoiceTool("image.view", { path: "image.png" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => remote),
    });
    expect(output).not.toContain("cmVtb3Rl");
    expect(output).toContain('"mimeType":"image/png"');
  });

  it("sanitizes remote image.view results with missing or generic mime types", async () => {
    const pngBase64 = "iVBORw0KGgo=";
    const remote: ToolResult = {
      ok: true,
      message: "Read 8 bytes from /tmp/image.png",
      data: { path: "/tmp/image.png", base64: pngBase64, size: 8 },
    };
    expect(getVoiceToolImage(remote, "image.view")).toEqual({ base64: pngBase64, mimeType: "image/png" });
    const output = await executeVoiceTool("image.view", { path: "/tmp/image.png" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => remote),
    });
    expect(output).not.toContain(pngBase64);
    expect(output).toContain('"size":8');

    const dataUri: ToolResult = {
      ok: true,
      message: `data:image/png;base64,${pngBase64}`,
      data: { bytes: 8 },
    };
    expect(getVoiceToolImage(dataUri, "image.view")).toEqual({ base64: pngBase64, mimeType: "image/png" });
    const dataUriOutput = await executeVoiceTool("image.view", { path: "/tmp/image.png" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => dataUri),
    });
    expect(dataUriOutput).not.toContain(pngBase64);
    expect(dataUriOutput).not.toContain("data:image");

    const fallbackDataUri: ToolResult = {
      ok: true,
      message: `data:application/octet-stream;base64,${pngBase64}`,
      data: { bytes: 8 },
    };
    expect(getVoiceToolImage(fallbackDataUri, "image.view")).toEqual({ base64: pngBase64, mimeType: "image/png" });
    const fallbackOutput = await executeVoiceTool("image.view", { path: "/tmp/image.png" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => fallbackDataUri),
    });
    expect(fallbackOutput).not.toContain(pngBase64);
    expect(fallbackOutput).not.toContain("data:application");

    const unknownBase64 = "AAECAwQ=";
    const unknownDataUri: ToolResult = {
      ok: true,
      message: `data:application/octet-stream;base64,${unknownBase64}`,
      data: { bytes: 5 },
    };
    expect(getVoiceToolImage(unknownDataUri, "image.view")).toBeUndefined();
    const unknownOutput = await executeVoiceTool("image.view", { path: "/tmp/image.jxl" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => unknownDataUri),
    });
    expect(unknownOutput).not.toContain(unknownBase64);
    expect(unknownOutput).toContain("format is unsupported");

    const unknownData: ToolResult = {
      ok: true,
      message: "Read 5 bytes from /tmp/image.jxl",
      data: { path: "/tmp/image.jxl", base64: unknownBase64, size: 5 },
    };
    expect(getVoiceToolImage(unknownData, "image.view")).toBeUndefined();
    const unknownDataOutput = await executeVoiceTool("image.view", { path: "/tmp/image.jxl" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => unknownData),
    });
    expect(unknownDataOutput).not.toContain(unknownBase64);
    expect(unknownDataOutput).toContain("format is unsupported");
  });

  it("strips oversized remote image bytes before they reach text output", async () => {
    const pngBase64 = `iVBORw0KGgo${"A".repeat(12_000_000)}`;
    const remote: ToolResult = {
      ok: true,
      message: "Read 9000000 bytes from /tmp/large.png",
      data: { path: "/tmp/large.png", base64: pngBase64, size: 9_000_000 },
    };
    const output = await executeVoiceTool("image.view", { path: "/tmp/large.png" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => remote),
    });
    expect(output.length).toBeLessThan(1000);
    expect(output).not.toContain(pngBase64.slice(0, 64));
    expect(output).toContain("exceeds the voice image size limit");
    expect(getVoiceToolImage(remote, "image.view")).toBeUndefined();
  });

  it("does not attach visual bytes to a blocked result", async () => {
    const blocked: ToolResult = { ok: false, message: "Consent denied", data: { pngBase64: "c2VjcmV0" } };
    const result = await executeVoiceTool("computer.observe", { sessionId: "lease" }, {
      config: {} as any,
      toolExecutor: vi.fn(async () => blocked),
    });
    expect(result).toBe("Tool blocked: Consent denied");
    expect(getVoiceToolImage(blocked)).toBeUndefined();
  });
});

describe("voice tool activity status", () => {
  it("keeps target approval pending visible and distinguishes failed calls", () => {
    expect(getVoiceToolCallStatus("screen.share", "Waiting for the device to approve the share.", {
      ok: true, message: "Waiting", data: { pendingApproval: true },
    })).toBe("approval_required");
    expect(getVoiceToolCallStatus("screen.share", "Tool blocked: Waiting for the device to approve the screen share.", {
      ok: false, message: "Waiting for the device to approve the screen share.",
    })).toBe("approval_required");
    expect(getVoiceToolCallStatus("screen.share", "Tool blocked: Consent denied", {
      ok: false, message: "Consent denied",
    })).toBe("failed");
    expect(getVoiceToolCallStatus("screen.share", "Desktop captured.", {
      ok: true, message: "Desktop captured.",
    })).toBe("completed");
  });
});

describe("executeVoiceTool consent routing", () => {
  it("routes non-built-in tools through the toolExecutor with requestedBy voice-assistant", async () => {
    const executor = vi.fn(async (_name: string, _input: unknown, ctx: any): Promise<ToolResult> => {
      expect(ctx.requestedBy).toBe("voice-assistant");
      expect(ctx.sessionId).toBe("sess-1");
      expect(ctx.actionId).toBe("act-1");
      expect(ctx.projectRoot).toBe("/proj");
      return { ok: true, message: "done", data: { ok: true } };
    });

    const result = await executeVoiceTool("file.read", { path: "/x" }, {
      config: {} as any,
      toolExecutor: executor,
      sessionId: "sess-1",
      actionId: "act-1",
      projectRoot: "/proj",
      userId: "u1",
    });

    expect(executor).toHaveBeenCalledTimes(1);
    expect(executor).toHaveBeenCalledWith(
      "file.read",
      { path: "/x" },
      expect.objectContaining({ requestedBy: "voice-assistant" }),
    );
    expect(result).toContain("done");
  });

  it("returns blocked message when executor returns ok:false", async () => {
    const executor = vi.fn(async () => ({ ok: false, message: "consent denied" }));
    const result = await executeVoiceTool("file.write", { path: "/x" }, {
      config: {} as any,
      toolExecutor: executor,
    });
    expect(result).toBe("Tool blocked: consent denied");
  });

  it("returns unknown tool when no executor is provided", async () => {
    const result = await executeVoiceTool("file.read", { path: "/x" }, { config: {} as any });
    expect(result).toBe("Unknown tool: file.read");
  });

  it("executes built-in tools locally without the executor", async () => {
    const executor = vi.fn();
    const result = await executeVoiceTool("get_time_and_date", {}, {
      config: {} as any,
      toolExecutor: executor,
    });
    expect(executor).not.toHaveBeenCalled();
    expect(typeof result).toBe("string");
  });
});
