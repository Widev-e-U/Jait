/**
 * Plan orchestration contracts: dependency-ordered runs of plan tasks with
 * bounded parallelism, resource claims, verification gates and recovery.
 * Shapes only; scheduling and persistence live in packages/gateway.
 */
import type { JaitBackend } from "./thread.js";

export const ORCHESTRATION_TASK_STATES = [
  "pending", // waiting for at least one dependency to pass
  "ready", // dependencies passed; waiting for a worker slot and free resources
  "running", // an attempt holds a worker and its resource claims
  "verifying", // the agent reported completion; verification gates are running
  "passed", // every required gate passed (final)
  "failed", // attempts exhausted, or the agent reported a blocker
  "blocked", // a dependency failed, was blocked or was cancelled
  "cancelled", // stopped by the operator (final)
  "interrupted", // outcome unknown after restart, halt or timeout; needs inspection
] as const;
export type OrchestrationTaskState = (typeof ORCHESTRATION_TASK_STATES)[number];

export const ORCHESTRATION_RUN_STATES = ["running", "interrupted", "passed", "failed", "cancelled"] as const;
export type OrchestrationRunState = (typeof ORCHESTRATION_RUN_STATES)[number];

export const ORCHESTRATION_LIMITS = {
  maxTasks: 200,
  minWorkers: 1,
  defaultWorkers: 2,
  maxWorkers: 8,
  minAttempts: 1,
  defaultAttempts: 2,
  maxAttempts: 5,
  minTimeoutSeconds: 1,
  defaultTimeoutSeconds: 1800,
  maxTimeoutSeconds: 86_400,
  maxPriority: 10,
} as const;

/**
 * Declared resource use relative to the project root. "." is the whole project;
 * "name:<id>" is an opaque shared resource. Absent `resources` means "may write
 * the whole project", so such tasks run serially until they declare claims.
 */
export interface TaskResources {
  reads?: string[];
  writes?: string[];
  /**
   * Restriction inside `writes`, not a claim: nothing under these paths may be
   * created, changed or deleted, so a task cannot make a check pass by editing
   * or removing the tests. Entries are project-relative paths, or globs where `*`
   * and `?` stay inside one path segment and a `**` segment spans any number of
   * segments. An entry that names a directory protects everything below it.
   * Globs apply here only; `reads` and `writes` are literal paths.
   */
  protects?: string[];
  /**
   * Adds the common test locations (`**\/*.test.*`, `**\/*.spec.*`, `**\/__tests__/**`,
   * `**\/tests/**`, `**\/test/**` and common test-runner configs) to `protects`.
   * Needs at least one write path, like `protects`.
   */
  protectTests?: boolean;
}

/**
 * Tools a plan may grant a worker. File and search tools are limited to the
 * task's workspace and declared paths. `terminal.run` needs a writing task, so it
 * only runs in the task's own worktree. Every call still passes consent.
 */
export const WORKFLOW_TOOL_NAMES = [
  "file.read",
  "file.list",
  "file.stat",
  "search",
  "file.write",
  "file.patch",
  "terminal.run",
  "web.search",
  "web.fetch",
  "codegraph.query",
  "codegraph.path",
] as const;
export type WorkflowToolName = (typeof WORKFLOW_TOOL_NAMES)[number];

/** A small JSON Schema subset for `json` gates. Unknown keywords are rejected when the plan is validated. */
export interface WorkflowJsonSchema {
  type?: "object" | "array" | "string" | "number" | "integer" | "boolean" | "null";
  required?: string[];
  properties?: Record<string, WorkflowJsonSchema>;
  items?: WorkflowJsonSchema;
  enum?: Array<string | number | boolean | null>;
  minItems?: number;
  maxItems?: number;
  minLength?: number;
  maxLength?: number;
  minimum?: number;
  maximum?: number;
}

export type VerificationCheck =
  | { kind: "command"; command: string; timeoutSeconds?: number }
  | { kind: "artifact"; path: string }
  /**
   * Text checks on one file. Every `contains` string must appear, no `notContains`
   * string may appear, `matches` (a regular expression, max 500 characters) must match,
   * and the file must have at least `minBytes` bytes.
   */
  | {
    kind: "content";
    path: string;
    contains?: string[];
    notContains?: string[];
    matches?: string;
    minBytes?: number;
  }
  /** The file must parse as JSON and, when given, satisfy the schema subset. */
  | { kind: "json"; path: string; schema?: WorkflowJsonSchema }
  /**
   * Judgement gate: a read-only reviewer agent checks the named paths (or the whole
   * workspace) against the criteria and returns pass or fail. It runs after every
   * deterministic gate of the task has passed. Without `model`, it uses the owner's
   * selected Jait model.
   */
  | { kind: "review"; criteria: string; paths?: string[]; model?: string; backend?: JaitBackend };

/** Gates are authored in the plan. Agent reports can never add or change them. */
export interface VerificationGate {
  id: string;
  label: string;
  /** Defaults to true; a failing required gate fails the attempt. */
  required?: boolean;
  check: VerificationCheck;
}

/**
 * Who carries out a task. `jait` (the default) is the in-process Jait provider.
 * Without `model` it uses the owner's selected Jait model, which needs Jait as
 * the owner's chat provider. With `model` (and optionally `backend`) it runs on
 * that Jait model, whatever the owner's chat provider is. The model is part of the
 * approved plan, so a resume or restart cannot change it. `acp` runs an ACP coding
 * agent, such as Claude Code or Codex, in the task's own worktree. An ACP task
 * must declare writes, and every tool approval it asks for goes through consent
 * on the run's workflow session.
 */
export type TaskWorker =
  | { kind: "jait"; backend?: JaitBackend; model?: string }
  | { kind: "acp"; providerId: string; model?: string }
  /**
   * A saved agent from the Agents page. The run resolves it when it starts and keeps
   * that snapshot (name, role, persona, provider and model), so later profile edits
   * never change a run. A paused agent cannot start a run.
   */
  | { kind: "agent"; agentId: string }
  /** No agent: the task only runs its gates, for example combined checks after other tasks. */
  | { kind: "none" };

/** The snapshot of a saved agent that a run carries. */
export interface ResolvedAgentWorker {
  kind: "agent";
  agentId: string;
  name: string;
  role: string;
  persona: string;
  /** Tools the agent profile allows. Empty means no extra restriction beyond the task's tools. */
  allowedTools: string[];
  base: { kind: "jait"; backend?: JaitBackend; model?: string } | { kind: "acp"; providerId: string; model?: string };
}

/** Execution settings a plan task adds to its definition. */
export interface OrchestrationTaskSpec {
  resources?: TaskResources;
  /** Who runs the task. Absent means the in-process Jait worker. */
  worker?: TaskWorker;
  /**
   * Tools the in-process worker may use, from WORKFLOW_TOOL_NAMES. Absent means the
   * file tools for the task's access (read: file.read, file.list; write: also
   * file.write, file.patch). Not allowed for ACP workers, which bring their own tools.
   */
  tools?: string[];
  /** Attempts including repair attempts. Default 2, max 5. */
  maxAttempts?: number;
  timeoutSeconds?: number;
  /** Range -10..10; higher starts first among ready tasks. Default 0. */
  priority?: number;
  /** At least one gate is required; a task cannot pass without verification. */
  verification?: VerificationGate[];
}

export type AgentReportStatus = "completed" | "failed" | "blocked";

/**
 * Structured agent output, validated before use. `completed` starts
 * verification; it never marks a task passed by itself.
 */
export interface AgentTaskReport {
  taskId: string;
  attemptId: string;
  status: AgentReportStatus;
  summary: string;
  changedFiles: string[];
  artifacts: Array<{ path: string; kind?: string }>;
  error?: string;
  followUps: string[];
}

export interface VerificationOutcome {
  gateId: string;
  label: string;
  required: boolean;
  passed: boolean;
  detail: string;
}

export interface OrchestrationTaskView {
  taskId: string;
  title: string;
  state: OrchestrationTaskState;
  dependsOn: string[];
  /**
   * What the task owns while it runs: paths it may read and write, and paths inside its
   * writes it must leave untouched. A task that declared no resources shows writes ["."],
   * which is why it runs alone.
   */
  resources: { reads: string[]; writes: string[]; protects: string[] };
  /** Who runs the task, for example `jait`, `acp:claude-code`, `agent:<name>` or `none` for a check-only task. */
  workerLabel: string;
  /** Tools the worker may use. Empty for ACP workers, which bring their own, and for check-only tasks. */
  tools: string[];
  attemptCount: number;
  maxAttempts: number;
  currentAttemptId: string | null;
  lastError: string | null;
  agentRef: string | null;
  worktreeRef: string | null;
  verification: VerificationOutcome[] | null;
  result: AgentTaskReport | null;
  startedAt: string | null;
  finishedAt: string | null;
}

export interface OrchestrationAttemptView {
  id: string;
  attemptNo: number;
  state: Extract<OrchestrationTaskState, "running" | "verifying" | "passed" | "failed" | "interrupted" | "cancelled">;
  agentRef: string | null;
  worktreeRef: string | null;
  error: string | null;
  startedAt: string;
  finishedAt: string | null;
  result: AgentTaskReport | null;
  verification: VerificationOutcome[] | null;
}

/** A consent prompt raised by a worker. It blocks that worker until the owner answers, or it is cancelled. */
export interface OrchestrationPendingApproval {
  id: string;
  toolName: string;
  summary: string;
  createdAt: string;
}

export interface OrchestrationRunView {
  id: string;
  planId: string | null;
  title: string;
  status: OrchestrationRunState;
  /** True while the run waits for an explicit operator resume (after restart or halt). */
  paused: boolean;
  maxWorkers: number;
  error: string | null;
  createdAt: string;
  updatedAt: string;
  finishedAt: string | null;
  /** Session that holds the workers' consent prompts (`workflow:<runId>`), not the chat that started the run. */
  workerSessionId: string;
  /** Approvals the workers wait on now. Answer them in the worker session or they time out. */
  pendingApprovals: OrchestrationPendingApproval[];
  /** The chat that started the run, where worker approvals are mirrored. Null for runs started elsewhere. */
  originSessionId: string | null;
  /** The run's review branch, `jait/wf/<runId>/integration`, once a task with resources ran. */
  integrationBranch: string | null;
  tasks: OrchestrationTaskView[];
}

/** The run's review branch compared with the repository's current branch. */
export interface OrchestrationIntegrationView {
  runId: string;
  /** False when no task created the branch yet. */
  exists: boolean;
  branch: string;
  head: string | null;
  /** The repository checkout's current branch, or null when it is detached. */
  targetBranch: string | null;
  targetHead: string | null;
  /** True when the review branch is already contained in the current branch. */
  applied: boolean;
  /** Commits on the review branch that the current branch lacks. */
  commitsAhead: number;
  /** Files the review branch changes relative to its merge base with the current branch (bounded). */
  changedFiles: string[];
  changedFilesOmitted: number;
  /** Workflow worktrees of this run that still exist on disk. */
  worktrees: number;
}

export interface PlanTemplateParameter {
  name: string;
  description: string;
  /** Used when the caller gives no value. Absent means the parameter is required. */
  default?: string;
}

/** A built-in, general-purpose plan shape. Placeholders `{{name}}` in task strings are filled from parameters. */
export interface PlanTemplate {
  id: string;
  title: string;
  description: string;
  parameters: PlanTemplateParameter[];
  tasks: Array<OrchestrationTaskSpec & { id: string; title: string; description: string; dependsOn?: string[] }>;
}
