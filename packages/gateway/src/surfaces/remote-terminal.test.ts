import { describe, expect, it, vi } from "vitest";
import type { WsControlPlane } from "../ws.js";
import { RemoteTerminalSurface } from "./remote-terminal.js";

class FakeWs {
  proxyCalls: Array<{ nodeId: string; op: string; params: Record<string, unknown>; timeoutMs?: number }> = [];
  fireAndForgetCalls: Array<{ nodeId: string; op: string; params: Record<string, unknown> }> = [];

  async proxyTerminalOp<T>(
    nodeId: string,
    op: string,
    params: Record<string, unknown>,
    timeoutMs?: number,
  ): Promise<T> {
    this.proxyCalls.push({ nodeId, op, params, timeoutMs });
    if (op === "start") return { pid: 1234, shell: "/bin/bash" } as T;
    return { ok: true } as T;
  }

  sendTerminalOp(nodeId: string, op: string, params: Record<string, unknown>): void {
    this.fireAndForgetCalls.push({ nodeId, op, params });
  }
}

describe("RemoteTerminalSurface", () => {
  it("starts on the owning node and keeps terminal metadata scoped to that node", async () => {
    const fakeWs = new FakeWs();
    const surface = new RemoteTerminalSurface(
      "term-remote",
      fakeWs as unknown as WsControlPlane,
      "node-1",
      { cols: 100, rows: 40 },
    );

    await surface.start({ sessionId: "session-1", projectRoot: "/remote/project" });

    expect(fakeWs.proxyCalls[0]).toMatchObject({
      nodeId: "node-1",
      op: "start",
      params: {
        terminalId: "term-remote",
        sessionId: "session-1",
        projectRoot: "/remote/project",
        cols: 100,
        rows: 40,
      },
    });
    expect(surface.snapshot()).toMatchObject({
      id: "term-remote",
      type: "terminal",
      state: "running",
      sessionId: "session-1",
      metadata: {
        cwd: "/remote/project",
        nodeId: "node-1",
        remote: true,
        pid: 1234,
        shell: "/bin/bash",
      },
    });
  });

  it("redacts GitHub tokens before broadcasting, notifying listeners, or saving output", () => {
    const surface = new RemoteTerminalSurface("term-remote", new FakeWs() as unknown as WsControlPlane, "node-1");
    const liveOutput: string[] = [];
    const commandOutput: string[] = [];
    surface.onOutput = (data) => { liveOutput.push(data); };
    surface.addOutputListener((data) => { commandOutput.push(data); });

    surface.ingestOutput("  - Token: gh");
    surface.ingestOutput("s_123456_fixture.payload.");
    surface.ingestOutput("********************\r\n");

    const expected = "  - Token: [redacted GitHub App token]\r\n";
    expect(liveOutput.join("")).toBe(expected);
    expect(commandOutput.join("")).toBe(expected);
    expect(surface.getRecentOutput()).toBe(expected);
  });

  it("replays output from a command-local offset", () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
    );

    surface.ingestOutput("older command output\r\n");
    const outputOffset = surface.getOutputOffset();
    surface.ingestOutput("current command output\r\n");
    const outputEndOffset = surface.getOutputOffset();
    surface.ingestOutput("later command output\r\n");

    expect(surface.getRecentOutputSince(outputOffset, outputEndOffset)).toBe("current command output\r\n");
  });

  it("keeps the active shell prompt before a sliced command", () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
    );

    surface.ingestOutput("older command output\r\n");
    surface.ingestOutput("jakob@movable-base:~/jait$ ");
    const outputOffset = surface.getOutputOffset();
    surface.ingestOutput("command\r\n");
    const outputEndOffset = surface.getOutputOffset();

    expect(surface.getRecentOutputSince(outputOffset, outputEndOffset)).toBe(
      "jakob@movable-base:~/jait$ command\r\n",
    );
  });

  it("trims the next prompt redraw bundled with the 633;D marker out of a finished command", () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
    );

    surface.ingestOutput("older command output\r\n");
    const outputOffset = surface.getOutputOffset();
    surface.ingestOutput("command output line one\r\nline two\r\n");
    // Shells with OSC 633 integration deliver the "command finished" marker
    // together with the next prompt redraw in the same PTY read:
    surface.ingestOutput(
      "\x1b]633;D;0\x07\x1b]633;A\x07\x1b]633;B\x07jakob@movable-base:~/jait$ \x1b]633;C\x07",
    );
    const outputEndOffset = surface.getOutputOffset();

    expect(surface.getCommandDoneEndOffset()).toBe(outputEndOffset);
    const slice = surface.getRecentOutputSince(outputOffset, outputEndOffset);
    expect(slice).toBe("command output line one\r\nline two\r\n");
    expect(slice).not.toContain("jakob@movable-base");
  });

  it("waits for the remote shell's prompt marker before reporting ready", async () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
    );
    await surface.start({ sessionId: "session-1", projectRoot: "/remote/project" });

    const settled = vi.fn();
    const prompt = surface.waitForPrompt(5000).then(settled);

    // Well past the flat 25 ms this used to resolve after. A slow remote shell
    // (PowerShell loading its profile) is still starting up here, so writing a
    // command now would drop the keystrokes and the run would come back empty.
    await new Promise((r) => setTimeout(r, 80));
    expect(surface.shellIntegrationReady).toBe(false);
    expect(settled).not.toHaveBeenCalled();

    surface.ingestOutput("\x1b]633;B\x07PS C:\\remote\\project> ");
    await prompt;

    expect(surface.shellIntegrationReady).toBe(true);
    expect(settled).toHaveBeenCalled();
  });

  it("detects bracketed paste enablement from the prompt sequence", () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
    );

    expect(surface.bracketedPasteEnabled).toBe(false);
    surface.ingestOutput("\x1b]633;B\x07PS C:\\remote\\project> ");
    expect(surface.bracketedPasteEnabled).toBe(false);

    // PSReadLine enables bracketed paste at the prompt (CSI ?2004h):
    surface.ingestOutput("\x1b[?2004h\x1b]633;B\x07PS C:\\remote\\project> ");
    expect(surface.bracketedPasteEnabled).toBe(true);
  });

  it("treats a reattached terminal as already prompt-ready", async () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
      { reuseOnly: true },
    );

    expect(surface.shellIntegrationReady).toBe(true);
    const raced = await Promise.race([
      surface.waitForPrompt(5000).then(() => "ready"),
      new Promise((r) => setTimeout(() => r("stalled"), 50)),
    ]);
    expect(raced).toBe("ready");
  });

  it("falls back to the timeout for shells without OSC 633 integration", async () => {
    const surface = new RemoteTerminalSurface(
      "term-remote",
      new FakeWs() as unknown as WsControlPlane,
      "node-1",
    );
    await surface.start({ sessionId: "session-1", projectRoot: "/remote/project" });

    surface.ingestOutput("$ ");
    await expect(surface.waitForPrompt(30)).resolves.toBeUndefined();
    expect(surface.shellIntegrationReady).toBe(false);
  });

  it("forwards input, resize, output replay, and stop through the remote node", async () => {
    const fakeWs = new FakeWs();
    const surface = new RemoteTerminalSurface(
      "term-remote",
      fakeWs as unknown as WsControlPlane,
      "node-1",
    );
    const onOutput = vi.fn();
    surface.onOutput = onOutput;

    await surface.start({ sessionId: "session-1", projectRoot: "/remote/project" });
    surface.write("pwd\r");
    surface.resize(80, 24);
    surface.ingestOutput("/remote/project\r\n");
    await surface.stop();

    expect(fakeWs.fireAndForgetCalls).toEqual([
      { nodeId: "node-1", op: "input", params: { terminalId: "term-remote", data: "pwd\r" } },
      { nodeId: "node-1", op: "resize", params: { terminalId: "term-remote", cols: 80, rows: 24 } },
    ]);
    expect(surface.getRecentOutput()).toBe("/remote/project\r\n");
    expect(onOutput).toHaveBeenCalledWith("/remote/project\r\n");
    expect(fakeWs.proxyCalls.at(-1)).toMatchObject({
      nodeId: "node-1",
      op: "stop",
      params: { terminalId: "term-remote" },
    });
  });
});


describe("remote shell readiness", () => {
  it("recognizes bracketed paste separately from shell prompt readiness", async () => {
    const surface = new RemoteTerminalSurface("term-paste", new FakeWs() as unknown as WsControlPlane, "node-1");
    expect(surface.bracketedPasteEnabled).toBe(false);
    surface.ingestOutput("\x1b[?2004h");
    expect(surface.bracketedPasteEnabled).toBe(true);
    expect(surface.shellIntegrationReady).toBe(false);
    surface.ingestOutput("\x1b[?2004h\x1b]633;B\x07");
    expect(surface.shellIntegrationReady).toBe(true);
    await surface.waitForPrompt();
  });
});

describe("remote terminal exit observers", () => {
  it("notifies remaining observers once per exit even when one throws", () => {
    const surface = new RemoteTerminalSurface("term-exit", new FakeWs() as unknown as WsControlPlane, "node-1");
    const removed = vi.fn();
    const observer = vi.fn();
    surface.addExitListener(removed);
    surface.removeExitListener(removed);
    surface.addExitListener(() => { throw new Error("observer failure"); });
    surface.addExitListener(observer);
    surface.ingestExit(7, "SIGTERM");
    expect(observer).toHaveBeenLastCalledWith(7);
    expect(removed).not.toHaveBeenCalled();
    expect(surface.state).toBe("stopped");
    expect(surface.getRecentOutput()).toContain("with code 7, signal SIGTERM");
    const output = surface.getRecentOutput();
    surface.ingestExit();
    expect(observer).toHaveBeenLastCalledWith(null);
    expect(surface.getRecentOutput()).toBe(output);
  });
});
