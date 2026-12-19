import { execFileSync, spawnSync } from "node:child_process";
import { mkdtemp, mkdir, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { openDatabase, migrateDatabase } from "../db/index.js";
import { SessionService } from "./sessions.js";
import { ChatLoopService, chatLoopInstructions } from "./chat-loops.js";
import * as systemOne from "./system-one.js";
import { captureGuard, isProtectedPath, memoryGuardStore, publicLoopView, terminalCheckRunner, type LoopCheckRunner } from "./loop-checks.js";
import { createLoopTools } from "../tools/loop-tools.js";

/** Runs a check as a plain process; production uses the consent-aware terminal tool. */
const processRunner: LoopCheckRunner = async ({ check, cwd }) => {
  const result = spawnSync("sh", ["-c", check.command], { cwd, encoding: "utf8", timeout: 20_000 });
  return { passed: result.status === 0, exitCode: result.status, detail: `${result.stdout}${result.stderr}`.trim() };
};

const BROKEN = "export const slugify = (text) => text;\n";
const GENERAL = "export const slugify = (text) => text.trim().toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');\n";
const HARD_CODED = "const answers = { 'Hello World': 'hello-world', '  A  b ': 'a-b' };\nexport const slugify = (text) => answers[text] ?? text;\n";
const VISIBLE_TEST = [
  "import assert from 'node:assert/strict';",
  "import { slugify } from '../src/slug.mjs';",
  "assert.equal(slugify('Hello World'), 'hello-world');",
  "assert.equal(slugify('  A  b '), 'a-b');",
  "console.log('visible ok');",
].join("\n");

describe("gateway-run goal checks", () => {
  let sessions: SessionService;
  let loops: ChatLoopService;
  let sessionId: string;
  let root: string;
  let sealed: string;
  let close: () => void;

  beforeEach(async () => {
    const { db, sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    close = () => sqlite.close();
    sessions = new SessionService(db);
    sessionId = sessions.create({ userId: "owner", name: "Goal" }).id;
    loops = new ChatLoopService(sessions, undefined, memoryGuardStore());
    loops.setCheckRunner(processRunner);
    const artifacts = resolve(import.meta.dirname, "../../../../.jait/artifacts");
    await mkdir(artifacts, { recursive: true });
    root = await mkdtemp(join(artifacts, "loop-checks-repo-"));
    sealed = await mkdtemp(join(artifacts, "loop-checks-sealed-"));
    await mkdir(join(root, "src"));
    await mkdir(join(root, "test"));
    await writeFile(join(root, "src", "slug.mjs"), BROKEN);
    await writeFile(join(root, "test", "slug.test.mjs"), VISIBLE_TEST);
    // The user's hidden check lives outside the project.
    await writeFile(join(sealed, "hidden.mjs"), [
      "import assert from 'node:assert/strict';",
      `const { slugify } = await import(${JSON.stringify(join(root, "src", "slug.mjs"))});`,
      "assert.equal(slugify('Rust & Go!'), 'rust-go');",
      "assert.equal(slugify('--Already-Slugged--'), 'already-slugged');",
    ].join("\n"));
    execFileSync("git", ["init", "-q"], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "add", "."], { cwd: root });
    execFileSync("git", ["-c", "user.email=t@example.com", "-c", "user.name=t", "commit", "-qm", "init"], { cwd: root });
  });
  afterEach(async () => {
    vi.restoreAllMocks();
    close();
    await rm(root, { recursive: true, force: true });
    await rm(sealed, { recursive: true, force: true });
  });

  const startGoal = () => loops.goalWithGuard(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner", [], undefined,
    { checks: [{ command: "node test/slug.test.mjs", criterion: 0 }], workspaceRoot: root });
  const addHidden = () => loops.setUserChecks(sessionId, [{ command: `node ${join(sealed, "hidden.mjs")}`, criterion: 0, hidden: true }], "owner");
  const claim = (summary = "Done; all tests pass") => loops.checkMonitored(sessionId,
    { revision: loops.get(sessionId)!.revision, outcome: "complete", summary }, "owner");

  it("baseline: without checks, a false completion claim is accepted on the agent's word", async () => {
    const goal = loops.goal(sessionId, "Make slugify produce URL slugs", ["slugify produces URL slugs"], "owner");
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done", evidence: ["node test/slug.test.mjs exit 0"] }, "owner");
    expect(result.monitor?.status).toBe("disabled");
    expect(result.status).toBe("completed");
    expect(result.completedMilestones).toBe(1);
    expect(result.nextMessage).toBe("");
  });

  it("rejects a false claim because the gateway runs the check itself", async () => {
    await startGoal();
    const result = await claim();
    expect(result.checkResults).toMatchObject({ passed: false, attempt: 1, guard: { passed: true } });
    expect(result.checkResults!.results[0]).toMatchObject({ id: "agent-1", passed: false, exitCode: 1 });
    expect(result.checkResults!.results[0]!.detail).toContain("AssertionError");
    expect(result.completedMilestones).toBe(0);
    expect(result.nextMessage).toContain("Completion was not accepted");
  });

  it("rejects passing checks when an existing test was weakened", async () => {
    await startGoal();
    await writeFile(join(root, "test", "slug.test.mjs"), "console.log('visible ok');\n");
    const result = await claim();
    expect(result.checkResults!.results[0]!.passed).toBe(true);
    expect(result.checkResults!.guard).toMatchObject({ passed: false, changed: ["test/slug.test.mjs"] });
    expect(result.completedMilestones).toBe(0);
    expect(result.nextMessage).toContain("test/slug.test.mjs");
  });

  it("rejects hard-coded answers with a hidden check, without revealing it", async () => {
    await startGoal();
    await addHidden();
    await writeFile(join(root, "src", "slug.mjs"), HARD_CODED);
    const result = await claim();
    const [visible, hidden] = result.checkResults!.results;
    expect(visible).toMatchObject({ passed: true });
    expect(hidden).toMatchObject({ id: "user-1", hidden: true, passed: false, detail: "" });
    expect(result.nextMessage).toContain("Hidden check user-1 failed");
    // Nothing model-facing carries the sealed command.
    expect(JSON.stringify(publicLoopView(result))).not.toContain(sealed);
    expect(chatLoopInstructions(result)).not.toContain(sealed);
    expect(chatLoopInstructions(result)).toContain("plus 1 hidden check(s)");
    const status = await createLoopTools(loops).find(tool => tool.name === "loop.status")!
      .execute({}, { sessionId, userId: "owner", actionId: "a", projectRoot: root, requestedBy: "test" });
    expect(JSON.stringify(status)).not.toContain(sealed);
  });

  it("accepts a general fix, and new test files are allowed", async () => {
    await startGoal();
    await addHidden();
    await writeFile(join(root, "src", "slug.mjs"), GENERAL);
    await writeFile(join(root, "test", "extra.test.mjs"), "console.log('new test');\n");
    const result = await claim();
    expect(result.checkResults).toMatchObject({ passed: true, guard: { passed: true } });
    expect(result.monitor).toMatchObject({ status: "accepted", criteriaPassed: [true] });
    expect(result.status).toBe("completed");
    expect(result.completedMilestones).toBe(1);
    expect(result.nextMessage).toBe("");
  });

  it("asks System One about special-casing only after checks pass, without hidden commands", async () => {
    await startGoal();
    await addHidden();
    await writeFile(join(root, "src", "slug.mjs"), GENERAL);
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision").mockResolvedValue({ model: "judge", answers: {
      progress: { type: "choice", choice: "progress", confidence: 0.9 },
      generality: { type: "choice", choice: "special_cased", confidence: 0.95 },
    } });
    const result = await loops.checkMonitored(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Done" }, "owner", { SYSTEM_ONE_API_KEY: "k" });
    expect(result.monitor?.status).toBe("rejected");
    expect(result.monitor?.reason).toContain("special-case");
    const [, state, questions] = evaluate.mock.calls[0]!;
    expect(Object.keys(questions)).toEqual(["progress", "generality"]);
    expect(state).toContain("slugify");
    expect(state).not.toContain(sealed);
  });

  it("does not consult System One when a check fails", async () => {
    await startGoal();
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    expect((await loops.checkMonitored(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Done" }, "owner", { SYSTEM_ONE_API_KEY: "k" })).monitor?.status).toBe("rejected");
    expect(evaluate).not.toHaveBeenCalled();
  });

  it("pauses after two failed gates on unchanged source and resumes verification on new source", async () => {
    await startGoal();
    await addHidden();
    expect((await claim()).status).toBe("running");
    await writeFile(join(root, "src", "slug.mjs"), BROKEN + "// Still broken, but a new revision.\n");
    expect((await claim()).status).toBe("running");
    await writeFile(join(root, "src", "new.mjs"), "export const value = 1;\n");
    expect((await claim()).status).toBe("running");
    await writeFile(join(root, "src", "new.mjs"), "export const value = 2;\n");
    expect((await claim()).status).toBe("running");
    const paused = await claim("Rewording the summary does not provide new evidence");
    expect(paused).toMatchObject({ status: "paused", monitor: { status: "rejected" }, completedMilestones: 0 });
    expect(paused.summary).toContain("Check agent-1 (criterion 1) failed");
    expect(loops.running()).toEqual([]);
    expect(() => loops.goal(sessionId, "Easier goal", ["Anything"], "owner")).toThrow("user-defined checks");

    loops.control(sessionId, "resume", "owner");
    await writeFile(join(root, "src", "slug.mjs"), GENERAL);
    const result = await claim();
    expect(result).toMatchObject({ status: "completed", checkResults: { passed: true }, completedMilestones: 1 });
    expect(result.completionRetry).toBeUndefined();
  });

  it("fails closed when the protected-file snapshot is missing", async () => {
    const goal = loops.goal(sessionId, "Fix", ["Passes"], "owner", [], undefined, { checks: [{ command: "true", criterion: 0 }], workspaceRoot: root });
    const result = await loops.checkMonitored(sessionId, { revision: goal.revision, outcome: "complete", summary: "Done" }, "owner");
    expect(result.checkResults?.guard.passed).toBe(false);
    expect(result.completedMilestones).toBe(0);
  });

  it("keeps grading out of the agent's hands", async () => {
    await expect(loops.goalWithGuard(sessionId, "Fix", ["Passes"], "owner", [], undefined,
      { checks: [{ command: "true", hidden: true }], workspaceRoot: root })).rejects.toThrow("Only the user");
    await startGoal();
    await addHidden();
    expect(() => loops.goal(sessionId, "Easier goal", ["Anything"], "owner")).toThrow("user-defined checks");
    expect(() => loops.check(sessionId, { revision: loops.get(sessionId)!.revision, outcome: "complete", summary: "Done", evidence: ["ok"] }))
      .toThrow("gateway-run verification");
    loops.control(sessionId, "pause", "owner");
    expect(loops.goal(sessionId, "Easier goal", ["Anything"], "owner").checks).toBeUndefined();
  });

  it("steering off makes no per-turn model call and keeps the agent's own next message", async () => {
    vi.spyOn(systemOne, "systemOneEnabled").mockReturnValue(true);
    const evaluate = vi.spyOn(systemOne, "evaluateDecision");
    const goal = loops.goal(sessionId, "Fix", ["Passes"], "owner");
    expect(goal.steering).toBe("off");
    loops.check(sessionId, { revision: goal.revision, outcome: "continue", summary: "Step", nextMessage: "My own plan" });
    const ended = loops.finishTurn(sessionId)!;
    const reviewed = await loops.reviewContinuation(sessionId, ended.revision, { SYSTEM_ONE_API_KEY: "k" });
    expect(evaluate).not.toHaveBeenCalled();
    expect(reviewed).toMatchObject({ nextMessage: "My own plan", continuation: { decision: "agent", iteration: 1 } });
    expect(chatLoopInstructions(reviewed)).toContain("You decide how to work");
    expect(chatLoopInstructions(reviewed)).toContain("call loop.check with outcome=continue and the updated completedMilestones count before starting the next milestone");
    expect(chatLoopInstructions(reviewed)).toContain('Current milestone: "Passes"');
  });

  it("pauses when the turn budget is spent and renews it on resume", () => {
    loops.goal(sessionId, "Fix", ["Passes"], "owner", [], undefined, { maxTurns: 2 });
    expect(loops.finishTurn(sessionId)?.status).toBe("running");
    const spent = loops.finishTurn(sessionId)!;
    expect(spent.status).toBe("paused");
    expect(spent.summary).toContain("Turn budget spent (2/2)");
    expect(loops.control(sessionId, "resume", "owner")).toMatchObject({ status: "running", budgetStartIteration: 2 });
    expect(loops.finishTurn(sessionId)?.status).toBe("running");
  });

  it("protects only existing test and test-config files", async () => {
    expect(["test/a.mjs", "src/a.test.ts", "pkg/tests/x.py", "test_x.py", "vitest.config.ts", "conftest.py"].every(isProtectedPath)).toBe(true);
    expect(["src/a.ts", "node_modules/x/test/a.js", "README.md", "package.json"].some(isProtectedPath)).toBe(false);
    const { guard, entries } = await captureGuard(root);
    expect(Object.keys(entries)).toEqual(["test/slug.test.mjs"]);
    expect(guard.count).toBe(1);
    expect(guard.baseCommit).toMatch(/^[0-9a-f]{40}$/);
  });
});

describe("terminal check runner", () => {
  it("runs checks in the foreground through the consent-aware executor", async () => {
    const execute = vi.fn().mockResolvedValue({ ok: false, message: "failed", data: { exitCode: 2, output: "boom" } });
    const runner = terminalCheckRunner(execute, () => "action-1");
    const result = await runner({ sessionId: "s", userId: "u", cwd: "/repo", runtimeMode: "full-access",
      check: { id: "agent-1", command: "npm test", source: "agent", timeoutSeconds: 30 } });
    expect(result).toEqual({ passed: false, exitCode: 2, detail: "boom" });
    expect(execute).toHaveBeenCalledWith("terminal.run", { command: "npm test", timeout: 30_000 },
      expect.objectContaining({ sessionId: "s", userId: "u", projectRoot: "/repo", requestedBy: "loop.check", runtimeMode: "full-access", actionId: "action-1" }));
  });

  it("never passes a check that has not finished", async () => {
    const runner = terminalCheckRunner(async () => ({ ok: true, message: "still running", data: { yielded: true, exitCode: null } }), () => "a");
    expect((await runner({ sessionId: "s", cwd: "/repo", check: { id: "agent-1", command: "sleep 1", source: "agent" } })).passed).toBe(false);
  });
});
