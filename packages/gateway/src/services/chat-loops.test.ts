import { mkdtempSync, symlinkSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { SessionService } from "./sessions.js";
import { ChatLoopService, chatLoopInstructions } from "./chat-loops.js";
import * as systemOne from "./system-one.js";
import { backgroundCommandMonitor } from "./background-command-monitor.js";
import { sessionWaits } from "./session-waits.js";
import { createLoopTools } from "../tools/loop-tools.js";

const review = { steering: "review" as const };

describe("persistent chat goal loops", () => {
  let sessions: SessionService;
  let loops: ChatLoopService;
  let sessionId: string;
  let close: () => void;
  beforeEach(async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ name: "Goal", metadata: { chat: { model: "saved" } } }).id;
    loops = new ChatLoopService(sessions);
  });
  afterEach(() => { sessionWaits.clearForTests(); vi.restoreAllMocks(); close(); });

  it("saves new progress reports and applies corrections to the original entry", () => {
    const goal = loops.goal(sessionId, "Finish", ["Verify the checks"]);
    const first = loops.check(sessionId, {
      revision: goal.revision, outcome: "continue", nextMessage: "Check the build", summary: "Batch one started", progressId: "batch-one",
    });
    const second = loops.check(sessionId, {
      revision: first.revision, outcome: "continue", nextMessage: "Check the build", summary: "Batch two started",
    });
    loops.check(sessionId, {
      revision: second.revision, outcome: "continue", nextMessage: "Check the build", summary: "Batch one passed", progressId: "batch-one",
    });
    expect(loops.get(sessionId)).toMatchObject({
      completedMilestones: 0,
      progressUpdates: [{ summary: "Batch two started" }, { summary: "Batch one passed" }],
    });
  });

  it("restores a file source, rejects stale revisions and ignores symlinks", () => {
    const root = mkdtempSync(`${tmpdir()}/progress-`);
    const id = sessions.create({ name: "File", projectPath: root }).id;
    const source = { type: "file" as const, path: "work.json" };
    try {
      const goal = loops.goal(id, "Work", ["verified"]);
      expect(() => loops.setProgress(id, undefined, goal.revision, { ...source, path: "../work.json" }, root)).toThrow();
      const tracked = loops.setProgress(id, undefined, goal.revision, source, root);
      expect(tracked.progressSnapshot?.status).toBe("error");
      expect(() => loops.setProgress(id, undefined, goal.revision, null, root)).toThrow();
      loops.progress.close();
      writeFileSync(`${root}/work.json`, JSON.stringify({completed: 3, total: 4, unit: "tests"}));
      loops = new ChatLoopService(sessions);
      loops.restoreProgress();
      expect(loops.get(id)?.measurement?.completed).toBe(3);
      symlinkSync(`${root}/work.json`, `${root}/link.json`);
      const linked = loops.setProgress(id, undefined, tracked.revision, { ...source, path: "link.json" }, root);
      expect(linked.progressSnapshot?.status).toBe("error");
      expect(linked.measurement).toBeUndefined();
      expect(loops.setProgress(id, undefined, linked.revision, null, root).progressSnapshot).toBeUndefined();
    } finally {
      loops.progress.close();
      rmSync(root, {recursive:true});
    }
  });

  it("observes only the configured ledger and recovers without advancing the loop", async () => {
    const root = mkdtempSync(`${tmpdir()}/ledger-`);
    const id = sessions.create({ name: "Ledger", projectPath: root }).id;
    const write = (raw: string) => writeFileSync(`${root}/data.json`, raw);
    const read = () => loops.get(id)!;
    try {
      loops.goal(sessionId, "Manual", ["done"]);
      write('{"rows":[{"status":"todo"}]}');
      const initial = loops.goal(id, "Track", ["done"], undefined, [], undefined, {workspaceRoot: root,
        progressSource: { type: "json", path: "data.json", collection: "rows", completedWhen: {status:"done"}, unit:"rows" }});
      expect(initial.measurement?.completed).toBe(0);
      const report = () => loops.check(id, {revision: read().revision, outcome: "continue", summary: "Same report", nextMessage: "Inspect"});
      expect(report().stalledChecks).toBe(1);
      const ended = loops.finishTurn(id)!;
      write('{');
      await vi.waitFor(() => expect(read().progressSnapshot?.status).toBe("stale"), {timeout: 2500});
      expect(read().measurement).toEqual(initial.measurement);
      write('{"rows":[{"status":"done"}]}');
      await vi.waitFor(() => expect(read().measurement?.completed).toBe(1), {timeout: 2500});
      expect(read()).toMatchObject({revision:ended.revision,status:"running",stalledChecks:1});
      expect(report().stalledChecks).toBe(0);
      expect(loops.get(sessionId)?.measurement).toBeUndefined();
    } finally {
      if (read()) loops.setProgress(id, undefined, read().revision, null, root);
      rmSync(root, {recursive:true});
    }
  }, 8000);

  it("initializes milestone defaults for new and saved goals and persists checkpoint progress", () => {
    const criteria = ["First check passes", "Second check passes"];
    const { milestones, completedMilestones, ...legacy } = loops.goal(sessionId, "Fix", criteria);
    expect(milestones).toEqual(criteria);
    expect(completedMilestones).toBe(0);
    sessions.update(sessionId, { metadata: { loop: legacy } });
    expect(loops.get(sessionId)?.milestones).toEqual(criteria);

    const checkpoint = { revision: legacy.revision, outcome: "continue" as const, summary: "First passed", nextMessage: "Run second check" };
    expect(() => loops.check(sessionId, { ...checkpoint, completedMilestones: 2 })).toThrow(/requires outcome=complete/);
    const saved = loops.check(sessionId, { ...checkpoint, completedMilestones: 1 });
    expect(new ChatLoopService(sessions).get(sessionId)).toMatchObject({ milestones: criteria, completedMilestones: 1 });
    const updated = loops.check(sessionId, { ...checkpoint, revision: saved.revision });
    expect(updated.completedMilestones).toBe(1);
    expect(loops.check(sessionId, { revision: updated.revision, outcome: "complete", summary: "Verified", evidence: ["First result", "Second result"] }).completedMilestones).toBe(2);
    expect(loops.goal(sessionId, "Next goal", criteria, undefined, [], ["Custom checkpoint"]))
      .toMatchObject({ milestones: ["Custom checkpoint"], completedMilestones: 0 });
  });

  it("checks cited execution status within the chat before accepting completion", async () => {
    const inspect = vi.spyOn(backgroundCommandMonitor, "inspectExecution");
    const goal = loops.goal(sessionId, "Repair", ["Tests pass"]);
    const input = { revision: goal.revision, outcome: "complete" as const, summary: "Tests pass",
      evidence: ["Test execution passed"], executionRefs: [{ criterion: 0, terminalId: "terminal", executionId: "run" }] };
    inspect.mockReturnValueOnce(null);
    await expect(loops.checkMonitored(sessionId, input)).rejects.toThrow("unavailable or belongs to another chat");
    expect(inspect).toHaveBeenCalledWith(sessionId, "terminal", "run");
    inspect.mockReturnValueOnce({ terminalId: "terminal", executionId: "run", status: "failed", exitCode: 101, output: "compile failed", durationMs: 1 });
    await expect(loops.checkMonitored(sessionId, input)).rejects.toThrow("failed");
    expect(loops.get(sessionId)?.status).toBe("running");
    inspect.mockReturnValueOnce({ terminalId: "terminal", executionId: "run", status: "completed", exitCode: 0, output: "ok", durationMs: 1 });
    const result = await loops.checkMonitored(sessionId, input);
    expect(result.executionEvidence).toEqual([{ criterion: 0, terminalId: "terminal", executionId: "run", status: "completed", exitCode: 0 }]);
    expect(result.status).toBe("completed");
  });

  it("persists the measured turn duration", () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    loops.finishTurn(sessionId, undefined, false, 1250.4);
    expect(new ChatLoopService(sessions).get(sessionId)?.lastTurnDurationMs).toBe(1250);
  });

  it("rejects waiting without a real blocking Q&A in the same chat", async () => {
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    const input = { revision: goal.revision, outcome: "waiting" as const, summary: "Can I stop?" };
    expect(() => loops.check(sessionId, input)).toThrow("pending user.ask");
    sessionWaits.raise({ key: "other", kind: "question", sessionId: "another-chat" });
    sessionWaits.raise({ key: "consent", kind: "consent", sessionId });
    sessionWaits.raise({ key: "nonblocking", kind: "question", sessionId, blocking: false });
    await expect(loops.checkMonitored(sessionId, input)).rejects.toThrow("pending user.ask");
    expect(loops.finishTurn(sessionId)?.status).toBe("running");
  });

  it("waits for actual Q&A even when the model omits its checkpoint", () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    sessionWaits.raise({ key: "question:real", kind: "question", sessionId });
    expect(loops.finishTurn(sessionId)?.status).toBe("waiting");
    sessionWaits.clear("question:real");
    expect(loops.resumeAfterAnswer(sessionId, "real")?.status).toBe("running");
  });

  it("continues beyond 50 turns and respects questions", () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    for (let i = 0; i < 55; i++) expect(loops.finishTurn(sessionId)?.status).toBe("running");
    sessionWaits.raise({ key: "question:last", kind: "question", sessionId });
    expect(loops.finishTurn(sessionId)?.status).toBe("waiting");
    sessionWaits.clear("question:last");
    expect(loops.resumeAfterAnswer(sessionId)?.status).toBe("running");
  });

  it("reviews unchecked turns and schedules a bounded automatic wait", async () => {
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue({ model: "test", answers: { continuation: { type: "choice", choice: "wait", confidence: 0.9 } } });
    loops.goal(sessionId, "Fix", ["Pass"], undefined, [], undefined, review);
    const ended = loops.finishTurn(sessionId, undefined, false, 10, "Waiting for compilation")!;
    const reviewed = await loops.reviewContinuation(sessionId, ended.revision, { SYSTEM_ONE_API_KEY: "secret-key" });
    expect(reviewed?.continuation).toMatchObject({ iteration: 1, decision: "wait" });
    expect(reviewed!.continuation!.waitUntil).toBeGreaterThan(Date.now());
    expect(reviewed?.nextMessage).toContain("brief wait");
    await loops.reviewContinuation(sessionId, reviewed!.revision, { SYSTEM_ONE_API_KEY: "secret-key" });
    expect(evaluate).toHaveBeenCalledTimes(1);
  });

  it("redacts review input and falls back if System One fails", async () => {
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockRejectedValue(new Error("unavailable"));
    loops.goal(sessionId, "Fix", ["Pass"], undefined, [], undefined, review);
    const ended = loops.finishTurn(sessionId, undefined, false, 10, "Bearer abc123 and secret-key")!;
    const reviewed = await loops.reviewContinuation(sessionId, ended.revision, { SYSTEM_ONE_API_KEY: "secret-key" });
    const state = evaluate.mock.calls[0]![1];
    expect(state).not.toContain("abc123");
    expect(state).not.toContain("secret-key");
    expect(reviewed?.continuation?.decision).toBe("fallback");
    expect(new ChatLoopService(sessions).get(sessionId)?.continuation).toEqual(reviewed?.continuation);
    expect(reviewed?.status).toBe("running");
  });

  it("does not override a pause while the reviewer is running", async () => {
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    let resolve!: (value: any) => void;
    vi.spyOn(systemOne, "evaluateDecision").mockReturnValue(new Promise(r => { resolve = r; }));
    loops.goal(sessionId, "Fix", ["Pass"], undefined, [], undefined, review);
    const ended = loops.finishTurn(sessionId)!;
    const pending = loops.reviewContinuation(sessionId, ended.revision, {});
    loops.control(sessionId, "pause");
    resolve({ model: "test", answers: { continuation: { type: "choice", choice: "follow", confidence: 1 } } });
    expect((await pending)?.status).toBe("paused");
  });

  it("requires execution references for designated criteria", async () => {
    const goal = loops.goal(sessionId, "Repair", ["Tests pass"], undefined, [0]);
    await expect(loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["Tests passed"] })).rejects.toThrow("requires a tracked execution");
    expect(loops.get(sessionId)?.status).toBe("running");
    expect(() => loops.goal(sessionId, "Repair", ["Tests pass"], undefined, [1])).toThrow("Invalid execution criteria");
  });

  it("rejects malformed execution references", async () => {
    const goal = loops.goal(sessionId, "Repair", ["Tests pass"]);
    await expect(loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "continue", summary: "Trying",
      nextMessage: "Check", executionRefs: [{ criterion: 1, terminalId: "t", executionId: "e" }] })).rejects.toThrow("Invalid execution reference");
  });

  it("persists checkpoints, uses the next self-message once and keeps unrelated metadata", () => {
    const wake = vi.fn();
    loops.onWake = wake;
    const goal = loops.goal(sessionId, "Fix the issue", ["Regression test passes"], undefined, [], undefined, review);
    loops.check(sessionId, { revision: goal.revision, outcome: "continue", summary: "Reproduced", nextMessage: "Implement the fix and rerun the test" });
    expect(loops.finishTurn(sessionId)).toMatchObject({ status: "running", iteration: 1, nextMessage: "Implement the fix and rerun the test" });
    const restarted = new ChatLoopService(sessions);
    expect(restarted.running()).toHaveLength(1);
    expect(restarted.get(sessionId)).toMatchObject({ goal: "Fix the issue", iteration: 1, summary: "Reproduced" });
    expect(JSON.parse(sessions.getById(sessionId)!.metadata!).chat.model).toBe("saved");
    expect(restarted.finishTurn(sessionId)?.nextMessage).toContain("Verify completed work before repeating actions");
    expect(wake).toHaveBeenCalledWith(sessionId);
  });

  it("rejects empty goals and false completion without verification for every criterion", () => {
    expect(() => loops.goal(sessionId, " ", ["Pass"])).toThrow();
    const goal = loops.goal(sessionId, "Fix", ["Regression passes", "Build passes"]);
    expect(() => loops.check(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["Regression passes"] })).toThrow(/per acceptance criterion/);
    expect(loops.get(sessionId)?.status).toBe("running");
    expect(loops.check(sessionId, { revision: goal.revision, outcome: "complete", summary: "Verified", evidence: ["Test command exit 0", "Build command exit 0"] }).status).toBe("completed");
    expect(loops.running()).toHaveLength(0);
    expect(loops.get(sessionId)?.nextMessage).toBe("");
  });

  it("pause, replacement and resume invalidate stale agent checks", () => {
    const first = loops.goal(sessionId, "First", ["Pass"]);
    loops.control(sessionId, "pause");
    expect(loops.finishTurn(sessionId)?.status).toBe("paused");
    loops.control(sessionId, "resume");
    expect(() => loops.check(sessionId, { revision: first.revision, outcome: "complete", summary: "Stale", evidence: ["old"] })).toThrow(/changed/);
    const next = loops.goal(sessionId, "Second", ["New evidence"]);
    expect(next.id).not.toBe(first.id);
    // Replacing a goal also needs a fresh revision, even at the same iteration.
    expect(() => loops.check(sessionId, { revision: first.revision, outcome: "complete", summary: "Stale", evidence: ["old"] })).toThrow(/changed/);
  });

  it("persists a stopped goal without resuming or scheduling another turn", () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    loops.finishTurn(sessionId, "Provider failed");
    const stopped = loops.control(sessionId, "stop");
    expect(stopped).toMatchObject({ status: "stopped", goal: "Fix", nextMessage: expect.stringContaining("current state first") });
    const restarted = new ChatLoopService(sessions);
    expect(restarted.running()).toHaveLength(0);
    expect(restarted.control(sessionId, "stop")).toEqual(stopped);
    expect(() => restarted.control(sessionId, "resume")).toThrow(/Choose a loop from history/);
    expect(restarted.finishTurn(sessionId, undefined, true)).toEqual(stopped);
    expect(chatLoopInstructions(restarted.get(sessionId))).toContain("explicitly asks");
  });

  it("restores an earlier loop with its checkpoint and a fresh revision", () => {
    const first = loops.goal(sessionId, "Fix", ["Pass", "Verify"]);
    loops.check(sessionId, { revision: first.revision, outcome: "continue", summary: "Found the cause", nextMessage: "Run the check", completedMilestones: 1 });
    const stopped = loops.control(sessionId, "stop");
    const second = loops.goal(sessionId, "Another goal", ["Pass again"]);
    const restarted = new ChatLoopService(sessions);
    expect(restarted.history(sessionId)).toEqual([stopped]);
    expect(() => restarted.control(sessionId, "resume", undefined, first.id)).toThrow(/Pause or exit/);
    expect(() => restarted.control(sessionId, "stop", undefined, first.id)).toThrow(/Loop changed/);
    restarted.control(sessionId, "pause");
    const resumed = restarted.control(sessionId, "resume", undefined, first.id);
    expect(resumed).toMatchObject({ id: first.id, status: "running", summary: "Found the cause", nextMessage: "Run the check", completedMilestones: 1 });
    expect(resumed.revision).toBeGreaterThan(second.revision);
    expect(restarted.history(sessionId).map(loop => loop.id)).toEqual([second.id]);
  });

  it("lets the chat agent find and resume a saved loop by ID", async () => {
    const userId = "owner";
    const chat = sessions.create({ userId, name: "Loop history" });
    const saved = loops.goal(chat.id, "Fix", ["Pass"], userId);
    loops.control(chat.id, "stop", userId);
    loops.goal(chat.id, "New goal", ["Verify"], userId);
    loops.control(chat.id, "pause", userId);
    const context = { sessionId: chat.id, userId, actionId: "test", projectRoot: ".", requestedBy: "test" };
    const tools = createLoopTools(loops);
    const status = await tools.find(tool => tool.name === "loop.status")!.execute({}, context);
    expect(status.message).toContain(`${saved.id} · stopped · Fix`);
    const resume = tools.find(tool => tool.name === "loop.resume")!;
    expect(await resume.execute({ loopId: saved.id }, context)).toMatchObject({ ok: true, data: { id: saved.id, status: "running" } });
  });

  it("pauses on cancellation and errors and preserves an explicit waiting checkpoint", () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    expect(loops.finishTurn(sessionId, undefined, true)?.status).toBe("paused");
    loops.control(sessionId, "resume");
    expect(loops.finishTurn(sessionId, "Provider failed")?.status).toBe("error");
    const goal = loops.control(sessionId, "resume");
    sessionWaits.raise({ key: "question:test", kind: "question", sessionId });
    loops.check(sessionId, { revision: goal.revision, outcome: "waiting", summary: "Which target is authorized?" });
    expect(loops.finishTurn(sessionId)?.status).toBe("waiting");
    expect(chatLoopInstructions(loops.get(sessionId))).toContain("Loop status: waiting");
  });

  it.each(["off", "review"] as const)("limits terminal waits to dependent work (%s)", (steering) => {
    const goal = loops.goal(sessionId, "Verify build and compare fixtures", ["Build passes", "Fixtures match"],
      undefined, [], undefined, { steering });
    const instructions = chatLoopInstructions(goal)!;
    expect(instructions).toContain("yieldTimeMs");
    expect(instructions).toContain("keep the command's inputs stable");
    expect(instructions).toContain("omit waitForExecution");
    expect(instructions).toContain("explain the dependency in summary");
    expect(instructions).toContain("waitForExecution set to its terminalId and executionId");
    expect(chatLoopInstructions(loops.control(sessionId, "pause"))).not.toContain("waitForExecution");
  });

  it("keeps stopped goals visible without granting permission to resume", () => {
    expect(chatLoopInstructions(null)).toBeUndefined();
    loops.goal(sessionId, "Finish migration", ["All components verified"]);
    loops.finishTurn(sessionId, "Workspace is out of credits");
    const instructions = chatLoopInstructions(loops.get(sessionId))!;
    expect(instructions).toContain("Loop status: error");
    expect(instructions).toContain("Workspace is out of credits");
    expect(instructions).toContain("All components verified");
    expect(instructions).toContain("loop.resume before working on it");
    expect(instructions).toContain("Background notifications and unrelated messages do not authorize resumption");
    expect(loops.running()).toHaveLength(0);
    loops.control(sessionId, "pause");
    expect(chatLoopInstructions(loops.get(sessionId))).toContain("Loop status: paused");
    const resumed = loops.control(sessionId, "resume");
    expect(chatLoopInstructions(resumed)).toContain("Before ending each turn");
    expect(chatLoopInstructions(resumed)).toContain("even in the middle of a turn");
    loops.check(sessionId, { revision: resumed.revision, outcome: "complete", summary: "Verified", evidence: ["All checks passed"] });
    expect(loops.get(sessionId)?.status).toBe("completed");
    expect(chatLoopInstructions(loops.get(sessionId))).toContain("automatic continuation is inactive");
  });

  it("collects submitted structured answers before continuing and preserves explicit pauses", () => {
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    sessionWaits.raise({ key: "question:test", kind: "question", sessionId });
    loops.check(sessionId, { revision: goal.revision, outcome: "waiting", summary: "Which target?" });
    expect(loops.resumeAfterAnswer(sessionId, "question-1")).toMatchObject({ status: "running", checkedIteration: -1 });
    expect(loops.get(sessionId)?.nextMessage).toContain('requestId="question-1"');
    loops.control(sessionId, "pause");
    expect(loops.resumeAfterAnswer(sessionId, "question-2")?.status).toBe("paused");
  });

  it("does not copy autorun into question branches", () => {
    const user = sessions.create({ userId: "fork-owner", name: "Original" });
    loops.goal(user.id, "Fix", ["Pass"], "fork-owner");
    const branch = sessions.fork(user.id, { userId: "fork-owner" })!;
    expect(loops.get(branch.id)).toBeNull();
    expect(loops.get(user.id)?.status).toBe("running");
  });

  it("lets the chat agent pause only the current running revision", async () => {
    const userId = "owner";
    const chat = sessions.create({ userId, name: "Agent pause" });
    const goal = loops.goal(chat.id, "Fix", ["Pass"], userId);
    const pause = createLoopTools(loops).find(tool => tool.name === "loop.pause")!;
    const context = { sessionId: chat.id, userId, actionId: "test", projectRoot: ".", requestedBy: "test" };
    const stale = await pause.execute({ revision: goal.revision - 1 }, context);
    expect(stale.ok).toBe(false);
    expect(stale.message).toContain("Read loop.status before pausing");
    expect(loops.get(chat.id)?.status).toBe("running");
    expect(await pause.execute({ revision: goal.revision }, context)).toMatchObject({ ok: true, data: { status: "paused" } });
    expect(loops.running()).toHaveLength(0);
    expect((await pause.execute({ revision: loops.get(chat.id)!.revision }, context)).ok).toBe(false);
    expect(loops.control(chat.id, "resume", userId).status).toBe("running");
  });

  it("tools reject unauthenticated and worker contexts", async () => {
    const goal = createLoopTools(loops).find(tool => tool.name === "loop.goal")!;
    const context = { sessionId, actionId: "test", projectRoot: ".", requestedBy: "test" };
    expect((await goal.execute({ goal: "Fix", criteria: ["Pass"] }, context)).ok).toBe(false);
    expect((await goal.execute({ goal: "Fix", criteria: ["Pass"] }, { ...context, userId: "owner", threadId: "different-thread" })).ok).toBe(false);
    expect(loops.get(sessionId)).toBeNull();
  });
  const keys = { SYSTEM_ONE_API_KEY: "test-key" };
  function verdict(passed = true, progress = true) {
    return { model: "monitor-test", answers: {
      progress: { type: "choice" as const, choice: progress ? "progress" : "stalled", confidence: 0.95 },
      criterion_0: { type: "choice" as const, choice: passed ? "passed" : "unverified", confidence: 0.95 },
    } };
  }

  it("reports the reason for each rejected criterion", async () => {
    vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue({ model: "test", answers: {
      progress: { type: "choice", choice: "progress", confidence: 0.95 },
      criterion_0: { type: "choice", choice: "mismatch", confidence: 0.95 },
      criterion_1: { type: "choice", choice: "passed", confidence: 0.5 },
    } });
    const goal = loops.goal(sessionId, "Fix", ["First", "Second"]);
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Checked", evidence: ["Evidence one", "Evidence two"] }, undefined, keys);
    expect(result.completedMilestones).toBe(0);
    expect(result.monitor?.reason).toContain("Criterion 1: Evidence does not demonstrate this criterion");
    expect(result.monitor?.reason).toContain("Criterion 2: Passing assessment had low confidence");
    expect(result.nextMessage).toContain(result.monitor?.reason);
  });

  it("requires configured System One to accept completion and records its review", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict(false));
    const goal = loops.goal(sessionId, "Fix", ["Regression passes"]);
    const input = { revision: goal.revision, outcome: "complete" as const, summary: "Tested", evidence: ["Regression test exit 0"] };
    const rejected = await loops.checkMonitored(sessionId, input, undefined, keys);
    expect(rejected).toMatchObject({ status: "running", monitor: { status: "rejected", criteriaPassed: [false], reviewedRevision: goal.revision } });
    expect(rejected.nextMessage).toContain("criteria 1");
    evaluate.mockResolvedValue(verdict());
    const completed = await loops.checkMonitored(sessionId, { ...input, revision: rejected.revision }, undefined, keys);
    expect(completed).toMatchObject({ status: "completed", monitor: { status: "accepted", model: "monitor-test" } });
    expect(evaluate.mock.calls[0][1]).toContain("Regression test exit 0");
    expect(evaluate.mock.calls[0][1]).not.toContain("test-key");
  });

  it("rejects uncertain or missing criterion decisions", async () => {
    const result = verdict();
    result.answers.criterion_0.confidence = 0.5;
    vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(result);
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    expect(await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["Test exit 0"] }, undefined, keys))
      .toMatchObject({ status: "running", monitor: { status: "rejected" } });
  });

  it("keeps running on monitor failure without leaking errors or accepting completion", async () => {
    vi.spyOn(systemOne, "evaluateDecision").mockRejectedValue(new Error("private endpoint credentials"));
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["Test exit 0"] }, undefined, keys);
    expect(result).toMatchObject({ status: "running", stalledChecks: 1, monitor: { status: "unavailable" } });
    expect(result.nextMessage).toContain("completion is not confirmed");
    expect(JSON.stringify(result)).not.toContain("private endpoint");
  });

  it("logs the review failure cause server-side and records only the error class", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    vi.spyOn(systemOne, "evaluateDecision").mockRejectedValue(new TypeError("fetch failed: private endpoint"));
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "continue", summary: "Step", nextMessage: "Next" }, undefined, keys);
    expect(warn).toHaveBeenCalledWith(expect.stringContaining(`chat ${sessionId}`), "TypeError: fetch failed: private endpoint");
    expect(result.monitor?.reason).toContain("TypeError");
    expect(JSON.stringify(result)).not.toContain("private endpoint");
  });

  it("does not pause continue checkpoints when System One is unavailable", async () => {
    vi.spyOn(systemOne, "evaluateDecision").mockRejectedValue(new Error("timeout"));
    loops.goal(sessionId, "Fix", ["Pass"]);
    for (let i = 0; i < 5; i++) {
      const goal = loops.get(sessionId)!;
      const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "continue", summary: `Attempt ${i}`, nextMessage: "Keep going" }, undefined, keys);
      expect(result).toMatchObject({ status: "running", stalledChecks: 0, monitor: { status: "unavailable" } });
      loops.finishTurn(sessionId);
    }
  });

  it("keeps running when completion cannot be reviewed repeatedly", async () => {
    vi.spyOn(systemOne, "evaluateDecision").mockRejectedValue(new Error("down"));
    loops.goal(sessionId, "Fix", ["Pass"]);
    for (let i = 0; i < 3; i++) {
      const goal = loops.get(sessionId)!;
      await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: `Done ${i}`, evidence: ["Test exit 0"] }, undefined, keys);
      loops.finishTurn(sessionId);
    }
    expect(loops.get(sessionId)).toMatchObject({ status: "running", stalledChecks: 3 });
  });

  it("does not overwrite pauses or replacement goals during model evaluation", async () => {
    let resolve!: (value: ReturnType<typeof verdict>) => void;
    vi.spyOn(systemOne, "evaluateDecision").mockImplementation(() => new Promise(r => { resolve = r; }));
    for (const action of ["pause", "replace"] as const) {
      const goal = loops.goal(sessionId, "Fix", ["Pass"]);
      const pending = loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["Test exit 0"] }, undefined, keys);
      if (action === "pause") loops.control(sessionId, "pause");
      else loops.goal(sessionId, "Different goal", ["Different check"]);
      resolve(verdict());
      await expect(pending).rejects.toThrow("changed");
      expect(loops.get(sessionId)?.status).toBe(action === "pause" ? "paused" : "running");
      expect(loops.get(sessionId)?.monitor).toBeUndefined();
    }
  });

  it("keeps running after stalled checkpoints and renews budgets only on explicit resume", async () => {
    vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict(false, false));
    loops.goal(sessionId, "Fix", ["Pass"]);
    for (let i = 0; i < 3; i++) {
      const goal = loops.get(sessionId)!;
      await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "continue", summary: `Attempt ${i}`, nextMessage: "Inspect failure" }, undefined, keys);
      loops.finishTurn(sessionId);
    }
    expect(loops.get(sessionId)).toMatchObject({ status: "running", stalledChecks: 3 });
    expect(loops.control(sessionId, "resume")).toMatchObject({ status: "running", stalledChecks: 0, budgetStartIteration: 3 });
  });

  it.each(["off", "review"] as const)("recovers after three stalled turns with steering %s", async steering => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict(false, false));
    loops.goal(sessionId, "Fix", ["Pass"], undefined, [], ["Implement", "Verify"], { steering });
    const report = (summary: string, completedMilestones = 0) => loops.checkMonitored(sessionId, {
      revision: loops.get(sessionId)!.revision, outcome: "continue", summary, completedMilestones, nextMessage: "Retry",
    }, undefined, keys);
    for (let turn = 1; turn <= 4; turn++) {
      expect((await report("Attempt " + turn)).stalledChecks).toBe(turn);
      expect((await report("Retry " + turn)).stalledChecks).toBe(turn);
      const ended = loops.finishTurn(sessionId)!;
      evaluate.mockClear();
      const ready = (await loops.reviewContinuation(sessionId, ended.revision, keys))!;
      if (turn < 3) {
        expect(ready.nextMessage).toBe("Retry");
        continue;
      }
      expect(evaluate).not.toHaveBeenCalled();
      expect(ready.continuation?.decision).toBe("reassess");
      expect(ready.nextMessage).toMatch(/^Cycle recovery.*change approach.*context only: Retry$/);
      expect(await new ChatLoopService(sessions).reviewContinuation(sessionId, ready.revision, keys)).toEqual(ready);
    }
    expect((await report("Retry 4", 1)).stalledChecks).toBe(0);
    const ended = loops.finishTurn(sessionId)!;
    expect((await loops.reviewContinuation(sessionId, ended.revision))?.nextMessage).toBe("Retry");
  });

  it("detects flat comparable counts without review and credits a verified blocker fix", async () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    const report = (turn: number, completed: number) => ({
      revision: loops.get(sessionId)!.revision, outcome: "continue" as const, summary: "Attempt " + turn,
      nextMessage: "Retry", measurement: { workId: "suite", unit: "checks", completed, total: 4 },
    });
    for (let turn = 0; turn <= 3; turn++) {
      expect(loops.check(sessionId, report(turn, 1)).stalledChecks).toBe(turn);
      loops.finishTurn(sessionId);
    }
    expect(loops.check(sessionId, report(3, 2)).stalledChecks).toBe(0);
    loops.finishTurn(sessionId);
    expect(loops.check(sessionId, report(4, 2)).stalledChecks).toBe(1);
    loops.finishTurn(sessionId);
    vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict());
    expect((await loops.checkMonitored(sessionId, report(5, 2), undefined, keys)).stalledChecks).toBe(0);
  });

  it("tracks unchecked turns and continues without System One", () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    for (let i = 0; i < 3; i++) loops.finishTurn(sessionId);
    expect(loops.get(sessionId)).toMatchObject({ status: "running", uncheckedTurns: 3 });
    loops.control(sessionId, "resume");
    for (let i = 0; i < 50; i++) {
      const goal = loops.get(sessionId)!;
      loops.check(sessionId, { revision: goal.revision, outcome: "continue", summary: `Progress ${i}`, nextMessage: "Next" });
      loops.finishTurn(sessionId);
    }
    expect(loops.get(sessionId)).toMatchObject({ status: "running", iteration: 53 });
    expect(loops.get(sessionId)?.summary).toContain("Progress 49");
  });

  it("awaits monitored tool results, preserving unconfigured behavior and waiting checkpoints", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    const user = sessions.create({ userId: "owner", name: "Tool chat" });
    const goal = loops.goal(user.id, "Fix", ["Pass"], "owner");
    const tool = createLoopTools(loops).find(t => t.name === "loop.check")!;
    const result = await tool.execute({ revision: goal.revision, outcome: "complete", summary: "Tested", evidence: ["exit 0"] },
      { sessionId: user.id, userId: "owner", actionId: "test", projectRoot: ".", requestedBy: "test" });
    expect(result).toMatchObject({ ok: true, data: { status: "completed", monitor: { status: "disabled" } } });
    const waiting = loops.goal(sessionId, "Fix", ["Pass"]);
    sessionWaits.raise({ key: "question:test", kind: "question", sessionId });
    expect(await loops.checkMonitored(sessionId, { revision: waiting.revision, outcome: "waiting", summary: "Need user answer" }, undefined, keys)).toMatchObject({ status: "waiting" });
    expect(evaluate).not.toHaveBeenCalled();
  });

  it("scrubs configured credentials and authorization text from review state", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict());
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete",
      summary: "Bearer other-secret https://user:password@example.com",
      evidence: ["Test passed; test-key"] }, undefined, keys);
    const state = evaluate.mock.calls[0][1];
    expect(state).not.toContain("test-key");
    expect(state).not.toContain("other-secret");
    expect(state).not.toContain("user:password");
    expect(state).toContain("[REDACTED]");
  });

  it("shows the reviewer a redacted tail of each cited execution's recorded output without persisting it", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue({ model: "monitor-test", answers: {
      progress: { type: "choice", choice: "progress", confidence: 0.95 },
      criterion_0: { type: "choice", choice: "passed", confidence: 0.95 },
      criterion_1: { type: "choice", choice: "passed", confidence: 0.95 },
    } });
    const outputs: Record<string, string> = {
      suite: `${"early setup noise\n".repeat(400)}\x1b[32m ✓ orders dependent tasks\x1b[0m\r\nauth test-key\n Tests  12 passed (12)`,
      lint: "Found 0 warnings and 0 errors.",
    };
    vi.spyOn(backgroundCommandMonitor, "inspectExecution").mockImplementation((_session, terminalId, executionId) =>
      ({ terminalId, executionId, status: "completed", exitCode: 0, output: outputs[executionId]!, durationMs: 1 }));
    const goal = loops.goal(sessionId, "Fix", ["Ordering works", "Lint is clean"], undefined, [0, 1]);
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Verified",
      evidence: ["Suite passed", "Lint clean"], executionRefs: [
        { criterion: 0, terminalId: "t", executionId: "suite" }, { criterion: 1, terminalId: "t", executionId: "suite" },
        { criterion: 1, terminalId: "t", executionId: "lint" },
      ] }, undefined, keys);

    const recorded = JSON.parse(evaluate.mock.calls[0][1]).proposed.gatewayRecordedOutput as Array<{ executionId: string; outputTail: string }>;
    expect(recorded.map(item => item.executionId)).toEqual(["suite", "lint"]);
    expect(recorded[0].outputTail).toMatch(/^…/);
    expect(recorded[0].outputTail.length).toBeLessThanOrEqual(2001);
    expect(recorded[0].outputTail).toContain(" ✓ orders dependent tasks\nauth [REDACTED]\n Tests  12 passed (12)");
    for (const removed of ["\u001b", "test-key", "\r"]) expect(recorded[0].outputTail).not.toContain(removed);
    expect(recorded[1].outputTail).toBe("Found 0 warnings and 0 errors.");
    expect(result.monitor).toMatchObject({ status: "accepted", criteriaPassed: [true, true] });
    expect(JSON.stringify(loops.get(sessionId))).not.toContain("orders dependent tasks");
  });

  it("shrinks recorded output to fit the bounded review state and leaves it out when there is no room", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict());
    const inspect = vi.spyOn(backgroundCommandMonitor, "inspectExecution");
    const recordedOutput = (output: string) => inspect.mockImplementation((_session, terminalId, executionId) =>
      ({ terminalId, executionId, status: "completed", exitCode: 0, output, durationMs: 1 }));
    loops.goal(sessionId, "Fix", ["Pass"], undefined, [0]);
    const executionRefs = ["a", "b", "c"].map(executionId => ({ criterion: 0, terminalId: "t", executionId }));
    // Evidence entries hold at most 2000 characters each; pad the review state with several.
    const submit = (padding = 0) => loops.checkMonitored(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "continue",
      summary: "Step", nextMessage: "Next", executionRefs,
      evidence: Array.from({ length: Math.ceil(padding / 2000) }, (_, i) => "p".repeat(Math.min(2000, padding - i * 2000))) }, undefined, keys);
    const sent = (call: number) => evaluate.mock.calls[call][1];

    recordedOutput("");
    await submit();
    const base = sent(0).length;
    expect(sent(0)).not.toContain("gatewayRecordedOutput");

    recordedOutput(`${"line of test output\n".repeat(800)}Tests 3 passed (3)`);
    await submit(20000 - base);
    const shrunk = JSON.parse(sent(1)).proposed.gatewayRecordedOutput as Array<{ outputTail: string }>;
    expect(sent(1).length).toBeLessThanOrEqual(24000);
    expect(shrunk).toHaveLength(3);
    for (const { outputTail } of shrunk) {
      expect(outputTail.length).toBeLessThan(2000);
      expect(outputTail).toMatch(/Tests 3 passed \(3\)$/);
    }

    loops.goal(sessionId, "Fix", ["Pass"], undefined, [0]);
    await submit(23850 - base);
    expect(sent(2).length).toBeLessThanOrEqual(24000);
    expect(sent(2)).not.toContain("gatewayRecordedOutput");
    expect(loops.get(sessionId)?.monitor?.status).toBe("accepted");
  });

  it("does not accept oversized review state without sending incomplete criteria", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    const goal = loops.goal(sessionId, "Fix", Array.from({ length: 20 }, () => "x".repeat(2000)));
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete",
      summary: "Done", evidence: Array.from({ length: 20 }, () => "Reported test passed") }, undefined, keys);
    expect(result).toMatchObject({ status: "running", monitor: { status: "unavailable" } });
    expect(evaluate).not.toHaveBeenCalled();
  });

  it("allows verified completion after previous stalled checkpoints", async () => {
    vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict(false, false));
    loops.goal(sessionId, "Fix", ["Pass"]);
    for (let i = 0; i < 2; i++) {
      const goal = loops.get(sessionId)!;
      await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "continue", summary: `Attempt ${i}`, nextMessage: "Verify" }, undefined, keys);
      loops.finishTurn(sessionId);
    }
    vi.mocked(systemOne.evaluateDecision).mockResolvedValue(verdict(true, false));
    const goal = loops.get(sessionId)!;
    const completed = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Verified", evidence: ["Test exit 0"] }, undefined, keys);
    expect(completed.status).toBe("completed");
    expect(loops.finishTurn(sessionId)).toEqual(completed);
    expect(loops.running()).toHaveLength(0);
  });

  it("routes configured tool checks through System One and waits for the verdict", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict(false));
    const user = sessions.create({ userId: "owner", name: "Monitored tool chat" });
    const goal = loops.goal(user.id, "Fix", ["Pass"], "owner");
    const tool = createLoopTools(loops).find(t => t.name === "loop.check")!;
    const result = await tool.execute({ revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["Test exit 0"] },
      { sessionId: user.id, userId: "owner", actionId: "test", projectRoot: ".", requestedBy: "test", apiKeys: keys });
    expect(result).toMatchObject({ ok: true, data: { status: "running", monitor: { status: "rejected" } } });
    expect(evaluate).toHaveBeenCalledOnce();
  });

  it("requires a separate supported verdict for every acceptance criterion", async () => {
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict());
    const goal = loops.goal(sessionId, "Fix", ["Tests pass", "Build passes"]);
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Verified", evidence: ["Tests exit 0", "Build exit 0"] }, undefined, keys);
    expect(result).toMatchObject({ status: "running", monitor: { criteriaPassed: [true, false] } });
    expect(evaluate.mock.calls[0][2]).toHaveProperty("criterion_1");
  });

  it("reports measured checkpoints without treating a full count as verification", async () => {
    const goal = loops.goal(sessionId, "Run suite", ["Tests pass", "Review failures"]);
    const measurement = { workId: "suite", unit: "tests run", completed: 18, total: 32 };
    const check = { revision: goal.revision, outcome: "continue" as const, summary: "Running", nextMessage: "Review" };
    for (const invalid of [{ total: 0 }, { completed: 33 }, { milestone: 1 }, { unit: " " }, { completed: 0.1 }, { total: 2 ** 53 }]) {
      expect(() => loops.check(sessionId, { ...check, measurement: { ...measurement, ...invalid } })).toThrow(/measured counts/);
    }
    const first = await loops.checkMonitored(sessionId, { ...check, measurement });
    expect(loops.get(sessionId)?.measurement).toEqual(measurement);
    expect(() => loops.check(sessionId, { ...check, measurement: null })).toThrow(/changed/);
    const kept = loops.check(sessionId, { ...check, revision: first.revision, completedMilestones: 1 });
    expect(kept.measurement).toEqual(measurement);
    const cleared = loops.check(sessionId, { ...check, revision: kept.revision, measurement: null });
    expect(cleared.measurement).toBeUndefined();
    const full = loops.check(sessionId, { ...check, revision: cleared.revision, measurement: { ...measurement, completed: 32, milestone: 1 } });
    expect(full.completedMilestones).toBe(1);
    expect(full.status).toBe("running");
    expect(loops.check(sessionId, { ...check, revision: full.revision, completedMilestones: 0 }).measurement).toBeUndefined();
  });
});
