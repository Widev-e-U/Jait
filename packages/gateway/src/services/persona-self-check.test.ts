import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { eq } from "drizzle-orm";
import { personaAgentProfileSchema } from "@jait/shared";
import type { AppConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { messages } from "../db/schema.js";
import { ProviderRegistry } from "../providers/registry.js";
import { AgentControlService } from "./agent-control.js";
import { callJaitLlmCompletion, resolveJaitLlmConfig } from "./jait-llm.js";
import { PersonaSelfCheck } from "./persona-self-check.js";
import { SessionService } from "./sessions.js";
import { DecisionError, evaluateDecision } from "./system-one.js";
import { TeamChatService } from "./team-chat.js";
import { ThreadService } from "./threads.js";
import type { UserService } from "./users.js";

vi.mock("./system-one.js", async importOriginal => ({
  ...await importOriginal<typeof import("./system-one.js")>(), evaluateDecision: vi.fn(),
}));
vi.mock("./jait-llm.js", () => ({ resolveJaitLlmConfig: vi.fn(), callJaitLlmCompletion: vi.fn() }));

const owner = "owner";
const profile = personaAgentProfileSchema.parse({
  id: "james", name: "James", persona: "Check the calendar for material deadlines.", avatar: "James", providerId: "jait",
  model: "owner-selected-model", repositoryIds: [], skillIds: [], allowedTools: [], paused: false,
  schedule: { kind: "adaptive", rules: "" }, notificationChannels: [], notificationEvents: [],
});
const decision = (choice: string) => ({ model: "test", answers: { next: { type: "choice" as const, choice } } });

describe("saved-agent self-checks", () => {
  let database: Awaited<ReturnType<typeof openDatabase>>;
  let threads: ThreadService;
  let control: AgentControlService;
  let team: TeamChatService;
  let runner: PersonaSelfCheck;
  let apiKeys: Record<string, string>;
  const chatBusy = vi.fn((_userId: string, _agentId: string) => false);
  const publishFailure = vi.fn();
  const chatMessages = (agentId = profile.id) => {
    const chat = team.openProfileChat(owner, agentId)!;
    return database.db.select().from(messages).where(eq(messages.sessionId, chat.id)).all();
  };
  const startThread = vi.fn(async (_userId: string, _threadId: string, _prompt: string, _signal: AbortSignal) => {});

  beforeEach(async () => {
    vi.clearAllMocks();
    apiKeys = { SYSTEM_ONE_BASE_URL: "http://localhost:9999" };
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    threads = new ThreadService(database.db);
    const sessions = new SessionService(database.db);
    team = new TeamChatService(database.db, sessions, threads);
    control = new AgentControlService(database.db, { stopRunning: userId => runner.halt(userId) });
    team.setHaltGuard(userId => control.isHalted(userId));
    threads.savePersonaAgent(owner, profile);
    runner = new PersonaSelfCheck({ db: database.db, config: {} as AppConfig, providers: new ProviderRegistry(),
      users: { getSettings: () => ({ apiKeys, jaitBackend: "openai" }) } as unknown as UserService,
      team, control, threads, startThread, chatBusy, reportError: vi.fn(), publishFailure,
    });
  });

  afterEach(() => {
    runner?.close();
    team?.close();
    database?.sqlite.close();
    vi.useRealTimers();
  });

  it("checks on startup and every 30 minutes and keeps idle decisions silent", async () => {
    vi.useFakeTimers();
    vi.mocked(evaluateDecision).mockResolvedValue(decision("idle"));
    runner.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(29 * 60_000);
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(evaluateDecision).toHaveBeenCalledTimes(2);
    expect(threads.list(owner)).toEqual([]);
    expect(startThread).not.toHaveBeenCalled();
    expect(callJaitLlmCompletion).not.toHaveBeenCalled();
  });

  it("checks every unpaused agent, including agents with active work, and reports each failed check in its own chat", async () => {
    vi.useFakeTimers();
    const busy = { ...profile, id: "active", name: "Active" };
    threads.savePersonaAgent(owner, busy);
    threads.savePersonaAgent(owner, { ...profile, id: "paused", name: "Paused", paused: true });
    chatBusy.mockImplementationOnce(() => true);
    vi.mocked(evaluateDecision).mockResolvedValueOnce(decision("update"))
      .mockRejectedValue(new DecisionError("timeout", "System One request timed out."));

    runner.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(evaluateDecision).toHaveBeenCalledTimes(2);
    expect(chatMessages(busy.id)).toEqual([]);
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: expect.stringContaining("System One request timed out.") }]);
    expect(publishFailure).toHaveBeenCalledTimes(1);
    expect(startThread).not.toHaveBeenCalled();

    await runner.sweep(); // Simulate another sweep in the same interval.
    expect(chatMessages()).toHaveLength(1);
    expect(chatMessages(busy.id)).toMatchObject([{ role: "assistant", content: expect.stringContaining("System One request timed out.") }]);
    await vi.advanceTimersByTimeAsync(30 * 60_000);
    expect(chatMessages(busy.id)).toHaveLength(2);
    expect(chatMessages()).toHaveLength(2);
    expect(publishFailure).toHaveBeenCalledTimes(4);
    expect(threads.getPersonaAgent("paused", owner)?.chatSessionId).toBeUndefined();
  });

  it("leaves a pending direct request actionable after a decision failure", async () => {
    const chat = team.openProfileChat(owner, profile.id)!;
    new SessionService(database.db).appendTranscriptMessage({ userId: owner, sessionId: chat.id, role: "user",
      content: "Check the calendar.", createdAt: new Date().toISOString() });
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError("timeout", "System One request timed out."))
      .mockResolvedValueOnce(decision("work"));
    await runner.sweep();
    await runner.sweep();
    expect(startThread).toHaveBeenCalledTimes(1);
  });

  it("posts one error for a failing self-check thread and links to the run", async () => {
    vi.mocked(evaluateDecision).mockResolvedValue(decision("update"));
    startThread.mockRejectedValueOnce(new Error("Provider unavailable"));
    await runner.sweep();
    const thread = threads.list(owner)[0]!;
    expect(thread.status).toBe("error");
    threads.markError(thread.id, "Provider unavailable");
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: expect.stringContaining("Provider unavailable") }]);
    expect(publishFailure).toHaveBeenCalledExactlyOnceWith(owner,
      expect.objectContaining({ reply: expect.objectContaining({ persona: expect.objectContaining({ sourceThreadId: thread.id }) }) }));
  });

  it("uses the assigned provider model without System One and opens a supervised, deduplicated update thread", async () => {
    apiKeys = {};
    vi.mocked(callJaitLlmCompletion).mockResolvedValue("update");
    await runner.sweep();
    expect(resolveJaitLlmConfig).toHaveBeenCalledWith(expect.objectContaining({ requestedModel: profile.model }));
    expect(evaluateDecision).not.toHaveBeenCalled();
    expect(startThread).toHaveBeenCalledTimes(1);
    const thread = threads.list(owner)[0]!;
    expect(thread).toMatchObject({ personaAgentId: profile.id, providerId: profile.providerId, model: profile.model });
    expect(threads.handoffAuthority(owner, thread.id)?.runtimeMode).toBe("supervised");
    expect(threads.handoffAuthority("other", thread.id)).toBeUndefined();
    expect(startThread.mock.calls[0]?.[2]).toContain("Stay quiet by default");
    expect(startThread.mock.calls[0]?.[2]).toContain("do not call user.notify");
    await runner.sweep();
    expect(startThread).toHaveBeenCalledTimes(1);
  });

  it("does not reopen answered chat or failed checks, but accepts fresh requests", async () => {
    vi.useFakeTimers();
    const sessions = new SessionService(database.db);
    const chat = sessions.create({ userId: owner });
    threads.savePersonaAgent(owner, { ...profile, chatSessionId: chat.id });
    const append = (role: "user" | "assistant") => {
      vi.advanceTimersByTime(1000);
      sessions.appendTranscriptMessage({ userId: owner, sessionId: chat.id, role, content: "Daily", createdAt: new Date().toISOString() });
    };
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    append("user");
    append("assistant");
    await runner.sweep();
    expect(startThread).not.toHaveBeenCalled();
    append("user");
    await runner.sweep();
    expect(startThread).toHaveBeenCalledTimes(1);
    threads.markError(threads.list(owner)[0]!.id, "Tool consent unavailable");
    vi.advanceTimersByTime(31 * 60_000);
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(3);
    expect(startThread).toHaveBeenCalledTimes(1);
    append("user");
    await runner.sweep();
    expect(startThread).toHaveBeenCalledTimes(2);
    expect(callJaitLlmCompletion).not.toHaveBeenCalled();
  });

  it("cancels a decision on global stop and discards a late result", async () => {
    let answer!: (result: ReturnType<typeof decision>) => void;
    vi.mocked(evaluateDecision).mockImplementation(() => new Promise(resolve => { answer = resolve; }));
    const sweep = runner.sweep();
    const result = await control.halt(owner);
    expect(result.stopped).toBe(1);
    expect(vi.mocked(evaluateDecision).mock.calls[0]?.[3]?.aborted).toBe(true);
    answer(decision("update"));
    await sweep;
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
    expect(threads.list(owner)).toEqual([]);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("queues supervised team work for an owned open milestone", async () => {
    threads.savePersonaAgent(owner, { ...profile, id: "report", name: "Report", reportsToId: profile.id, paused: true });
    const room = team.ensureRoom(owner, profile.id)!;
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"],
      { kind: "user", name: "Owner", id: owner, avatar: null });
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    await runner.sweep();
    const delivery = team.deliveries(owner, room.id).at(-1)!;
    expect(delivery.agentId).toBe(profile.id);
    expect(threads.getById(delivery.sessionId)?.runtimeMode).toBe("supervised");
    expect(startThread).not.toHaveBeenCalled();
  });

  it("posts a direct chat error when a team self-check fails after dispatch", async () => {
    threads.savePersonaAgent(owner, { ...profile, id: "report", name: "Report", reportsToId: profile.id, paused: true });
    const room = team.ensureRoom(owner, profile.id)!;
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"],
      { kind: "user", name: "Owner", id: owner, avatar: null });
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    team.setDispatcher(async () => { throw new Error("Provider connection closed"); });

    await runner.sweep();
    await vi.waitFor(() => expect(publishFailure).toHaveBeenCalledTimes(1));
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: expect.stringContaining("Provider connection closed") }]);
    expect(threads.getPersonaAgent("report", owner)?.chatSessionId).toBeUndefined();
  });
});
