import { nanoid } from "nanoid";
import type { WsControlPlane } from "../ws.js";
import type { ToolDefinition, ToolResult } from "./contracts.js";

interface WorkerInput {
  action: "list" | "status" | "start" | "result";
  nodeId?: string;
  command?: string;
  jobId?: string;
}

export function createResourceWorkerTool(ws: WsControlPlane): ToolDefinition<WorkerInput> {
  return {
    name: "resource.worker",
    displayName: "PC Resource Worker",
    description: "List, inspect or use your opted-in Windows PC for Linux CPU or supported GPU work. Commands run in the dedicated JaitWorker WSL 2 distro, starting in its home directory. Start returns a job ID; result returns its current state and recent output. The owner can stop the entire worker from the desktop tray at any time.",
    tier: "standard",
    category: "terminal",
    source: "builtin",
    risk: "high",
    defaultConsentLevel: "once",
    parameters: {
      type: "object",
      properties: {
        action: { type: "string", enum: ["list", "status", "start", "result"] },
        nodeId: { type: "string", description: "PC ID from list. Required for status, start and result." },
        command: { type: "string", description: "Linux shell command for start. It uses the PC's dedicated workspace, not the gateway filesystem." },
        jobId: { type: "string", description: "Job ID from start. Required for result." },
      },
      required: ["action"],
    },
    async execute(input, context) {
      if (!context.userId) return { ok: false, message: "A signed-in user is required." };
      const nodes = ws.listResourceWorkers(context.userId);
      if (input.action === "list") {
        return {
          ok: true,
          message: nodes.length ? "Connected PC resource workers." : "No compatible PC resource workers are connected.",
          data: { nodes },
        };
      }
      if (!input.nodeId || !nodes.some((node) => node.id === input.nodeId)) {
        return { ok: false, message: "Choose one of your connected PC resource workers." };
      }
      let args: Record<string, unknown>;
      switch (input.action) {
        case "status":
          args = { action: "status" };
          break;
        case "start":
          if (typeof input.command !== "string" || !input.command.trim() || Buffer.byteLength(input.command) > 16_384) {
            return { ok: false, message: "Supply a Linux shell command of up to 16 KiB." };
          }
          args = { action: "start", command: input.command, jobId: nanoid() };
          break;
        case "result":
          if (typeof input.jobId !== "string" || !input.jobId) return { ok: false, message: "Supply the job ID from start." };
          args = { action: "result", jobId: input.jobId };
          break;
        default:
          return { ok: false, message: "Unsupported resource worker action." };
      }
      const backgroundId = input.action === "start" && input.command
        ? ws.registerRemoteBackgroundCommand({ nodeId: input.nodeId, sessionId: context.sessionId, command: input.command })
        : undefined;
      try {
        const result = await ws.proxyToolOp<ToolResult>(input.nodeId, "resource.worker", args, {
          sessionId: context.sessionId,
          userId: context.userId,
          backgroundId,
          timeoutMs: 15_000,
        });
        if (!result.ok && backgroundId) ws.unregisterRemoteBackgroundCommand(backgroundId);
        return result;
      } catch (error) {
        if (backgroundId && !(error instanceof Error && error.message.includes("timed out"))) {
          ws.unregisterRemoteBackgroundCommand(backgroundId);
        }
        return { ok: false, message: error instanceof Error ? error.message : String(error), ...(input.action === "start" ? { data: { jobId: args.jobId } } : {}) };
      }
    },
  };
}
