import { randomUUID } from "node:crypto";
import { chmodSync, unlinkSync, writeFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { TerminalSurface } from "../surfaces/terminal.js";
import { executeInTerminal } from "./terminal-tools.js";

// Runs a real PTY, so it is opt-in: set JAIT_PTY_TESTS=1 on a POSIX host.
const enabled = process.platform !== "win32" && process.env.JAIT_PTY_TESTS === "1";

/**
 * Mimics sudo's password loop: echo disabled before the prompt, the prompt
 * stays on the last line, a wrong answer draws "Sorry, try again." plus a
 * re-prompt, and three wrong answers fail the command.
 */
const FAKE_SUDO = `#!/bin/bash
for attempt in 1 2 3; do
  stty -echo
  printf '[sudo] password for %s: ' "$(whoami)"
  IFS= read -r pw
  stty echo
  printf '\\n'
  if [ "$pw" = "correct" ]; then
    echo "fake-sudo: access granted"
    exit 0
  fi
  if [ "$attempt" -lt 3 ]; then
    echo "Sorry, try again."
  fi
done
echo "sudo: 3 incorrect password attempts" >&2
exit 1
`;

describe.skipIf(!enabled)("interactive secret retry on a real terminal", () => {
  it("re-asks after a wrong password and completes when the retry is correct", async () => {
    const scriptPath = `/tmp/jait-fake-sudo-${randomUUID()}.sh`;
    writeFileSync(scriptPath, FAKE_SUDO);
    chmodSync(scriptPath, 0o755);
    const surface = new TerminalSurface(`pty-retry-${randomUUID()}`, { shell: "/bin/bash" });
    await surface.start({
      sessionId: "pty-retry-session",
      userId: "pty-retry-owner",
      projectRoot: "/tmp",
    } as Parameters<TerminalSurface["start"]>[0]);
    await surface.waitForPrompt();

    const requests: { attempt: number; retry: boolean }[] = [];
    const answers = ["wrong", "correct"];
    try {
      const outcome = await executeInTerminal(
        surface as unknown as Parameters<typeof executeInTerminal>[0],
        `bash ${scriptPath}`,
        30_000,
        "/bin/bash",
        "/tmp",
        undefined,
        undefined,
        (_prompt, meta) => {
          requests.push(meta);
          return Promise.resolve(answers[requests.length - 1] ?? null);
        },
      );
      expect(requests).toHaveLength(2);
      expect(requests[0]).toMatchObject({ attempt: 1, retry: false });
      expect(requests[1]).toMatchObject({ attempt: 2, retry: true });
      expect(outcome).toMatchObject({ exitCode: 0, timedOut: false });
      expect(outcome.output).toContain("fake-sudo: access granted");
    } finally {
      await surface.stop();
      unlinkSync(scriptPath);
    }
  }, 30_000);

  it("surfaces the failure after three wrong passwords instead of hanging", async () => {
    const scriptPath = `/tmp/jait-fake-sudo-${randomUUID()}.sh`;
    writeFileSync(scriptPath, FAKE_SUDO);
    chmodSync(scriptPath, 0o755);
    const surface = new TerminalSurface(`pty-retry-3-${randomUUID()}`, { shell: "/bin/bash" });
    await surface.start({
      sessionId: "pty-retry-session",
      userId: "pty-retry-owner",
      projectRoot: "/tmp",
    } as Parameters<TerminalSurface["start"]>[0]);
    await surface.waitForPrompt();

    let calls = 0;
    try {
      const outcome = await executeInTerminal(
        surface as unknown as Parameters<typeof executeInTerminal>[0],
        `bash ${scriptPath}`,
        30_000,
        "/bin/bash",
        "/tmp",
        undefined,
        undefined,
        () => {
          calls += 1;
          return Promise.resolve("wrong");
        },
      );
      expect(calls).toBe(3);
      expect(outcome.timedOut).toBe(false);
      expect(outcome.exitCode).not.toBe(0);
    } finally {
      await surface.stop();
      unlinkSync(scriptPath);
    }
  }, 30_000);
});
