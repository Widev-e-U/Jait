import { describe, expect, it } from "vitest";
import { executeInTerminal } from "./terminal-tools.js";

type Surface = Parameters<typeof executeInTerminal>[0];

/** Minimal PTY mock: captures writes, lets the test emit output and exits. */
function makeTerminal() {
  const exitListeners = new Set<(exitCode: number | null) => void>();
  const outputListeners = new Set<(data: string) => void>();
  const writes: string[] = [];
  let exited = false;
  return {
    writes,
    surface: {
      write(data: string) { writes.push(data); },
      snapshot() { return { metadata: { shell: "bash" } }; },
      addOutputListener(listener: (data: string) => void) { outputListeners.add(listener); },
      removeOutputListener(listener: (data: string) => void) { outputListeners.delete(listener); },
      addExitListener(listener: (exitCode: number | null) => void) { exitListeners.add(listener); },
      removeExitListener(listener: (exitCode: number | null) => void) { exitListeners.delete(listener); },
    } as unknown as Surface,
    emit(data: string) {
      for (const listener of outputListeners) listener(data);
    },
    exit(exitCode: number) {
      if (exited) return;
      exited = true;
      for (const listener of exitListeners) listener(exitCode);
    },
  };
}

const tick = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

describe("interactive secret retry", () => {
  it("re-asks when sudo rejects a wrong password and re-prompts", async () => {
    const terminal = makeTerminal();
    const requests: { prompt: string; attempt: number; retry: boolean }[] = [];
    const answers = ["wrong-password", "correct-password"];
    const running = executeInTerminal(
      terminal.surface, "sudo -k true", 60_000, "bash", "/tmp",
      undefined, undefined,
      (prompt, meta) => {
        requests.push({ prompt, ...meta });
        return Promise.resolve(answers[requests.length - 1] ?? null);
      },
    );

    terminal.emit("[sudo] password for jakob: ");
    await tick(10);
    expect(requests).toHaveLength(1);
    expect(requests[0]).toMatchObject({ attempt: 1, retry: false });
    expect(terminal.writes).toContain("wrong-password\r");

    // Wrong password: sudo complains and shows the prompt again.
    terminal.emit("\r\nSorry, try again.\r\n[sudo] password for jakob: ");
    await tick(10);
    expect(requests).toHaveLength(2);
    expect(requests[1]).toMatchObject({ attempt: 2, retry: true });
    expect(terminal.writes).toContain("correct-password\r");

    // Correct password: the command runs and completes.
    terminal.emit("\x1b]633;D;0\x07");
    terminal.emit("\x1b]633;B\x07");
    await expect(running).resolves.toMatchObject({ exitCode: 0, timedOut: false });
  });

  it("bounds secret retries at three attempts, then lets the command fail on its own", async () => {
    const terminal = makeTerminal();
    const requests: { attempt: number; retry: boolean }[] = [];
    const running = executeInTerminal(
      terminal.surface, "sudo -k true", 60_000, "bash", "/tmp",
      undefined, undefined,
      (_prompt, meta) => {
        requests.push(meta);
        return Promise.resolve("wrong");
      },
    );

    for (let i = 0; i < 4; i += 1) {
      terminal.emit(
        i === 0
          ? "[sudo] password for jakob: "
          : "\r\nSorry, try again.\r\n[sudo] password for jakob: ",
      );
      await tick(10);
    }
    expect(requests).toHaveLength(3);
    expect(requests.map((r) => r.attempt)).toEqual([1, 2, 3]);

    // sudo gives up after its own three attempts and exits non-zero.
    terminal.emit("\r\nsudo: 3 incorrect password attempts\r\n");
    terminal.exit(1);
    await expect(running).resolves.toMatchObject({ exitCode: 1, timedOut: false });
  });

  it("treats a distinct later prompt as a fresh request, not a retry", async () => {
    const terminal = makeTerminal();
    const requests: { prompt: string; attempt: number; retry: boolean }[] = [];
    const running = executeInTerminal(
      terminal.surface, "ssh host true", 60_000, "bash", "/tmp",
      undefined, undefined,
      (prompt, meta) => {
        requests.push({ prompt, ...meta });
        return Promise.resolve("secret");
      },
    );

    terminal.emit("jakob@host's password: ");
    await tick(10);
    terminal.emit("\r\nEnter passphrase for key 'id_rsa': ");
    await tick(10);

    expect(requests).toHaveLength(2);
    expect(requests[0]).toMatchObject({ attempt: 1, retry: false });
    expect(requests[1]).toMatchObject({ attempt: 2, retry: false });

    terminal.exit(0);
    await expect(running).resolves.toMatchObject({ exitCode: 0 });
  });

  it("does not re-request for ordinary output after an answered prompt", async () => {
    const terminal = makeTerminal();
    let calls = 0;
    const running = executeInTerminal(
      terminal.surface, "sudo -k true", 60_000, "bash", "/tmp",
      undefined, undefined,
      () => {
        calls += 1;
        return Promise.resolve("pw");
      },
    );

    terminal.emit("[sudo] password for jakob: ");
    await tick(10);
    expect(calls).toBe(1);

    terminal.emit("\r\nhello\r\n");
    await tick(10);
    expect(calls).toBe(1);

    terminal.emit("\x1b]633;D;0\x07");
    terminal.emit("\x1b]633;B\x07");
    await expect(running).resolves.toMatchObject({ exitCode: 0 });
  });

  it("cancelling a re-prompted secret still aborts the command", async () => {
    const terminal = makeTerminal();
    let calls = 0;
    const running = executeInTerminal(
      terminal.surface, "sudo -k true", 60_000, "bash", "/tmp",
      undefined, undefined,
      () => {
        calls += 1;
        return Promise.resolve(calls === 1 ? "wrong" : null);
      },
    );

    terminal.emit("[sudo] password for jakob: ");
    await tick(10);
    terminal.emit("\r\nSorry, try again.\r\n[sudo] password for jakob: ");
    await tick(10);
    expect(calls).toBe(2);

    await tick(600);
    await expect(running).resolves.toMatchObject({ exitCode: null, timedOut: false });
    expect(terminal.writes).toContain("\x03\r");
  });
});
