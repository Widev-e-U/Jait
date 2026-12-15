import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Database } from "bun:sqlite";
import { migrateDatabase, openDatabase, type JaitDB } from "../db/index.js";
import { parseThreadActivityCursor, ThreadService } from "./threads.js";

describe("ThreadService activity persistence", () => {
  let db: JaitDB;
  let sqlite: Database;
  let service: ThreadService;
  let threadId: string;

  beforeEach(async () => {
    const opened = await openDatabase(":memory:");
    db = opened.db;
    sqlite = opened.sqlite;
    migrateDatabase(sqlite);
    service = new ThreadService(db);
    threadId = service.create({
      title: "Persistence bounds",
      providerId: "codex",
    }).id;
  });

  it("normalizes legacy thread records and ignores supervised updates", () => {
    sqlite.prepare("UPDATE agent_threads SET runtime_mode = 'supervised' WHERE id = ?").run(threadId);
    expect(service.getById(threadId)).not.toHaveProperty("runtimeMode");
    expect(service.update(threadId, { title: "Updated", ...JSON.parse('{"runtimeMode":"supervised"}') })).not.toHaveProperty("runtimeMode");
  });

  afterEach(() => {
    sqlite.close();
  });

  it("defers context only for opted-in readers and scopes details to the owning thread", () => {
    const payload = { rounds: [{ content: "x".repeat(100_000) }] };
    const trace = service.addActivity(threadId, "context_flow", "Trace", payload);
    const message = service.addActivity(threadId, "message", "Hi", { role: "assistant", content: "Hi" });
    const page = service.getActivityPage(threadId, undefined, true);
    expect(page.activities[0]).toMatchObject({ id: trace.id, detailsDeferred: true });
    expect(page.activities[0]?.payload).toBeUndefined();
    expect(page.activities[1]?.payload).toEqual(message.payload);
    expect(service.getActivityPage(threadId).activities[0]?.payload).toEqual(payload);
    expect(service.getContextActivity(threadId, trace.id)?.payload).toEqual(payload);
    expect(service.getContextActivity("other", trace.id)).toBeUndefined();
    expect(service.getContextActivity(threadId, message.id)).toBeUndefined();
  });

  it("pages same-timestamp transcript activities in order and keeps full tool details available", () => {
    const todo = service.addActivity(threadId, "todo", "Saved checklist", { items: [{ content: "Check paging" }] });
    const expected: string[] = [];
    for (let index = 0; index < 130; index++) {
      const activity = service.addActivity(threadId, "message", `Message ${index}`, {
        role: index % 20 === 0 ? "user" : "assistant",
      });
      expected.push(activity.id);
    }
    const output = "x".repeat(40_000);
    const result = service.addActivity(threadId, "tool.result", "Full terminal output", { tool: "jait.terminal", data: { output } });
    expected.push(result.id);
    service.addActivity(threadId, "execution.checkpoint", "Internal checkpoint", { task: "not in transcript" });
    sqlite.prepare("UPDATE agent_thread_activities SET created_at = ? WHERE thread_id = ?")
      .run("2026-12-12T00:00:00.000Z", threadId);

    let page = service.getActivityPage(threadId);
    expect(page.activities.length).toBeLessThanOrEqual(60);
    expect(page.latestTodo?.id).toBe(todo.id);
    expect(page.activities[0]?.payload).toMatchObject({ role: "user" });
    expect(page.activities.at(-1)).toMatchObject({ id: result.id, detailsDeferred: true });
    expect(JSON.stringify(page)).not.toContain(output);
    expect(service.getToolResultActivity(threadId, result.id)?.payload).toMatchObject({ data: { output } });
    expect(service.getToolResultActivity("other-thread", result.id)).toBeUndefined();
    expect(service.getToolResultActivity(threadId, todo.id)).toBeUndefined();
    expect(service.getActivities(threadId)[1]?.payload).toMatchObject({ data: { output } });

    const fetched = page.activities.map(activity => activity.id);
    while (page.olderCursor) {
      const cursor = parseThreadActivityCursor(page.olderCursor);
      expect(cursor).toBeDefined();
      page = service.getActivityPage(threadId, cursor);
      fetched.unshift(...page.activities.map(activity => activity.id));
    }
    expect(fetched).toEqual(expected);
  });

  it("bounds transcript pages by bytes when large inline activities cannot be summarized", () => {
    const content = "x".repeat(200_000);
    const ids = Array.from({ length: 10 }, (_, index) => service.addActivity(threadId, "context_flow", `Turn ${index}`, { content }).id);
    const page = service.getActivityPage(threadId);
    expect(Buffer.byteLength(JSON.stringify(page))).toBeLessThan(1_048_576);
    expect(page.activities.map(activity => activity.id)).toEqual(ids.slice(5));
    expect(page.activities[0]?.payload).toEqual({ content });
    const before = parseThreadActivityCursor(page.olderCursor!);
    expect(before).toBeDefined();
    expect(service.getActivityPage(threadId, before)).toMatchObject({
      activities: ids.slice(0, 5).map(id => expect.objectContaining({ id })), olderCursor: null,
    });
  });

  it("preserves blocked work and queues automatic continuation", () => {
    service.markRunning(threadId, "live-provider");
    service.addActivity(threadId, "message", "Work preserved", { content: "Patch prepared" });
    const blocked = service.markError(threadId, "Execution blocked: Required executable unavailable persisted after two retries.");
    expect(blocked?.status).toBe("blocked");
    // The blocked session is retired into the recovery row, not reused.
    expect(blocked?.providerSessionId).toBeNull();
    expect(service.getRecovery(threadId)).toMatchObject({ pending: true, attempts: 0, staleProviderSessionId: "live-provider" });
    expect(blocked?.completedAt).toBeNull();
    expect(service.getActivities(threadId)).toHaveLength(1);
    service.markRunning(threadId, "live-provider");
    expect(service.getById(threadId)?.error).toBeNull();
    expect(service.getActivities(threadId)).toHaveLength(1);
  });

  it("preserves blocked-recovery attempts across re-blocks and resets on completion", () => {
    service.markRunning(threadId, "live-provider");
    service.markError(threadId, "Execution blocked: first.");
    expect(service.claimRecovery(threadId)).toBe(true);
    service.markRunning(threadId, "live-provider");
    service.markError(threadId, "Execution blocked: second.");
    expect(service.getRecovery(threadId)).toMatchObject({ pending: true, attempts: 1 });
    service.markCompleted(threadId);
    expect(service.getRecovery(threadId)).toBeUndefined();
  });

  it("bounds persisted summaries and payloads", () => {
    const activity = service.addActivity(
      threadId,
      "tool.result",
      "🙂".repeat(10_000),
      { output: "x".repeat(1_000_000) },
    );

    const row = sqlite.prepare(
      "SELECT summary, payload FROM agent_thread_activities WHERE id = ?",
    ).get(activity.id) as { summary: string; payload: string };

    expect(Buffer.byteLength(row.summary, "utf8")).toBeLessThanOrEqual(8_000);
    expect(Buffer.byteLength(row.payload, "utf8")).toBeLessThanOrEqual(512_000);
    expect(JSON.parse(row.payload)).toBeTruthy();
  });

  it("broadcasts reconstructible deltas without persisting them", () => {
    const activity = service.logProviderEvent(threadId, {
      type: "activity",
      sessionId: "provider-session",
      kind: "codex/event/exec_command_output_delta",
      summary: "streamed output",
      payload: { delta: "hello" },
    });

    expect(activity).toMatchObject({
      threadId,
      kind: "codex/event/exec_command_output_delta",
      summary: "streamed output",
      payload: { delta: "hello" },
    });
    const row = sqlite.prepare(
      "SELECT id FROM agent_thread_activities WHERE id = ?",
    ).get(activity!.id);
    expect(row ?? undefined).toBeUndefined();
  });

  it("persists only the latest context-flow snapshot when a turn completes", () => {
    const first = service.logProviderEvent(threadId, {
      type: "activity",
      sessionId: "provider-session",
      kind: "context_flow",
      summary: "Round 1 context",
      payload: { provider: "jait", rounds: [{ round: 1 }] },
    });
    const second = service.logProviderEvent(threadId, {
      type: "activity",
      sessionId: "provider-session",
      kind: "context_flow",
      summary: "Round 2 context",
      payload: { provider: "jait", rounds: [{ round: 1 }, { round: 2 }] },
    });

    expect(first?.payload).toMatchObject({ rounds: [{ round: 1 }] });
    expect(second?.payload).toMatchObject({ rounds: [{ round: 1 }, { round: 2 }] });
    expect(sqlite.prepare(
      "SELECT COUNT(*) AS count FROM agent_thread_activities WHERE kind = 'context_flow'",
    ).get()).toMatchObject({ count: 0 });

    service.logProviderEvent(threadId, {
      type: "turn.completed",
      sessionId: "provider-session",
    });

    const rows = sqlite.prepare(
      "SELECT payload FROM agent_thread_activities WHERE kind = 'context_flow'",
    ).all() as Array<{ payload: string }>;
    expect(rows).toHaveLength(1);
    expect(JSON.parse(rows[0]!.payload)).toMatchObject({
      provider: "jait",
      rounds: [{ round: 1 }, { round: 2 }],
    });
  });

  it("persists final provider results within the payload ceiling", () => {
    const activity = service.logProviderEvent(threadId, {
      type: "tool.result",
      sessionId: "provider-session",
      tool: "terminal.run",
      ok: true,
      message: "done",
      data: { output: "x".repeat(1_000_000) },
    });

    const row = sqlite.prepare(
      "SELECT payload FROM agent_thread_activities WHERE id = ?",
    ).get(activity!.id) as { payload: string };

    expect(Buffer.byteLength(row.payload, "utf8")).toBeLessThanOrEqual(512_000);
    expect(JSON.parse(row.payload)).toBeTruthy();
  });
});
