import { createHash, randomBytes } from "node:crypto";
import { z } from "zod";
import type { AgentSubscription, AgentWorkPage, ApprovedResponsibility } from "@jait/shared";
import type { SqliteDatabase } from "../db/connection.js";
import { uuidv7 } from "../db/uuidv7.js";
import queries from "./agent-work.json" with { type: "json" };

export const sourceTools = { calendar: "calendar_events", email: "email_list", messenger: "messenger.messages",
  job: "cron.list", memory: "memory.search", reminder: "memory.search", manual: "", webhook: "" };

export const autonomyEnabled = () => process.env.JAIT_AGENT_AUTONOMY === "1";
export const digest = (value: string) => createHash("sha256").update(value).digest("hex");
export const instruction = queries.instruction.join("\n");
export const sourceKey = (rule: ApprovedResponsibility, id: string) =>
  rule.accountId ? JSON.stringify([rule.accountId, rule.resource ?? "inbox"]) : rule.resource ?? id;

export interface Change {
  user: string;
  source: string;
  resource: string;
  item: string;
  revision: string;
  start?: number;
  cancelled?: boolean;
}
export interface Work {
  id: string;
  subscription: string;
  agent: string;
  ownerAgent: string;
  user: string;
  model: string | null;
  item: string;
  resource: string;
  rule: ApprovedResponsibility;
  version: number;
  profileVersion: string;
  generation: number;
  through: number;
  noteRevision: number;
  thread: string;
  note: string;
  request: string | null;
  persona: string | null;
  changes: number;
  answers: unknown[];
  peers: { id: string; manager: string | null; role: string | null }[];
  depth: number;
}
const outcome = z.object({
  note: z.string().max(4000),
  result: z.string().trim().min(1).max(12000),
  waitMinutes: z.number().int().min(5).max(1440).optional(),
  waitForEvent: z.boolean().optional(),
  questions: z.array(z.object({ agentId: z.string(), question: z.string().trim().min(1).max(1500) }).strict()).max(4).default([]),
}).strict();

export class AgentWork {
  constructor(readonly db: SqliteDatabase, readonly clock = Date.now) {}
  sql(key: keyof typeof queries) { return this.db.prepare(queries[key].join("\n")); }
  atomic<T>(fn: () => T) { return this.db.transaction(fn).immediate() as T; }

  validate(user: string, agent: string, rule: ApprovedResponsibility) {
    if (rule.peers.includes(agent) || (rule.expiresAt !== undefined && rule.expiresAt <= this.clock())) return false;
    const tool = sourceTools[rule.source];
    if (this.sql("denied").get(user, tool, rule.peers.length)) return false;
    for (const id of [agent, ...rule.peers]) {
      if (!this.sql("grant").get(id, user, rule.roomId ?? null, rule.roomId ?? null, tool, tool, rule.peers.length)) return false;
    }
    const table = { calendar: "calendar_accounts", email: "email_accounts", job: "scheduled_jobs",
      reminder: "reminders", memory: "sessions", manual: "", webhook: "", messenger: "" }[rule.source];
    return !table || !!this.db.prepare("SELECT 1 FROM " + table + " WHERE user_id=? AND id=?" +
      (rule.accountId ? " AND status='connected'" : "")).get(user, rule.accountId ?? rule.resource);
  }

  create(user: string, agent: string, rule: ApprovedResponsibility) {
    return this.atomic(() => {
      if (!this.validate(user, agent, rule)) return null;
      const id = uuidv7();
      const secret = rule.source === "webhook" ? randomBytes(32).toString("hex") : undefined;
      const resource = sourceKey(rule, id);
      this.sql("create").run(id, user, agent, rule.source, resource, JSON.stringify(rule), this.clock(), secret ? digest(secret) : null);
      if (rule.source === "manual") this.ingest({ user, resource, source: rule.source, item: id, revision: "1" });
      return { id, revision: 1, ...(secret ? { secret } : {}) };
    });
  }

  list(user: string, agent: string) {
    const rows = this.sql("subscriptions").all(user, agent) as (Omit<AgentSubscription, "rule"> & { rule: string })[];
    return {
      subscriptions: rows.map(r => ({ ...r, paused: !!r.paused, rule: JSON.parse(r.rule) as ApprovedResponsibility })),
      work: this.sql("work").all(user, agent) as AgentWorkPage[],
    };
  }

  ingest(e: Change) {
    return !!this.sql("event").get(e.user, e.source, e.resource, e.item, e.revision, this.clock(), e.start ?? null, Number(!!e.cancelled));
  }

  private read(id: string, now: number): Work | undefined {
    const row = this.sql("load").get(id, now, now) as { payload: string } | undefined;
    if (row) return JSON.parse(row.payload);
  }

  claim(sources: string[]) {
    return this.atomic(() => {
      const now = this.clock();
      this.sql("recover").run(now, now, now);
      const next = this.sql("next").get(JSON.stringify(sources), now, now, now, now, now) as { id: string } | undefined;
      if (!next) return;
      this.sql("claim").get(now, now, uuidv7(), next.id);
      return this.read(next.id, now);
    });
  }

  current(work: Work) {
    const row = this.read(work.id, this.clock());
    return row && row.generation === work.generation && row.version === work.version &&
      row.profileVersion === work.profileVersion && row.noteRevision === work.noteRevision &&
      JSON.stringify(row.peers) === JSON.stringify(work.peers);
  }

  evidence(work: Work) {
    const { user, resource, item } = work;
    const source = work.rule.source;
    if (source !== "memory" && source !== "reminder" && source !== "job") return null;
    const args = source === "reminder" ? [user, resource] : [user, resource, item];
    if (source === "memory") args.push(new Date(this.clock()).toISOString());
    const row = this.sql(source).get(...args) as { evidence: string } | undefined;
    if (!row) throw new Error("Source no longer available");
    return row.evidence;
  }

  fail(work: Work) {
    const now = this.clock();
    this.sql("fail").run("Source, model or checkpoint unavailable. Check access and retry.", now, now, work.id, work.generation, now);
  }

  finish(work: Work, answer: string) {
    const { note, result, questions, waitForEvent, waitMinutes } = outcome.parse(JSON.parse(answer));
    return this.atomic(() => {
      const now = this.clock();
      if (!this.current(work)) return false;
      for (const { agentId, question } of questions) {
        if (agentId === work.agent || !work.rule.peers.includes(agentId) ||
            !this.sql("ask").get(agentId, question, now, now, work.id, agentId)) throw new Error("Invalid or cyclic handoff");
      }
      const state = questions.length || waitForEvent || waitMinutes ? "waiting" : "done";
      const due = waitMinutes ? now + waitMinutes * 60000 : null;
      this.sql("finish").run(state, due, note, result, now, work.id, work.generation, work.noteRevision, now);
      const date = new Date(now).toISOString();
      this.sql("record").run(work.thread, work.user, work.agent, work.model, date, date, date);
      this.sql("activity").run(uuidv7(), work.thread, result.slice(0, 500),
        JSON.stringify({ role: "assistant", content: result, workId: work.id, through: work.through }), date);
      return true;
    });
  }
}

export function prompt(work: Work, evidence: unknown) {
  return JSON.stringify({ purpose: work.rule.purpose, persona: work.persona, agentId: work.agent,
    request: work.request, peers: work.depth < 3 ? work.peers : [], answers: work.answers,
    checkpoint: work.note, changes: work.changes, source: work.rule.source, evidence });
}
