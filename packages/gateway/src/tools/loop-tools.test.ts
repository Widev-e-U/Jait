import { describe, expect, it, vi } from "vitest";

import type { ToolContext } from "./contracts.js";
import { createLoopTools, LOOP_TOOL_NAMES } from "./loop-tools.js";
import type { ChatLoopService } from "../services/chat-loops.js";

function stubService() {
  return {
    get: vi.fn(() => null),
    history: vi.fn(() => []),
    control: vi.fn(() => null),
    goalWithGuard: vi.fn(() => null),
    checkMonitored: vi.fn(async () => null),
  };
}

function context(overrides: Partial<ToolContext> = {}): ToolContext {
  return {
    sessionId: "session-1",
    actionId: "action-1",
    projectRoot: process.cwd(),
    requestedBy: "test",
    userId: "user-1",
    ...overrides,
  };
}

describe("loop tools in agent chats (core hierarchy)", () => {
  it("LOOP_TOOL_NAMES is exactly the surface createLoopTools registers", () => {
    const tools = createLoopTools(stubService() as unknown as ChatLoopService);
    expect(tools.map((tool) => tool.name)).toEqual([...LOOP_TOOL_NAMES]);
  });

  it("rejects loop tools when the gateway stamps a persona agent", async () => {
    const service = stubService();
    const tools = createLoopTools(service as unknown as ChatLoopService);
    const goal = tools.find((tool) => tool.name === "loop.goal")!;
    const result = await goal.execute({ goal: "g", criteria: ["c"] }, context({ personaAgentId: "agent-1" }));
    expect(result.ok).toBe(false);
    expect(result.message).toContain("not available in agent chats");
    expect(service.goalWithGuard).not.toHaveBeenCalled();
  });

  it("still serves loop tools to a plain (non-agent) chat", async () => {
    const tools = createLoopTools(stubService() as unknown as ChatLoopService);
    const status = tools.find((tool) => tool.name === "loop.status")!;
    const result = await status.execute({}, context());
    expect(result.ok).toBe(true);
  });

  it("still rejects thread workers", async () => {
    const tools = createLoopTools(stubService() as unknown as ChatLoopService);
    const status = tools.find((tool) => tool.name === "loop.status")!;
    const result = await status.execute({}, context({ threadId: "thread-1" }));
    expect(result.ok).toBe(false);
    expect(result.message).toContain("thread workers cannot start chat loops");
  });
});
