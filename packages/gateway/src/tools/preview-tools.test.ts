import { describe, expect, it, vi } from "vitest";
import { createPreviewInspectTool, createPreviewOpenTool, createPreviewRestartTool } from "./preview-tools.js";
import type { ToolContext } from "./contracts.js";
import { buildToolSchemas, buildTieredToolSchemas } from "./agent-loop.js";
import { createToolRegistry } from "./index.js";
import { BrowserProfileRequest } from "../services/browser-profiles.js";
import { SurfaceRegistry } from "../surfaces/registry.js";

describe("createPreviewOpenTool", () => {
  it("exposes browser tools while retaining legacy execution without duplicate schemas", () => {
    const tools = createToolRegistry(new SurfaceRegistry());
    const schemas = buildToolSchemas(tools);
    const names = new Set(schemas.map((schema) => schema.function.name));

    expect(names.has("browser_open")).toBe(true);
    expect(names.has("browser_inspect")).toBe(false);
    expect(tools.get("browser.inspect")).toBeDefined();
    expect(names.has("browser_status")).toBe(false);
    expect(tools.get("browser.status")).toBeDefined();
    expect(tools.rankSearch("browser preview session startup", { limit: 1 })[0]?.tool.name).toBe("browser.open");
    expect(names.has("preview_open")).toBe(false);
    expect(tools.get("preview.open")).toBeDefined();
    expect(tools.list().some(tool => tool.name.startsWith("preview."))).toBe(false);
    expect(names.has("preview_start")).toBe(false);
    const resumed = buildTieredToolSchemas(tools, undefined, { activatedToolNames: ["preview.open"] });
    expect(resumed.some(schema => schema.function.name === "browser_open")).toBe(true);
    expect(resumed.some(schema => schema.function.name === "preview_open")).toBe(false);
    expect(tools.isExecutable("browser.open", new Set(["preview.open"]))).toBe(false);
    expect(tools.isExecutable("preview.open", new Set(["browser.open"]))).toBe(false);
    expect(tools.isExecutable("browser.open", new Set(["browser.inspect"]))).toBe(false);
    expect(tools.isExecutable("browser.inspect", new Set(["browser.open"]))).toBe(false);
    const inspected = buildTieredToolSchemas(tools, undefined, { activatedToolNames: ["browser.inspect"] });
    expect(inspected.some(schema => schema.function.name === "browser_open")).toBe(true);
    expect(inspected.some(schema => schema.function.name === "browser_inspect")).toBe(false);
  });

  it("validates supplied URLs before starting the canonical browser tool", async () => {
    const registry = new SurfaceRegistry();
    const surface = { id: "browser-owned", type: "browser", state: "running", sessionId: "owned",
      getLiveViewInfo: () => ({ novncUrl: "live" }),
      navigate: vi.fn().mockResolvedValue({ url: "https://example.com/path", title: "Example", text: "Loaded", elements: [] }) };
    vi.spyOn(registry, "getSurface").mockReturnValue(undefined);
    const start = vi.spyOn(registry, "startSurface").mockResolvedValue(surface as any);
    const tools = createToolRegistry(registry);
    const context: ToolContext = { sessionId: "owned", userId: "owner", actionId: "action", projectRoot: "/project", requestedBy: "assistant" };
    expect(tools.get("browser.open")?.parameters.required ?? []).not.toContain("url");
    expect((await tools.execute("browser.open", { url: "about:blank" }, context)).ok).toBe(false);
    expect(start).not.toHaveBeenCalled();
    expect((await tools.execute("browser.open", { url: "https://example.com/path" }, context)).ok).toBe(true);
    expect(start).toHaveBeenCalledWith("browser", "browser-owned", {
      sessionId: "owned", projectRoot: "/project", userId: "owner", requireLiveView: true,
      browserProfile: new BrowserProfileRequest("owner", "agents"),
    });
    expect(surface.navigate).toHaveBeenCalledWith("https://example.com/path", undefined);
    expect((await tools.execute("browser.open", { url: "https://example.com/path" }, { ...context, sessionId: "" })).ok).toBe(false);
  });

  it("starts a managed preview and broadcasts panel state", async () => {
    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const mockSession = {
      id: "preview-session-123",
      sessionId: "session-123",
      status: "ready",
      url: "http://127.0.0.1:5173/",
      target: "3000",
      mode: "local",
      logs: [],
      browserEvents: [],
    };
    const previewService = {
      start: vi.fn().mockResolvedValue(mockSession),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const context: ToolContext = {
      sessionId: "session-123",
      actionId: "action-123",
      projectRoot: "/project/app",
      requestedBy: "assistant",
    };

    const result = await tool.execute({ target: "3000" }, context);

    expect(result.ok).toBe(true);
    expect(previewService.start).toHaveBeenCalledWith(
      expect.objectContaining({ sessionId: "session-123", target: "3000" }),
    );
    expect(sendUICommand).toHaveBeenCalledWith(
      {
        command: "dev-preview.open",
        data: { target: "3000", projectRoot: "/project/app" },
      },
      "session-123",
    );
    expect(broadcast).toHaveBeenCalledWith(
      "session-123",
      expect.objectContaining({
        type: "ui.state-sync",
        sessionId: "session-123",
        payload: {
          key: "dev-preview.panel",
          value: {
            open: true,
            target: "3000",
            projectRoot: "/project/app",
            displayState: "connected",
            displayTarget: "3000",
          },
        },
      }),
    );
    expect(set).toHaveBeenCalledWith("session-123", {
      "dev-preview.panel": {
        open: true,
        target: "3000",
        projectRoot: "/project/app",
        displayState: "connected",
        displayTarget: "3000",
      },
    });
  });

  it("uses the MCP session when starting previews from MCP calls", async () => {
    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        status: "ready",
        url: "http://127.0.0.1:8765/",
        target: "8765",
        mode: "url",
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const context: ToolContext = {
      sessionId: "mcp-session",
      actionId: "action-456",
      projectRoot: "/project/mcp",
      requestedBy: "mcp-client",
    };

    const result = await tool.execute({ target: "8765" }, context);

    expect(result.ok).toBe(true);
    expect(previewService.start).toHaveBeenCalledWith(
      expect.objectContaining({ sessionId: "mcp-session", target: "8765" }),
    );
    expect(sendUICommand).toHaveBeenCalledWith(
      {
        command: "dev-preview.open",
        data: { target: "8765", projectRoot: "/project/mcp" },
      },
      "mcp-session",
    );
    expect(broadcast).toHaveBeenCalledWith(
      "mcp-session",
      expect.objectContaining({
        type: "ui.state-sync",
        sessionId: "mcp-session",
      }),
    );
    expect(set).toHaveBeenCalledWith("mcp-session", {
      "dev-preview.panel": {
        open: true,
        target: "8765",
        projectRoot: "/project/mcp",
        displayState: "connected",
        displayTarget: "8765",
      },
    });
  });

  it("syncs the browser collaboration record when opening a preview", async () => {
    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        id: "preview-session-999",
        sessionId: "session-999",
        status: "ready",
        url: "/api/dev-proxy/4173/",
        mode: "local",
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const context: ToolContext = {
      sessionId: "session-999",
      actionId: "action-999",
      projectRoot: "/project/live",
      requestedBy: "assistant",
      userId: "user-999",
    };

    const result = await tool.execute({ projectRoot: "/project/live" }, context);

    expect(result.ok).toBe(true);
  });

  it("does not open the preview panel when preview start fails", async () => {
    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        id: "preview-session-error",
        sessionId: "session-error",
        status: "error",
        url: null,
        target: "3000",
        mode: "local",
        lastError: "Preview server did not become ready",
        logs: [],
        browserEvents: [],
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
    );

    const result = await tool.execute({ target: "3000" }, {
      sessionId: "session-error",
      actionId: "action-error",
      projectRoot: "/project/error",
      requestedBy: "assistant",
      userId: "user-error",
    });

    expect(result.ok).toBe(false);
    expect(result.message).toContain("Preview failed: Preview server did not become ready");
    expect(sendUICommand).not.toHaveBeenCalled();
    expect(broadcast).toHaveBeenCalledWith(
      "session-error",
      expect.objectContaining({
        type: "ui.state-sync",
        sessionId: "session-error",
        payload: {
          key: "dev-preview.panel",
          value: {
            open: false,
            target: null,
            projectRoot: "/project/error",
            displayState: "hidden",
            displayTarget: null,
          },
        },
      }),
    );
    expect(set).toHaveBeenCalledWith("session-error", {
      "dev-preview.panel": {
        open: false,
        target: null,
        projectRoot: "/project/error",
        displayState: "hidden",
        displayTarget: null,
      },
    });
  });

  it("does not open the preview panel when preview start fails", async () => {
    const sendUICommand = vi.fn();
    const broadcast = vi.fn();
    const set = vi.fn();
    const syncPreviewSession = vi.fn();
    const previewService = {
      start: vi.fn().mockResolvedValue({
        id: "preview-session-error",
        sessionId: "session-error",
        status: "error",
        url: null,
        target: "3000",
        mode: "local",
        lastError: "Preview server did not become ready",
        logs: [],
        browserEvents: [],
      }),
    };
    const tool = createPreviewOpenTool(
      { sendUICommand, broadcast } as any,
      { set } as any,
      previewService as any,
      { syncPreviewSession } as any,
    );

    const result = await tool.execute({ target: "3000" }, {
      sessionId: "session-error",
      actionId: "action-error",
      projectRoot: "/project/error",
      requestedBy: "assistant",
      userId: "user-error",
    });

    expect(result.ok).toBe(false);
    expect(result.message).toContain("Preview failed: Preview server did not become ready");
    expect(sendUICommand).not.toHaveBeenCalled();
    expect(syncPreviewSession).not.toHaveBeenCalled();
    expect(broadcast).toHaveBeenCalledWith(
      "session-error",
      expect.objectContaining({
        type: "ui.state-sync",
        sessionId: "session-error",
        payload: {
          key: "dev-preview.panel",
          value: {
            open: false,
            target: null,
            projectRoot: "/project/error",
            displayState: "hidden",
            displayTarget: null,
          },
        },
      }),
    );
    expect(set).toHaveBeenCalledWith("session-error", {
      "dev-preview.panel": {
        open: false,
        target: null,
        projectRoot: "/project/error",
        displayState: "hidden",
        displayTarget: null,
      },
    });
  });
});

describe("createPreviewInspectTool", () => {
  it("omits screenshots by default and reports browser error counts", async () => {
    const previewService = {
      get: vi.fn().mockReturnValue({ browserId: "preview-browser-session-1" }),
      assertAgentControl: vi.fn(),
      inspect: vi.fn().mockResolvedValue({
        status: "ready",
        url: "/api/dev-proxy/4173/",
        logs: [{ id: 1, stream: "system", text: "ready", timestamp: "2026-03-27T00:00:00.000Z" }],
        browserEvents: [
          { type: "console", text: "ready" },
          { type: "pageerror", text: "boom" },
          { type: "response", status: 500, url: "http://127.0.0.1:4173/api" },
        ],
        screenshot: "base64-image",
        page: { title: "Preview App" },
        snapshot: "Title: Preview App",
      }),
    };
    const tool = createPreviewInspectTool(previewService as any);

    const result = await tool.execute({}, {
      sessionId: "session-1",
      actionId: "action-1",
      projectRoot: "/project/app",
      requestedBy: "assistant",
    });

    expect(result.ok).toBe(true);
    expect(result.message).toContain("2 errors");
    expect(result.message).not.toContain("screenshot included");
    expect(result.data).toMatchObject({
      browserId: "preview-browser-session-1",
      status: "ready",
      screenshot: null,
      page: { title: "Preview App" },
      snapshot: "Title: Preview App",
    });
  });

  it("keeps screenshots when explicitly requested", async () => {
    const previewService = {
      get: vi.fn().mockReturnValue({ browserId: "preview-browser-session-1" }),
      assertAgentControl: vi.fn(),
      inspect: vi.fn().mockResolvedValue({
        status: "ready",
        url: "/api/dev-proxy/4173/",
        logs: [],
        browserEvents: [],
        screenshot: "base64-image",
        page: null,
        snapshot: null,
      }),
    };
    const tool = createPreviewInspectTool(previewService as any);

    const result = await tool.execute({ screenshot: true }, {
      sessionId: "session-1",
      actionId: "action-1",
      projectRoot: "/project/app",
      requestedBy: "assistant",
    });

    expect(result.ok).toBe(true);
    expect(result.message).toContain("screenshot included");
    expect(result.data).toMatchObject({
      screenshot: "base64-image",
    });
  });
});

describe("createPreviewRestartTool", () => {
  it("restarts the preview session", async () => {
    const restartedSession = {
      id: "preview-session-1",
      sessionId: "session-1",
      projectRoot: "/project/app",
      target: "http://127.0.0.1:5173/",
      status: "ready",
      url: "/noVNC/vnc_lite.html?path=api/live-view/38345/websockify",
      mode: "url",
      logs: [],
      browserEvents: [],
    };
    const previewService = {
      restart: vi.fn().mockResolvedValue(restartedSession),
    };
    const tool = createPreviewRestartTool(
      previewService as any,
    );

    const result = await tool.execute({}, {
      sessionId: "session-1",
      actionId: "action-1",
      projectRoot: "/project/app",
      requestedBy: "assistant",
      userId: "user-1",
    });

    expect(result.ok).toBe(true);
  });
});
