// The contract suite reads the same typed fixtures that the gateway imports.
import type {
  PlanTask, ProviderLoginResult, ProviderAuthStatus, ProviderAuthInfo,
  CreateThreadParams, UpdateThreadParams, RuntimeMode,
} from "../../../packages/shared/src/types/index.js";

const plan = {
  id: "task", title: "Check changes", description: "Verify and review", status: "approved",
  skillCandidate: false, skillTitle: "Checks", skillRationale: "Repeatable",
  threadId: "thread", dependsOn: ["prepare"],
  resources: { reads: ["src"], writes: ["out"], protects: ["out/**/*.spec.ts"], protectTests: true },
  worker: { kind: "jait", model: "fixture", backend: "openai" },
  tools: ["file.read", "file.write"], maxAttempts: 2, priority: -1, timeoutSeconds: 30,
  verification: [
    { id: "a", label: "Command", check: { kind: "command", command: "fixture", timeoutSeconds: 4 } },
    { id: "b", label: "File", check: { kind: "artifact", path: "out/ok" } },
    { id: "c", label: "Text", required: false, check: {
      kind: "content", path: "out/result", contains: ["ok"], notContains: ["bad"], matches: "^ok", minBytes: 2,
    } },
    { id: "d", label: "Data", check: {
      kind: "json", path: "out/result.json", schema: {
        type: "object", required: ["values"], properties: {
          values: { type: "array", minItems: 1, maxItems: 2, items: { enum: [true, null, "ok", 1.25] } },
          label: { type: "string", minLength: 0, maxLength: 3 },
          count: { type: "integer", minimum: 0, maximum: 3 },
        },
      },
    } },
    { id: "e", label: "Review", required: true, check: {
      kind: "review", criteria: "Correct", paths: ["out/result"], backend: "ollama", model: "review",
    } },
  ],
} satisfies Required<PlanTask>;

const workers = [plan.worker, { kind: "jait" }, { kind: "acp", providerId: "p", model: "acp-model" },
  { kind: "agent", agentId: "a" }, { kind: "none" }] satisfies NonNullable<PlanTask["worker"]>[];
const login = {
  ok: true, status: "started", providerId: "p", message: "Ready", terminalId: "terminal-1",
} satisfies ProviderLoginResult;
const picker = { login: true, logout: false, deviceCode: false, authenticated: null } satisfies ProviderAuthInfo;
const auth = { ...picker, loginError: "Sign-in failed" } satisfies ProviderAuthStatus;
const create = { title: "Owned", providerId: "p", kind: "delivery", userId: "owner" } satisfies CreateThreadParams;
const update = { model: null, status: "interrupted", reasoningEffort: null, providerId: "other" } satisfies UpdateThreadParams;
const modes = ["supervised", "full-access"] satisfies RuntimeMode[];
console.log(JSON.stringify({ plan, workers, login, picker, auth, create, update, modes }));
