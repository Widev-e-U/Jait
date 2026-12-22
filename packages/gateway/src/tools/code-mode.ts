import { Worker } from "node:worker_threads";
import type { ToolDefinition, ToolResult } from "./contracts.js";
import type { ToolRegistry } from "./registry.js";
import { projectModelData } from "./model-result.js";
import { validateToolInput } from "./validate.js";

export const CODE_MODE = "tools.execute";
export const codeModeTool: ToolDefinition = {
  name: CODE_MODE,
  tier: "core",
  category: "meta",
  source: "builtin",
  risk: "high",
  description:
    "Prefer Code Mode for multi-step work or filtering large results. Supply an async JavaScript body. Discover available tools with return await search({query:'files'}). Use exact returned names with await tools[name](args) or await call(name,args). Results have ok, message, data. Await each call. Up to 16 operations, no host APIs. Return a concise JSON value to the model. Each tool retains normal approvals. Use direct tools for images and user interaction.",
  parameters: {
    type: "object",
    properties: { code: { type: "string", description: "JavaScript function body with await and return" } },
    required: ["code"],
  },
  // Only provider dispatchers can supply a scoped catalog and guarded executor.
  async execute() {
    return { ok: false, message: "Code Mode requires a provider tool session." };
  },
};

interface CodeModeOptions {
  registry: ToolRegistry;
  candidates: ToolDefinition[];
  encodeName?: (name: string) => string;
  signal?: AbortSignal;
  invoke: (name: string, args: Record<string, unknown>) => Promise<ToolResult>;
}

const MAX_OPERATIONS = 16;
const MAX_JSON = 1024 * 1024;
let active = 0;

export async function runCodeMode(input: unknown, options: CodeModeOptions): Promise<ToolResult> {
  const code = (input as { code?: unknown } | null)?.code;
  if (typeof code !== "string" || !code.trim() || code.length > 32_768) {
    return { ok: false, message: "Supply 1–32768 characters of JavaScript." };
  }
  if (active >= 8) return { ok: false, message: "Code Mode is busy." };
  const { registry, signal, invoke } = options;
  const candidates = options.candidates.filter((t) => t.name !== CODE_MODE);
  const url = new URL(
    import.meta.url.endsWith(".ts") ? "./code-mode-worker.mts" : "./code-mode-worker.mjs",
    import.meta.url,
  );
  active++;
  let worker: Worker | undefined;
  const actions: string[] = [];
  const summary = () => (actions.length ? ` (${actions.join(", ")})` : "");
  try {
    signal?.throwIfAborted();
    worker = new Worker(url, { workerData: { code }, execArgv: [] });
    // Exclude time waiting for tools (especially interactive approvals).
    let remaining = 3000;
    for (let count = 0; ; count++) {
      const start = performance.now();
      const raw = await receive(worker, remaining, signal);
      remaining -= performance.now() - start;
      if (remaining <= 0) throw Error("Execution time limit reached");
      if (typeof raw !== "string") throw Error("Invalid Code Mode response");
      if (raw.length > 65_536) throw Error("Code Mode output too large. Return a smaller summary.");
      const { kind, name, args, value } = JSON.parse(raw);
      if (kind === "done") return { ok: true, message: `Code completed${summary()}`, data: value };
      if (kind === "error") throw Error(String(value));
      if (count >= MAX_OPERATIONS) throw Error("Code Mode operation limit reached");
      if (typeof name !== "string" || !name || name.length > 512) throw Error("Invalid tool name or query");
      signal?.throwIfAborted();
      let reply: unknown;
      if (kind === "search") {
        const limit = Number.isInteger(args) ? Math.min(20, Math.max(1, args)) : 5;
        reply = registry
          .search(name, { candidates, limit })
          .map(({ name, description, parameters }) => ({ name, description, parameters }));
      } else {
        if (kind !== "call") throw Error("Invalid Code Mode operation");
        let tool = candidates.find(t => t.name === name);
        const encode = options.encodeName;
        if (!tool && encode && !registry.get(name) && name.includes("_")) {
          // Reject collisions even when one of the tools is hidden or disabled.
          const matches = registry.list().filter(t => encode(t.name) === name);
          if (matches.length === 1 && candidates.includes(matches[0]!)) tool = matches[0];
        }
        if (!tool || registry.get(tool.name) !== tool) throw Error(`Unavailable tool: ${name}`);
        if (!args || typeof args !== "object" || Array.isArray(args))
          throw Error("Expected tool arguments object");
        const validation = validateToolInput(tool.parameters, args);
        if (!validation.valid) throw Error(validation.errors.join("; "));
        actions.push(tool.name);
        const result = await invoke(tool.name, args);
        if (!result.ok) actions[actions.length - 1] = `${tool.name} failed`;
        signal?.throwIfAborted();
        reply = {
          ok: result.ok,
          message: result.message,
          data: result.modelImage ? undefined : projectModelData(result.data),
        };
      }
      const json = JSON.stringify(reply);
      if (json.length > MAX_JSON) throw Error("Tool result too large for Code Mode. Request a smaller page.");
      worker.postMessage(json);
    }
  } catch (error) {
    return {
      ok: false,
      message: `Code Mode${summary()}: ${error instanceof Error ? error.message : String(error)}`,
    };
  } finally {
    try {
      await worker?.terminate();
    } finally {
      active--;
    }
  }
}

function receive(worker: Worker, timeout: number, signal?: AbortSignal): Promise<string> {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => finish(Error("Execution time limit reached")), timeout);
    const cancel = () => finish(Error("Cancelled"));
    const exit = () => finish(Error("Sandbox stopped"));
    function finish(error?: Error, message?: string) {
      clearTimeout(timer);
      signal?.removeEventListener("abort", cancel);
      worker.off("exit", exit).off("error", finish).off("message", receiveMessage);
      if (error) reject(error);
      else resolve(message!);
    }
    function receiveMessage(message: string) {
      finish(undefined, message);
    }
    signal?.addEventListener("abort", cancel, { once: true });
    worker.once("exit", exit).once("error", finish).once("message", receiveMessage);
  });
}
