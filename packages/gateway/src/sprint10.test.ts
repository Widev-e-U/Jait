import { describe, expect, it } from "vitest";
import { ScreenShareService } from "@jait/screen-share";
import { SurfaceRegistry } from "./surfaces/registry.js";
import { createToolRegistry } from "./tools/index.js";
import { handleMcpRequest } from "./routes/mcp-server.js";

describe("Sprint 10 — Screen Sharing (WebRTC control plane)", () => {
  it.each(["all", "deferred"] as const)("advertises the OS tool once in the %s MCP catalog", async (toolSet) => {
    const tools = createToolRegistry(new SurfaceRegistry(), { screenShare: new ScreenShareService() });
    const context = { sessionId: "screen-session" };
    const response = await handleMcpRequest(
      { jsonrpc: "2.0", id: 1, method: "tools/list" },
      tools, undefined, context, undefined, undefined, toolSet,
    );
    const names = (response.result as { tools: { name: string }[] }).tools.map(tool => tool.name);
    expect(names.filter(name => name === "os_tool")).toEqual(["os_tool"]);
    expect(names.every(Boolean)).toBe(true);
    expect(new Set(names).size).toBe(names.length);

    for (const name of ["os_tool", "os.tool"]) {
      const call = await handleMcpRequest(
        { jsonrpc: "2.0", id: 2, method: "tools/call", params: { name, arguments: { action: "state" } } },
        tools, undefined, context, undefined, undefined, toolSet,
      );
      expect(call.result).toMatchObject({ isError: false });
    }
  });

  it("registers Sprint 10 tools and returns full os_tool state", async () => {
    const screenShare = new ScreenShareService();
    const tools = createToolRegistry(new SurfaceRegistry(), { screenShare });

    expect(tools.listNames()).toContain("screen.share");
    expect(tools.listNames()).toContain("screen.capture");
    expect(tools.listNames()).toContain("screen.record");
    expect(tools.listNames()).toContain("os_tool");

    await tools.execute("os_tool", {
      action: "register-device",
      device: { id: "host-1", name: "Primary Desktop", platform: "desktop", capabilities: ["capture", "remote-input"] },
    }, {
      actionId: "a1",
      sessionId: "s1",
      projectRoot: "/project/Jait",
      requestedBy: "test",
    });

    await tools.execute("os_tool", {
      action: "register-device",
      device: { id: "viewer-1", name: "Phone", platform: "react-native", capabilities: ["view", "control"] },
    }, {
      actionId: "a2",
      sessionId: "s1",
      projectRoot: "/project/Jait",
      requestedBy: "test",
    });

    const share = await tools.execute("screen.share", {
      action: "start",
      hostDeviceId: "host-1",
      viewerDeviceIds: ["viewer-1"],
    }, {
      actionId: "a3",
      sessionId: "s1",
      projectRoot: "/project/Jait",
      requestedBy: "test",
    });

    const state = await tools.execute("os_tool", { action: "state" }, {
      actionId: "a4",
      sessionId: "s1",
      projectRoot: "/project/Jait",
      requestedBy: "test",
    });

    expect(state.ok).toBe(true);
    const payload = state.data as {
      devices: Array<{ id: string }>;
      activeSession: {
        hostDeviceId: string;
        viewers: Array<{ deviceId: string }>;
        controllerDeviceId: string | null;
        capabilities: { remoteInput: boolean };
      } | null;
    };
    expect(payload.devices).toHaveLength(2);
    // Agent-initiated shares are owned by their chat and await host approval.
    expect(share.ok).toBe(true);
    expect(payload.activeSession).toBeNull();
    const scopedSession = screenShare.getSessionForChat("s1");
    expect(scopedSession?.pendingApproval).toBe(true);
    expect(scopedSession?.hostDeviceId).toBe("host-1");
    expect(scopedSession?.viewers[0]?.deviceId).toBe("viewer-1");
    expect(scopedSession?.controllerDeviceId).toBe("viewer-1");
    expect(scopedSession?.capabilities.remoteInput).toBe(true);
  });

  it("keeps P2P under 100ms and falls back to TURN when degraded", async () => {
    const screenShare = new ScreenShareService();
    screenShare.registerDevice({ id: "host", name: "Desktop", platform: "desktop", authorized: true, capabilities: ["capture"] });
    screenShare.registerDevice({ id: "viewer", name: "Tablet", platform: "react-native", authorized: true, capabilities: ["view", "control"] });

    screenShare.startShare({ hostDeviceId: "host", viewerDeviceIds: ["viewer"] });
    screenShare.updateViewerTransport({ deviceId: "viewer", latencyMs: 82, preferP2P: true });

    let session = screenShare.getState().activeSession;
    expect(session?.transport.routeMode).toBe("p2p");
    expect(session?.transport.avgLatencyMs).toBeLessThan(100);

    screenShare.updateViewerTransport({ deviceId: "viewer", latencyMs: 180, preferP2P: true });
    session = screenShare.getState().activeSession;
    expect(session?.transport.routeMode).toBe("turn");
    expect(session?.transport.relayActive).toBe(true);
  });

  it("transfers control between authorized devices without restarting stream", () => {
    const screenShare = new ScreenShareService();
    screenShare.registerDevice({ id: "host", name: "Desktop", platform: "desktop", authorized: true, capabilities: ["capture"] });
    screenShare.registerDevice({ id: "phone", name: "Phone", platform: "react-native", authorized: true, capabilities: ["view", "control"] });
    screenShare.registerDevice({ id: "viewer-web", name: "Browser", platform: "web", authorized: true, capabilities: ["view"] });

    const started = screenShare.startShare({ hostDeviceId: "host", viewerDeviceIds: ["phone", "viewer-web"] });
    const sessionId = started.id;

    const transferred = screenShare.transferControl("phone");
    expect(transferred.id).toBe(sessionId);
    expect(transferred.controllerDeviceId).toBe("phone");
    expect(transferred.status).toBe("sharing");
  });
});
