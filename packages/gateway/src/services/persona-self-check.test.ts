import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { eq } from "drizzle-orm";
import { personaAgentProfileSchema } from "@jait/shared";
import type { AppConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { messages, teamDeliveries } from "../db/schema.js";
import type { CliProviderAdapter, ProviderEvent } from "../providers/contracts.js";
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
  // Node's abortable promise timer uses real time even with Vitest's fake clock.
  SYSTEM_ONE_COOLDOWN_MS: 25,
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
  let providers: ProviderRegistry;
  let apiKeys: Record<string, string>;
  const chatBusy = vi.fn((_userId: string, _agentId: string) => false);
  const publishFailure = vi.fn();
  const reportDecision = vi.fn();
  const chatMessages = (agentId = profile.id) => {
    const chat = team.openProfileChat(owner, agentId)!;
    return database.db.select().from(messages).where(eq(messages.sessionId, chat.id)).all();
  };
  const startThread = vi.fn(async (_userId: string, _threadId: string, _prompt: string, _signal: AbortSignal) => {});

  beforeEach(async () => {
    vi.clearAllMocks();
    vi.mocked(evaluateDecision).mockReset();
    vi.mocked(callJaitLlmCompletion).mockReset();
    apiKeys = { SYSTEM_ONE_BASE_URL: "http://localhost:9999" };
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    threads = new ThreadService(database.db);
    const sessions = new SessionService(database.db);
    team = new TeamChatService(database.db, sessions, threads);
    control = new AgentControlService(database.db, { stopRunning: userId => runner.halt(userId) });
    team.setHaltGuard(userId => control.isHalted(userId));
    threads.savePersonaAgent(owner, profile);
    providers = new ProviderRegistry();
    runner = new PersonaSelfCheck({ db: database.db, config: {} as AppConfig, providers,
      users: { getSettings: () => ({ apiKeys, jaitBackend: "openai" }) } as unknown as UserService,
      team, control, threads, startThread, chatBusy, reportError: vi.fn(), publishFailure, reportDecision,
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
    expect(reportDecision.mock.calls).toEqual([[profile.id, "idle", false], [profile.id, "idle", false]]);
    expect(threads.list(owner)).toEqual([]);
    expect(startThread).not.toHaveBeenCalled();
    expect(callJaitLlmCompletion).not.toHaveBeenCalled();
  });

  it.each(["timeout", "cooldown"] as const)("recovers from a startup %s without losing the rest of the sweep", async code => {
    apiKeys = { JEV_API_KEY: "test" };
    threads.savePersonaAgent(owner, { ...profile, id: "second", name: "Second" });
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError(code, "Temporary failure"))
      .mockResolvedValue(decision("idle"));
    const sweep = runner.sweep();
    await new Promise(resolve => setImmediate(resolve));
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
    expect(vi.mocked(evaluateDecision).mock.calls[0]?.[0]?.SYSTEM_ONE_TIMEOUT_MS).toBe("20000");
    expect(apiKeys.SYSTEM_ONE_TIMEOUT_MS).toBeUndefined();
    await sweep;
    expect(reportDecision.mock.calls).toEqual([[profile.id, "idle", false], ["second", "idle", false]]);
    expect(evaluateDecision).toHaveBeenCalledTimes(3);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it.each(["timeout", "unavailable"] as const)("retries a real-duration %s within the remaining System One budget", async code => {
    vi.useFakeTimers();
    apiKeys = { JEV_API_KEY: "test" };
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      // Account for the request itself, unlike a mock that rejects immediately.
      vi.advanceTimersByTime(20_010);
      throw new DecisionError(code, "Connection lost");
    }).mockResolvedValueOnce(decision("idle"));
    await runner.sweep();
    const calls = vi.mocked(evaluateDecision).mock.calls;
    expect(calls).toHaveLength(2);
    expect(Number(calls[1]![0]?.SYSTEM_ONE_TIMEOUT_MS)).toBeLessThan(20_000);
    expect(Number(calls[1]![0]?.SYSTEM_ONE_TIMEOUT_MS)).toBeGreaterThan(0);
    expect(callJaitLlmCompletion).not.toHaveBeenCalled();
    expect(reportDecision).toHaveBeenCalledWith(profile.id, "idle", false);
  });

  it("respects a configured timeout and stops during cooldown without retrying", async () => {
    apiKeys.SYSTEM_ONE_TIMEOUT_MS = "3500";
    vi.mocked(evaluateDecision).mockRejectedValue(new DecisionError("cooldown", "Temporary failure"));
    const sweep = runner.sweep();
    await new Promise(resolve => setImmediate(resolve));
    expect(vi.mocked(evaluateDecision).mock.calls[0]?.[0]?.SYSTEM_ONE_TIMEOUT_MS).toBe("3500");
    expect((await control.halt(owner)).stopped).toBe(1);
    await sweep;
    expect(callJaitLlmCompletion).not.toHaveBeenCalled();
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("falls back after a Jev timeout and cooldown and keeps the remaining checks silent", async () => {
    apiKeys = { JEV_API_KEY: "test" };
    threads.savePersonaAgent(owner, { ...profile, id: "second", name: "Second", model: "second-model" });
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError("timeout", "Timed out"))
      .mockRejectedValue(new DecisionError("cooldown", "Unavailable"));
    vi.mocked(callJaitLlmCompletion).mockResolvedValue("idle");
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(4);
    expect(vi.mocked(resolveJaitLlmConfig).mock.calls.map(([settings]) => settings.requestedModel)).toEqual([profile.model, "second-model"]);
    expect(reportDecision.mock.calls).toEqual([[profile.id, "idle", false], ["second", "idle", false]]);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("falls back to the assigned supervised CLI model and closes its session", async () => {
    threads.savePersonaAgent(owner, { ...profile, providerId: "codex" });
    const startSession = vi.fn(async () => ({ id: "review" }));
    const stopSession = vi.fn();
    let emit: (event: ProviderEvent) => void;
    providers.register({
      id: "codex", ownerUserId: owner, info: { modes: ["supervised"] }, startSession, stopSession,
      onEvent(listener: typeof emit) { emit = listener; return () => {}; },
      async sendTurn(sessionId: string) {
        emit({ type: "token", sessionId, content: "idle" });
        emit({ type: "turn.completed", sessionId });
      },
    } as unknown as CliProviderAdapter);
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError("upstream_http", "System One request failed.", 503));
    await runner.sweep();
    expect(startSession).toHaveBeenCalledWith(expect.objectContaining({ mode: "supervised", model: profile.model, mcpServers: [] }));
    expect(stopSession).toHaveBeenCalledWith("review");
    expect(reportDecision).toHaveBeenCalledWith(profile.id, "idle", false);
    expect(callJaitLlmCompletion).not.toHaveBeenCalled();
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("reserves time for the assigned model even with a long System One timeout", async () => {
    vi.useFakeTimers();
    apiKeys.SYSTEM_ONE_TIMEOUT_MS = "120000";
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError("timeout", "Timed out"));
    vi.mocked(callJaitLlmCompletion).mockResolvedValueOnce("update");
    await runner.sweep();
    expect(vi.mocked(evaluateDecision).mock.calls[0]?.[0]?.SYSTEM_ONE_TIMEOUT_MS).toBe("40000");
    expect(callJaitLlmCompletion).toHaveBeenCalledTimes(1);
    expect(startThread).toHaveBeenCalledTimes(1);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("uses the assigned model on an invalid choice and rejects invalid fallback output", async () => {
    vi.mocked(evaluateDecision).mockResolvedValue(decision("unknown"));
    vi.mocked(callJaitLlmCompletion).mockResolvedValueOnce("idle").mockResolvedValueOnce("maybe work");
    await runner.sweep();
    expect(publishFailure).not.toHaveBeenCalled();
    await runner.sweep();
    expect(chatMessages()).toMatchObject([{ content: expect.stringContaining("Assigned model failed") }]);
    expect(startThread).not.toHaveBeenCalled();
  });

  it("checks every unpaused agent, including agents with active work, and reports each failed check in its own chat", async () => {
    vi.useFakeTimers();
    const busy = { ...profile, id: "active", name: "Active" };
    threads.savePersonaAgent(owner, busy);
    threads.savePersonaAgent(owner, { ...profile, id: "paused", name: "Paused", paused: true });
    chatBusy.mockImplementationOnce(() => true);
    vi.mocked(callJaitLlmCompletion).mockRejectedValue(new Error("Backend unavailable"));
    vi.mocked(evaluateDecision).mockResolvedValueOnce(decision("update"))
      .mockRejectedValue(new DecisionError("invalid_response", "Invalid decision answer."));

    runner.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(evaluateDecision).toHaveBeenCalledTimes(2);
    expect(chatMessages(busy.id)).toEqual([]);
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: expect.stringContaining("Invalid decision answer.") }]);
    expect(publishFailure).toHaveBeenCalledTimes(1);
    expect(startThread).not.toHaveBeenCalled();

    await runner.sweep(); // Simulate another sweep in the same interval.
    expect(chatMessages()).toHaveLength(1);
    expect(chatMessages(busy.id)).toMatchObject([{ role: "assistant", content: expect.stringContaining("Invalid decision answer.") }]);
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
      .mockRejectedValueOnce(new DecisionError("timeout", "System One request timed out."))
      .mockResolvedValueOnce(decision("work"));
    vi.mocked(callJaitLlmCompletion).mockRejectedValueOnce(new Error("Backend unavailable"));
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(2);
    expect(publishFailure).toHaveBeenCalledTimes(1);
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

  const sender = { kind: "user" as const, name: "Owner", id: owner, avatar: null };
  function ensureTeam() {
    threads.savePersonaAgent(owner, { ...profile, id: "report", name: "Report", reportsToId: profile.id, paused: true });
    return team.ensureRoom(owner, profile.id)!;
  }

  it("reviews live progress even when newer finished threads fill the history, without starting a second run", async () => {
    vi.useFakeTimers();
    const params = { userId: owner, personaAgentId: profile.id, providerId: profile.providerId, title: "Verify" };
    const live = threads.create(params);
    threads.markRunning(live.id, "session");
    threads.addActivity(live.id, "todo", "Checking sample token=private", { internal: "raw payload" });
    threads.addActivity(live.id, "context_flow", "internal context");
    vi.advanceTimersByTime(1000);
    for (let i = 0; i < 9; i++) threads.markCompleted(threads.create(params).id);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("update"));
    await runner.sweep();
    const [, state, questions] = vi.mocked(evaluateDecision).mock.calls[0]!;
    expect(questions.next?.instructions).toContain("Does my approach still make sense");
    expect(state).toContain(live.id);
    expect(state).toContain("Checking sample token=[redacted]");
    expect(state).not.toMatch(/private|raw payload|internal context/);
    expect(startThread).not.toHaveBeenCalled();
  });

  it("distinguishes a later failed run from a milestone still waiting for its results", async () => {
    vi.useFakeTimers();
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Check the build", ["Verify the tests"], sender);
    team.updateMilestone(owner, room.id, { criterion: 0, status: "active", evidence: ["Waiting for test results"] }, sender);
    vi.advanceTimersByTime(1_000);
    const thread = threads.create({ userId: owner, personaAgentId: profile.id, providerId: profile.providerId, title: "Verify the tests" });
    threads.addActivity(thread.id, "message", "Started tests in job A", { secret: "private payload" });
    vi.advanceTimersByTime(1_000);
    threads.addActivity(thread.id, "error", "fetch failed");
    threads.markError(thread.id, "fetch failed");
    vi.mocked(evaluateDecision).mockResolvedValueOnce(decision("adjust"));
    await runner.sweep();
    const [, state, questions] = vi.mocked(evaluateDecision).mock.calls[0]!;
    expect(state).toContain("Waiting for test results");
    expect(state).toContain("Started tests in job A");
    expect(state).toContain("fetch failed");
    expect(state).not.toContain("private payload");
    expect(questions.next?.instructions).toContain("verify existing results");
    expect(team.history(owner, room.id).at(-1)?.content).toContain("Check existing results");
    expect(team.deliveries(owner, room.id)).toHaveLength(1);
  });

  it("drops a stale choice when the agent reports new progress during the decision", async () => {
    const thread = threads.create({ userId: owner, personaAgentId: profile.id, providerId: profile.providerId, title: "Verify" });
    threads.markCompleted(thread.id);
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      threads.addActivity(thread.id, "message", "The owner was already informed.");
      return decision("update");
    });
    await runner.sweep();
    expect(startThread).not.toHaveBeenCalled();
  });

  it("keeps a private clarification in the agent's supervised thread, including with a long history", async () => {
    const room = ensureTeam();
    const rules = "Report urgent changes only. ".repeat(20) + "Check once between 08:30 and 10:30.";
    threads.savePersonaAgent(owner, { ...profile, schedule: { kind: "adaptive", rules } });
    const chat = team.openProfileChat(owner, profile.id)!;
    const sessions = new SessionService(database.db);
    for (let i = 0; i < 8; i++) {
      sessions.appendTranscriptMessage({ userId: owner, sessionId: chat.id, role: "user",
        content: "Check my calendar " + "\u0001".repeat(430), createdAt: new Date().toISOString() });
    }
    team.setGoal(owner, room.id, "Goal", Array(8).fill("a".repeat(300)), sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("clarify"));
    await runner.sweep();
    const state = vi.mocked(evaluateDecision).mock.calls[0]![1];
    expect(state.length).toBeLessThanOrEqual(24_000);
    const evidence = JSON.parse(state.slice(state.indexOf("\n") + 1));
    expect(evidence.directChat[0].content).toContain("Check my calendar");
    expect(evidence.profile.adaptiveRules).toBe(rules);
    expect(team.deliveries(owner, room.id)).toHaveLength(0);
    expect(startThread.mock.calls[0]?.[2]).toContain("ask the responsible person one focused question");
    expect(threads.list(owner)[0]?.runtimeMode).toBe("supervised");
  });

  it.each(["adjust", "clarify"])("does not invent work or restart stopped work to %s", async choice => {
    const thread = threads.create({ userId: owner, personaAgentId: profile.id, providerId: profile.providerId, title: "Stopped" });
    threads.markInterrupted(thread.id);
    vi.mocked(evaluateDecision).mockResolvedValue(decision(choice));
    await runner.sweep();
    expect(startThread).not.toHaveBeenCalled();
  });

  it.each(["completed", "error", "interrupted"] as const)("releases a historical blocked delivery after its thread ends as %s", async status => {
    const room = ensureTeam();
    team.post(owner, room.id, { sender, clientKey: "previous", content: "Previous task", recipientIds: [profile.id] });
    const previous = team.deliveries(owner, room.id)[0]!;
    team.setGoal(owner, room.id, "New goal", ["Verify the new deliverable"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    await runner.sweep(); // The previous delivery is still queued.
    expect(team.deliveries(owner, room.id)).toHaveLength(1);

    threads.markError(previous.sessionId, "Execution blocked: waiting for recovery");
    database.db.update(teamDeliveries).set({ status: "blocked" }).where(eq(teamDeliveries.id, previous.id)).run();
    await runner.sweep();
    expect(team.deliveries(owner, room.id)).toHaveLength(1);
    expect(threads.claimRecovery(previous.sessionId)).toBe(true);
    await runner.sweep(); // Recovery claimed, provider hasn't started yet.
    expect(team.deliveries(owner, room.id)).toHaveLength(1);

    if (status === "completed") threads.markCompleted(previous.sessionId);
    if (status === "error") threads.markError(previous.sessionId, "No retries left");
    if (status === "interrupted") threads.markInterrupted(previous.sessionId);
    await runner.sweep();
    const deliveries = team.deliveries(owner, room.id);
    expect(deliveries).toHaveLength(2);
    expect(deliveries[0]?.status).toBe("blocked");
    expect(deliveries[1]?.sessionId).not.toBe(previous.sessionId);
    expect(threads.getById(deliveries[1]!.sessionId)?.runtimeMode).toBe("supervised");
  });

  it.each([
    ["work", "Continue the next concrete step"],
    ["adjust", "Change approach"],
    ["clarify", "Resolve a specific ambiguity"],
  ])("passes the %s decision to supervised team work for an owned open milestone", async (choice, instruction) => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"], sender);
    team.updateMilestone(owner, room.id, { criterion: 0, status: "active", evidence: ["Drafted", "Missing sample"] }, sender);
    team.post(owner, room.id, { sender: { kind: "agent", id: profile.id, name: profile.name, avatar: null },
      content: "Asked the reviewer for a sample", kind: "discussion", clientKey: "reply", recipientIds: [] });
    vi.mocked(evaluateDecision).mockResolvedValue(decision(choice));
    await runner.sweep();
    const state = vi.mocked(evaluateDecision).mock.calls[0]![1];
    expect(state).toContain("Missing sample");
    expect(state).toContain("Asked the reviewer for a sample");
    expect(team.history(owner, room.id).at(-1)?.content).toContain(instruction);
    const delivery = team.deliveries(owner, room.id).at(-1)!;
    expect(delivery.agentId).toBe(profile.id);
    expect(threads.getById(delivery.sessionId)?.runtimeMode).toBe("supervised");
    expect(startThread).not.toHaveBeenCalled();
  });

  it("posts a direct chat error when a team self-check fails after dispatch", async () => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    team.setDispatcher(async () => { throw new Error("Provider connection closed"); });

    await runner.sweep();
    await vi.waitFor(() => expect(publishFailure).toHaveBeenCalledTimes(1));
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: expect.stringContaining("Provider connection closed") }]);
    expect(threads.getPersonaAgent("report", owner)?.chatSessionId).toBeUndefined();
  });
});
