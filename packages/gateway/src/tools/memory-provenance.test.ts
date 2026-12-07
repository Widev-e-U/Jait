import { describe, expect, it, vi } from "vitest";
import type { MemoryService, SaveMemoryInput } from "../memory/contracts.js";
import type { ReminderService } from "../services/reminders.js";
import type { ToolContext } from "./contracts.js";
import { createJaitTool } from "./core/jait.js";
import { createMemorySaveTool } from "./memory-tools.js";

const context: ToolContext = {
  sessionId: "executing-session",
  actionId: "action-1",
  projectRoot: "/project/jait",
  requestedBy: "agent",
  userId: "owner",
};

const input = {
  scope: "project" as const,
  content: "Project preference",
  sourceType: "user",
  sourceId: "another-session",
  sourceSurface: "settings",
};

const source = { type: "agent", id: context.sessionId, surface: "chat" };

describe("memory tool provenance", () => {
  it("records the executing session for standalone and core memory saves", async () => {
    const save = vi.fn(async (entry: SaveMemoryInput) => ({ id: "memory-1", ...entry }));
    const memory = { save } as unknown as MemoryService;

    expect((await createMemorySaveTool(memory).execute(input, context)).ok).toBe(true);
    expect((await createJaitTool({ memoryService: memory }).execute({ action: "memory.save", ...input }, context)).ok).toBe(true);
    expect(save.mock.calls.map(([entry]) => entry.source)).toEqual([source, source]);
  });

  it("records the executing session for standalone and core reminder saves", async () => {
    const create = vi.fn((entry: object) => ({ id: "reminder-1", ...entry }));
    const reminders = { create } as unknown as ReminderService;
    const memory = {} as MemoryService;

    expect((await createMemorySaveTool(memory, reminders).execute({ kind: "reminder", ...input }, context)).ok).toBe(true);
    expect((await createJaitTool({ reminderService: reminders }).execute({ action: "reminder.save", ...input }, context)).ok).toBe(true);
    expect(create).toHaveBeenCalledTimes(2);
    for (const [entry] of create.mock.calls) {
      expect(entry).toMatchObject({
        sourceType: source.type,
        sourceId: source.id,
        sourceSurface: source.surface,
      });
    }
  });
});
