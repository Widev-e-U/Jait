import { stripVTControlCharacters } from "node:util";
import { visibleWidth } from "@earendil-works/pi-tui";
import { describe, expect, test, vi } from "vitest";
import type { ChatTuiContext } from "./chat-tui.js";
import { SettingsSelectorComponent } from "./settings-selector.js";
import { escapeFolderPath } from "./terminal-path.js";

const down = "\x1b[B";
const up = "\x1b[A";
const enter = "\r";
const esc = "\x1b";

function settings({
  mode = "session",
  remembered = false,
  height = 21,
  save = async () => {},
}: {
  mode?: "session" | "background" | "gateway";
  remembered?: boolean;
  height?: number;
  save?: () => Promise<void>;
} = {}) {
  const context: ChatTuiContext = {
    sessionId: "test",
    mode: "agent",
    runtimeMode: "supervised",
    nodeMode: mode === "gateway" ? undefined : mode,
    nodeState: mode === "gateway" ? undefined : "connected",
    providerLabel: "Jait",
    modelLabel: "Test model",
  };
  const apply = vi.fn(save);
  const done = vi.fn();
  const open = vi.fn();
  const selector = new SettingsSelectorComponent({
    current: () => context,
    folder: { path: "/workspace/example", isRemembered: () => remembered },
    requestRender: vi.fn(),
    availableRows: () => height,
    clean: (message) => stripVTControlCharacters(message).replaceAll("private-value", "[redacted]"),
    apply, done, open,
  });
  const press = (...keys: string[]) => keys.forEach((key) => selector.handleInput(key));
  const screen = (width = 90) => stripVTControlCharacters(selector.render(width).join("\n"));
  return { selector, context, apply, done, open, press, screen };
}

describe("terminal settings", () => {
  test.each([esc, "\x03"])("focus and cancellation do not change the saved node lifetime (%j)", (cancel) => {
    const { screen, press, apply, done, open } = settings({ mode: "background" });
    expect(screen()).toContain("→ Run in the background ✓");
    expect(screen()).toContain("one-time access");
    press(up);
    expect(screen()).toContain("→ Single chat session");
    expect(screen()).toContain("Run in the background ✓");
    press(cancel);
    expect(apply).not.toHaveBeenCalled();
    expect(open).not.toHaveBeenCalled();
    expect(done).toHaveBeenCalledOnce();
  });

  test("a failed save stays open, renders safely, and can be retried exactly once", async () => {
    const pending = Promise.withResolvers<void>();
    const { screen, press, apply, done } = settings({ save: () => pending.promise });
    press(down, enter, enter, up, esc);
    expect(apply).toHaveBeenCalledTimes(1);
    expect(apply).toHaveBeenCalledWith("background");
    expect(screen()).toContain("Saving");
    expect(done).not.toHaveBeenCalled();
    pending.reject(new Error("Service failed: \x1b[31mprivate-value\x1b[0m"));
    await pending.promise.catch(() => {});
    expect(screen()).toContain("Service failed: [redacted]");
    expect(screen()).toContain("Single chat session ✓");
    expect(screen()).not.toContain("private-value");
    apply.mockResolvedValue(undefined);
    press(enter);
    await Promise.resolve();
    expect(apply).toHaveBeenCalledTimes(2);
    expect(done).toHaveBeenCalledOnce();
  });

  test("a detached selector ignores a late completion", async () => {
    const pending = Promise.withResolvers<void>();
    const { selector, press, apply, done } = settings({ save: () => pending.promise });
    press("j", enter);
    selector.close();
    pending.resolve();
    await pending.promise;
    press(enter);
    expect(apply).toHaveBeenCalledOnce();
    expect(done).not.toHaveBeenCalled();
  });

  test.each([false, true])("folder changes are explicit and independent of node lifetime (remembered %s)", (remembered) => {
    const { screen, press, apply, done } = settings({ remembered });
    press(down, down, enter);
    expect(screen()).toContain("/workspace/example");
    expect(screen()).toContain(remembered ? "Remember this folder ✓" : "This session only ✓");
    press(down, esc);
    expect(screen()).toContain("→ Folder access");
    expect(apply).not.toHaveBeenCalled();
    expect(done).not.toHaveBeenCalled();
    press(enter, "k", enter);
    expect(apply).toHaveBeenCalledWith(remembered ? "once" : "remember");
    expect(apply).toHaveBeenCalledOnce();
  });

  test.each(["provider", "model", "effort", "mode"])("gateway settings route to the existing %s picker", (picker) => {
    const { screen, press, apply, open } = settings({ mode: "gateway" });
    expect(screen()).toContain("jait setup");
    expect(screen()).not.toContain("Run in the background");
    for (let i = 0; i < ["provider", "model", "effort", "mode"].indexOf(picker); i++) press(down);
    press(enter);
    expect(open).toHaveBeenCalledWith(picker);
    expect(apply).not.toHaveBeenCalled();
  });

  test("the current setting stays legible without color and every line fits on resize", () => {
    vi.stubEnv("NO_COLOR", "1");
    try {
      const { screen, selector, context, press } = settings();
      context.providerLabel = "分布式".repeat(80) + "\n\x1b[31m";
      for (const width of [24, 32, 40, 60, 80, 120]) {
        for (const line of selector.render(width)) {
          expect(line).not.toContain("\x1b");
          expect(visibleWidth(line)).toBeLessThanOrEqual(width);
        }
        expect(screen(width)).toContain("→ Single chat session ✓");
      }
      press(down, down, enter);
      expect(screen(32)).toContain("→ This session only ✓");
    } finally {
      vi.unstubAllEnvs();
    }
  });

  test("a narrow screen keeps the node choice and access level readable", () => {
    const { screen, press } = settings({ mode: "background" });
    expect(screen(24)).toMatch(/→ Run in the back.*✓/u);
    expect(screen(43)).toContain("This chat");
    expect(screen(43)).not.toContain("…");
    press(down, enter);
    expect(screen(43)).not.toContain("Remove saved trust");
    expect(screen(43)).not.toContain("…");
  });

  test.each([6, 9, 12, 14])("short terminals keep the focused choice and keys visible in %i rows", (height) => {
    const { selector, press, screen } = settings({ height });
    for (const label of ["Single chat session", "Run in the background", "Folder access", "Provider", "Model", "Reasoning effort", "Chat mode"]) {
      expect(selector.render(36).length).toBeLessThanOrEqual(height);
      expect(screen(36)).toContain(`→ ${label}`);
      expect(screen(36)).toContain("esc close");
      press(down);
    }
  });

  test("folder names cannot hide control or directional characters", () => {
    expect(escapeFolderPath("project\n\x1b[2J\u202e")).toBe("project\\u000a\\u001b[2J\\u202e");
  });
});

test("guidance can reveal and open a picker but cannot grant trust or change settings", () => {
  const { selector, screen, open, apply } = settings();
  expect(selector.guideTo("model")).toBe(true);
  expect(screen()).toContain("→ Model");
  expect(open).not.toHaveBeenCalled();
  expect(selector.guideTo("remember")).toBe(false);
  selector.openGuidedPicker();
  expect(open).toHaveBeenCalledWith("model");
  open.mockClear();
  expect(selector.guideTo("background")).toBe(true);
  expect(selector.guideTo("folder")).toBe(true);
  expect(selector.guideActions()).toEqual(["provider", "model", "effort", "mode"]);
  selector.openGuidedPicker();
  expect(open).not.toHaveBeenCalled();
  expect(apply).not.toHaveBeenCalled();
  selector.close();
  expect(selector.guideTo("provider")).toBe(false);
});
