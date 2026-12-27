import { z } from "zod";

export const LoopCheckSchema = z.object({
  id: z.string().min(1).max(64),
  command: z.string().trim().min(1).max(2000),
  /** Zero-based acceptance criterion this check verifies. */
  criterion: z.number().int().nonnegative().max(19).optional(),
  /** "user" checks come from the authenticated user; "agent" checks from loop.goal. */
  source: z.enum(["user", "agent"]),
  hidden: z.boolean().optional(),
  timeoutSeconds: z.number().int().positive().max(3600).optional(),
});
export type LoopCheck = z.infer<typeof LoopCheckSchema>;

export const LoopCheckResultsSchema = z.object({
  revision: z.number().int().nonnegative(),
  at: z.string(),
  passed: z.boolean(),
  attempt: z.number().int().positive(),
  turnsUsed: z.number().int().nonnegative(),
  results: z.array(z.object({
    id: z.string().max(64),
    hidden: z.boolean(),
    criterion: z.number().int().nonnegative().max(19).optional(),
    passed: z.boolean(),
    exitCode: z.number().int().nullable(),
    durationMs: z.number().nonnegative(),
    // Empty for hidden checks: only pass/fail is reported.
    detail: z.string().max(2000),
  })).max(20),
  guard: z.object({
    passed: z.boolean(),
    changed: z.array(z.string().max(1000)).max(20),
    reason: z.string().max(500).optional(),
  }),
});
export type LoopCheckResults = z.infer<typeof LoopCheckResultsSchema>;

/** Measured work is informational. Only the existing verification gates can finish a loop. */
export const LoopMeasurementSchema = z.object({
  workId: z.string().trim().min(1).max(64),
  unit: z.string().trim().min(1).max(32),
  completed: z.number().int().nonnegative().max(Number.MAX_SAFE_INTEGER),
  total: z.number().int().positive().max(Number.MAX_SAFE_INTEGER),
  // Omit for whole-loop work, otherwise the zero-based current milestone.
  milestone: z.number().int().nonnegative().max(19).optional(),
}).refine(value => value.completed <= value.total, { message: "Completed work exceeds the total" });
export type LoopMeasurement = z.infer<typeof LoopMeasurementSchema>;

const progressPath = z.string().max(512).regex(/^(?:[a-zA-Z0-9_ -][a-zA-Z0-9_. -]*\/)*[a-zA-Z0-9_ -][a-zA-Z0-9_. -]*\.json$/);
export const ProgressSourceSchema = z.discriminatedUnion("type", [
  z.object({ type: z.literal("file"), path: progressPath }).strict(),
  z.object({ type: z.literal("json"), path: progressPath, collection: z.string().min(1).max(128),
    completedWhen: z.record(z.string().min(1).max(128), z.string().max(128)).refine(v => Object.keys(v).length > 0),
    unit: z.string().trim().min(1).max(32) }).strict(),
]);
export type ProgressSource = z.infer<typeof ProgressSourceSchema>;

export const LoopProgressIdSchema = z.string().regex(/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/);
export const LOOP_PROGRESS_UPDATE_LIMIT = 1000;

/** A loop belongs to one chat and never grants additional tool permissions. */
export const ChatLoopSchema = z.object({
  id: z.string().min(1),
  goal: z.string().trim().min(1).max(8000),
  criteria: z.array(z.string().trim().min(1).max(2000)).min(1).max(20),
  // Older goals use their acceptance criteria as milestones until saved again.
  milestones: z.array(z.string().trim().min(1).max(2000)).min(1).max(20).optional(),
  measurement: LoopMeasurementSchema.optional(),
  progressSource: ProgressSourceSchema.optional(),
  progressSnapshot: z.object({ sequence: z.number().int().positive(), observedAt: z.string(), status: z.enum(["current", "stale", "error"]) }).optional(),
  completedMilestones: z.number().int().nonnegative().max(20).optional(),
  progressUpdates: z.array(z.object({
    revision: z.number().int().nonnegative(),
    progressId: LoopProgressIdSchema.optional(),
    summary: z.string().min(1).max(8000),
    updatedAt: z.string(),
  })).max(LOOP_PROGRESS_UPDATE_LIMIT).optional(),
  status: z.enum(["running", "paused", "waiting", "completed", "error", "stopped"]),
  errorSource: z.enum(["provider", "gateway"]).optional(),
  iteration: z.number().int().nonnegative(),
  revision: z.number().int().nonnegative(),
  checkedIteration: z.number().int().min(-1),
  summary: z.string().max(8000),
  nextMessage: z.string().max(8000),
  evidence: z.array(z.string().max(2000)).max(20),
  waitForExecution: z.object({
    terminalId: z.string().min(1).max(200),
    executionId: z.string().min(1).max(200),
  }).optional(),
  executionCriteria: z.array(z.number().int().nonnegative().max(19)).max(20).optional(),
  executionEvidence: z.array(z.object({
    criterion: z.number().int().nonnegative().max(19),
    terminalId: z.string().min(1).max(200),
    executionId: z.string().min(1).max(200),
    status: z.enum(["completed", "failed", "timed_out", "cancelled", "running"]),
    exitCode: z.number().int().nullable(),
  })).max(20).optional(),
  // Optional for persisted loops and clients predating gateway monitoring.
  budgetStartIteration: z.number().int().nonnegative().optional(),
  stalledChecks: z.number().int().nonnegative().optional(),
  // Watchers update measurement between turns. Keep the last checked count for comparison.
  checkpointMeasurement: LoopMeasurementSchema.optional(),
  completionRetry: z.object({
    fingerprint: z.string().regex(/^[a-f0-9]{64}$/),
    paused: z.literal(true).optional(),
  }).optional(),
  uncheckedTurns: z.number().int().nonnegative().optional(),
  lastTurnDurationMs: z.number().nonnegative().optional(),
  lastTurnSummary: z.string().max(4000).optional(),
  continuation: z.object({
    iteration: z.number().int().nonnegative(),
    // "agent": steering is off, so the agent's own next message is used unchanged.
    decision: z.enum(["follow", "verify", "reassess", "wait", "fallback", "agent"]),
    reviewedAt: z.string(),
    waitUntil: z.number().nonnegative().optional(),
  }).optional(),
  /**
   * Checks the gateway runs itself when completion is claimed. The agent's
   * written evidence never satisfies a criterion that a check covers. Hidden
   * checks are user-defined and are not disclosed to the model.
   */
  checks: z.array(LoopCheckSchema).max(20).optional(),
  checkResults: LoopCheckResultsSchema.optional(),
  /** Project directory checks run in and the guard snapshot covers. */
  workspaceRoot: z.string().min(1).max(4000).optional(),
  executionNodeId: z.string().min(1).max(200).optional(),
  /** Digest of the existing test and test-config files when the goal started. */
  guard: z.object({
    digest: z.string().max(128),
    count: z.number().int().nonnegative(),
    baseCommit: z.string().max(64).optional(),
    takenAt: z.string(),
  }).optional(),
  /**
   * "off": the agent chooses its own process without model steering.
   * Local recovery still applies after three stalled turns.
   * Older goals without this setting keep reviewed continuation.
   */
  steering: z.enum(["review", "off"]).optional(),
  /** Turn budget since the goal started or was last resumed. */
  maxTurns: z.number().int().positive().max(1000).optional(),
  monitor: z.object({
    status: z.enum(["accepted", "rejected", "unavailable", "disabled"]),
    model: z.string().max(200).optional(),
    reviewedRevision: z.number().int().nonnegative(),
    reviewedAt: z.string(),
    durationMs: z.number().nonnegative().optional(),
    criteriaPassed: z.array(z.boolean()).max(20),
    progress: z.enum(["progress", "stalled", "unknown"]),
    reason: z.string().max(2000),
  }).optional(),
  updatedAt: z.string(),
}).refine(loop => (loop.completedMilestones ?? 0) <= (loop.milestones ?? loop.criteria).length, {
  path: ["completedMilestones"], message: "Completed milestone count exceeds the number of milestones",
});
export type ChatLoop = z.infer<typeof ChatLoopSchema>;

export function readChatLoop(metadata: unknown): ChatLoop | null {
  try {
    const value = typeof metadata === "string" ? JSON.parse(metadata) : metadata;
    const parsed = ChatLoopSchema.safeParse(value?.loop);
    return parsed.success ? parsed.data : null;
  } catch { return null; }
}

export function readChatLoopHistory(metadata: unknown): ChatLoop[] {
  try {
    const value = typeof metadata === "string" ? JSON.parse(metadata) : metadata;
    if (!Array.isArray(value?.loopHistory)) return [];
    return value.loopHistory.flatMap((entry: unknown) => {
      const loop = readChatLoop({ loop: entry });
      return loop ? [loop] : [];
    });
  } catch { return []; }
}
