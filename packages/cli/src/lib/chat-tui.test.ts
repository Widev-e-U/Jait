import { stripVTControlCharacters } from "node:util";
import { visibleWidth } from "@earendil-works/pi-tui";
import { describe, expect, test, vi } from "vitest";
import { renderChatHeader, renderWorkspaceLine, type ChatTuiContext } from "./chat-tui.js";
import { createEditorTheme, renderJaitLogoLines, theme } from "./tui-theme.js";

const context: ChatTuiContext = {
  sessionId: "session-1",
  role: "node",
  mode: "agent",
  runtimeMode: "supervised",
  nodeState: "connected",
  nodeMode: "background",
  version: "1.2.3",
};

describe("terminal header and status", () => {
  test("keeps the Jait mark and primary shortcuts together in three rows", () => {
    const header = renderChatHeader(80, context).map(stripVTControlCharacters);
    expect(header).toHaveLength(3);
    expect(header[0]).toContain("Jait  v1.2.3");
    expect(header[1]).toContain("/settings");
    expect(header[1]).toContain("ctrl+p");
    expect(header[2]).toContain("ctrl+o");
    expect(header[2]).toContain("ctrl+d");
    expect(renderJaitLogoLines().map(visibleWidth)).toEqual([4, 4, 4]);
    expect(createEditorTheme().borderColor).toBe(theme.accent);
  });

  test("reserves space for node status and the working folder on narrow terminals", () => {
    const path = "/work/" + "项目/".repeat(18) + "design";
    for (const width of [1, 8, 18, 19, 20, 21, 22, 24, 28, 32, 36, 40, 60, 80, 110]) {
      const row = renderWorkspaceLine(width, context, path, "branch");
      expect(visibleWidth(row)).toBeLessThanOrEqual(width);
      for (const line of renderChatHeader(width, context)) expect(visibleWidth(line)).toBeLessThanOrEqual(width);
      if (width >= 18) expect(stripVTControlCharacters(row)).toContain("background node");
      if (width >= 28) expect(stripVTControlCharacters(row)).toContain("design");
    }
  });

  test("state changes stay distinguishable without color", () => {
    vi.stubEnv("NO_COLOR", "1");
    try {
      expect(renderChatHeader(24, context).join("\n")).not.toContain("\x1b");
      expect(renderWorkspaceLine(64, { ...context, nodeMode: "session" }, "~/example", "main")).toContain("session node");
      expect(renderWorkspaceLine(64, { ...context, nodeState: "error" }, "~/example")).toContain("node error");
      expect(renderWorkspaceLine(64, { ...context, nodeState: "disconnected" }, "~/example")).toContain("reconnecting");
      expect(renderWorkspaceLine(64, { ...context, role: "gateway" }, "~/example", "main")).toBe("~/example (main)");
    } finally {
      vi.unstubAllEnvs();
    }
  });
});
