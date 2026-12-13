import { afterEach, describe, expect, it, vi } from "vitest";
import { access, copyFile, mkdir, mkdtemp, readdir, rm, writeFile, symlink } from "node:fs/promises";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";
import { chromium } from "playwright";
import { createBrowserRecordTool } from "./browser-tools.js";
import type { SurfaceRegistry } from "../surfaces/registry.js";
import type { ToolContext } from "./contracts.js";

const root = resolve(import.meta.dirname, "../../../../.jait/artifacts");
const directories: string[] = [];
afterEach(async () => { await Promise.all(directories.splice(0).map(path => rm(path, { recursive: true, force: true }))); });

async function fixture(screenshot: (path: string) => Promise<string>) {
  await mkdir(root, { recursive: true });
  const projectRoot = await mkdtemp(resolve(root, "record-test-"));
  directories.push(projectRoot);
  const context: ToolContext = { projectRoot, sessionId: "chat", actionId: "action", userId: "user", requestedBy: "test" };
  const session = { sessionId: "chat", browserId: "browser", controller: "agent", secretSafe: false };
  let listener: (id: string) => void = () => {};
  const surface = { id: "browser", type: "browser", state: "running", sessionId: "chat", screenshot };
  const registry = { getSurface: () => surface } as unknown as SurfaceRegistry;
  const collaboration = {
    getSessionByPreviewSessionId: () => ({ ...session, id: "preview" }),
    getSessionByBrowserId: () => ({ ...session, id: "preview" }),
    assertAgentControl: () => { if (session.controller !== "agent") throw new Error("control lost"); },
    onBrowserControlLost: (callback: (id: string) => void) => { listener = callback; return () => { listener = () => {}; }; },
  };
  return { tool: createBrowserRecordTool(registry, collaboration), context, session, handoff: () => { session.controller = "user"; listener("browser"); } };
}

describe("browser recording", () => {
  it("rejects secret-safe sessions before capturing", async () => {
    const screenshot = vi.fn();
    const f = await fixture(screenshot);
    f.session.secretSafe = true;
    await expect(f.tool.execute({ action: "start" }, f.context)).rejects.toThrow("permission was lost");
    expect(screenshot).not.toHaveBeenCalled();
  });

  it("discards an in-flight frame when control is handed to the user", async () => {
    let release!: () => void;
    let began!: () => void;
    const started = new Promise<void>(r => { began = r; });
    const gate = new Promise<void>(r => { release = r; });
    const f = await fixture(async path => { began(); await gate; await writeFile(path, "private frame"); return path; });
    expect((await f.tool.execute({ action: "start" }, f.context)).ok).toBe(true);
    await started;
    f.handoff();
    release();
    const result = await f.tool.execute({ action: "stop" }, f.context);
    expect(result.ok).toBe(false);
    expect(result.message).toContain("discarded");
    expect(await readdir(resolve(f.context.projectRoot, ".jait/artifacts"))).toEqual([]);
  });

  it("cancels a one-call GIF and removes its frames", async () => {
    let began!: () => void;
    const started = new Promise<void>(resolve => { began = resolve; });
    const f = await fixture(async path => {
      await writeFile(path, "private frame");
      began();
      return path;
    });
    const controller = new AbortController();
    const capture = f.tool.execute({ action: "capture" }, { ...f.context, signal: controller.signal });
    await started;
    controller.abort();
    expect((await capture).ok).toBe(false);
    expect(await readdir(resolve(f.context.projectRoot, ".jait/artifacts"))).toEqual([]);
    expect((await f.tool.execute({ action: "status" }, f.context)).message).toBe("No recording for this chat.");
  });

  it("rejects an artifact directory symlink outside the project", async () => {
    const f = await fixture(async path => path);
    const external = await mkdtemp(resolve(root, "record-external-"));
    directories.push(external);
    await symlink(external, resolve(f.context.projectRoot, ".jait"));
    await expect(f.tool.execute({ action: "start" }, f.context)).rejects.toThrow("escapes the project");
    expect(await readdir(external)).toEqual([]);
  });

  it("isolates recordings by user and rejects a second start", async () => {
    let release!: () => void;
    const gate = new Promise<void>(r => { release = r; });
    const f = await fixture(async path => { await gate; await writeFile(path, "frame"); return path; });
    expect((await f.tool.execute({ action: "start" }, f.context)).ok).toBe(true);
    expect((await f.tool.execute({ action: "start" }, f.context)).ok).toBe(false);
    expect((await f.tool.execute({ action: "stop" }, { ...f.context, userId: "other" })).ok).toBe(false);
    f.handoff(); release();
    await f.tool.execute({ action: "stop" }, f.context);
  });

  it.each(["mp4", "gif", "capture"] as const)("records real browser motion with %s", async mode => {
    try { execFileSync("ffmpeg", ["-version"], { stdio: "ignore" }); await access(chromium.executablePath()); }
    catch { return; }
    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage({ viewport: { width: 640, height: 360 } });
      await page.setContent(`
        <style>
          body { font: 28px system-ui; padding: 48px; background: #edf2fb; color: #172646; }
          button, aside { border: 0; border-radius: 12px; padding: 12px 20px; font: inherit; }
          button { background: #254f9b; color: white; }
          aside { width: max-content; margin-top: 12px; background: white; box-shadow: 0 4px 24px #17264626; }
          aside:not([hidden]) { animation: enter 400ms ease-out; }
          @keyframes enter { from { opacity: 0; transform: translateY(-8px); } }
        </style>
        <button onclick="this.nextElementSibling.hidden = false">Provider actions</button>
        <aside hidden>Refresh models</aside>
      `);
      let frames = 0;
      const f = await fixture(async path => { await page.screenshot({ path }); frames++; return path; });
      let result;
      if (mode === "capture") {
        const capture = f.tool.execute({ action: "capture" }, f.context);
        await vi.waitFor(() => expect(frames).toBeGreaterThanOrEqual(1));
        await page.click("button");
        result = await capture;
      } else {
        const args = mode === "gif" ? { action: "start", format: "gif" as const } : { action: "start" };
        expect((await f.tool.execute(args, f.context)).ok).toBe(true);
        await vi.waitFor(() => expect(frames).toBeGreaterThanOrEqual(1));
        await page.click("button");
        await vi.waitFor(() => expect(frames).toBeGreaterThanOrEqual(3));
        result = await f.tool.execute({ action: "stop" }, f.context);
      }
      expect(result.ok, result.message).toBe(true);
      const data = result.data as { path: string; frames: number; format?: string };
      expect(data.frames).toBeGreaterThanOrEqual(3);
      const metadata = execFileSync("ffprobe", ["-v", "error", "-count_frames", "-show_entries", "stream=codec_name,width,height,nb_read_frames", "-of", "csv=p=0", data.path], { encoding: "utf8" });
      if (mode === "mp4") {
        expect(metadata).toContain("h264,1280,720,");
      } else {
        expect(data.format).toBe("gif");
        expect(data.path).toMatch(/\.jait\/artifacts\/browser-.*\.gif$/);
        const [codec, width, height, count] = metadata.trim().split(",");
        expect([codec, width, height]).toEqual(["gif", "800", "450"]);
        expect(Number(count)).toBe(data.frames);
        if (mode === "capture" && process.env.JAIT_BROWSER_GIF_SAMPLE) {
          await copyFile(data.path, process.env.JAIT_BROWSER_GIF_SAMPLE);
        }
      }
    } finally { await browser.close(); }
  }, 30000);
});
