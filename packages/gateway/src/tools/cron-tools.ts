import { withJaitDestination } from "@jait/shared";
import type { ToolDefinition, ToolResult } from "./contracts.js";
import type { ScheduledJobRecord, SchedulerService } from "../scheduler/service.js";
import { formatEllipsedList } from "./list-preview.js";

function normalizeString(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

function normalizeToolName(value: unknown): string {
  const raw = normalizeString(value).trim();
  if (!raw) return raw;
  const firstUnderscore = raw.indexOf("_");
  if (firstUnderscore === -1) return raw;
  return `${raw.slice(0, firstUnderscore)}.${raw.slice(firstUnderscore + 1)}`;
}

export function cronJobResult(scheduler: SchedulerService, job: ScheduledJobRecord, message: string, label?: string) {
  const review = scheduler.getReview?.(job);
  const linkLabel = review ? "Review scheduled job" : label;
  return {
    message: review ? `${message}. It will not run until the user reviews and approves its action in Jobs. Tell them and share the job link.` : message,
    data: linkLabel ? withJaitDestination(job, "jobs.job", { jobId: job.id }, linkLabel) : job,
  };
}

export function createCronAddTool(scheduler: SchedulerService): ToolDefinition {
  return {
    name: "cron.add",
    description: "Add a scheduled cron job",
    tier: "standard",
    category: "scheduler",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        name: { type: "string" },
        cron: { type: "string" },
        toolName: { type: "string" },
        input: { type: "object" },
        sessionId: { type: "string" },
        projectRoot: { type: "string" },
      },
      required: ["name", "cron", "toolName"],
    },
    execute: async (input, context): Promise<ToolResult> => {
      const body = (input as Record<string, unknown>) ?? {};
      if (!context.userId) return { ok: false, message: "A scheduled job requires an owning account." };
      const sessionId = normalizeString(body["sessionId"], "default");
      const projectRoot = normalizeString(body["projectRoot"], context.projectRoot);
      if ((sessionId !== "default" && sessionId !== context.sessionId) || projectRoot !== context.projectRoot) {
        return { ok: false, message: "Schedule the job from the chat and project where it will run." };
      }
      const job = scheduler.create({
        userId: context.userId,
        name: normalizeString(body["name"]),
        cron: normalizeString(body["cron"]),
        toolName: normalizeToolName(body["toolName"]),
        input: (body["input"] as Record<string, unknown> | undefined) ?? {},
        sessionId,
        projectRoot,
      });
      return {
        ok: true,
        changeFields: ["schedule", "toolName", "input"],
        ...cronJobResult(scheduler, job, "Cron job created", "View scheduled job"),
      };
    },
  };
}

export function createCronListTool(scheduler: SchedulerService): ToolDefinition {
  return {
    name: "cron.list",
    description: "List configured cron jobs",
    tier: "standard",
    category: "scheduler",
    source: "builtin",
    parameters: { type: "object", properties: {} },
    execute: async (_input, context): Promise<ToolResult> => {
      const jobs = scheduler.list(context.userId);
      const lines = jobs.map(
        (job) => `• ${job.name} — "${job.cron}" → ${job.toolName}${job.enabled ? "" : " [disabled]"}`,
      );
      return {
        ok: true,
        message:
          `${jobs.length} cron job(s)` + (lines.length ? `:\n${formatEllipsedList(lines, 25)}` : "."),
        data: { jobs },
      };
    },
  };
}

export function createCronRemoveTool(scheduler: SchedulerService): ToolDefinition {
  return {
    name: "cron.remove",
    description: "Remove a cron job by id",
    tier: "standard",
    category: "scheduler",
    source: "builtin",
    parameters: {
      type: "object",
      properties: { id: { type: "string" } },
      required: ["id"],
    },
    execute: async (input, context): Promise<ToolResult> => {
      const id = normalizeString((input as Record<string, unknown>)?.["id"]);
      const removed = scheduler.remove(id, context.userId);
      return { ok: removed, message: removed ? "Cron job removed" : "Cron job not found", data: { removed } };
    },
  };
}

export function createCronUpdateTool(scheduler: SchedulerService): ToolDefinition {
  return {
    name: "cron.update",
    description: "Update cron job fields",
    tier: "standard",
    category: "scheduler",
    source: "builtin",
    parameters: {
      type: "object",
      properties: {
        id: { type: "string" },
        name: { type: "string" },
        cron: { type: "string" },
        enabled: { type: "boolean" },
        input: { type: "object" },
      },
      required: ["id"],
    },
    execute: async (input, context): Promise<ToolResult> => {
      const body = (input as Record<string, unknown>) ?? {};
      const id = normalizeString(body["id"]);
      const updated = scheduler.update(id, {
        name: typeof body["name"] === "string" ? body["name"] : undefined,
        cron: typeof body["cron"] === "string" ? body["cron"] : undefined,
        enabled: typeof body["enabled"] === "boolean" ? body["enabled"] : undefined,
        input: body["input"] as unknown,
      }, context.userId);
      if (!updated) return { ok: false, message: "Cron job not found", data: { id } };
      return {
        ok: true,
        changeFields: ["name", "cron", "enabled", "input"].filter(key => Object.hasOwn(body, key)),
        ...cronJobResult(scheduler, updated, "Cron job updated", "View updated job"),
      };
    },
  };
}
