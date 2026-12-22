import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { responsibilitySchema } from "@jait/shared";
import { migrateDatabase, openDatabase } from "../db/connection.js";
import fixture from "../../../../tests/contract/agent-work.json" with { type: "json" };
import { AgentSources } from "./agent-sources.js";
import { AgentRunner } from "./agent-runner.js";
import { AgentWork } from "./agent-work.js";

describe("private agent work", () => {
  let store: AgentWork;
  let now: number;
  let id: string;
  const claim = () => store.claim(["webhook", "manual", "calendar"])!;
  const emit = (revision: string) => store.ingest({ user: "owner", source: "webhook", resource: id, item: "meeting", revision });
  beforeEach(async () => {
    now = fixture.now;
    const { sqlite } = await openDatabase(":memory:");
    migrateDatabase(sqlite);
    store = new AgentWork(sqlite, () => now);
    for (const agent of ["manager", "scheduler", "accounts"]) {
      sqlite.prepare("INSERT INTO persona_agents VALUES(?,?,?,?)").run(agent, "owner",
        JSON.stringify({ providerId: "jait", reportsToId: agent === "manager" ? null : "manager" }), "v1");
    }
    sqlite.exec("INSERT INTO team_rooms VALUES('room','owner','manager','{}')");
    id = store.create("owner", "manager", responsibilitySchema.parse(fixture.rule))!.id;
  });
  afterEach(() => store.db.close());

  it("collects two private specialist answers and resumes once without a repository", () => {
    expect(emit("first")).toBe(true);
    expect(emit("first")).toBe(false);
    const first = claim();
    store.finish(first, JSON.stringify(fixture.consult));
    const a = claim(), b = claim();
    expect(new Set([a.agent, b.agent])).toEqual(new Set(fixture.rule.peers));
    store.finish(a, JSON.stringify(fixture.answer));
    expect(claim()).toBeUndefined();
    store.finish(b, JSON.stringify(fixture.answer));
    const review = claim();
    expect(review.answers).toHaveLength(2);
    expect(review.thread).toBe(first.thread);
    expect(review.note).toBe(fixture.consult.note);
    store.finish(review, JSON.stringify(fixture.answer));
    expect(claim()).toBeUndefined();
    expect(store.db.prepare("SELECT working_directory FROM agent_threads").all()).toEqual(
      Array(3).fill({ working_directory: null }));
  });

  it("runs a full private team turn and discards results after revocation", async () => {
    const sources = new AgentSources(store, {});
    const prompts: string[] = [];
    const runner = new AgentRunner(sources, async (_work, _policy, input) => {
      prompts.push(input);
      if (prompts.length === 5) store.sql("edit").get(1, id, "owner", "manager", 1);
      return JSON.stringify(prompts.length === 1 ? fixture.consult : fixture.answer);
    }, () => { throw new Error("Unexpected sweep error"); });
    try {
      emit("initial");
      for (let i = 0; i < 4; i++) await runner.drain();
      expect(prompts).toHaveLength(4);
      expect(prompts[3]).toContain(fixture.answer.result);
      expect(store.db.prepare("SELECT count(*) AS n FROM session_state WHERE key='thread.generalWork'").get()).toEqual({ n: 3 });
      emit("updated");
      await runner.drain();
      expect(prompts).toHaveLength(5);
      expect(store.db.prepare("SELECT count(*) AS n FROM agent_thread_activities").get()).toEqual({ n: 4 });
    } finally { runner.close(); }
  });

  it("retains the last answer when the coordinator is already running", () => {
    emit("first");
    const first = claim();
    store.finish(first, JSON.stringify(fixture.consult));
    const a = claim(), b = claim();
    store.finish(a, JSON.stringify(fixture.answer));
    emit("changed");
    const early = claim();
    expect(early.answers).toHaveLength(1);
    store.finish(b, JSON.stringify(fixture.answer));
    store.finish(early, JSON.stringify(fixture.wait));
    const final = claim();
    expect(final.answers).toHaveLength(2);
    store.finish(final, JSON.stringify(fixture.answer));
    expect(claim()).toBeUndefined();
  });

  it("moves and cancels calendar wakes without retaining the old deadline", async () => {
    store.db.exec("INSERT INTO calendar_accounts(id,user_id,provider,email,created_at,updated_at) VALUES('cal','owner','google','test@example.org','now','now')");
    const rule = responsibilitySchema.parse({ source: "calendar", accountId: "cal", resource: "primary", purpose: "Brief" });
    expect(store.create("owner", "manager", rule)).toBeTruthy();
    let events = [{ id: "meeting", calendarId: "primary", title: "Brief", start: new Date(now + 3600000).toISOString(), description: "" }];
    const sources = new AgentSources(store, { calendarService: { listEvents: async () => ({ events, account: { userId: "owner", id: "cal" } }) } } as unknown as AgentSources["deps"]);
    await sources.sync();
    expect(store.list("owner", "manager").work[0]?.dueAt).toBe(now + 1800000);
    now += 1800000;
    events[0]!.start = new Date(now + 3600000).toISOString();
    await sources.sync();
    expect(claim()).toBeUndefined();
    expect(store.list("owner", "manager").work[0]?.dueAt).toBe(now + 1800000);
    events = [];
    now += 1800000;
    await sources.sync();
    expect(store.list("owner", "manager").work[0]?.state).toBe("cancelled");
    expect(claim()).toBeUndefined();
  });

  it("baselines Messenger and drops inaccessible or encrypted content", async () => {
    const rule = responsibilitySchema.parse({ source: "messenger", accountId: "matrix", resource: "room", purpose: "Summarize" });
    const snapshot = { selectedRoomId: "room", assistantAccess: true, status: "ready", session: { userId: "matrix" },
      rooms: [{ id: "room", membership: "join" }], messages: [{ id: "old", body: "Old", unableToDecrypt: false }] };
    const sources = new AgentSources(store, {}, { snapshot: () => snapshot } as unknown as AgentSources["messenger"]);
    store.create("owner", "manager", rule);
    await sources.sync();
    expect(store.list("owner", "manager").work).toHaveLength(0);
    snapshot.messages.push({ id: "new", body: "Visible", unableToDecrypt: false }, { id: "locked", body: "Hidden", unableToDecrypt: true });
    now += 6000;
    await sources.sync();
    expect(store.list("owner", "manager").work).toHaveLength(1);
    const work = store.claim(sources.available())!;
    expect(sources.evidence(work)).toContain("Visible");
    snapshot.assistantAccess = false;
    expect(() => sources.evidence(work)).toThrow();
  });

  it("baselines the inbox and checks ownership before reading new mail", async () => {
    store.db.exec("INSERT INTO email_accounts(id,user_id,provider,email,created_at,updated_at) VALUES('mail','owner','google','test@example.org','now','now')");
    const rule = responsibilitySchema.parse({ source: "email", accountId: "mail", purpose: "Triage" });
    const account = { userId: "owner", id: "mail" };
    const messages = [{ id: "old", snippet: "old" }];
    const sources = new AgentSources(store, { emailService: { listMessages: async () => ({ messages, account }) } } as unknown as AgentSources["deps"]);
    store.create("owner", "manager", rule);
    await sources.sync();
    expect(store.list("owner", "manager").work).toHaveLength(0);
    messages.push({ id: "new", snippet: "new" });
    now += 61000;
    await sources.sync();
    const work = store.claim(sources.available())!;
    expect(sources.evidence(work)).toContain("new");
    account.userId = "other";
    now += 61000;
    await sources.sync();
    expect(() => sources.evidence(work)).toThrow();
  });

  it("routes only chat memories with captured ownership and invalidates deleted evidence", () => {
    now = Date.now() - 1000;
    store.db.exec(`INSERT INTO sessions(id,user_id,created_at,last_active_at) VALUES
      ('mine','owner','now','now'),('theirs','other','now','now')`);
    const rule = responsibilitySchema.parse({ source: "memory", resource: "mine", purpose: "Watch decisions" });
    expect(store.create("owner", "manager", { ...rule, resource: "theirs" })).toBeNull();
    store.create("owner", "manager", rule);
    store.db.exec(`INSERT INTO memories(id,scope,content,source_type,source_id,source_surface,embedding,created_at,updated_at) VALUES
      ('other','user','Unrelated','agent','theirs','chat','[]','now','now'),
      ('own','user','Approved','agent','mine','chat','[]','now','now')`);
    now = Date.now() + 1000;
    expect(store.list("owner", "manager").work).toHaveLength(1);
    const work = store.claim(["memory"])!;
    expect(store.evidence(work)).toBe("Approved");
    store.db.exec("DELETE FROM memories WHERE id='own'");
    expect(store.finish(work, JSON.stringify(fixture.answer))).toBe(false);
    expect(store.list("owner", "manager").work).toHaveLength(0);
  });

  it("wakes on reminder edits and exposes job status without raw output", () => {
    now = Date.now() - 1000;
    store.db.exec(`INSERT INTO reminders(id,user_id,content,created_at,updated_at) VALUES('r','owner','Before','now','now');
      INSERT INTO scheduled_jobs(id,user_id,name,cron,tool_name,created_at,updated_at) VALUES('j','owner','job','* * * * *','test','now','now');
      INSERT INTO scheduled_job_runs(id,job_id,started_at) VALUES('run','j','now')`);
    for (const [source,resource] of [["reminder","r"],["job","j"]]) {
      expect(store.create("owner", "manager", responsibilitySchema.parse({ source, resource, purpose: "Monitor" }))).toBeTruthy();
    }
    store.db.exec(`UPDATE reminders SET content='Revised' WHERE id='r';
      UPDATE scheduled_job_runs SET status='completed',output='Private output' WHERE id='run'`);
    now = Date.now() + 1000;
    const reminder = store.claim(["reminder"])!;
    expect(store.evidence(reminder)).toBe("Revised");
    store.finish(reminder, JSON.stringify(fixture.answer));
    expect(store.evidence(store.claim(["job"])!)).toBe("completed");
  });

  it("fences stale workers and preserves one follow-up during a burst", () => {
    emit("first");
    const old = claim();
    now += 121000;
    const replacement = new AgentWork(store.db, () => now).claim(["webhook"])!;
    expect(store.finish(old, JSON.stringify(fixture.answer))).toBe(false);
    for (let i=0; i<100; i++) emit(String(i));
    store.finish(replacement, JSON.stringify(fixture.wait));
    const next = claim();
    expect(next.changes).toBe(100);
    store.finish(next, JSON.stringify(fixture.wait));
    expect(claim()).toBeUndefined();
    now += 600000;
    expect(claim().id).toBe(next.id);
  });

  it("honours owner, revision, pause, membership, halt and budget", () => {
    emit("first");
    const first = claim();
    expect(store.list("other", "manager").work).toEqual([]);
    expect(store.sql("note").get("new", first.id, 0, "owner", "manager")).toBeTruthy();
    expect(store.sql("note").get("bad", first.id, 0, "owner", "manager")).toBeFalsy();
    expect(store.finish(first, JSON.stringify(fixture.answer))).toBe(false);
    expect(store.sql("edit").get(1, id, "owner", "manager", 1)).toBeTruthy();
    expect(claim()).toBeUndefined();
    store.sql("edit").get(0, id, "owner", "manager", 2);
    const restored = claim();
    store.db.exec("INSERT INTO agent_control(user_id,halted,updated_at) VALUES('owner',1,'now')");
    expect(store.finish(restored, JSON.stringify(fixture.answer))).toBe(false);
    expect(claim()).toBeUndefined();
    store.db.exec("UPDATE agent_control SET halted=0; UPDATE agent_usage SET runs=8");
    expect(claim()).toBeUndefined();
    now += 86400000;
    store.db.exec("DELETE FROM team_rooms");
    expect(claim()).toBeUndefined();
  });
});
