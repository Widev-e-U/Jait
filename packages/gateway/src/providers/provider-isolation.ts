import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { platform } from "node:os";

export interface AgentSpawnSpec {
  command: string;
  args: string[];
  /** Transient systemd scope unit name when Linux cgroup isolation is active. */
  scopeUnit?: string;
}

export type AgentIsolationKind = "agent" | "probe" | "terminal";

export interface ResolveAgentSpawnOptions {
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  systemdRunAvailable?: boolean;
  /** Distinguish long-lived agent sessions from short-lived probes and ACP terminals. */
  kind?: AgentIsolationKind;
}

export const SYSTEMD_RUN_PATH = "/usr/bin/systemd-run";
export const SYSTEMCTL_PATH = "/usr/bin/systemctl";
export const DEFAULT_AGENT_SLICE = "jait-agents.slice";
export const DEFAULT_AGENT_MEMORY_HIGH = "4G";
export const DEFAULT_AGENT_MEMORY_MAX = "6G";
export const DEFAULT_AGENT_SWAP_MAX = "1G";

const DEFAULT_AGENT_TIMEOUT_STOP = "5s";
const SYSTEMD_MEMORY_VALUE_RE = /^\d+(?:[KMGTPE])?$/i;
const SYSTEMD_UNIT_NAME_RE = /^[a-zA-Z0-9_@.-]+$/;
const SYSTEMD_SLICE_NAME_RE = /^[a-zA-Z0-9_.-]+\.slice$/;

const UNIT_PREFIX_BY_KIND: Record<AgentIsolationKind, string> = {
  agent: "jait-agent-",
  probe: "jait-agent-probe-",
  terminal: "jait-acp-terminal-",
};

function validSystemdMemoryValue(value: string | undefined, fallback: string): string {
  const normalized = value?.trim();
  return normalized && SYSTEMD_MEMORY_VALUE_RE.test(normalized) ? normalized : fallback;
}

function validSystemdSlice(value: string | undefined, fallback: string): string {
  const normalized = value?.trim();
  return normalized && SYSTEMD_SLICE_NAME_RE.test(normalized) ? normalized : fallback;
}

function resolveGatewayServiceUnit(raw: string | undefined): string | undefined {
  const normalized = raw?.trim();
  if (!normalized || !SYSTEMD_UNIT_NAME_RE.test(normalized)) return undefined;
  return normalized.endsWith(".service") ? normalized : `${normalized}.service`;
}

function sanitizeUnitSegment(value: string, maxLength: number): string {
  const cleaned = value.replace(/[^a-zA-Z0-9_.-]/g, "-").replace(/^-+|-+$/g, "");
  return (cleaned || "unknown").slice(0, maxLength);
}

/**
 * Isolate agent provider processes (and every child build/test they spawn,
 * including `setsid` PTY shells) in a per-session transient systemd scope
 * outside the gateway service cgroup.
 *
 * Without this, concurrent builds launched by ACP providers (such as `agy acp`,
 * `codex`, `claude-code`, etc.) share `jait-gateway.service`'s cgroup and can
 * push the gateway past `MemoryHigh`, freezing HTTP/WebSocket handling even
 * when the host has plenty of free RAM.
 */
export function resolveAgentSpawnSpec(
  command: string,
  args: string[],
  scopeKey: string,
  options: ResolveAgentSpawnOptions = {},
): AgentSpawnSpec {
  const currentPlatform = options.platform ?? platform();
  const env = options.env ?? process.env;
  const isolationEnabled = env["JAIT_AGENT_ISOLATION"] !== "0"
    && (env["JAIT_AGENT_ISOLATION"] === "1" || Boolean(env["JAIT_UNIT"]));
  const systemdRunAvailable = options.systemdRunAvailable ?? existsSync(SYSTEMD_RUN_PATH);
  if (currentPlatform !== "linux" || !isolationEnabled || !systemdRunAvailable) {
    return { command, args };
  }

  const kind = options.kind ?? "agent";
  const prefix = UNIT_PREFIX_BY_KIND[kind];
  const safeKey = sanitizeUnitSegment(scopeKey, 180);
  const scopeUnit = `${prefix}${safeKey}.scope`;
  const slice = validSystemdSlice(env["JAIT_AGENT_SLICE"], DEFAULT_AGENT_SLICE);
  const memoryHigh = validSystemdMemoryValue(env["JAIT_AGENT_MEMORY_HIGH"], DEFAULT_AGENT_MEMORY_HIGH);
  const memoryMax = validSystemdMemoryValue(env["JAIT_AGENT_MEMORY_MAX"], DEFAULT_AGENT_MEMORY_MAX);
  const swapMax = validSystemdMemoryValue(env["JAIT_AGENT_SWAP_MAX"], DEFAULT_AGENT_SWAP_MAX);
  const partOfUnit = resolveGatewayServiceUnit(env["JAIT_UNIT"]);

  return {
    command: SYSTEMD_RUN_PATH,
    args: [
      "--user",
      "--scope",
      "--quiet",
      "--collect",
      `--slice=${slice}`,
      `--unit=${scopeUnit}`,
      "--property=OOMPolicy=kill",
      `--property=TimeoutStopSec=${DEFAULT_AGENT_TIMEOUT_STOP}`,
      `--property=MemoryHigh=${memoryHigh}`,
      `--property=MemoryMax=${memoryMax}`,
      `--property=MemorySwapMax=${swapMax}`,
      ...(partOfUnit ? [`--property=PartOf=${partOfUnit}`] : []),
      "--",
      command,
      ...args,
    ],
    scopeUnit,
  };
}

function isValidScopeUnit(scopeUnit: string | undefined): scopeUnit is string {
  return typeof scopeUnit === "string"
    && scopeUnit.endsWith(".scope")
    && SYSTEMD_UNIT_NAME_RE.test(scopeUnit);
}

/**
 * Request non-blocking teardown of a transient agent scope so descendants that
 * moved into their own session/process group (e.g. PTY shells) cannot outlive
 * the agent session. Safe no-op outside Linux or when the scope already exited.
 */
export function stopAgentScope(scopeUnit: string | undefined): void {
  if (process.platform !== "linux" || !isValidScopeUnit(scopeUnit) || !existsSync(SYSTEMCTL_PATH)) {
    return;
  }
  try {
    const child = spawn(SYSTEMCTL_PATH, ["--user", "stop", "--no-block", scopeUnit], {
      stdio: "ignore",
    });
    child.on("error", () => {});
    child.unref();
  } catch {
    // Best-effort cleanup; never fail session teardown.
  }
}

/**
 * Stop a transient agent scope and wait until systemd finishes tearing down
 * every process inside its cgroup. Never rejects.
 */
export function stopAgentScopeAndWait(scopeUnit: string | undefined, timeoutMs = 10_000): Promise<void> {
  if (process.platform !== "linux" || !isValidScopeUnit(scopeUnit) || !existsSync(SYSTEMCTL_PATH)) {
    return Promise.resolve();
  }
  return new Promise<void>((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(finish, timeoutMs);
    timer.unref();
    try {
      const child = spawn(SYSTEMCTL_PATH, ["--user", "stop", scopeUnit], {
        stdio: "ignore",
      });
      child.once("error", finish);
      child.once("exit", finish);
      child.unref();
    } catch {
      finish();
    }
  });
}
