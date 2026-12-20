/**
 * Terminal Routes — Sprint 3.5
 *
 * REST + WebSocket endpoints for terminal interaction.
 */

import type { FastifyInstance } from "fastify";
import { escapeRegExp } from "../lib/small-utils.js";
import type { AppConfig } from "../config.js";
import { loadConfig } from "../config.js";
import { requireAuth, resolveAuth } from "../security/http-auth.js";
import { ControlAccess } from "../security/control-access.js";
import type { SurfaceRegistry } from "../surfaces/index.js";
import { isUtcpToolVisibleToUser, type ToolRegistry } from "../tools/registry.js";
import type { ToolContext, ToolResult } from "../tools/contracts.js";
import type { AuditWriter } from "../services/audit.js";
import type { WsControlPlane } from "../ws.js";
import { TerminalSurface, availableShells } from "../surfaces/terminal.js";
import { RemoteFileSystemSurface } from "../surfaces/remote-filesystem.js";
import { RemoteTerminalSurface } from "../surfaces/remote-terminal.js";
import { uuidv7 } from "../db/uuidv7.js";
import { getManagedTerminalExecution, getManagedTerminalExecutions } from "../tools/terminal-tools.js";
import { resolveCommandTimeoutMs } from "../lib/command-timeout.js";
import { writeFileSync, unlinkSync, mkdirSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";

/** Strip ANSI escape sequences. OSC must be tried before the single-char
 * class, otherwise `ESC ]` matches `[@-Z\\-_]` and the "0;user@host: dir"
 * title payload leaks into the cleaned output. */
function stripAnsi(s: string): string {
  // eslint-disable-next-line no-control-regex
  return s.replace(/\x1B(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[[0-?]*[ -/]*[@-~]|[@-Z\\-_])/g, "");
}

function isPowerShellShell(shell: string): boolean {
  return /(^|[\\/])(pwsh|powershell)(\.exe)?$/i.test(shell);
}

function isShellPromptLine(line: string, shell: string): boolean {
  const trimmed = line.trim();
  if (!trimmed) return false;
  // An echoed command starts with the prompt too. Only a bare prompt means
  // the shell is ready; otherwise ConPTY can settle before command output.
  if (isPowerShellShell(shell)) return /^PS .+?>$/.test(trimmed);
  if (/^[^@\n]+@[^:]+:.*[$#]$/.test(trimmed)) return true;
  if (/^(?:~|\/|\.{1,2}(?:\/|$)|[A-Za-z]:[\\/]).*[$#%]$/.test(trimmed)) return true;
  return /^[A-Za-z][A-Za-z0-9_.-]*\s*[%$#]$/.test(trimmed);
}

function hasShellPrompt(rawOutput: string, shell: string): boolean {
  const cleaned = stripAnsi(rawOutput).replace(/\r/g, "");
  const lines = cleaned
    .split("\n")
    .map((line) => line.replace(/^[^\x07]*\x07/, "").trim())
    .filter(Boolean);
  const lastLine = lines[lines.length - 1] ?? "";
  return isShellPromptLine(lastLine, shell);
}

function inferFallbackExitCode(rawOutput: string): number {
  const cleaned = stripAnsi(rawOutput).replace(/\r/g, "");
  if (/command not found|not recognized as (?:an internal|the name of a cmdlet)|No such file or directory/i.test(cleaned)) {
    return 127;
  }
  if (/permission denied|access is denied/i.test(cleaned)) {
    return 126;
  }
  return 0;
}

/**
 * OSC 633;D;{exitCode} — the shell integration's "command finished" marker.
 * Terminated by BEL (\x07) or ST (\x1b\\).
 *
 * This is the authoritative exit-code source. The inline `__JAIT_EXIT__`
 * sentinel below is only a legacy fallback: the route never actually echoes
 * it, so without reading this sequence every failing command (e.g. `false`)
 * was reported as exit code 0 by the text-only heuristic.
 */
const OSC_DONE_RE = /\x1b\]633;D;(-?\d*)(?:\x07|\x1b\\)/;

/** OSC 633;B — prompt end / command-line ready (emitted right after D). */
const OSC_PROMPT_END_RE = /\x1b\]633;B(?:\x07|\x1b\\)/;

/** Parse the *last* OSC 633;D;{exit} marker from a raw PTY buffer. */
function parseShellIntegrationExitCode(raw: string): number | null {
  const re = /\x1b\]633;D;(-?\d*)(?:\x07|\x1b\\)/g;
  let match: RegExpExecArray | null;
  let last: RegExpExecArray | null = null;
  while ((match = re.exec(raw)) !== null) last = match;
  if (!last) return null;
  return last[1] ? parseInt(last[1], 10) : 0;
}

export function registerTerminalRoutes(
  app: FastifyInstance,
  surfaceRegistry: SurfaceRegistry,
  toolRegistry: ToolRegistry,
  audit: AuditWriter,
  toolExecutor?: (
    toolName: string,
    input: unknown,
    context: ToolContext,
    options?: { dryRun?: boolean; consentTimeoutMs?: number },
  ) => Promise<ToolResult>,
  ws?: WsControlPlane,
  security: { config: AppConfig; access: ControlAccess } = { config: loadConfig(), access: new ControlAccess(undefined, surfaceRegistry) },
) {
  // Guard every route in this module, including generic tool execution.
  app.addHook("preHandler", async (request, reply) => {
    if (!/^\/api\/(terminals|tools|surfaces)(?:\/|$)/.test(request.url)) return;
    const user = await requireAuth(request, reply, security.config.jwtSecret);
    if (!user) return;
    const params = request.params as { id?: string };
    const body = (request.body ?? {}) as { sessionId?: string };
    if (params.id && !security.access.surface(params.id, user.id)) {
      return reply.status(404).send({ error: "NOT_FOUND" });
    }
    if (request.method === "POST" && !params.id && body.sessionId && body.sessionId !== "default"
        && !security.access.session(body.sessionId, user.id)) {
      return reply.status(404).send({ error: "Session not found" });
    }
  });
  // POST /api/terminals — create a new terminal
  app.post("/api/terminals", async (request, reply) => {
    const body = (request.body as Record<string, unknown>) ?? {};
    const sessionId = typeof body["sessionId"] === "string" ? body["sessionId"] : "default";
    const projectRoot = typeof body["projectRoot"] === "string" ? body["projectRoot"] : process.cwd();
    const cols = typeof body["cols"] === "number" ? body["cols"] : 120;
    const rows = typeof body["rows"] === "number" ? body["rows"] : 30;
    const shell = typeof body["shell"] === "string" ? body["shell"] : undefined;
    const nodeId = typeof body["nodeId"] === "string" ? body["nodeId"].trim() : "";
    // Rehydration may not have populated the UI's transient nodeId yet.
    // Keep terminals on the device already owning this session's filesystem.
    const remoteProject = surfaceRegistry.getBySession(sessionId)
      .find((surface) => surface instanceof RemoteFileSystemSurface && surface.state === "running");
    const ownerNodeId = remoteProject?.snapshot().metadata?.nodeId;
    const resolvedNodeId = nodeId || (typeof ownerNodeId === "string" ? ownerNodeId : "");
    const remoteNodeId = resolvedNodeId && resolvedNodeId !== "gateway" ? resolvedNodeId : "";

    const authUser = await requireAuth(request, reply, security.config.jwtSecret);
    if (!authUser) return;
    if (resolvedNodeId && resolvedNodeId !== "gateway" && ws?.canAccessNode && !ws.canAccessNode(resolvedNodeId, authUser.id)) {
      return reply.status(404).send({ error: "Node not found" });
    }
    const termId = `term-${uuidv7()}`;
    surfaceRegistry.setOwner(termId, authUser.id);

    try {
      let surface: TerminalSurface | RemoteTerminalSurface;
      if (remoteNodeId) {
        if (!ws) {
          return reply.status(503).send({
            error: "REMOTE_NODE_UNAVAILABLE",
            details: "Remote terminals require the WebSocket control plane",
          });
        }
        surface = new RemoteTerminalSurface(termId, ws, remoteNodeId, { ...(shell ? { shell } : {}), cols, rows });
        surfaceRegistry.registerInstance(termId, surface);
        try {
          await surface.start({ sessionId, projectRoot, nodeId: remoteNodeId });
          surfaceRegistry.onSurfaceStarted?.(termId, surface);
        } catch (err) {
          surfaceRegistry.unregister(termId);
          throw err;
        }
      } else if (shell) {
        // Create terminal with a specific shell, bypassing the default factory
        surface = new TerminalSurface(termId, { shell });
        surfaceRegistry.registerInstance(termId, surface);
        await surface.start({ sessionId, projectRoot });
        surfaceRegistry.onSurfaceStarted?.(termId, surface);
      } else {
        surface = await surfaceRegistry.startSurface("terminal", termId, {
          sessionId,
          projectRoot,
        }) as TerminalSurface;
      }

      // onOutput is auto-wired by surfaceRegistry.onSurfaceStarted
      if (cols && rows) surface.resize(cols, rows);

      audit.write({
        sessionId,
        actionId: uuidv7(),
        actionType: "terminal.create",
        toolName: "terminal.stream",
        inputs: { termId, projectRoot, nodeId: remoteNodeId || "gateway" },
        status: "executed",
      });

      return reply.status(201).send(surface.snapshot());
    } catch (err) {
      return reply.status(500).send({
        error: "TERMINAL_ERROR",
        details: err instanceof Error ? err.message : "Failed to create terminal",
      });
    }
  });

  // GET /api/terminals — list terminals
  app.get("/api/terminals", async (request, reply) => {
    const user = await requireAuth(request, reply, security.config.jwtSecret);
    if (!user) return;
    const terminals = surfaceRegistry
      .listSurfaces()
      .filter((s) => s.type === "terminal" && security.access.surface(s.id, user.id))
      .map((s) => {
        const snapshot = s.snapshot();
        const toolExecution = getManagedTerminalExecution(snapshot.id);
        const toolExecutions = getManagedTerminalExecutions(snapshot.id);
        return toolExecution || toolExecutions.length > 0
          ? { ...snapshot, metadata: { ...snapshot.metadata, toolExecution, toolExecutions } }
          : snapshot;
      });
    return { terminals };
  });

  // GET /api/terminals/shells — list available shells on this host
  app.get("/api/terminals/shells", async () => {
    return { shells: availableShells() };
  });

  // GET /api/terminals/:id — get terminal info
  app.get("/api/terminals/:id", async (request, reply) => {
    const { id } = request.params as { id: string };
    const surface = surfaceRegistry.getSurface(id);
    if (!surface || surface.type !== "terminal") {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Terminal not found" });
    }
    return surface.snapshot();
  });

  // POST /api/terminals/:id/write — write data to terminal
  app.post("/api/terminals/:id/write", async (request, reply) => {
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const data = typeof body["data"] === "string" ? body["data"] : "";

    const surface = surfaceRegistry.getSurface(id) as TerminalSurface | undefined;
    if (!surface || surface.type !== "terminal") {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Terminal not found" });
    }

    try {
      surface.write(data);
      return { ok: true };
    } catch (err) {
      return reply.status(400).send({
        error: "TERMINAL_ERROR",
        details: err instanceof Error ? err.message : "Write failed",
      });
    }
  });

  // POST /api/terminals/:id/resize — resize terminal
  app.post("/api/terminals/:id/resize", async (request, reply) => {
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const cols = typeof body["cols"] === "number" ? body["cols"] : 120;
    const rows = typeof body["rows"] === "number" ? body["rows"] : 30;

    const surface = surfaceRegistry.getSurface(id) as TerminalSurface | undefined;
    if (!surface || surface.type !== "terminal") {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Terminal not found" });
    }

    surface.resize(cols, rows);
    return { ok: true, cols, rows };
  });

  // DELETE /api/terminals/:id — kill terminal
  app.delete("/api/terminals/:id", async (request, reply) => {
    const { id } = request.params as { id: string };
    const stopped = await surfaceRegistry.stopSurface(id, "user request");
    if (!stopped) {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Terminal not found" });
    }

    audit.write({
      actionId: uuidv7(),
      actionType: "terminal.stop",
      toolName: "terminal.stream",
      inputs: { termId: id },
      status: "executed",
    });

    return { ok: true };
  });

  // POST /api/terminals/:id/execute — run a command and return output
  app.post("/api/terminals/:id/execute", async (request, reply) => {
    const { id } = request.params as { id: string };
    const body = (request.body as Record<string, unknown>) ?? {};
    const command = typeof body["command"] === "string" ? body["command"] : "";
    // Timeout invariant: route executions are always bounded. Callers may lift
    // the 1-hour default up to the 24-hour cap, but there is no unbounded mode.
    const timeout = resolveCommandTimeoutMs(body["timeout"]);

    if (!command.trim()) {
      return reply.status(400).send({ error: "VALIDATION_ERROR", details: "command is required" });
    }

    const surface = surfaceRegistry.getSurface(id) as TerminalSurface | undefined;
    if (!surface || surface.type !== "terminal") {
      return reply.status(404).send({ error: "NOT_FOUND", details: "Terminal not found" });
    }

    try {
      // Ensure shell integration is ready before executing
      await surface.waitForPrompt();
      const shell = String(surface.snapshot().metadata?.shell ?? "");
      const powershell = isPowerShellShell(shell);
      const marker = `__JAIT_EXIT__${Date.now()}_${Math.random().toString(36).slice(2)}__`;
      const markerRe = new RegExp(`${escapeRegExp(marker)}(-?\\d+)`, "g");

      // Execute command inside the interactive shell and append a unique
      // sentinel so completion does not depend on shell integration markers.
      const result = await new Promise<{ output: string; exitCode: number | null; timedOut: boolean }>((resolve) => {
        let raw = "";
        let settled = false;
        let settleTimer: ReturnType<typeof setTimeout> | null = null;
        let dMatch: { exitCode: number; end: number } | null = null;
        let pendingExitCode: number | null = null;

        const listener = (data: string) => {
          raw += data;

          if (settled) return;

          // Completion already detected: keep the settle window open while
          // output is still flushing. ConPTY can deliver command output after
          // the completion marker or the shell prompt; re-arming the 50ms
          // timer on every chunk means we settle 50ms after the stream goes
          // quiet instead of dropping late output.
          if (settleTimer) {
            clearTimeout(settleTimer);
            settleTimer = setTimeout(() => finish(false, pendingExitCode), 50);
            return;
          }

          // Preferred path: OSC 633;D carries the real exit code, and the
          // following 633;B confirms the shell is back at the prompt.  Wait for
          // B before settling — the shell can flush command output after D.
          if (!dMatch) {
            const m = raw.match(OSC_DONE_RE);
            if (m) {
              dMatch = { exitCode: m[1] ? parseInt(m[1], 10) : 0, end: m.index! + m[0].length };
            }
          }
          if (dMatch && OSC_PROMPT_END_RE.test(raw.slice(dMatch.end))) {
            pendingExitCode = dMatch.exitCode;
            settleTimer = setTimeout(() => finish(false, pendingExitCode), 50);
            return;
          }

          markerRe.lastIndex = 0;
          if (markerRe.test(raw)) {
            settleTimer = setTimeout(() => finish(false), 50);
            return;
          }

          // No shell integration markers: fall back to prompt detection.
          if (!dMatch && hasShellPrompt(raw, shell)) {
            pendingExitCode = inferFallbackExitCode(raw);
            settleTimer = setTimeout(() => finish(false, pendingExitCode), 100);
          }
        };

        const finish = (timedOut: boolean, exitCode: number | null = null) => {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          if (settleTimer) clearTimeout(settleTimer);
          surface.removeOutputListener(listener);

          // Clean up temp script file
          if (tmpFile) {
            try { unlinkSync(tmpFile); } catch { /* already gone */ }
          }

          // Fallbacks for the exit code, in order of authority: the settled
          // OSC 633;D marker, then any 633;D still present in the buffer, then
          // the inline sentinel / text heuristic applied below.
          if (exitCode == null && dMatch) exitCode = dMatch.exitCode;
          if (exitCode == null) {
            const integrated = parseShellIntegrationExitCode(raw);
            if (integrated != null) exitCode = integrated;
          }

          // Strip all OSC 633 sequences — they are invisible control codes,
          // so removing them leaves visible text in order:
          //   echoed command → command output → prompt text
          let output = raw.replace(/\x1b\]633;[A-Z][^\x07]*(?:\x07|\x1b\\)/g, "");
          output = stripAnsi(output).replace(/\r/g, "");
          const markerMatches = [...output.matchAll(markerRe)];
          if (exitCode == null && markerMatches.length > 0) {
            exitCode = parseInt(markerMatches[markerMatches.length - 1]![1]!, 10);
          }
          if (markerMatches.length > 0) {
            const lastMarker = markerMatches[markerMatches.length - 1]!;
            output = output.slice(0, lastMarker.index ?? 0) + output.slice((lastMarker.index ?? 0) + lastMarker[0].length);
          }

          // Split into lines for targeted cleanup
          const lines = output.split("\n");

          // Remove echoed command line(s)
          if (tmpFile) {
            // For dot-sourced multi-line: remove the ". 'path'" echo
            if (lines.length > 0 && (lines[0]!.trim().startsWith(". '") || lines[0]!.trim().startsWith("."))) {
              lines.shift();
            }
          } else {
            const cmdLines = command.trim().split("\n").map((l) => l.trim());
            while (lines.length > 0 && cmdLines.length > 0) {
              const head = lines[0]!.trim();
              const cmdHead = cmdLines[0]!;
              if (head === cmdHead || head.endsWith(cmdHead) || cmdHead.startsWith(head)) {
                lines.shift();
                cmdLines.shift();
              } else {
                break;
              }
            }
          }

          // Remove trailing empty lines
          while (lines.length > 0 && lines[lines.length - 1]!.trim() === "") {
            lines.pop();
          }

          // Remove the prompt line at the end.
          if (lines.length > 0) {
            const lastLine = lines[lines.length - 1]!.replace(/^[^\x07]*\x07/, "").trim();
            if (isShellPromptLine(lastLine, shell)) {
              lines.pop();
            }
          }

          output = lines.join("\n").trim();
          if (output.length > 200_000) output = "…(truncated)\n" + output.slice(-200_000);
          resolve({ output: output || "(no output)", exitCode, timedOut });
        };

        surface.addOutputListener(listener);

        const timer = setTimeout(() => {
          surface.write("\x03\r");
          setTimeout(() => finish(true), 500);
        }, timeout);

        // For multi-line commands, write to a temp .ps1 file and
        // dot-source it — PSReadLine treats \n as separate Enter
        // keystrokes, garbling execution order.
        let tmpFile: string | null = null;
        if (command.includes("\n")) {
          const dir = join(tmpdir(), "jait-terminal");
          mkdirSync(dir, { recursive: true });
          tmpFile = join(dir, `cmd-${Date.now()}.ps1`);
          writeFileSync(tmpFile, command, "utf-8");
          if (powershell) {
            surface.write(`. '${tmpFile.replace(/'/g, "''")}'\r`);
          } else {
            surface.write(`. '${tmpFile.replace(/'/g, `'\\''`)}'\r`);
          }
        } else {
          surface.write(command + "\r");
        }
      });

      const cleanOutput = result.output;
      const ok = !result.timedOut && result.exitCode === 0;
      const message = ok
        ? "Command completed (exit code 0)"
        : result.timedOut
          ? `Command timed out after ${timeout}ms`
          : result.exitCode == null
            ? "Command failed (exit status unavailable)"
            : `Command failed (exit code ${result.exitCode})`;

      audit.write({
        sessionId: surface.sessionId ?? undefined,
        actionId: uuidv7(),
        actionType: "terminal.run",
        toolName: "terminal.run",
        inputs: { command },
        outputs: {
          output: cleanOutput.slice(0, 10000),
          exitCode: result.exitCode,
          timedOut: result.timedOut,
        },
        status: ok ? "executed" : "failed",
      });

      return {
        ok,
        message,
        output: cleanOutput,
        exitCode: result.exitCode,
        timedOut: result.timedOut,
      };
    } catch (err) {
      return reply.status(500).send({
        error: "TERMINAL_ERROR",
        details: err instanceof Error ? err.message : "Command execution failed",
      });
    }
  });

  // POST /api/tools/execute — generic tool execution endpoint
  app.post("/api/tools/execute", async (request, reply) => {
    const body = (request.body as Record<string, unknown>) ?? {};
    const toolName = typeof body["tool"] === "string" ? body["tool"] : "";
    const input = body["input"] ?? {};
    let sessionId = typeof body["sessionId"] === "string" ? body["sessionId"] : "default";
    const projectRoot = typeof body["projectRoot"] === "string" ? body["projectRoot"] : process.cwd();
    const nodeId = typeof body["nodeId"] === "string" ? body["nodeId"].trim() : "";
    const dryRun = body["dryRun"] === true;
    const consentTimeoutMs = typeof body["consentTimeoutMs"] === "number" ? body["consentTimeoutMs"] : undefined;

    if (!toolName) {
      return reply.status(400).send({ error: "VALIDATION_ERROR", details: "tool name is required" });
    }

    const user = await requireAuth(request, reply, security.config.jwtSecret);
    if (!user) return;
    if (nodeId && nodeId !== "gateway" && ws?.canAccessNode && !ws.canAccessNode(nodeId, user.id)) {
      return reply.status(404).send({ error: "Node not found" });
    }
    const terminalInput = (input && typeof input === "object" ? input : {}) as { terminalId?: string; sessionId?: string };
    if ((terminalInput.terminalId && !security.access.surface(terminalInput.terminalId, user.id))
        || (terminalInput.sessionId && terminalInput.sessionId !== "default" && !security.access.session(terminalInput.sessionId, user.id))) {
      return reply.status(404).send({ error: "Resource not found" });
    }
    sessionId = security.access.executionSession(sessionId, user.id, projectRoot);
    const context = {
      userId: user.id,
      sessionId,
      actionId: uuidv7(),
      projectRoot,
      requestedBy: "api",
    } as const;

    if (nodeId && nodeId !== "gateway") {
      if (!ws) {
        return reply.status(503).send({
          error: "REMOTE_NODE_UNAVAILABLE",
          details: "Remote node execution requires the WebSocket control plane",
        });
      }
      try {
        return await ws.proxyToolOp<ToolResult>(
          nodeId,
          toolName,
          input as Record<string, unknown>,
          {
            sessionId,
            projectRoot,
            timeoutMs: consentTimeoutMs ?? 120_000,
          },
        );
      } catch (err) {
        return reply.status(502).send({
          ok: false,
          message: err instanceof Error ? err.message : "Remote node execution failed",
        });
      }
    }

    const result = toolExecutor
      ? await toolExecutor(toolName, input, context, { dryRun, consentTimeoutMs })
      : await toolRegistry.execute(toolName, input, context, audit);

    return result;
  });

  // GET /api/tools — list all available tools
  app.get("/api/tools", async (request) => {
    const user = await resolveAuth(request, security.config.jwtSecret);
    const tools = toolRegistry.list().filter((tool) => isUtcpToolVisibleToUser(tool, user?.id)).map((t) => ({
      name: t.name,
      description: t.description,
      page: t.page,
      category: t.category,
      risk: t.risk,
      source: t.source,
      sourceMetadata: t.sourceMetadata,
    }));
    return { tools };
  });

  // GET /api/surfaces — list all surfaces
  app.get("/api/surfaces", async (request, reply) => {
    const user = await requireAuth(request, reply, security.config.jwtSecret);
    if (!user) return;
    return {
      surfaces: surfaceRegistry.listSnapshots().filter((s) => security.access.surface(s.id, user.id)),
      registeredTypes: surfaceRegistry.registeredTypes,
    };
  });
}
