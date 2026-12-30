import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { fileURLToPath } from "node:url";
import type { ToolDefinition, ToolResult } from "./contracts.js";

const worker = fileURLToPath(new URL("../../bin/camera.py", import.meta.url));
const definitions: Omit<ToolDefinition, "execute">[] = JSON.parse(
  readFileSync(new URL("../../bin/camera.json", import.meta.url), "utf8"),
);
const active = new Map<string, () => void>();

export function cameraTools(): ToolDefinition[] {
  return definitions.map(definition => ({
    ...definition,
    defaultConsentLevel: ["camera.snapshot", "camera.live", "camera.install"].includes(definition.name)
      ? "dangerous" : "none",
    async execute(input, context): Promise<ToolResult> {
      if (!context.userId || !context.sessionId || context.signal?.aborted) {
        return { ok: false, message: "Camera tools need an active signed-in chat." };
      }
      const key = JSON.stringify([context.userId, context.sessionId]);
      const op = definition.name.slice(7);
      if (op === "stop") {
        const stop = active.get(key);
        stop?.();
        return { ok: true, message: stop ? "Camera cancellation requested." : "No active camera." };
      }
      const capture = op === "snapshot" || op === "live";
      if (capture && active.has(key)) return { ok: false, message: "Stop the current camera first." };
      const body = JSON.stringify(input ?? {});
      if (body.length > 4096) return { ok: false, message: "Camera arguments too long." };
      return new Promise(resolve => {
        const child = spawn("python3", ["-I", "-B", worker, op], {
          cwd: homedir(), stdio: ["pipe", "pipe", "ignore"],
          timeout: op === "install" ? 120000 : 60000, killSignal: "SIGKILL",
        });
        const stop = () => { child.kill("SIGKILL"); };
        if (capture) active.set(key, stop);
        context.signal?.addEventListener("abort", stop, { once: true });
        let result = "";
        child.stdout.setEncoding("utf8").on("data", chunk => {
          result += chunk;
          if (result.length > 262144) stop();
        });
        child.stdin.on("error", stop);
        child.stdin.end(body);
        child.once("error", () => resolve({ ok: false, message: "Cannot start isolated Python 3 camera worker." }));
        child.once("close", code => {
          if (capture) active.delete(key);
          context.signal?.removeEventListener("abort", stop);
          if (code === 0) {
            try {
              resolve(JSON.parse(result));
              return;
            } catch { /* Invalid worker output is never forwarded. */ }
          }
          resolve({ ok: false, message: "Camera stopped, timed out or failed." });
        });
      });
    },
  }));
}
