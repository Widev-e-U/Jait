import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createServer as createHttpServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { createServer } from "../server.js";
import { loadConfig } from "../config.js";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { SessionService } from "../services/sessions.js";
import { SessionStateService } from "../services/session-state.js";
import { UserService } from "../services/users.js";
import { ChatLoopService } from "../services/chat-loops.js";
import * as loopChecks from "../services/loop-checks.js";
import * as systemOne from "../services/system-one.js";
import { backgroundCommandMonitor } from "../services/background-command-monitor.js";
import { backgroundWaitKey, sessionWaits } from "../services/session-waits.js";
import { WsControlPlane } from "../ws.js";
import { signAuthToken } from "../security/http-auth.js";
import { messages } from "../db/schema.js";
import { eq } from "drizzle-orm";

describe("chat loop automatic continuation", () => {
  let app: Awaited<ReturnType<typeof createServer>>;
  let mock: Server;
  let loops: ChatLoopService;
  let sessionId: string;
  let headers: { authorization: string };
  let otherHeaders: { authorization: string };
  let calls: Array<{ model?: string; messages: Array<{ role: string; content: string }> }>;
  let onTurn: () => void;
  let trailingReply: Promise<string> | undefined;
  let responseStatus: number;
  let closeDb: () => void;
  let state: SessionStateService;
  let reopen: () => Promise<Awaited<ReturnType<typeof createServer>>>;
  let publish: ReturnType<typeof vi.spyOn>;
  let readMessages: (id?: string) => Array<{ role: string; content: string }>;
  let sessions: SessionService;
  let userId: string;

  const checkpoint = (input: Parameters<ChatLoopService["check"]>[1]) => {
    if (input.outcome === "waiting") sessionWaits.raise({ key: "question:fixture", kind: "question", sessionId });
    return loops.check(sessionId, input);
  };

  beforeEach(async () => {
    calls = [];
    responseStatus = 200;
    onTurn = () => {};
    trailingReply = undefined;
    mock = createHttpServer(async (req, res) => {
      let body = "";
      for await (const chunk of req) body += chunk;
      calls.push(JSON.parse(body));
      if (responseStatus !== 200) {
        res.writeHead(responseStatus, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ error: { message: "Test provider failed" } }));
        return;
      }
      onTurn();
      if (req.url?.endsWith("/api/chat")) {
        res.writeHead(200, { "Content-Type": "application/x-ndjson" });
        res.write(JSON.stringify({ message: { role: "assistant", content: "Progress recorded" }, done: false }) + "\n");
        if (trailingReply) res.write(JSON.stringify({ message: { role: "assistant", content: await trailingReply }, done: false }) + "\n");
        res.end(JSON.stringify({ done: true, done_reason: "stop", prompt_eval_count: 1, eval_count: 1 }) + "\n");
      } else {
        res.writeHead(200, { "Content-Type": "text/event-stream" });
        res.write(`data: ${JSON.stringify({ choices: [{ delta: { content: "Progress recorded" }, finish_reason: null }] })}\n\n`);
        if (trailingReply) res.write(`data: ${JSON.stringify({ choices: [{ delta: { content: await trailingReply }, finish_reason: null }] })}\n\n`);
        res.end("data: [DONE]\n\n");
      }
    });
    await new Promise<void>(resolve => mock.listen(0, "127.0.0.1", resolve));
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    closeDb = () => sqlite.close();
    const config = { ...loadConfig(), port: 0, wsPort: 0, logLevel: "silent" as const, nodeEnv: "test", llmProvider: "ollama" as const, ollamaUrl: `http://127.0.0.1:${(mock.address() as AddressInfo).port}`, jwtSecret: "loop-test-secret" };
    sessions = new SessionService(db);
    const users = new UserService(db);
    const user = users.createUser("loop-owner", "password123");
    userId = user.id;
    const otherUser = users.createUser("loop-other-owner", "password123");
    otherHeaders = { authorization: `Bearer ${await signAuthToken({ id: otherUser.id, username: otherUser.username }, config.jwtSecret)}` };
    const ws = new WsControlPlane(config, db);
    publish = vi.spyOn(ws, "publishChatNotification");
    loops = new ChatLoopService(sessions, ws);
    sessionId = sessions.create({ userId: user.id, name: "Fix goal" }).id;
    state = new SessionStateService(db);
    // The user's explicit choice for this chat. Loop turns must run on exactly
    // this provider and model; nothing is inferred when either is missing.
    state.set(sessionId, {
      "chat.provider": "jait",
      "chat.cliModels": { jait: "fixture-model" },
    });
    reopen = () => createServer(config, { db, sqlite, sessionService: sessions, sessionState: state, userService: users, ws, chatLoops: loops });
    app = await reopen();
    headers = { authorization: `Bearer ${await signAuthToken({ id: user.id, username: user.username }, config.jwtSecret)}` };
    readMessages = (id = sessionId) => db.select().from(messages).where(eq(messages.sessionId, id)).all();
    await app.ready();
  });
  afterEach(async () => {
    backgroundCommandMonitor.stopForSession(sessionId);
    await Promise.resolve();
    sessionWaits.clearSession(sessionId);
    await app.close();
    await new Promise<void>(resolve => mock.close(() => resolve()));
    closeDb();
  });

  it("stops after verified completion without another turn", async () => {
    onTurn = () => {
      const loop = loops.get(sessionId)!;
      loops.check(sessionId, calls.length === 1
        ? { revision: loop.revision, outcome: "continue", summary: "Fix prepared", nextMessage: "Run the regression test" }
        : { revision: loop.revision, outcome: "complete", summary: "Verified", evidence: ["Regression command exited 0"] });
    };
    loops.goal(sessionId, "Fix the bug", ["Regression passes"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"), { timeout: 10000 });
    await new Promise(resolve => setTimeout(resolve, 350));
    expect(calls).toHaveLength(2);
    expect(JSON.stringify(calls[1])).toContain("Run the regression test");
    expect(readMessages().filter(message => message.role === "user")).toHaveLength(0);
    expect(readMessages().filter(message => message.role === "assistant")).toHaveLength(2);
    expect(publish).not.toHaveBeenCalled();
  });

  it("replays a terminal notice between the same reply segments in live, resumed and finished chat", async () => {
    const execution = { terminalId: "test-terminal", executionId: "test-execution" };
    const command = Promise.withResolvers<{ exitCode: number; output: string }>();
    const reply = Promise.withResolvers<string>();
    trailingReply = reply.promise;
    backgroundCommandMonitor.trackExternal({ ...execution, sessionId, command: "test build", startedAt: Date.now(), exitPromise: command.promise });
    backgroundCommandMonitor.announceYield(sessionId, execution.executionId);
    const turn = app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content: "Run the build" } }).then(response => response);
    const getSnapshot = async () => (await app.inject({ url: `/api/sessions/${sessionId}/messages`, headers })).json();
    const before = { type: "text", content: "Progress recorded" };
    const notice = { type: "terminal_notice", content: expect.stringContaining("execution test-execution.") };
    const after = { type: "text", content: "Reply continued" };
    try {
      await vi.waitFor(async () => {
        const snapshot = await getSnapshot();
        expect(snapshot.streaming).toBe(true);
        expect(snapshot.messages.at(-1)?.segments).toEqual([before]);
      });
      command.resolve({ exitCode: 0, output: "Fixture build passed" });
      await vi.waitFor(async () => {
        const snapshot = await getSnapshot();
        expect(snapshot).toMatchObject({ streaming: true, total: 2 });
        expect(snapshot.messages.at(-1)?.segments).toEqual([before, notice]);
      });
    } finally {
      reply.resolve(after.content);
      await turn;
    }
    const response = await turn;
    const events = response.body.split("\n").filter(line => line.startsWith("data: "))
      .map(line => JSON.parse(line.slice(6)))
      .filter(event => event.type === "token" || event.type === "terminal_notice");
    expect(events.slice(0, 3)).toEqual([
      { ...before, type: "token" }, notice, { ...after, type: "token" },
    ]);
    expect(events.filter(event => event.type === "terminal_notice")).toEqual([notice]);
    const saved = await getSnapshot();
    expect(saved).toMatchObject({ streaming: false, total: 2 });
    expect(saved.messages.at(-1)?.segments).toEqual([
      before, notice, { ...after, content: expect.stringMatching(/^Reply continued/) },
    ]);
  });

  it("sends recovery to the provider after three repeats and honors the turn budget", async () => {
    onTurn = () => {
      const { revision } = loops.get(sessionId)!;
      checkpoint({ revision, outcome: "continue", summary: "Build unchanged", nextMessage: "Repeat build" });
    };
    loops.goal(sessionId, "Verify migration", ["Build passes"], userId, [], undefined, { maxTurns: 5 });
    await vi.waitFor(() => expect(loops.get(sessionId)).toMatchObject({ status: "paused", iteration: 5 }), { timeout: 5000 });
    expect(calls).toHaveLength(5);
    expect(JSON.stringify(calls.slice(0, 4))).not.toContain("Cycle recovery");
    expect(JSON.stringify(calls[4])).toContain("Cycle recovery");
    expect(JSON.stringify(calls[4])).toContain("context only: Repeat build");
  });

  it("dispatches no further turn after two failed completion attempts with the same evidence", async () => {
    vi.spyOn(loopChecks, "verificationSource").mockResolvedValue("source revision");
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const verdict = (choice: string) => ({ model: "reviewer", answers: {
      progress: { type: "choice" as const, choice: "stalled", confidence: 1 },
      criterion_0: { type: "choice" as const, choice, confidence: 1 },
    } });
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue(verdict("mismatch"));
    onTurn = () => {
      const loop = loops.get(sessionId)!;
      trailingReply = loops.checkMonitored(sessionId, {
        revision: loop.revision, outcome: "complete", summary: "Claimed verified",
        evidence: [loop.iteration === 0 ? "Initial report" : "New report"],
      }, userId).then(result => result.summary);
    };
    loops.goal(sessionId, "Verify migration", ["Regression passes"], userId, [], undefined, { workspaceRoot: "/fixture" });
    await vi.waitFor(() => expect(loops.get(sessionId)).toMatchObject({ status: "paused", iteration: 3 }), { timeout: 5000 });
    expect(loops.get(sessionId)?.summary).toContain("Criterion 1: Evidence does not demonstrate this criterion");
    await new Promise(resolve => setTimeout(resolve, 350));
    expect(calls).toHaveLength(3);

    evaluate.mockResolvedValue(verdict("passed"));
    loops.control(sessionId, "resume", userId);
    await vi.waitFor(() => expect(loops.get(sessionId)).toMatchObject({ status: "completed", completedMilestones: 1 }), { timeout: 5000 });
    expect(calls).toHaveLength(4);
  });

  it.each([
    { review: true, pause: false },
    { review: false, pause: false },
    { review: false, pause: true },
  ])("handles a queued build without polling (review=$review, pause=$pause)", async ({ review, pause }) => {
    const execution = { terminalId: "test-terminal", executionId: "test-execution" };
    const comparisons: string[][] = [];
    let resumedWithWait: unknown;
    let finishCommand!: () => void;
    const exitPromise = new Promise<{ exitCode: number; output: string }>(resolve => {
      finishCommand = () => resolve({ exitCode: 0, output: "Fixture build passed" });
    });
    const activeWatchers = () => sessions.list("active", userId).filter(session => session.id !== sessionId);
    onTurn = () => {
      if (!JSON.stringify(calls.at(-1)).includes("Next message to yourself:")) return;
      const loop = loops.get(sessionId)!;
      if (loop.iteration === 0) {
        backgroundCommandMonitor.trackExternal({ ...execution, sessionId, command: "test build", startedAt: Date.now(), exitPromise });
        sessionWaits.raise({ key: backgroundWaitKey(execution.terminalId), kind: "background", sessionId });
        backgroundCommandMonitor.announceYield(sessionId, execution.executionId);
        if (review) {
          loops.check(sessionId, { revision: loop.revision, outcome: "continue", summary: "Build running", nextMessage: "Compare existing fixture keys" });
          return;
        }
      }
      if (loop.iteration < turnsBeforeExit) {
        if (review) comparisons.push(Object.keys(execution).sort());
        const summary = review
          ? `Fixture keys: ${comparisons[0]!.join(", ")}. Verification needs the build exit code.`
          : "Only the build exit code remains.";
        loops.check(sessionId, { revision: loop.revision, outcome: "continue", summary, nextMessage: "Verify build", waitForExecution: execution });
      } else {
        resumedWithWait = loop.waitForExecution;
        checkpoint({ revision: loop.revision, outcome: "waiting", summary: "Build received" });
      }
    };
    const turnsBeforeExit = review ? 2 : 1;
    loops.goal(sessionId, "Finish build", review ? ["Compare fixture keys", "Verification"] : ["Verification"], userId);
    await vi.waitFor(() => expect(loops.get(sessionId)).toMatchObject({
      iteration: turnsBeforeExit, waitForExecution: execution,
    }), { timeout: 5000 });
    expect(calls).toHaveLength(turnsBeforeExit);
    expect(JSON.stringify(calls[0])).toContain("omit waitForExecution");
    if (review) expect(JSON.stringify(calls[1])).toContain("Compare existing fixture keys");
    expect(activeWatchers()).toEqual([]);
    expect(sessionWaits.list(sessionId)).toMatchObject([{ kind: "background", blocking: false }]);
    await new Promise(resolve => setTimeout(resolve, 350));
    expect(calls).toHaveLength(turnsBeforeExit);
    expect(comparisons).toEqual(review ? [["executionId", "terminalId"]] : []);
    if (pause) loops.control(sessionId, "pause", userId);
    finishCommand();
    if (pause) {
      await vi.waitFor(() => expect(readMessages()).toContainEqual(expect.objectContaining({
        role: "system", content: expect.stringContaining("(exit 0)"),
      })));
      expect(loops.get(sessionId)?.status).toBe("paused");
      expect(calls).toHaveLength(turnsBeforeExit);
      return;
    }
    await vi.waitFor(() => expect(loops.get(sessionId)).toMatchObject({ iteration: turnsBeforeExit + 1, status: "waiting" }), { timeout: 5000 });
    const parentTurns = calls.filter(call => JSON.stringify(call).includes("Next message to yourself:"));
    expect(resumedWithWait).toBeUndefined();
    expect(parentTurns).toHaveLength(turnsBeforeExit + 1);
    expect(JSON.stringify(parentTurns.at(-1))).toContain("Background terminal result");
    expect(activeWatchers()).toEqual([]);
    expect(sessionWaits.list(sessionId).filter(wait => wait.kind === "background")).toEqual([]);
    expect(readMessages()).toContainEqual(expect.objectContaining({ role: "system", content: expect.stringContaining("(exit 0)") }));
    expect(JSON.stringify(parentTurns.at(-1))).toContain("Fixture build passed");
    expect(calls).toHaveLength(turnsBeforeExit + 1);
  });

  it("wakes a normal idle chat once after a yielded command finishes", async () => {
    const execution = { terminalId: "test-terminal", executionId: "test-execution" };
    let finishCommand!: () => void;
    const exitPromise = new Promise<{ exitCode: number; output: string }>(resolve => {
      finishCommand = () => resolve({ exitCode: 1, output: "Fixture build failed" });
    });
    backgroundCommandMonitor.trackExternal({ ...execution, sessionId, command: "test build", startedAt: Date.now(), exitPromise });
    backgroundCommandMonitor.announceYield(sessionId, execution.executionId);
    backgroundCommandMonitor.announceYield(sessionId, execution.executionId);
    const watchers = sessions.list("active", userId).filter(session => session.id !== sessionId);
    expect(watchers).toHaveLength(0);
    expect(calls).toHaveLength(0);
    finishCommand();
    await vi.waitFor(() => expect(readMessages()).toContainEqual(expect.objectContaining({ role: "assistant", content: "Progress recorded" })));
    const completionTurns = calls.filter(call => JSON.stringify(call).includes("[system-notification: background command finished]"));
    expect(completionTurns).toHaveLength(1);
    expect(JSON.stringify(completionTurns[0])).toContain("Fixture build failed");
    expect(JSON.stringify(completionTurns[0])).toContain("Execution: test-execution");
    expect(readMessages().filter(message => message.role === "system")).toHaveLength(1);
    expect(sessions.list("active", userId).filter(session => session.id !== sessionId)).toEqual([]);
  });

  it("restores a running loop after gateway startup without an open browser", async () => {
    loops.goal(sessionId, "Finish saved work", ["Check passes"]);
    await app.close();
    onTurn = () => checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Verified", evidence: ["Check passed"] });
    app = await reopen();
    await app.ready();
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"), { timeout: 10000 });
    expect(calls).toHaveLength(1);
    expect(publish).not.toHaveBeenCalled();
  });

  it("uses the chat's selected model and never lets saved UI state retarget a continuation", async () => {
    state.set(sessionId, { "loop.turn-options": {
      turnId: "previous", startedAt: new Date().toISOString(), mode: "agent", responseStyle: "normal", model: "stale-marker-model",
      provider: "stale-marker-provider",
      sessionId: "another-chat", _systemNotification: "Wrong hidden task",
    } });
    onTurn = () => checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Verified", evidence: ["Check passed"] });
    loops.goal(sessionId, "Fix the authorized target", ["Pass"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"), { timeout: 10000 });
    expect(calls[0]?.model).toBe("fixture-model");
    expect(JSON.stringify(calls[0])).toContain("Fix the authorized target");
    expect(JSON.stringify(calls[0])).not.toContain("Wrong hidden task");
  });

  it("notifies for a manual reply while leaving the loop paused", async () => {
    onTurn = () => {
      const loop = loops.get(sessionId)!;
      if (loop.status === "running") checkpoint({ revision: loop.revision, outcome: "continue", summary: "Progress recorded", nextMessage: "Wait for the user" });
    };
    loops.goal(sessionId, "Fix", ["Pass"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.iteration).toBe(1), { timeout: 10000 });
    expect(publish).not.toHaveBeenCalled();
    loops.control(sessionId, "pause");
    const reply = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content: "Explain the result" } });
    expect(reply.statusCode).toBe(200);
    expect(reply.body).toContain('"type":"done"');
    expect(publish).toHaveBeenCalledExactlyOnceWith(expect.any(String), expect.objectContaining({
      sessionId, kind: "completion", level: "success", includeToast: true,
    }));
    expect(loops.get(sessionId)?.iteration).toBe(1);
  });

  it("cancel during the gap pauses continuation, and controls require ownership", async () => {
    expect((await app.inject({ method: "POST", url: `/api/sessions/${sessionId}/loop`, payload: { action: "pause" } })).statusCode).toBe(401);
    expect((await app.inject({ method: "POST", url: `/api/sessions/missing/loop`, headers, payload: { action: "resume" } })).statusCode).toBe(404);
    // Keep the queued continuation from starting while the cancel request is
    // processed, even if the event loop is delayed beyond its 250ms timer.
    sessionWaits.raise({ key: "cancel-gap", sessionId, kind: "question" });
    loops.goal(sessionId, "Fix", ["Pass"]);
    await app.inject({ method: "POST", url: `/api/sessions/${sessionId}/cancel`, headers });
    expect(loops.get(sessionId)?.status).toBe("paused");
    sessionWaits.clear("cancel-gap");
    await new Promise(resolve => setTimeout(resolve, 350));
    expect(calls).toHaveLength(0);
    expect((await app.inject({ method: "GET", url: `/api/sessions/${sessionId}/loop`, headers })).json().loop.status).toBe("paused");
  });

  it("blocks on pending human input and wakes when the wait is cleared", async () => {
    sessionWaits.raise({ key: "loop-question", sessionId, kind: "question" });
    onTurn = () => checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Verified", evidence: ["Check passed"] });
    loops.goal(sessionId, "Fix", ["Pass"]);
    await new Promise(resolve => setTimeout(resolve, 350));
    expect(calls).toHaveLength(0);
    sessionWaits.clear("loop-question");
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"), { timeout: 10000 });
    expect(calls).toHaveLength(1);
  });

  it("stops on provider errors and resumes only on request", async () => {
    responseStatus = 400;
    loops.goal(sessionId, "Fix", ["Pass"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("error"), { timeout: 10000 });
    expect(publish.mock.calls[0]?.[1]).toMatchObject({ kind: "attention", title: "Loop stopped" });
    await new Promise(resolve => setTimeout(resolve, 350));
    expect(calls).toHaveLength(1);
  });

  it("resumes a saved quota failure before the first Continue turn without a model tool call", async () => {
    const goal = loops.goal(sessionId, "Finish the saved migration", ["Regression passes"]);
    loops.finishTurn(sessionId, "Rate limited by the model provider. Please wait a moment and try again.\nOpenCode Go usage limit reached (weekly)");
    state.set(sessionId, { "chat.cliModels": { jait: "replacement-model" } });
    const statuses: string[] = [];
    onTurn = () => {
      const current = loops.get(sessionId)!;
      statuses.push(current.status);
      if (current.status !== "running") return;
      if (calls.length === 1) {
        loops.check(sessionId, { revision: current.revision, outcome: "continue", summary: "Recovered", nextMessage: "Run the remaining regression" });
      } else {
        sessionWaits.raise({ key: "question:fixture", kind: "question", sessionId });
      }
    };
    await app.inject({ method: "POST", url: "/api/chat", headers, payload: {
      sessionId, content: "Continue from where you left off.", provider: "jait", model: "replacement-model",
    } });
    expect(statuses[0]).toBe("running");
    expect(JSON.stringify(calls[0])).toContain("chat goal loop is active");
    expect(JSON.stringify(calls[0])).toContain("Finish the saved migration");
    await vi.waitFor(() => expect(loops.get(sessionId)).toMatchObject({ id: goal.id, status: "waiting", iteration: 3 }), { timeout: 10000 });
    expect(statuses).toEqual(["running", "running"]);
    expect(JSON.stringify(calls[1])).toContain("Run the remaining regression");
    expect(calls.map(call => call.model)).toEqual(["replacement-model", "replacement-model"]);
  });

  it("resumes on typed Continue after a provider failure and stops again if it still fails", async () => {
    responseStatus = 400;
    loops.goal(sessionId, "Fix", ["Pass"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("error"), { timeout: 10000 });
    await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content: "Continue" } });
    expect(JSON.stringify(calls[1])).toContain("chat goal loop is active");
    expect(loops.get(sessionId)).toMatchObject({ status: "error", iteration: 2 });
  });

  it("leaves an unrelated message, a non-provider failure and explicit controls alone", async () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    const send = async (content: string) => {
      const before = loops.get(sessionId);
      const response = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content } });
      expect(response.statusCode).toBe(200);
      expect(loops.get(sessionId)).toEqual(before);
    };
    loops.finishTurn(sessionId, "Loop continuation failed. Review the chat before resuming.");
    await send("Continue");
    loops.control(sessionId, "resume");
    loops.finishTurn(sessionId, "Rate limited by the model provider. Please wait a moment and try again.");
    await send("Continue explaining the error");
    loops.control(sessionId, "pause");
    await send("Continue");
    loops.control(sessionId, "stop");
    await send("Continue");
  });

  it("exposes a stopped goal on a manual retry and continues automatically after resume", async () => {
    responseStatus = 400;
    loops.goal(sessionId, "Finish the saved migration", ["Regression passes"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("error"), { timeout: 10000 });
    responseStatus = 200;
    onTurn = () => {
      if (calls.length === 2) {
        const context = JSON.stringify(calls.at(-1));
        expect(context).toContain("Loop status: error");
        expect(context).toContain("Finish the saved migration");
        expect(context).toContain("loop.resume before working on it");
        // Model follows the explicit user request through the same service as
        // loop.resume. Its checkpoint must restart automatic continuation.
        const resumed = loops.control(sessionId, "resume");
        checkpoint({ revision: resumed.revision, outcome: "continue", summary: "Recovered", nextMessage: "Run the remaining regression" });
      } else {
        expect(JSON.stringify(calls.at(-1))).toContain("Run the remaining regression");
        checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Verified", evidence: ["Regression passes"] });
      }
    };
    await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content: "Continue the saved migration goal" } });
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"), { timeout: 10000 });
    expect(calls).toHaveLength(3);
  });

  it("continues a goal created mid-turn even when the model omits its check", async () => {
    onTurn = () => {
      if (calls.length === 1) loops.goal(sessionId, "Finish work", ["Check passes"]);
      if (calls.length === 3) checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Verified", evidence: ["Check passes"] });
    };
    await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content: "Work until the check passes" } });
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"), { timeout: 10000 });
    expect(calls).toHaveLength(3);
    // New goals leave the process to the agent: a skipped check gets a neutral nudge, not a review script.
    expect(JSON.stringify(calls[1])).toContain("Earlier actions may already have run");
    expect(JSON.stringify(calls[1])).toContain("You decide how to work");
  });

  it("lets only the owner set user checks, and only for goals with a project directory", async () => {
    loops.goal(sessionId, "Fix", ["Pass"]);
    const url = `/api/sessions/${sessionId}/loop/checks`;
    const checks = [{ command: "node hidden.mjs", hidden: true }];
    expect((await app.inject({ method: "PUT", url, headers: otherHeaders, payload: { checks } })).statusCode).toBe(404);
    expect((await app.inject({ method: "PUT", url, headers, payload: { checks: [{ hidden: true }] } })).statusCode).toBe(400);
    const conflict = await app.inject({ method: "PUT", url, headers, payload: { checks } });
    expect(conflict.statusCode).toBe(409);
    expect(conflict.json().details).toContain("no project directory");
  });

  it("a direct answer resumes a waiting goal and validates owner access", async () => {
    const goal = loops.goal(sessionId, "Fix", ["Pass"]);
    checkpoint({ revision: goal.revision, outcome: "waiting", summary: "Which target?" });
    expect((await app.inject({ method: "GET", url: `/api/sessions/${sessionId}/loop`, headers: otherHeaders })).statusCode).toBe(404);
    expect((await app.inject({ method: "POST", url: `/api/sessions/${sessionId}/loop`, headers: otherHeaders, payload: { action: "resume" } })).statusCode).toBe(404);
    onTurn = () => {
      expect(loops.get(sessionId)?.status).toBe("running");
      checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Verified", evidence: ["Regression passed"] });
    };
    sessionWaits.clear("question:fixture");
    const response = await app.inject({ method: "POST", url: "/api/chat", headers, payload: { sessionId, content: "Use the authorized lab target" } });
    expect(response.statusCode).toBe(200);
    await vi.waitFor(() => expect(loops.get(sessionId)?.status).toBe("completed"));
    expect(calls).toHaveLength(1);
  });

  it("waits for Q&A without duplicating the question notification", async () => {
    onTurn = () => checkpoint({ revision: loops.get(sessionId)!.revision, outcome: "waiting", summary: "Which network is authorized?" });
    loops.goal(sessionId, "Check the authorized network", ["Authorized checks pass"]);
    await vi.waitFor(() => expect(loops.get(sessionId)?.iteration).toBe(1), { timeout: 10000 });
    expect(calls).toHaveLength(1);
    expect(publish).not.toHaveBeenCalled();
    expect(loops.get(sessionId)?.status).toBe("waiting");
  });

  it("stops and asks the user instead of choosing a provider and model by itself", async () => {
    const unselected = sessions.create({ userId, name: "No chosen model" }).id;
    loops.goal(unselected, "Do the autonomous work", ["Check passes"]);
    await vi.waitFor(() => expect(publish).toHaveBeenCalled(), { timeout: 10000 });
    expect(publish.mock.calls[0]?.[1]).toMatchObject({ kind: "attention", title: "Loop needs a provider and model" });
    expect(loops.get(unselected)?.status).toBe("paused");
    // No provider was ever contacted: the loop did not pick one on its own.
    expect(calls).toHaveLength(0);
    sessionWaits.clearSession(unselected);
  });
});
