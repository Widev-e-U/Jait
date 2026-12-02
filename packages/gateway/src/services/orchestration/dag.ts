/**
 * Plan graph validation: ids, dependencies, cycles, resource claims, gates and
 * limits. Deterministic and free of I/O. Invalid plans never reach the scheduler.
 */
import { isJaitBackend, JAIT_BACKENDS, ORCHESTRATION_LIMITS, WORKFLOW_TOOL_NAMES } from "@jait/shared";
import type { ResolvedAgentWorker, TaskWorker, VerificationCheck, VerificationGate } from "@jait/shared/types";
import { readJsonSchema } from "./json-schema-lite.js";
import {
  isGlobKey,
  isNamedResourceKey,
  normalizeResourceKey,
  PROJECT_ROOT_KEY,
  type ResourceClaims,
  TEST_PROTECT_GLOBS,
} from "./resources.js";

export type PlanGraphIssueCode =
  | "invalid_shape"
  | "empty_plan"
  | "too_many_tasks"
  | "invalid_task_id"
  | "duplicate_task_id"
  | "invalid_title"
  | "invalid_description"
  | "missing_dependency"
  | "self_dependency"
  | "duplicate_dependency"
  | "cycle"
  | "invalid_resource"
  | "contradictory_resource"
  | "invalid_attempts"
  | "invalid_timeout"
  | "invalid_priority"
  | "missing_verification"
  | "invalid_verification"
  | "invalid_workers"
  | "invalid_worker"
  | "invalid_tools"
  | "agent_unavailable"
  | "task_not_approved"
  | "workspace_required";

/** A worker as a run stores it: saved agents are resolved to their snapshot when the run starts. */
export type StoredTaskWorker = Exclude<TaskWorker, { kind: "agent" }> | ResolvedAgentWorker | { kind: "agent"; agentId: string };

export interface PlanGraphIssue {
  code: PlanGraphIssueCode;
  taskId: string | null;
  message: string;
}

export interface NormalizedPlanTask {
  id: string;
  title: string;
  description: string;
  dependsOn: string[];
  claims: ResourceClaims;
  worker: StoredTaskWorker;
  /** Tools the in-process worker may use. Empty for ACP and check-only tasks. */
  tools: string[];
  maxAttempts: number;
  timeoutSeconds: number;
  priority: number;
  verification: VerificationGate[];
}

export type PlanGraphResult =
  | { ok: true; tasks: NormalizedPlanTask[]; order: string[] }
  | { ok: false; issues: PlanGraphIssue[] };

const ID_PATTERN = /^[A-Za-z0-9][A-Za-z0-9_.-]{0,63}$/;
const MAX_TITLE = 200;
const MAX_DESCRIPTION = 4000;
const MAX_RESOURCE_ENTRIES = 100;
const MAX_PROTECT_ENTRIES = 50;
const MAX_GATES = 20;
const MAX_COMMAND = 2000;
const MAX_GATE_TIMEOUT_SECONDS = 3600;

type Issues = PlanGraphIssue[];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function addIssue(issues: Issues, code: PlanGraphIssueCode, taskId: string | null, message: string): void {
  issues.push({ code, taskId, message });
}

function describeEntry(value: unknown): string {
  return typeof value === "string" ? JSON.stringify(value.slice(0, 80)) : typeof value;
}

function readInteger(
  issues: Issues,
  taskId: string,
  raw: unknown,
  fallback: number,
  range: { min: number; max: number },
  code: PlanGraphIssueCode,
  label: string,
): number {
  if (raw === undefined) return fallback;
  if (typeof raw === "number" && Number.isInteger(raw) && raw >= range.min && raw <= range.max) return raw;
  addIssue(issues, code, taskId, `${label} must be an integer from ${range.min} to ${range.max}`);
  return fallback;
}

function readDependencies(issues: Issues, taskId: string, raw: unknown): string[] {
  if (raw === undefined) return [];
  if (!Array.isArray(raw) || raw.some((entry) => typeof entry !== "string")) {
    addIssue(issues, "invalid_shape", taskId, "dependsOn must be an array of task ids");
    return [];
  }
  const deps = raw as string[];
  if (new Set(deps).size !== deps.length) {
    addIssue(issues, "duplicate_dependency", taskId, `task "${taskId}" lists a dependency more than once`);
  }
  return [...new Set(deps)];
}

function readKeys(issues: Issues, taskId: string, raw: unknown, field: "reads" | "writes"): string[] {
  if (raw === undefined) return [];
  if (!Array.isArray(raw) || raw.length > MAX_RESOURCE_ENTRIES) {
    addIssue(issues, "invalid_resource", taskId, `resources.${field} must be an array of at most ${MAX_RESOURCE_ENTRIES} entries`);
    return [];
  }
  const keys: string[] = [];
  for (const entry of raw) {
    const key = normalizeResourceKey(entry);
    if (key === null) {
      addIssue(issues, "invalid_resource", taskId, `resources.${field} entry ${describeEntry(entry)} is not a safe project path or name:<id>`);
    } else {
      keys.push(key);
    }
  }
  return [...new Set(keys)];
}

/**
 * Paths inside `writes` the task must leave untouched. Entries are paths or globs,
 * never named resources. Declaring protections without any write path, or a plain
 * path that covers a whole write entry, would leave the task unable to write, so
 * both are rejected as contradictory.
 */
function readProtects(issues: Issues, taskId: string, raw: unknown, writes: readonly string[]): string[] {
  if (raw === undefined) return [];
  if (!Array.isArray(raw) || raw.length > MAX_PROTECT_ENTRIES) {
    addIssue(issues, "invalid_resource", taskId, `resources.protects must be an array of at most ${MAX_PROTECT_ENTRIES} entries`);
    return [];
  }
  const keys: string[] = [];
  for (const entry of raw) {
    const key = normalizeResourceKey(entry);
    if (key === null || isNamedResourceKey(key)) {
      addIssue(issues, "invalid_resource", taskId, `resources.protects entry ${describeEntry(entry)} is not a safe project path or glob`);
    } else {
      keys.push(key);
    }
  }
  const protects = [...new Set(keys)];
  if (protects.length === 0) return [];
  const writePaths = writes.filter((write) => !isNamedResourceKey(write));
  if (writePaths.length === 0) {
    addIssue(issues, "contradictory_resource", taskId, "resources.protects needs at least one path under resources.writes");
    return [];
  }
  for (const key of protects) {
    if (isGlobKey(key)) continue;
    const covered = writePaths.find((write) => key === PROJECT_ROOT_KEY || write === key || write.startsWith(`${key}/`));
    if (covered !== undefined) {
      addIssue(issues, "contradictory_resource", taskId, `${covered} lies inside protected ${key}, so the task could never write it`);
    }
  }
  return protects;
}

/** Absent resources claim the whole project for writing; `{}` declares no claims. */
function readClaims(issues: Issues, taskId: string, raw: unknown): ResourceClaims {
  if (raw === undefined) return { reads: [], writes: [PROJECT_ROOT_KEY] };
  if (!isRecord(raw)) {
    addIssue(issues, "invalid_resource", taskId, "resources must be an object with reads and writes arrays");
    return { reads: [], writes: [] };
  }
  const reads = readKeys(issues, taskId, raw.reads, "reads");
  const writes = readKeys(issues, taskId, raw.writes, "writes");
  for (const key of reads) {
    if (writes.includes(key)) {
      addIssue(issues, "contradictory_resource", taskId, `${key} is listed as both read and write; declare it under writes only`);
    }
  }
  let protects = readProtects(issues, taskId, raw.protects, writes);
  if (raw.protectTests !== undefined && typeof raw.protectTests !== "boolean") {
    addIssue(issues, "invalid_resource", taskId, "resources.protectTests must be a boolean");
  } else if (raw.protectTests === true) {
    if (!writes.some((write) => !isNamedResourceKey(write))) {
      addIssue(issues, "contradictory_resource", taskId, "resources.protectTests needs at least one path under resources.writes");
    } else {
      protects = [...new Set([...protects, ...TEST_PROTECT_GLOBS])];
    }
  }
  return protects.length > 0 ? { reads, writes, protects } : { reads, writes };
}

const MAX_CONTENT_NEEDLES = 20;
const MAX_NEEDLE = 1000;
const MAX_PATTERN = 500;
const MAX_CRITERIA = 2000;
const MAX_REVIEW_PATHS = 20;

function readFilePath(raw: unknown): string | null {
  const path = normalizeResourceKey(raw);
  if (path === null || path === PROJECT_ROOT_KEY || isNamedResourceKey(path) || isGlobKey(path)) return null;
  return path;
}

function readNeedles(raw: unknown): string[] | null {
  if (raw === undefined) return [];
  if (
    !Array.isArray(raw)
    || raw.length > MAX_CONTENT_NEEDLES
    || raw.some((entry) => typeof entry !== "string" || entry.length === 0 || entry.length > MAX_NEEDLE)
  ) {
    return null;
  }
  return raw as string[];
}

function readContentCheck(raw: Record<string, unknown>, invalid: (reason: string) => null): VerificationCheck | null {
  const path = readFilePath(raw.path);
  if (!path) return invalid("content path must be a project-relative file");
  const contains = readNeedles(raw.contains);
  const notContains = readNeedles(raw.notContains);
  if (!contains || !notContains) {
    return invalid(`contains and notContains must be arrays of at most ${MAX_CONTENT_NEEDLES} strings of 1-${MAX_NEEDLE} characters`);
  }
  const check: Extract<VerificationCheck, { kind: "content" }> = { kind: "content", path };
  if (contains.length > 0) check.contains = contains;
  if (notContains.length > 0) check.notContains = notContains;
  if (raw.matches !== undefined) {
    if (typeof raw.matches !== "string" || !raw.matches || raw.matches.length > MAX_PATTERN) {
      return invalid(`matches must be a regular expression of 1-${MAX_PATTERN} characters`);
    }
    try {
      new RegExp(raw.matches, "m");
    } catch {
      return invalid("matches is not a valid regular expression");
    }
    check.matches = raw.matches;
  }
  if (raw.minBytes !== undefined) {
    if (typeof raw.minBytes !== "number" || !Number.isInteger(raw.minBytes) || raw.minBytes < 0 || raw.minBytes > 10_000_000) {
      return invalid("minBytes must be an integer from 0 to 10000000");
    }
    check.minBytes = raw.minBytes;
  }
  if (!check.contains && !check.notContains && check.matches === undefined && check.minBytes === undefined) {
    return invalid("content gates need contains, notContains, matches or minBytes");
  }
  return check;
}

function readReviewCheck(raw: Record<string, unknown>, invalid: (reason: string) => null): VerificationCheck | null {
  const criteria = typeof raw.criteria === "string" ? raw.criteria.trim() : "";
  if (!criteria || criteria.length > MAX_CRITERIA) return invalid(`review criteria must be 1-${MAX_CRITERIA} characters`);
  const check: Extract<VerificationCheck, { kind: "review" }> = { kind: "review", criteria };
  if (raw.paths !== undefined) {
    if (!Array.isArray(raw.paths) || raw.paths.length === 0 || raw.paths.length > MAX_REVIEW_PATHS) {
      return invalid(`review paths must list 1-${MAX_REVIEW_PATHS} project-relative paths`);
    }
    const paths: string[] = [];
    for (const entry of raw.paths) {
      const key = normalizeResourceKey(entry);
      if (key === null || isNamedResourceKey(key) || isGlobKey(key)) return invalid(`review path ${describeEntry(entry)} is not a safe project path`);
      paths.push(key);
    }
    check.paths = [...new Set(paths)];
  }
  const { model, backend } = raw;
  if (model !== undefined) {
    if (typeof model !== "string" || model.length > MAX_WORKER_MODEL || !WORKER_MODEL.test(model)) {
      return invalid(`review model must be a model name of 1-${MAX_WORKER_MODEL} printable characters without spaces`);
    }
    check.model = model;
  }
  if (backend !== undefined) {
    if (model === undefined) return invalid("review backend needs a model");
    if (!isJaitBackend(backend)) return invalid(`review backend must be one of: ${JAIT_BACKENDS.join(", ")}`);
    check.backend = backend;
  }
  return check;
}

function readCheck(issues: Issues, taskId: string, gateId: string, raw: unknown): VerificationCheck | null {
  const invalid = (reason: string): null => {
    addIssue(issues, "invalid_verification", taskId, `gate "${gateId}": ${reason}`);
    return null;
  };
  if (!isRecord(raw)) return invalid("check must be an object");
  if (raw.kind === "command") {
    const command = typeof raw.command === "string" ? raw.command.trim() : "";
    if (!command || command.length > MAX_COMMAND) return invalid(`command must be 1-${MAX_COMMAND} characters`);
    if (raw.timeoutSeconds === undefined) return { kind: "command", command };
    const timeoutSeconds = readInteger(
      issues, taskId, raw.timeoutSeconds, 1,
      { min: 1, max: MAX_GATE_TIMEOUT_SECONDS }, "invalid_verification", `gate "${gateId}" timeoutSeconds`,
    );
    return { kind: "command", command, timeoutSeconds };
  }
  if (raw.kind === "artifact") {
    const path = normalizeResourceKey(raw.path);
    if (path === null || path === PROJECT_ROOT_KEY || isNamedResourceKey(path)) {
      return invalid("artifact path must be a project-relative file");
    }
    return { kind: "artifact", path };
  }
  if (raw.kind === "content") return readContentCheck(raw, invalid);
  if (raw.kind === "json") {
    const path = readFilePath(raw.path);
    if (!path) return invalid("json path must be a project-relative file");
    if (raw.schema === undefined) return { kind: "json", path };
    const schema = readJsonSchema(raw.schema);
    if (!schema.ok) return invalid(schema.reason);
    return { kind: "json", path, schema: schema.schema };
  }
  if (raw.kind === "review") return readReviewCheck(raw, invalid);
  return invalid('kind must be "command", "artifact", "content", "json" or "review"');
}

function readGates(issues: Issues, taskId: string, raw: unknown): VerificationGate[] {
  if (raw === undefined || (Array.isArray(raw) && raw.length === 0)) {
    addIssue(issues, "missing_verification", taskId, "every task needs at least one verification gate");
    return [];
  }
  if (!Array.isArray(raw) || raw.length > MAX_GATES) {
    addIssue(issues, "invalid_verification", taskId, `verification must be an array of at most ${MAX_GATES} gates`);
    return [];
  }
  const gates: VerificationGate[] = [];
  const seen = new Set<string>();
  for (const item of raw) {
    if (!isRecord(item)) {
      addIssue(issues, "invalid_verification", taskId, "each gate must be an object");
      continue;
    }
    const id = typeof item.id === "string" ? item.id : "";
    if (!ID_PATTERN.test(id) || seen.has(id)) {
      addIssue(issues, "invalid_verification", taskId, `gate id ${describeEntry(item.id)} is invalid or duplicated`);
      continue;
    }
    seen.add(id);
    const label = typeof item.label === "string" ? item.label.trim() : "";
    if (!label || label.length > 200) {
      addIssue(issues, "invalid_verification", taskId, `gate "${id}" needs a label of 1-200 characters`);
      continue;
    }
    if (item.required !== undefined && typeof item.required !== "boolean") {
      addIssue(issues, "invalid_verification", taskId, `gate "${id}" required must be a boolean`);
      continue;
    }
    const check = readCheck(issues, taskId, id, item.check);
    if (check) gates.push({ id, label, required: item.required !== false, check });
  }
  return gates;
}

const JAIT_WORKER: TaskWorker = { kind: "jait" };
const WORKER_PROVIDER_ID = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const MAX_WORKER_MODEL = 200;
// Printable, no whitespace: model names and encoded Jait model ids are single tokens.
const WORKER_MODEL = /^[\x21-\x7E]+$/;

/**
 * Absent `worker` means the in-process Jait worker on the owner's selected model.
 * A Jait worker may name its model and backend. An ACP worker needs declared
 * writes, so its changes always land in an isolated worktree and pass the scope gate.
 */
const AGENT_ID = /^[A-Za-z0-9][A-Za-z0-9_.:-]{0,99}$/;

function readWorker(issues: Issues, taskId: string, raw: unknown, claims: ResourceClaims): StoredTaskWorker {
  if (raw === undefined) return JAIT_WORKER;
  const invalid = (reason: string): TaskWorker => {
    addIssue(issues, "invalid_worker", taskId, `worker ${reason}`);
    return JAIT_WORKER;
  };
  if (!isRecord(raw)) return invalid("must be an object with a kind");
  if (raw.kind === "jait") return readJaitWorker(raw, invalid);
  if (raw.kind === "none") {
    if (claims.writes.length > 0) return invalid("none runs no agent, so it cannot declare writes; use reads for the files its gates check");
    return { kind: "none" };
  }
  if (raw.kind === "agent") {
    const agentId = typeof raw.agentId === "string" ? raw.agentId : "";
    if (!AGENT_ID.test(agentId)) return invalid("agentId must be a saved agent id from the Agents page");
    return { kind: "agent", agentId };
  }
  if (raw.kind !== "acp") return invalid('kind must be "jait", "acp", "agent" or "none"');
  const providerId = typeof raw.providerId === "string" ? raw.providerId : "";
  if (!WORKER_PROVIDER_ID.test(providerId)) {
    return invalid('providerId must be an ACP provider id of letters, digits, ".", "_" or "-" (max 64)');
  }
  if (claims.writes.length === 0) {
    return invalid("acp needs declared writes, so the agent works in an isolated worktree");
  }
  if (raw.model === undefined) return { kind: "acp", providerId };
  if (typeof raw.model !== "string" || raw.model.length > MAX_WORKER_MODEL || !WORKER_MODEL.test(raw.model)) {
    return invalid(`model must be a model name of 1-${MAX_WORKER_MODEL} printable characters without spaces`);
  }
  return { kind: "acp", providerId, model: raw.model };
}

function readJaitWorker(raw: Record<string, unknown>, invalid: (reason: string) => TaskWorker): TaskWorker {
  const { model, backend } = raw;
  if (model === undefined && backend === undefined) return JAIT_WORKER;
  if (typeof model !== "string" || model.length > MAX_WORKER_MODEL || !WORKER_MODEL.test(model)) {
    return invalid(`model must be a model name of 1-${MAX_WORKER_MODEL} printable characters without spaces`);
  }
  if (backend === undefined) return { kind: "jait", model };
  if (!isJaitBackend(backend)) return invalid(`backend must be one of: ${JAIT_BACKENDS.join(", ")}`);
  return { kind: "jait", backend, model };
}

const WORKFLOW_TOOLS = new Set<string>(WORKFLOW_TOOL_NAMES);
const PATH_READ_TOOLS = new Set(["file.read", "file.list", "file.stat", "search"]);
const PATH_WRITE_TOOLS = new Set(["file.write", "file.patch", "terminal.run"]);

function hasPathClaim(keys: readonly string[]): boolean {
  return keys.some((key) => !isNamedResourceKey(key));
}

/** The file tools for the task's access, used when a plan does not list tools. */
export function defaultWorkflowTools(claims: ResourceClaims): string[] {
  if (hasPathClaim(claims.writes)) return ["file.read", "file.list", "file.write", "file.patch"];
  if (hasPathClaim(claims.reads)) return ["file.read", "file.list"];
  return [];
}

/**
 * Tools the plan grants the task's worker. File and search tools need declared
 * paths, and writing tools need declared writes, so every call stays inside the
 * task's workspace. ACP agents and check-only tasks take no tool list.
 */
function readTools(issues: Issues, taskId: string, raw: unknown, claims: ResourceClaims, worker: StoredTaskWorker): string[] {
  const runsInProcess = worker.kind === "jait" || worker.kind === "agent";
  if (raw === undefined) return runsInProcess ? defaultWorkflowTools(claims) : [];
  if (!runsInProcess) {
    addIssue(issues, "invalid_tools", taskId, `tools cannot be set for a ${worker.kind} worker`);
    return [];
  }
  if (!Array.isArray(raw) || raw.length > WORKFLOW_TOOLS.size || raw.some((entry) => typeof entry !== "string")) {
    addIssue(issues, "invalid_tools", taskId, `tools must be an array of tool names from: ${WORKFLOW_TOOL_NAMES.join(", ")}`);
    return [];
  }
  const tools = [...new Set(raw as string[])];
  for (const tool of tools) {
    if (!WORKFLOW_TOOLS.has(tool)) {
      addIssue(issues, "invalid_tools", taskId, `tool ${describeEntry(tool)} is not available to workflow workers`);
    } else if (PATH_WRITE_TOOLS.has(tool) && !hasPathClaim(claims.writes)) {
      addIssue(issues, "invalid_tools", taskId, `${tool} needs a path under resources.writes, so it only runs in the task's own worktree`);
    } else if (PATH_READ_TOOLS.has(tool) && !hasPathClaim(claims.reads) && !hasPathClaim(claims.writes)) {
      addIssue(issues, "invalid_tools", taskId, `${tool} needs a declared read or write path`);
    }
  }
  return tools;
}

function findCycle(tasks: readonly NormalizedPlanTask[], done: ReadonlySet<string>): string[] {
  const dependsOn = new Map(tasks.map((task) => [task.id, task.dependsOn] as const));
  const stack: string[] = [];
  const onStack = new Set<string>();
  const visited = new Set<string>();
  const visit = (id: string): string[] | null => {
    if (onStack.has(id)) return [...stack.slice(stack.indexOf(id)), id];
    if (done.has(id) || visited.has(id)) return null;
    visited.add(id);
    onStack.add(id);
    stack.push(id);
    for (const dep of dependsOn.get(id) ?? []) {
      const found = visit(dep);
      if (found) return found;
    }
    stack.pop();
    onStack.delete(id);
    return null;
  };
  for (const task of tasks) {
    const found = visit(task.id);
    if (found) return found;
  }
  return [];
}

/** Deterministic topological order: the earliest-defined ready task goes first. */
function topologicalOrder(tasks: readonly NormalizedPlanTask[], issues: Issues): string[] {
  const order: string[] = [];
  const done = new Set<string>();
  while (order.length < tasks.length) {
    const next = tasks.find((task) => !done.has(task.id) && task.dependsOn.every((dep) => done.has(dep)));
    if (!next) break;
    done.add(next.id);
    order.push(next.id);
  }
  if (order.length < tasks.length) {
    const cycle = findCycle(tasks, done);
    addIssue(issues, "cycle", cycle[0] ?? null, `dependency cycle: ${cycle.join(" -> ")}`);
  }
  return order;
}

export function validatePlanGraph(input: unknown): PlanGraphResult {
  const issues: Issues = [];
  if (!Array.isArray(input)) {
    return { ok: false, issues: [{ code: "invalid_shape", taskId: null, message: "tasks must be an array" }] };
  }
  if (input.length === 0) {
    return { ok: false, issues: [{ code: "empty_plan", taskId: null, message: "a plan needs at least one task" }] };
  }
  if (input.length > ORCHESTRATION_LIMITS.maxTasks) {
    return {
      ok: false,
      issues: [{ code: "too_many_tasks", taskId: null, message: `a plan may contain at most ${ORCHESTRATION_LIMITS.maxTasks} tasks` }],
    };
  }

  const tasks: NormalizedPlanTask[] = [];
  const seen = new Set<string>();
  input.forEach((raw: unknown, index: number) => {
    const label = `task #${index + 1}`;
    if (!isRecord(raw)) {
      addIssue(issues, "invalid_shape", null, `${label} must be an object`);
      return;
    }
    const id = typeof raw.id === "string" ? raw.id : "";
    if (!ID_PATTERN.test(id)) {
      addIssue(issues, "invalid_task_id", null, `${label} needs an id of letters, digits, ".", "_" or "-" (max 64)`);
      return;
    }
    if (seen.has(id)) {
      addIssue(issues, "duplicate_task_id", id, `task id "${id}" is used more than once`);
      return;
    }
    seen.add(id);
    const title = typeof raw.title === "string" ? raw.title.trim() : "";
    if (!title || title.length > MAX_TITLE) addIssue(issues, "invalid_title", id, `title must be 1-${MAX_TITLE} characters`);
    if (raw.description !== undefined && typeof raw.description !== "string") {
      addIssue(issues, "invalid_shape", id, "description must be a string");
    }
    const description = typeof raw.description === "string" ? raw.description.trim() : "";
    if (description.length > MAX_DESCRIPTION) {
      addIssue(issues, "invalid_description", id, `description must be at most ${MAX_DESCRIPTION} characters`);
    }
    const claims = readClaims(issues, id, raw.resources);
    const worker = readWorker(issues, id, raw.worker, claims);
    tasks.push({
      id,
      title,
      description,
      dependsOn: readDependencies(issues, id, raw.dependsOn),
      claims,
      worker,
      tools: readTools(issues, id, raw.tools, claims, worker),
      maxAttempts: readInteger(
        issues, id, raw.maxAttempts, ORCHESTRATION_LIMITS.defaultAttempts,
        { min: ORCHESTRATION_LIMITS.minAttempts, max: ORCHESTRATION_LIMITS.maxAttempts }, "invalid_attempts", "maxAttempts",
      ),
      timeoutSeconds: readInteger(
        issues, id, raw.timeoutSeconds, ORCHESTRATION_LIMITS.defaultTimeoutSeconds,
        { min: ORCHESTRATION_LIMITS.minTimeoutSeconds, max: ORCHESTRATION_LIMITS.maxTimeoutSeconds },
        "invalid_timeout", "timeoutSeconds",
      ),
      priority: readInteger(
        issues, id, raw.priority, 0,
        { min: -ORCHESTRATION_LIMITS.maxPriority, max: ORCHESTRATION_LIMITS.maxPriority }, "invalid_priority", "priority",
      ),
      verification: readGates(issues, id, raw.verification),
    });
  });

  const ids = new Set(tasks.map((task) => task.id));
  for (const task of tasks) {
    for (const dep of task.dependsOn) {
      if (dep === task.id) addIssue(issues, "self_dependency", task.id, `task "${task.id}" cannot depend on itself`);
      else if (!ids.has(dep)) addIssue(issues, "missing_dependency", task.id, `task "${task.id}" depends on unknown task "${dep}"`);
    }
  }
  if (issues.length > 0) return { ok: false, issues };

  const order = topologicalOrder(tasks, issues);
  if (issues.length > 0) return { ok: false, issues };
  return { ok: true, tasks, order };
}
