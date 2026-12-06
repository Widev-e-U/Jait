import { spawn } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  resolveAgentSpawnSpec,
  SYSTEMD_RUN_PATH,
} from "./provider-isolation.js";
import { stopSessionProcessAndWait } from "./session-process.js";

function isRunning(pid: number): boolean {
  try {
    const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
    return !/\) Z /.test(stat);
  } catch {
    try {
      process.kill(pid, 0);
      return true;
    } catch {
      return false;
    }
  }
}

const hasLiveUserSystemd = process.platform === "linux"
  && existsSync(SYSTEMD_RUN_PATH)
  && Boolean(process.env["XDG_RUNTIME_DIR"])
  && existsSync(`${process.env["XDG_RUNTIME_DIR"]}/bus`);

describe("resolveAgentSpawnSpec", () => {
  it("isolates service-owned Linux agent sessions in a bounded systemd scope and slice", () => {
    const result = resolveAgentSpawnSpec(
      "/home/jakob/.local/bin/agy",
      ["acp"],
      "antigravity/sess:1",
      {
        platform: "linux",
        systemdRunAvailable: true,
        env: { JAIT_UNIT: "jait-gateway" },
      },
    );

    expect(result.command).toBe(SYSTEMD_RUN_PATH);
    expect(result.scopeUnit).toBe("jait-agent-antigravity-sess-1.scope");
    expect(result.args).toEqual([
      "--user",
      "--scope",
      "--quiet",
      "--collect",
      "--slice=jait-agents.slice",
      "--unit=jait-agent-antigravity-sess-1.scope",
      "--property=OOMPolicy=kill",
      "--property=TimeoutStopSec=5s",
      "--property=MemoryHigh=4G",
      "--property=MemoryMax=6G",
      "--property=MemorySwapMax=1G",
      "--property=PartOf=jait-gateway.service",
      "--",
      "/home/jakob/.local/bin/agy",
      "acp",
    ]);
  });

  it("normalizes JAIT_UNIT with or without .service suffix and separates probe/terminal prefixes", () => {
    const probe = resolveAgentSpawnSpec("npx", ["-y", "@agentclientprotocol/codex-acp"], "codex-1", {
      platform: "linux",
      systemdRunAvailable: true,
      kind: "probe",
      env: { JAIT_UNIT: "jait-gateway.service" },
    });
    expect(probe.scopeUnit).toBe("jait-agent-probe-codex-1.scope");
    expect(probe.args).toContain("--property=PartOf=jait-gateway.service");

    const term = resolveAgentSpawnSpec("/bin/sh", ["-c", "echo hi"], "term-1", {
      platform: "linux",
      systemdRunAvailable: true,
      kind: "terminal",
      env: { JAIT_AGENT_ISOLATION: "1" },
    });
    expect(term.scopeUnit).toBe("jait-acp-terminal-term-1.scope");
    expect(term.args.some((arg) => arg.startsWith("--property=PartOf="))).toBe(false);
  });

  it("keeps direct spawning outside systemd, on non-Linux platforms, or when disabled", () => {
    expect(resolveAgentSpawnSpec("codex", ["acp"], "codex-1", {
      platform: "linux",
      systemdRunAvailable: true,
      env: {},
    })).toEqual({ command: "codex", args: ["acp"] });

    expect(resolveAgentSpawnSpec("codex", ["acp"], "codex-1", {
      platform: "linux",
      systemdRunAvailable: true,
      env: { JAIT_UNIT: "jait-gateway", JAIT_AGENT_ISOLATION: "0" },
    })).toEqual({ command: "codex", args: ["acp"] });

    expect(resolveAgentSpawnSpec("codex", ["acp"], "codex-1", {
      platform: "darwin",
      systemdRunAvailable: true,
      env: { JAIT_UNIT: "jait-gateway" },
    })).toEqual({ command: "codex", args: ["acp"] });

    expect(resolveAgentSpawnSpec("codex", ["acp"], "codex-1", {
      platform: "linux",
      systemdRunAvailable: false,
      env: { JAIT_UNIT: "jait-gateway" },
    })).toEqual({ command: "codex", args: ["acp"] });
  });

  it("accepts only validated systemd memory, slice, and unit values from configuration", () => {
    const custom = resolveAgentSpawnSpec("claude", ["acp"], "claude-1", {
      platform: "linux",
      systemdRunAvailable: true,
      env: {
        JAIT_AGENT_ISOLATION: "1",
        JAIT_AGENT_SLICE: "custom-agents.slice",
        JAIT_AGENT_MEMORY_HIGH: "6G",
        JAIT_AGENT_MEMORY_MAX: "8G",
        JAIT_AGENT_SWAP_MAX: "0",
      },
    });
    expect(custom.args).toContain("--slice=custom-agents.slice");
    expect(custom.args).toContain("--property=MemoryHigh=6G");
    expect(custom.args).toContain("--property=MemoryMax=8G");
    expect(custom.args).toContain("--property=MemorySwapMax=0");

    const invalid = resolveAgentSpawnSpec("claude", ["acp"], "claude-2", {
      platform: "linux",
      systemdRunAvailable: true,
      env: {
        JAIT_AGENT_ISOLATION: "1",
        JAIT_UNIT: "jait;rm",
        JAIT_AGENT_SLICE: "bad --property=Delegate=yes",
        JAIT_AGENT_MEMORY_HIGH: "6G;rm",
        JAIT_AGENT_MEMORY_MAX: "8G --property=Delegate=yes",
      },
    });
    expect(invalid.args).toContain("--slice=jait-agents.slice");
    expect(invalid.args).toContain("--property=MemoryHigh=4G");
    expect(invalid.args).toContain("--property=MemoryMax=6G");
    expect(invalid.args.some((arg) => arg.startsWith("--property=PartOf="))).toBe(false);
  });
});

describe.skipIf(!hasLiveUserSystemd)("live systemd scope isolation", () => {
  it("runs agent in jait-agents.slice and cleans up detached setsid descendants on stop", async () => {
    const scopeKey = `vitest-${process.pid}-${Date.now()}`;
    const script = [
      'const { spawn } = require("node:child_process");',
      'const { readFileSync } = require("node:fs");',
      'const gc = spawn("sleep", ["60"], { detached: true, stdio: "ignore" });',
      'process.stdout.write(JSON.stringify({',
      '  pid: process.pid,',
      '  gcPid: gc.pid,',
      '  cgroup: readFileSync("/proc/self/cgroup", "utf8").trim(),',
      '  gcCgroup: readFileSync(`/proc/${gc.pid}/cgroup`, "utf8").trim(),',
      '}) + "\\n");',
      'process.stdin.resume();',
    ].join(" ");
    const spec = resolveAgentSpawnSpec(process.execPath, ["-e", script], scopeKey, {
      platform: "linux",
      systemdRunAvailable: true,
      env: { JAIT_AGENT_ISOLATION: "1" },
    });
    expect(spec.scopeUnit).toBe(`jait-agent-${scopeKey}.scope`);

    const child = spawn(spec.command, spec.args, {
      detached: true,
      stdio: ["pipe", "pipe", "pipe"],
    });

    const payload = await new Promise<{ pid: number; gcPid: number; cgroup: string; gcCgroup: string }>(
      (resolve, reject) => {
        let out = "";
        let err = "";
        child.once("error", reject);
        child.stderr.on("data", (d: Buffer) => { err += d.toString(); });
        child.stdout.on("data", (d: Buffer) => {
          out += d.toString();
          const nl = out.indexOf("\n");
          if (nl >= 0) {
            try {
              resolve(JSON.parse(out.slice(0, nl)));
            } catch (parseErr) {
              reject(new Error(`Failed to parse stdout (${String(parseErr)}): ${out} / stderr: ${err}`));
            }
          }
        });
      },
    );

    expect(payload.pid).toBe(child.pid);
    expect(payload.cgroup).toContain(`/jait-agents.slice/${spec.scopeUnit}`);
    expect(payload.gcCgroup).toContain(`/jait-agents.slice/${spec.scopeUnit}`);
    expect(isRunning(payload.gcPid)).toBe(true);

    await stopSessionProcessAndWait(child, { scopeUnit: spec.scopeUnit });

    await expect.poll(() => isRunning(payload.gcPid), { timeout: 5_000, interval: 50 }).toBe(false);
  });
});
