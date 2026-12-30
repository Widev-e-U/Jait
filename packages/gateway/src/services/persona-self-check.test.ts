import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { eq } from "drizzle-orm";
import { personaAgentProfileSchema } from "@jait/shared";
import type { AppConfig } from "../config.js";
import { migrateDatabase, openDatabase } from "../db/index.js";
import { messages, scheduledJobRuns, scheduledJobs, teamDeliveries } from "../db/schema.js";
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
  const reportSystemOneFailure = vi.fn();
  const chatMessages = (agentId = profile.id) => {
    const chat = team.openProfileChat(owner, agentId)!;
    return database.db.select().from(messages).where(eq(messages.sessionId, chat.id)).all();
  };
  const startThread = vi.fn(async (_userId: string, _threadId: string, _prompt: string, _signal: AbortSignal, _teamWork: boolean, _titleTask: string) => {});

  beforeEach(async () => {
    vi.clearAllMocks();
    vi.mocked(evaluateDecision).mockReset();
    vi.mocked(callJaitLlmCompletion).mockReset();
    apiKeys = { SYSTEM_ONE_BASE_URL: "http://localhost:9999" };
    database = await openDatabase(":memory:");
    migrateDatabase(database.sqlite);
    threads = new ThreadService(database.db);
    const sessions = new SessionService(database.db);
    team = new TeamChatService(database.db, sessions, threads, () => "/agent-project");
    control = new AgentControlService(database.db, { stopRunning: userId => runner.halt(userId) });
    team.setHaltGuard(userId => control.isHalted(userId));
    threads.savePersonaAgent(owner, profile);
    providers = new ProviderRegistry();
    runner = new PersonaSelfCheck({ db: database.db, config: {} as AppConfig, providers,
      users: { getSettings: () => ({ apiKeys, jaitBackend: "openai" }) } as unknown as UserService,
      team, control, threads, startThread, chatBusy, reportError: vi.fn(), publishFailure, reportDecision, reportSystemOneFailure,
    });
  });

  afterEach(() => {
    runner?.close();
    team?.close();
    database?.sqlite.close();
    vi.useRealTimers();
  });

  it("keeps general checks tool-free even with a repository configured", async () => {
    vi.stubEnv("JAIT_AGENT_AUTONOMY", "1");
    try {
      vi.mocked(evaluateDecision).mockResolvedValue(decision("update"));
      vi.mocked(callJaitLlmCompletion).mockResolvedValue("Reviewed");
      await runner.sweep();
      const thread = threads.list(owner)[0]!;
      expect(thread).toMatchObject({ workingDirectory: null, status: "completed", providerSessionId: null });
      expect(threads.isGeneralWork(thread.id)).toBe(true);
      expect(threads.isGeneralTeamWork(thread.id)).toBe(false);
      expect(startThread).not.toHaveBeenCalled();
      expect(callJaitLlmCompletion).toHaveBeenCalledOnce();
    } finally { vi.unstubAllEnvs(); }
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

  it("recovers from startup cooldown without losing the rest of the sweep", async () => {
    apiKeys = { JEV_API_KEY: "test" };
    threads.savePersonaAgent(owner, { ...profile, id: "second", name: "Second" });
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError("cooldown", "Temporary failure"))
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

  it("retries an unavailable request within the remaining System One budget", async () => {
    vi.useFakeTimers();
    apiKeys = { JEV_API_KEY: "test" };
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      // Account for the request itself, unlike a mock that rejects immediately.
      vi.advanceTimersByTime(20_010);
      throw new DecisionError("unavailable", "Connection lost");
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

  it("falls back immediately after a Jev timeout and keeps the remaining checks running", async () => {
    apiKeys = { JEV_API_KEY: "test" };
    threads.savePersonaAgent(owner, { ...profile, id: "second", name: "Second", model: "second-model" });
    vi.mocked(evaluateDecision).mockRejectedValueOnce(new DecisionError("timeout", "Timed out", undefined, "body"))
      .mockRejectedValue(new DecisionError("cooldown", "Unavailable"));
    vi.mocked(callJaitLlmCompletion).mockImplementationOnce(async (_llm, _messages, options) => {
      expect(evaluateDecision).toHaveBeenCalledTimes(1);
      expect(options?.maxTokens).toBe(8192);
      expect(options?.signal?.aborted).toBe(false);
      return "idle";
    }).mockResolvedValue("idle");
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(3);
    expect(reportSystemOneFailure).toHaveBeenNthCalledWith(1, profile.id, {
      code: "timeout", stage: "body", status: undefined, attempt: 1, timeoutMs: 20_000,
      elapsedMs: expect.any(Number), stateChars: expect.any(Number),
    });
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

  it("gives the assigned model a fresh deadline after the System One budget expires", async ({ onTestFinished }) => {
    vi.useFakeTimers();
    const systemOneDeadline = new AbortController();
    const timeout = vi.spyOn(AbortSignal, "timeout").mockReturnValueOnce(systemOneDeadline.signal);
    onTestFinished(() => { timeout.mockRestore(); });
    apiKeys.SYSTEM_ONE_TIMEOUT_MS = "120000";
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      vi.advanceTimersByTime(40_000);
      systemOneDeadline.abort();
      throw new DecisionError("cancelled", "System One request cancelled.");
    });
    vi.mocked(callJaitLlmCompletion).mockResolvedValueOnce("update");
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
    expect(vi.mocked(evaluateDecision).mock.calls[0]?.[0]?.SYSTEM_ONE_TIMEOUT_MS).toBe("40000");
    expect(vi.mocked(evaluateDecision).mock.calls[0]?.[3]?.aborted).toBe(true);
    expect(timeout.mock.calls).toEqual([[40_000], [60_000]]);
    expect(callJaitLlmCompletion).toHaveBeenCalledTimes(1);
    expect(vi.mocked(callJaitLlmCompletion).mock.calls[0]?.[2]?.signal?.aborted).toBe(false);
    expect(startThread).toHaveBeenCalledTimes(1);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("uses the assigned model on an invalid choice and rejects invalid fallback output", async () => {
    vi.mocked(evaluateDecision).mockResolvedValue(decision("unknown"));
    vi.mocked(callJaitLlmCompletion).mockResolvedValueOnce("idle").mockResolvedValueOnce("maybe work");
    await runner.sweep();
    expect(vi.mocked(callJaitLlmCompletion).mock.calls[0]?.[2]?.maxTokens).toBe(8192);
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
      .mockResolvedValueOnce(decision("work"));
    vi.mocked(callJaitLlmCompletion).mockRejectedValueOnce(new Error("Backend unavailable"));
    await runner.sweep();
    expect(evaluateDecision).toHaveBeenCalledTimes(1);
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
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: "My 30-minute self-check failed. The error was `Provider unavailable`." }]);
    expect(publishFailure).toHaveBeenCalledExactlyOnceWith(owner,
      expect.objectContaining({ reply: expect.objectContaining({ persona: expect.objectContaining({ sourceThreadId: thread.id }) }) }));
  });

  it("stays silent on a transient execution block that recovers and completes", async () => {
    vi.mocked(evaluateDecision).mockResolvedValue(decision("update"));
    await runner.sweep();
    const thread = threads.list(owner)[0]!;
    threads.markError(thread.id, "Execution blocked: 20 tool calls produced no new evidence, edits, or test results.");
    expect(threads.getById(thread.id)?.status).toBe("blocked");
    expect(threads.getRecovery(thread.id)?.pending).toBe(true);
    expect(chatMessages()).toEqual([]);
    expect(publishFailure).not.toHaveBeenCalled();
    threads.markCompleted(thread.id);
    expect(chatMessages()).toEqual([]);
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("reports a blocker alert once automatic continuation is exhausted", async () => {
    vi.mocked(evaluateDecision).mockResolvedValue(decision("update"));
    await runner.sweep();
    const thread = threads.list(owner)[0]!;
    threads.markError(thread.id, "Execution blocked: 20 tool calls produced no new evidence, edits, or test results.");
    expect(publishFailure).not.toHaveBeenCalled();
    threads.markError(
      thread.id,
      "Automatic continuation stopped after repeated execution blocks (20 tool calls produced no new evidence, edits, or test results). Resume this thread manually; the blocker evidence is in the activity log.",
    );
    expect(threads.getById(thread.id)?.status).toBe("error");
    expect(chatMessages()).toMatchObject([{
      role: "assistant",
      content: expect.stringContaining("My 30-minute self-check was blocked. Automatic continuation stopped after repeated execution blocks"),
    }]);
    expect(publishFailure).toHaveBeenCalledExactlyOnceWith(owner,
      expect.objectContaining({ reply: expect.objectContaining({ persona: expect.objectContaining({ sourceThreadId: thread.id }) }) }));
  });

  it("uses the assigned provider model without System One and opens a full-access, deduplicated update thread", async () => {
    apiKeys = {};
    vi.mocked(callJaitLlmCompletion).mockResolvedValue("update");
    await runner.sweep();
    expect(resolveJaitLlmConfig).toHaveBeenCalledWith(expect.objectContaining({ requestedModel: profile.model }));
    expect(evaluateDecision).not.toHaveBeenCalled();
    expect(startThread).toHaveBeenCalledTimes(1);
    const thread = threads.list(owner)[0]!;
    expect(thread).toMatchObject({ personaAgentId: profile.id, providerId: profile.providerId, model: profile.model });
    expect(threads.handoffAuthority(owner, thread.id)?.runtimeMode).toBe("full-access");
    expect(threads.handoffAuthority("other", thread.id)).toBeUndefined();
    expect(startThread.mock.calls[0]?.[2]).toContain("Stay quiet by default");
    expect(startThread.mock.calls[0]?.[2]).toContain("do not call user.notify");
    expect(startThread.mock.calls[0]?.[2]).toContain("unavailable after one discovery attempt");
    expect(startThread.mock.calls[0]?.[5]).toMatch(/^Review a due standing commitment, requested result or alert/);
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

  it("checks each teammate every half hour and privately starts only the milestone owner's work", async () => {
    vi.useFakeTimers();
    const room = ensureTeam();
    threads.savePersonaAgent(owner, { ...profile, id: "report", name: "Report", reportsToId: profile.id });
    const source = new SessionService(database.db).create({ userId: owner, name: "Project", projectPath: "/team-project" });
    team.bindRoomProject(owner, room.id, source.id);
    team.setGoal(owner, room.id, "Finish the release", ["Verify the deliverable"], sender);
    team.updateMilestone(owner, room.id, { criterion: 0, ownerId: "report", status: "active" }, sender);
    const history = team.history(owner, room.id);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    runner.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(startThread).toHaveBeenCalledTimes(1);
    const id = startThread.mock.calls[0]![1];
    expect(threads.getById(id)).toMatchObject({ personaAgentId: "report", workingDirectory: "/team-project" });
    threads.markRunning(id, "session");
    await vi.advanceTimersByTimeAsync(30 * 60_000);
    expect(reportDecision.mock.calls).toEqual([
      [profile.id, "work", false], ["report", "work", false],
      [profile.id, "work", false], ["report", "work", true],
    ]);
    expect(startThread).toHaveBeenCalledTimes(1);
    expect(team.history(owner, room.id)).toEqual(history);
    expect(team.deliveries(owner, room.id)).toEqual([]);
  });

  it("keeps team self-checks inside the agent's project boundary", async () => {
    const room = ensureTeam();
    const sessions = new SessionService(database.db);
    const source = sessions.create({ userId: owner, name: "Project", projectPath: "/team-project" });
    team.bindRoomProject(owner, room.id, source.id);
    const chat = sessions.create({ userId: owner, name: "Direct", projectPath: "/other-project" });
    threads.savePersonaAgent(owner, { ...profile, chatSessionId: chat.id });
    team.setGoal(owner, room.id, "Finish the release", ["Verify the deliverable"], sender);
    const history = team.history(owner, room.id);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    await runner.sweep();
    expect(startThread).not.toHaveBeenCalled();
    expect(chatMessages()).toMatchObject([{ content: expect.stringContaining("different project") }]);
    expect(team.history(owner, room.id)).toEqual(history);
  });

  it.each(["review", "work", "adjust"])("routes %s to a configured source without an individually assigned milestone", async choice => {
    const room = ensureTeam();
    const rules = "Privately check GitHub Project 1 for Ready items in the active sprint.";
    threads.savePersonaAgent(owner, { ...profile, id: "report", name: "Report", reportsToId: profile.id,
      schedule: { kind: "adaptive", rules } });
    const project = new SessionService(database.db).create({ userId: owner, name: "Project", projectPath: "/team-project" });
    team.bindRoomProject(owner, room.id, project.id);
    team.setGoal(owner, room.id, "Finish the release", ["Verify the deliverable"], sender);
    const history = team.history(owner, room.id);
    vi.mocked(evaluateDecision).mockResolvedValueOnce(decision("idle")).mockResolvedValue(decision(choice));

    await runner.sweep();

    expect(startThread).toHaveBeenCalledTimes(1);
    const [, id, prompt, , teamWork] = startThread.mock.calls[0]!;
    expect(threads.getById(id)).toMatchObject({ personaAgentId: "report", workingDirectory: "/team-project" });
    expect(teamWork).toBe(true);
    expect(prompt).toContain(rules);
    expect(prompt).toContain("Verify access, status and ownership before acting");
    expect(prompt).toContain("highest-priority ready, unblocked item");
    expect(prompt).toContain("If the assignment permits self-selection");
    expect(prompt).toContain("Confirm ownership");
    expect(prompt).not.toContain("Take only the next authorized step");
    expect(team.history(owner, room.id)).toEqual(history);
    expect(team.deliveries(owner, room.id)).toEqual([]);
  });

  it("preserves source and identity restrictions beyond decision excerpts in team work", async () => {
    const room = ensureTeam();
    threads.savePersonaAgent(owner, { ...profile,
      persona: "Role details. ".repeat(400) + "Use only your assigned App identity.",
      schedule: { kind: "adaptive", rules: "Check the board. ".repeat(180) + "Use Git only for this team's repository." } });
    team.setGoal(owner, room.id, "Release", ["Verify the build"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("review"));
    await runner.sweep();
    const prompt = startThread.mock.calls[0]![2];
    expect(prompt).toContain("Use only your assigned App identity.");
    expect(prompt).toContain("Use Git only for this team's repository.");
  });

  it("coalesces overlapping reviews by agent and stops all of the owner's decisions", async () => {
    const room = ensureTeam();
    const schedule = { kind: "adaptive" as const, rules: "Review assigned drafts." };
    threads.savePersonaAgent(owner, { ...profile, schedule });
    threads.savePersonaAgent(owner, { ...profile, id: "report", name: "Report", reportsToId: profile.id, schedule });
    team.setGoal(owner, room.id, "Newsletter", ["Check the drafts"], sender);
    const answers: Array<(result: ReturnType<typeof decision>) => void> = [];
    vi.mocked(evaluateDecision).mockImplementation(() => new Promise(resolve => answers.push(resolve)));
    const reviews = [profile.id, "report", profile.id].map(id => team.onAssignmentResult!(owner, id, room.id, 1));
    expect(answers).toHaveLength(2);
    expect(runner.halt("other")).toBe(0);
    expect((await control.halt(owner)).stopped).toBe(2);
    for (const resolve of answers) resolve(decision("review"));
    await Promise.all(reviews);
    expect(startThread).not.toHaveBeenCalled();
    expect(publishFailure).not.toHaveBeenCalled();
  });

  it("retains the identity check for a team that allows agent.github", async () => {
    const room = ensureTeam();
    threads.savePersonaAgent(owner, { ...profile, allowedTools: ["agent.github"],
      schedule: { kind: "adaptive", rules: "Check assigned pull requests." } });
    team.setGoal(owner, room.id, "Review changes", ["Check the pull request"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    await runner.sweep();
    expect(startThread.mock.calls[0]![2]).toContain("use agent.github with action=test");
  });

  it("keeps the team work source and ignores legacy tool selections", async () => {
    const room = ensureTeam();
    threads.savePersonaAgent(owner, { ...profile, allowedTools: ["file.read"],
      schedule: { kind: "adaptive", rules: "Check the editorial calendar for approved drafts." } });
    team.setGoal(owner, room.id, "Publish the newsletter", ["Verify the draft"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    await runner.sweep();
    const [, id, prompt] = startThread.mock.calls[0]!;
    expect(prompt).toContain("editorial calendar");
    expect(prompt).toContain("refresh the goal and work source");
    expect(prompt).toContain("do not run terminal commands to inspect credentials.");
    expect(threads.handoffAuthority(owner, id)?.allowedTools).toBeNull();
  });

  it.each(["result", "verification", "blocked", "implicit", "restricted", "changed", "question"])(
    "checks for more work after an explicit assignment result only (%s)", async outcome => {
      const room = ensureTeam();
      threads.savePersonaAgent(owner, { ...profile, schedule: { kind: "adaptive", rules: "Check the team queue for ready tasks." } });
      team.setGoal(owner, room.id, "Release", ["Check the release"], sender);
      vi.mocked(evaluateDecision).mockResolvedValue(decision("review"));
      team.setDispatcher(async (delivery, agent) => {
        threads.markCompleted(delivery.sessionId);
        if (outcome === "changed") team.setGoal(owner, room.id, "New goal", ["New task"], sender);
        if (outcome !== "implicit") team.post(owner, room.id, {
          sender: { kind: "agent", id: agent.id, name: agent.name, avatar: null, sourceSessionId: delivery.sessionId },
          kind: outcome === "blocked" || outcome === "verification" ? outcome : "result",
          clientKey: "outcome", recipientIds: [], content: "Check recorded",
        });
        return { content: "Turn ended" };
      });
      const source = new SessionService(database.db).create({ userId: owner });
      team.post(owner, room.id, { sender: outcome === "restricted"
        ? { ...sender, kind: "chat", sourceSessionId: source.id } : sender,
        handoffAuthority: { runtimeMode: "full-access", allowedTools: ["file.read"], consentSessionId: source.id },
        content: "Check release", kind: outcome === "question" ? "question" : "assignment",
        clientKey: "assignment", recipientIds: [profile.id] });
      await vi.waitFor(() => expect(team.deliveries(owner, room.id)[0]?.status).toBe(outcome === "blocked" ? "failed" : "completed"));
      if (outcome === "result" || outcome === "verification") {
        await vi.waitFor(() => expect(startThread).toHaveBeenCalledTimes(1));
        expect(vi.mocked(evaluateDecision).mock.calls[0]![1]).toContain("An assignment result was reported");
        const [, id, prompt, , teamWork] = startThread.mock.calls[0]!;
        expect(teamWork).toBe(true);
        expect(prompt).toContain("Check recorded");
        expect(team.workForSession(owner, id)).toBeNull();
        threads.markCompleted(id);
        team.threadTurnSettled(id);
        await runner.sweep();
        expect(startThread).toHaveBeenCalledTimes(1);
      } else {
        expect(evaluateDecision).not.toHaveBeenCalled();
        expect(startThread).not.toHaveBeenCalled();
      }
      expect(team.deliveries(owner, room.id)).toHaveLength(1);
    });

  it("ignores out-of-room results, busy agents and a stale decision after a goal replacement", async () => {
    const room = ensureTeam();
    threads.savePersonaAgent(owner, { ...profile, schedule: { kind: "adaptive", rules: "Inspect the current queue." } });
    team.setGoal(owner, room.id, "Release", ["Check release"], sender);
    await team.onAssignmentResult!(owner, profile.id, "other-room", 1);
    chatBusy.mockReturnValueOnce(true);
    await team.onAssignmentResult!(owner, profile.id, room.id, 1);
    expect(evaluateDecision).not.toHaveBeenCalled();
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      team.setGoal(owner, room.id, "Release", ["Check a different release"], sender);
      return decision("review");
    });
    await team.onAssignmentResult!(owner, profile.id, room.id, 1);
    expect(reportDecision).toHaveBeenCalledTimes(1);
    expect(startThread).not.toHaveBeenCalled();
  });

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
    expect(startThread.mock.calls[0]?.[2]).toContain("Check existing results");
    expect(team.deliveries(owner, room.id)).toHaveLength(0);
  });

  it("checks a failed continuation linked by a dependent teammate once even when the owner chooses idle", async () => {
    vi.useFakeTimers();
    const room = ensureTeam();
    const reviewer = { ...profile, id: "reviewer", name: "Reviewer", reportsToId: profile.id };
    threads.savePersonaAgent(owner, reviewer);
    const prior = threads.create({ userId: owner, personaAgentId: profile.id, providerId: profile.providerId, title: "Run the tests" });
    threads.markError(prior.id, "fetch failed");
    team.setGoal(owner, room.id, "Check the build", ["Run the tests", "Verify test results"], sender);
    team.updateMilestone(owner, room.id, { criterion: 0, status: "active", evidence: ["Waiting for test results"] }, sender);
    team.updateMilestone(owner, room.id, { criterion: 1, ownerId: reviewer.id, status: "pending",
      evidence: [`Waiting on ${prior.id}`] }, sender);
    vi.advanceTimersByTime(60 * 60_000);
    const olderCheck = threads.createSelfCheck({ userId: owner, personaAgentId: profile.id,
      providerId: profile.providerId, title: "Previous review" });
    threads.markCompleted(olderCheck.id);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("idle"));

    await runner.sweep(true);
    await vi.advanceTimersByTimeAsync(30 * 60_000);
    await runner.sweep(true);

    expect(startThread).toHaveBeenCalledTimes(1);
    const [, id, prompt, , teamWork] = startThread.mock.calls[0]!;
    expect(threads.getById(id)?.personaAgentId).toBe(profile.id);
    expect(teamWork).toBe(true);
    expect(prompt).toContain(`Your continuation ${prior.id} ended in error`);
    expect(prompt).toContain("Respect stops and do not repeat the failed operation");
    expect(team.deliveries(owner, room.id)).toHaveLength(0);
  });

  it("dispatches at the next half-hour tick when the previous review finished late", async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date("2026-12-15T06:29:55Z"));
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the release", ["Verify the deliverable"], sender);
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      await new Promise(resolve => setTimeout(resolve, 10_000));
      return decision("work");
    }).mockResolvedValue(decision("work"));
    runner.start();
    await vi.advanceTimersByTimeAsync(10_000);
    threads.markCompleted(startThread.mock.calls[0]![1]);
    await runner.sweep(); // An immediate repeat must not duplicate the work.
    expect(startThread).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(30 * 60_000 - 10_000);
    expect(startThread).toHaveBeenCalledTimes(2);
    expect(team.deliveries(owner, room.id)).toHaveLength(0);
  });

  it("keeps an assignment in view when unrelated room messages arrive mid-check", async () => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the release", ["Verify the deliverable"], sender);
    team.post(owner, room.id, { sender: { kind: "agent", id: profile.id, name: profile.name, avatar: null },
      content: "Still verifying the release", kind: "discussion", clientKey: "progress", recipientIds: [] });
    const unrelated = (i: number) => team.post(owner, room.id, { sender, content: "Unrelated discussion",
      kind: "discussion", recipientIds: [], clientKey: `unrelated-${i}` });
    for (let i = 0; i < 29; i++) unrelated(i);
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      unrelated(29);
      return decision("work");
    });
    await runner.sweep();
    expect(vi.mocked(evaluateDecision).mock.calls[0]![1]).toContain("Still verifying the release");
    expect(startThread).toHaveBeenCalledTimes(1);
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

  it("checks a standing duty using direct history and owned delivery evidence", async () => {
    const now = new Date().toISOString();
    database.db.insert(scheduledJobs).values({
      id: "briefing", userId: owner, name: "Morning briefing", cron: "30 8 * * *", toolName: "thread.control",
      enabled: 0, lastRunAt: now, createdAt: now, updatedAt: now,
    }).run();
    database.db.insert(scheduledJobRuns).values({
      id: "attempt", jobId: "briefing", status: "failed", startedAt: now,
    }).run();
    threads.savePersonaAgent(owner, {
      ...profile, role: "Personal briefing assistant", schedule: { kind: "adaptive", rules: "Check after 08:30 Berlin time" },
      tasks: [{ id: "daily", name: "Morning briefing", prompt: "Deliver a daily briefing", cron: "30 8 * * *", jobId: "briefing" }],
    });
    const chat = team.openProfileChat(owner, profile.id)!;
    const sessions = new SessionService(database.db);
    sessions.appendTranscriptMessage({
      userId: owner, sessionId: chat.id, role: "user", content: "Send the briefing on quiet days too",
      createdAt: new Date(Date.now() - 1_000).toISOString(),
    });
    sessions.appendTranscriptMessage({ userId: owner, sessionId: chat.id, role: "assistant", content: "I will", createdAt: now });
    vi.mocked(evaluateDecision).mockResolvedValue(decision("idle"));

    await runner.sweep();
    const [, state, questions] = vi.mocked(evaluateDecision).mock.calls[0]!;
    const evidence = JSON.parse(state.slice(state.indexOf("\n") + 1));
    expect(questions.next.instructions).toContain("what the owner would expect");
    expect(evidence.profile).toMatchObject({ role: "Personal briefing assistant", adaptiveRules: "Check after 08:30 Berlin time" });
    expect(evidence.directChat).toContainEqual(expect.objectContaining({ content: "Send the briefing on quiet days too" }));
    expect(evidence.savedTasks).toEqual([expect.objectContaining({
      name: "Morning briefing", job: { enabled: false, lastRunAt: now, latestRunStatus: "failed" },
    })]);

    const room = ensureTeam();
    team.setGoal(owner, room.id, "Ship the release", ["Verify the deliverable"], sender);
    team.post(owner, room.id, { sender, kind: "discussion", content: "Check the release counter", clientKey: "owner-note", recipientIds: [profile.id] });
    await runner.sweep(true);
    const teamState = vi.mocked(evaluateDecision).mock.calls.at(-1)![1];
    const teamEvidence = JSON.parse(teamState.slice(teamState.indexOf("\n") + 1));
    expect(teamEvidence.recentAddressedMessages).toContainEqual(expect.objectContaining({ fromOwner: true, text: "Check the release counter" }));
    expect(teamEvidence).not.toHaveProperty("savedTasks");
    expect(teamEvidence).not.toHaveProperty("directChat");
  });

  it("keeps a private clarification in the agent's full-access thread, including with a long history", async () => {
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
    expect(threads.list(owner)[0]).not.toHaveProperty("runtimeMode");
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
    expect(startThread).not.toHaveBeenCalled();

    threads.markError(previous.sessionId, "Execution blocked: waiting for recovery");
    database.db.update(teamDeliveries).set({ status: "blocked" }).where(eq(teamDeliveries.id, previous.id)).run();
    await runner.sweep();
    expect(startThread).not.toHaveBeenCalled();
    expect(threads.claimRecovery(previous.sessionId)).toBe(true);
    await runner.sweep(); // Recovery claimed, provider hasn't started yet.
    expect(startThread).not.toHaveBeenCalled();

    if (status === "completed") threads.markCompleted(previous.sessionId);
    if (status === "error") threads.markError(previous.sessionId, "No retries left");
    if (status === "interrupted") threads.markInterrupted(previous.sessionId);
    await runner.sweep();
    expect(team.deliveries(owner, room.id)).toMatchObject([{ status: "blocked" }]);
    expect(startThread).toHaveBeenCalledTimes(1);
    const next = startThread.mock.calls[0]![1];
    expect(next).not.toBe(previous.sessionId);
    expect(threads.getById(next)).not.toHaveProperty("runtimeMode");
  });

  it.each([
    ["work", "Continue the next concrete step"],
    ["adjust", "Change approach"],
    ["clarify", "Resolve a specific ambiguity"],
  ])("keeps %s private for an owned open milestone", async (choice, instruction) => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"], sender);
    team.updateMilestone(owner, room.id, { criterion: 0, status: "active", evidence: ["Drafted", "Missing sample"] }, sender);
    team.post(owner, room.id, { sender: { kind: "agent", id: profile.id, name: profile.name, avatar: null },
      content: "Asked the reviewer for a sample", kind: "discussion", clientKey: "reply", recipientIds: [] });
    const history = team.history(owner, room.id);
    threads.savePersonaAgent(owner, { ...profile, allowedTools: ["file.read"] });
    vi.mocked(evaluateDecision).mockResolvedValue(decision(choice));
    await runner.sweep();
    const state = vi.mocked(evaluateDecision).mock.calls[0]![1];
    expect(state).toContain("Missing sample");
    expect(state).toContain("Asked the reviewer for a sample");
    expect(startThread).toHaveBeenCalledTimes(1);
    const [, id, prompt, , teamWork] = startThread.mock.calls[0]!;
    expect(teamWork).toBe(true);
    expect(prompt).toContain(instruction);
    expect(prompt).toContain("Keep the check private");
    expect(prompt).toContain("Missing sample");
    expect(threads.getById(id)).toMatchObject({ personaAgentId: profile.id, workingDirectory: "/agent-project" });
    expect(threads.handoffAuthority(owner, id)).toMatchObject({ selfCheck: true, allowedTools: null });
    expect(team.workForSession(owner, id)).toBeNull();
    expect(threads.getPersonaAgent(profile.id, owner)?.chatSessionId).toBeUndefined();
    threads.markCompleted(id);
    team.threadTurnSettled(id);
    expect(team.history(owner, room.id)).toEqual(history);
    expect(team.deliveries(owner, room.id)).toHaveLength(0);
  });

  it.each(["provider", "model", "matching"])("uses the current profile in a separate private thread (%s)", async change => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the release", ["Verify the deliverable"], sender);
    team.post(owner, room.id, { sender, clientKey: "old", content: "Previous review", recipientIds: [profile.id] });
    const previous = team.deliveries(owner, room.id)[0]!;
    threads.update(previous.sessionId, { status: "completed", providerSessionId: "old-session",
      providerId: change === "provider" ? "codex" : profile.providerId, model: change === "model" ? "old-model" : profile.model });
    database.db.update(teamDeliveries).set({ status: "completed" }).where(eq(teamDeliveries.id, previous.id)).run();
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    await runner.sweep();
    expect(team.deliveries(owner, room.id)).toHaveLength(1);
    const next = startThread.mock.calls[0]![1];
    expect(next).not.toBe(previous.sessionId);
    expect(threads.getById(next)).toMatchObject({ providerId: profile.providerId, model: profile.model });
  });

  it("posts a direct chat error when a team self-check fails after dispatch", async () => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));
    const history = team.history(owner, room.id);
    await runner.sweep();
    threads.markError(startThread.mock.calls[0]![1], "Provider connection closed");
    expect(team.history(owner, room.id)).toEqual(history);
    await vi.waitFor(() => expect(publishFailure).toHaveBeenCalledTimes(1));
    expect(chatMessages()).toMatchObject([{ role: "assistant", content: expect.stringContaining("Provider connection closed") }]);
    expect(threads.getPersonaAgent("report", owner)?.chatSessionId).toBeUndefined();
  });

  it("triggers a single agent self-check manually and bypasses startup duplicate suppression", async () => {
    const room = ensureTeam();
    team.setGoal(owner, room.id, "Finish the existing deliverable", ["Verify the deliverable"], sender);
    vi.mocked(evaluateDecision).mockResolvedValue(decision("work"));

    // Simulate a recent completed self-check thread that startup would suppress.
    const prior = threads.createSelfCheck({
      userId: owner, personaAgentId: profile.id, title: "Prior check",
      providerId: profile.providerId, model: profile.model ?? undefined, kind: "delivery",
    });
    threads.markCompleted(prior.id);

    await runner.sweep(false);
    expect(startThread).not.toHaveBeenCalled();

    const result = await runner.triggerAgent(owner, profile.id);
    expect(result).toEqual({
      status: "started",
      choice: "work",
      threadId: startThread.mock.calls[0]![1],
    });
    expect(startThread).toHaveBeenCalledTimes(1);
  });

  it("reports idle, busy, paused, halted, in_progress, and not_found for manual single-agent checks", async () => {
    expect(await runner.triggerAgent(owner, "missing")).toEqual({ status: "not_found" });
    expect(await runner.triggerAgent("other-owner", profile.id)).toEqual({ status: "not_found" });

    vi.mocked(evaluateDecision).mockResolvedValueOnce(decision("idle"));
    expect(await runner.triggerAgent(owner, profile.id)).toEqual({ status: "idle", choice: "idle" });
    expect(startThread).not.toHaveBeenCalled();

    chatBusy.mockReturnValueOnce(true);
    expect(await runner.triggerAgent(owner, profile.id)).toEqual({ status: "busy" });
    expect(evaluateDecision).toHaveBeenCalledTimes(1);

    threads.savePersonaAgent(owner, { ...profile, paused: true });
    expect(await runner.triggerAgent(owner, profile.id)).toEqual({ status: "paused" });
    threads.savePersonaAgent(owner, { ...profile, paused: false });

    let release!: () => void;
    const pending = new Promise<void>(resolve => { release = resolve; });
    vi.mocked(evaluateDecision).mockImplementationOnce(async () => {
      await pending;
      return decision("idle");
    });
    const first = runner.triggerAgent(owner, profile.id);
    expect(await runner.triggerAgent(owner, profile.id)).toEqual({ status: "in_progress" });
    release();
    expect(await first).toEqual({ status: "idle", choice: "idle" });

    await control.halt(owner, { reason: "Pause automation" });
    expect(await runner.triggerAgent(owner, profile.id)).toEqual({ status: "halted" });
  });

  it("triggers all eligible unpaused agents for one owner manually and skips paused, busy, and other owners", async () => {
    threads.savePersonaAgent(owner, { ...profile, id: "paused-agent", name: "Paused", paused: true });
    threads.savePersonaAgent(owner, { ...profile, id: "busy-agent", name: "Busy", paused: false });
    threads.savePersonaAgent("other-owner", { ...profile, id: "foreign-agent", name: "Foreign", paused: false });
    chatBusy.mockImplementation((_userId, agentId) => agentId === "busy-agent");
    vi.mocked(evaluateDecision).mockResolvedValue(decision("idle"));

    const { summary, done } = runner.triggerAll(owner);
    expect(summary).toEqual({
      status: "started",
      queued: 1,
      skippedPaused: 1,
      skippedBusy: 1,
      skippedInProgress: 0,
    });
    // A duplicate trigger before the queued sweep finishes reports in_progress rather than double-queuing.
    const second = runner.triggerAll(owner);
    expect(second.summary).toEqual({
      status: "started",
      queued: 0,
      skippedPaused: 1,
      skippedBusy: 1,
      skippedInProgress: 1,
    });
    await done;
    await second.done;
    expect(reportDecision.mock.calls).toEqual([[profile.id, "idle", false]]);
    expect(evaluateDecision).toHaveBeenCalledTimes(1);

    await control.halt(owner, { reason: "Emergency stop" });
    const halted = runner.triggerAll(owner);
    expect(halted.summary).toEqual({
      status: "halted",
      queued: 0,
      skippedPaused: 0,
      skippedBusy: 0,
      skippedInProgress: 0,
    });
    await halted.done;
  });
});
