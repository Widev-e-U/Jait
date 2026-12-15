import { afterEach, describe, expect, it, vi } from "vitest";
import {
  BrowserSurface,
  createConsoleFloodGuard,
  pushBrowserRuntimeEvent,
  type BrowserDriver,
  type BrowserRuntimeEvent,
  resolveBrowserRuntimeMode,
  selectInitialBrowserPage,
  selectVisibleBrowserPage,
  selectPageAfterClose,
  isReusableBootstrapPageUrl,
} from "./browser.js";

const originalPlatform = process.platform;
const originalBunVersion = process.versions.bun;
const originalBrowserRuntime = process.env.BROWSER_RUNTIME;

function setPlatform(value: NodeJS.Platform): void {
  Object.defineProperty(process, "platform", {
    value,
    configurable: true,
  });
}

function setBunVersion(value: string | undefined): void {
  if (value === undefined) {
    delete (process.versions as NodeJS.ProcessVersions & { bun?: string }).bun;
    return;
  }
  Object.defineProperty(process.versions, "bun", {
    value,
    configurable: true,
  });
}

function setBrowserRuntimeEnv(value: string): void {
  if (value) {
    process.env.BROWSER_RUNTIME = value;
    return;
  }
  delete process.env.BROWSER_RUNTIME;
}

describe("resolveBrowserRuntimeMode", () => {
  afterEach(() => {
    vi.useRealTimers();
    setPlatform(originalPlatform);
    setBunVersion(originalBunVersion);
    if (originalBrowserRuntime === undefined) {
      delete process.env.BROWSER_RUNTIME;
    } else {
      process.env.BROWSER_RUNTIME = originalBrowserRuntime;
    }
  });

  it("keeps auto mode on Bun for Windows unless explicitly overridden", () => {
    setBrowserRuntimeEnv("");
    setPlatform("win32");
    setBunVersion("1.2.0");

    expect(resolveBrowserRuntimeMode()).toBe("auto");
  });

  it("uses node-bridge when explicitly configured", () => {
    setBrowserRuntimeEnv("node-bridge");
    setPlatform("win32");
    setBunVersion("1.2.0");

    expect(resolveBrowserRuntimeMode()).toBe("node-bridge");
  });

  it("uses in-process when explicitly configured", () => {
    setBrowserRuntimeEnv("in-process");
    setPlatform("win32");
    setBunVersion("1.2.0");

    expect(resolveBrowserRuntimeMode()).toBe("in-process");
  });
});

describe("BrowserSurface idle tracking", () => {
  it("reports idle age and live-view container metadata", async () => {
    const now = vi.spyOn(Date, "now").mockReturnValue(0);
    const close = vi.fn().mockResolvedValue(undefined);
    const driver: BrowserDriver = {
      navigate: vi.fn().mockResolvedValue(undefined),
      click: vi.fn().mockResolvedValue(undefined),
      typeText: vi.fn().mockResolvedValue(undefined),
      scroll: vi.fn().mockResolvedValue(undefined),
      select: vi.fn().mockResolvedValue(undefined),
      waitFor: vi.fn().mockResolvedValue(undefined),
      screenshot: vi.fn().mockResolvedValue("/tmp/screen.png"),
      snapshot: vi.fn().mockResolvedValue({
        url: "about:blank",
        title: "Blank",
        text: "",
        elements: [],
        activeElement: null,
        dialogs: [],
        obstruction: null,
      }),
      diagnose: vi.fn().mockResolvedValue({ selector: "#target", found: false }),
      getMetrics: vi.fn().mockResolvedValue({ sampledAt: new Date().toISOString() }),
      getEvents: vi.fn().mockReturnValue([]),
      close,
      liveView: {
        display: "container:jait-browser-sb-test",
        vncPort: 5900,
        websockifyPort: 6080,
        novncUrl: "http://127.0.0.1:6080/vnc_lite.html",
        containerName: "jait-browser-sb-test",
      },
    };
    const surface = new BrowserSurface("browser-test", {
      driverFactory: async () => driver,
    });

    await surface.start({ sessionId: "session-1", projectRoot: "/project" });
    now.mockReturnValue(5 * 60 * 1000);

    expect(surface.idleMs).toBe(5 * 60 * 1000);
    expect(surface.snapshot().metadata.liveViewContainerName).toBe("jait-browser-sb-test");

    await surface.describe();
    expect(surface.idleMs).toBe(0);

    await surface.stop();
    expect(close).toHaveBeenCalledOnce();
    now.mockRestore();
  });
});

describe("browser page capture during navigation", () => {
  it("retries a read interrupted by a redirect without navigating again", async () => {
    const page = { url: "https://example.test/redirected", title: "Redirected", text: "", elements: [] };
    const snapshot = vi.fn()
      .mockRejectedValueOnce(new Error("page.evaluate: Execution context was destroyed, most likely because of a navigation"))
      .mockResolvedValueOnce(page);
    const navigate = vi.fn().mockResolvedValue(undefined);
    const driver = { navigate, snapshot, close: vi.fn().mockResolvedValue(undefined) } as unknown as BrowserDriver;
    const surface = new BrowserSurface("redirect-browser", { driverFactory: async () => driver });
    await surface.start({ sessionId: "session-1", projectRoot: "/project" });
    try {
      expect(await surface.navigate("https://example.test/start")).toEqual(page);
      expect(navigate).toHaveBeenCalledTimes(1);
      expect(snapshot).toHaveBeenCalledTimes(2);
      expect(surface.snapshot().metadata).toMatchObject({ currentUrl: page.url, actionCount: 1 });
    } finally {
      await surface.stop();
    }
  });
});

describe("closed browser readiness", () => {
  it("refreshes the snapshot and reports unsupported driver operations", async () => {
    const reload = vi.fn(async () => {});
    const driver = { reload, snapshot: async () => ({ url: "https://example.test/", title: "Refreshed", text: "", elements: [] }),
      close: async () => {} } as unknown as BrowserDriver;
    const surface = new BrowserSurface("reload-browser", { driverFactory: async () => driver });
    await surface.start({ sessionId: "session-1", projectRoot: "/project" });
    try {
      expect(await surface.getDevToolsConnection()).toBeNull();
      expect((await surface.reload()).title).toBe("Refreshed");
      expect(reload).toHaveBeenCalledOnce();
      delete driver.reload;
      await expect(surface.reload()).rejects.toThrow("does not support refresh");
    } finally { await surface.stop(); }
  });

  it("uses the driver for history and reports unsupported drivers", async () => {
    const history = vi.fn().mockResolvedValue(undefined);
    const driver = {
      history, snapshot: vi.fn().mockResolvedValue({ url: "https://example.test/previous", title: "Previous", text: "", elements: [] }),
      close: vi.fn().mockResolvedValue(undefined),
    } as unknown as BrowserDriver;
    const surface = new BrowserSurface("history-browser", { driverFactory: async () => driver });
    await surface.start({ sessionId: "session-1", projectRoot: "/project" });
    expect((await surface.history("back")).url).toBe("https://example.test/previous");
    await surface.history("forward");
    expect(history.mock.calls.map(call => call[0])).toEqual(["back", "forward"]);
    delete driver.history;
    await expect(surface.history("back")).rejects.toThrow("does not support history");
    await surface.stop();
  });

  it("reports an ended driver as unavailable in state and snapshots", async () => {
    let connected = true;
    const driver = { isConnected: () => connected, close: async () => {} } as BrowserDriver;
    const surface = new BrowserSurface("ended-browser", { driverFactory: async () => driver });
    await surface.start({ sessionId: "owned-chat", projectRoot: "/project" });
    expect(surface.state).toBe("running");
    connected = false;
    expect(surface.state).toBe("error");
    expect(surface.snapshot().state).toBe("error");
    await surface.stop();
  });
});

describe("console flood guard", () => {
  function pushConsole(events: BrowserRuntimeEvent[], guard: ReturnType<typeof createConsoleFloodGuard>, text: string, level = "log"): void {
    pushBrowserRuntimeEvent(events, { type: "console", level, text }, guard);
  }

  it("falls back to the default window, threshold and clock when no options are given", () => {
    const guard = createConsoleFloodGuard();
    const events: BrowserRuntimeEvent[] = [];

    // Defaults: 60s window, 200 events, 30s cooldown, real clock.
    pushConsole(events, guard, "first");

    expect(events).toHaveLength(1);
    expect(events[0].text).toBe("first");
    expect(guard.isPaused()).toBe(false);
    expect(guard.state()).toMatchObject({ paused: false, resumesAt: null, dropped: 0 });
  });

  it("passes a normal volume of console events through untouched", () => {
    let now = 0;
    const guard = createConsoleFloodGuard({ windowMs: 1000, threshold: 4, cooldownMs: 5000, now: () => now });
    const events: BrowserRuntimeEvent[] = [];

    pushConsole(events, guard, "a");
    pushConsole(events, guard, "b");
    pushConsole(events, guard, "c");

    expect(events.map((e) => e.text)).toEqual(["a", "b", "c"]);
    expect(guard.state(now).paused).toBe(false);
  });

  it("pauses capture with a notice when a burst exceeds the window threshold", () => {
    let now = 0;
    const guard = createConsoleFloodGuard({ windowMs: 1000, threshold: 4, cooldownMs: 5000, now: () => now });
    const events: BrowserRuntimeEvent[] = [];

    for (let i = 1; i <= 4; i++) pushConsole(events, guard, `msg-${i}`);

    // 4th event within the window triggers the pause: it is dropped and
    // replaced by a warn notice.
    expect(guard.state(now).paused).toBe(true);
    expect(events.length).toBe(4);
    expect(events[3]).toMatchObject({
      type: "console",
      level: "warn",
    });
    expect(events[3].text).toContain("paused");
    expect(events[3].text).toContain("flood detected");
  });

  it("drops console events during the cooldown but keeps other event types", () => {
    let now = 0;
    const guard = createConsoleFloodGuard({ windowMs: 1000, threshold: 4, cooldownMs: 5000, now: () => now });
    const events: BrowserRuntimeEvent[] = [];

    for (let i = 1; i <= 4; i++) pushConsole(events, guard, `msg-${i}`);
    const pausedAt = events.length;

    pushConsole(events, guard, "spam-1");
    pushConsole(events, guard, "spam-2");
    expect(events.length).toBe(pausedAt); // dropped

    // Non-console events are unaffected while console capture is paused.
    pushBrowserRuntimeEvent(events, { type: "pageerror", level: "error", text: "boom" }, guard);
    pushBrowserRuntimeEvent(events, { type: "response", level: "warn", text: "HTTP 500", status: 500, url: "/x", method: "GET" }, guard);
    expect(events.length).toBe(pausedAt + 2);
  });

  it("resumes capture with a notice after the cooldown expires", () => {
    let now = 0;
    const guard = createConsoleFloodGuard({ windowMs: 1000, threshold: 4, cooldownMs: 5000, now: () => now });
    const events: BrowserRuntimeEvent[] = [];

    for (let i = 1; i <= 4; i++) pushConsole(events, guard, `msg-${i}`);
    expect(guard.state(now).paused).toBe(true);

    now += 5000; // cooldown expires
    expect(guard.state(now).paused).toBe(false);

    pushConsole(events, guard, "after-pause");
    expect(events[events.length - 2].text).toBe("Console capture resumed after flood pause.");
    expect(events[events.length - 1].text).toBe("after-pause");
    expect(guard.state(now).paused).toBe(false);
  });

  it("only counts events inside the sliding window toward the threshold", () => {
    let now = 0;
    const guard = createConsoleFloodGuard({ windowMs: 1000, threshold: 4, cooldownMs: 5000, now: () => now });
    const events: BrowserRuntimeEvent[] = [];

    pushConsole(events, guard, "a");
    now += 600;
    pushConsole(events, guard, "b");
    now += 600; // 'a' now falls out of the 1000ms window
    pushConsole(events, guard, "c");
    pushConsole(events, guard, "d");

    expect(guard.state(now).paused).toBe(false);
    expect(events.length).toBe(4);
  });
});

describe("selectInitialBrowserPage", () => {
  it("reuses an existing about:blank bootstrap page", async () => {
    const blankPage = { url: () => "about:blank" };
    const appPage = { url: () => "http://127.0.0.1:8000/" };
    const newPage = vi.fn().mockResolvedValue({ url: () => "about:blank" });

    await expect(selectInitialBrowserPage({
      pages: () => [blankPage, appPage],
      newPage,
    })).resolves.toBe(blankPage);

    expect(newPage).not.toHaveBeenCalled();
  });

  it("reuses an existing Chromium new-tab bootstrap page", async () => {
    const newTabPage = { url: () => "chrome://new-tab-page/" };
    const appPage = { url: () => "http://127.0.0.1:8000/" };
    const newPage = vi.fn().mockResolvedValue({ url: () => "about:blank" });

    await expect(selectInitialBrowserPage({
      pages: () => [newTabPage, appPage],
      newPage,
    })).resolves.toBe(newTabPage);

    expect(newPage).not.toHaveBeenCalled();
  });

  it("opens a page when there is no reusable blank page", async () => {
    const createdPage = { url: () => "about:blank" };
    const newPage = vi.fn().mockResolvedValue(createdPage);

    await expect(selectInitialBrowserPage({
      pages: () => [{ url: () => "http://127.0.0.1:8000/" }],
      newPage,
    })).resolves.toBe(createdPage);

    expect(newPage).toHaveBeenCalledOnce();
  });

  it("ignores closed pages when reusing a bootstrap page", async () => {
    const closedBlankPage = { isClosed: () => true, url: () => "about:blank" };
    const openBlankPage = { isClosed: () => false, url: () => "about:blank" };
    const newPage = vi.fn().mockResolvedValue({ url: () => "about:blank" });

    await expect(selectInitialBrowserPage({
      pages: () => [closedBlankPage, openBlankPage],
      newPage,
    })).resolves.toBe(openBlankPage);

    expect(newPage).not.toHaveBeenCalled();
  });
});


describe("visible browser tab selection", () => {
  it("follows the visible popup instead of automating a hidden original tab", async () => {
    const original = { isClosed: () => false, evaluate: vi.fn().mockResolvedValue({ visible: false, focused: false }) };
    const popup = { isClosed: () => false, evaluate: vi.fn().mockResolvedValue({ visible: true, focused: true }) };
    expect(await selectVisibleBrowserPage([original, popup], original)).toBe(popup);
    const { createRequire } = await import("node:module");
    const bridge = createRequire(import.meta.url)("./playwright-node-bridge.cjs");
    expect(await bridge.selectVisiblePage([original, popup], original)).toBe(popup);
    original.evaluate.mockResolvedValue({ visible: true, focused: true });
    expect(await selectVisibleBrowserPage([original, popup], popup)).toBe(popup);
    expect(await bridge.selectVisiblePage([original, popup], popup)).toBe(popup);
    popup.evaluate.mockRejectedValue(new Error("Tab closed"));
    expect(await selectVisibleBrowserPage([original, popup], original)).toBe(original);
    expect(await bridge.selectVisiblePage([original, popup], original)).toBe(original);
  });
});

describe("search engine start page and closing tabs", () => {
  const page = (url: string, closed = false) => ({ url: () => url, isClosed: () => closed });

  it("reuses the search engine start page a fresh Debian Chromium opens instead of leaving it as a tab", async () => {
    const { createRequire } = await import("node:module");
    const bridge = createRequire(import.meta.url)("./playwright-node-bridge.cjs");
    const startPage = page("https://start.duckduckgo.com/");
    const newPage = vi.fn();
    await expect(selectInitialBrowserPage({ pages: () => [startPage], newPage })).resolves.toBe(startPage);
    expect(newPage).not.toHaveBeenCalled();
    for (const check of [isReusableBootstrapPageUrl, bridge.isReusableBootstrapPageUrl]) {
      expect(check("https://start.duckduckgo.com/")).toBe(true);
      expect(check("https://duckduckgo.com/?q=teams")).toBe(false);
    }
  });

  it("returns to the opener after a sign-in popup closes, not to the first tab", async () => {
    const { createRequire } = await import("node:module");
    const bridge = createRequire(import.meta.url)("./playwright-node-bridge.cjs");
    const startPage = page("https://start.duckduckgo.com/");
    const app = page("https://partner.microsoft.com/dashboard");
    const popup = page("https://login.microsoftonline.com/common/oauth2", true);
    for (const select of [selectPageAfterClose, bridge.selectPageAfterClose]) {
      expect(select(popup, [app, popup], [startPage, app])).toBe(app);
      // Without history, still prefer a real page over a stray start page.
      expect(select(popup, [], [startPage, app])).toBe(app);
      expect(select(popup, [], [startPage])).toBe(startPage);
      expect(select(popup, [popup], [])).toBeUndefined();
    }
  });
});
