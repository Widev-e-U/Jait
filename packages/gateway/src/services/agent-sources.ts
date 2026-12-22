import type { ApprovedResponsibility } from "@jait/shared";
import type { ServerDeps } from "../server.js";
import type { MessengerService } from "./messenger-service.js";
import { AgentWork, digest, sourceTools, type Work } from "./agent-work.js";
import { uuidv7 } from "../db/uuidv7.js";

interface Snapshot {
  id: string;
  revision: string;
  evidence: string;
  start?: number;
}
interface Source {
  user_id: string;
  resource: string;
  source: string;
  rule: string;
  cursor: string | null;
  synced_ms: number | null;
}
type Cursor = [string, string][];
const external = ["calendar", "email", "messenger"];
// Connector credentials stay in their existing owner-scoped services. No user
// supplied endpoint, tool name, write operation or generic proxy is accepted.
export class AgentSources {
  private cache = new Map<string, Snapshot[]>();
  private active = new Set<string>();
  private closed = false;
  constructor(readonly store: AgentWork, readonly deps: Pick<ServerDeps, "emailService" | "calendarService">,
    readonly messenger?: Pick<MessengerService, "snapshot">) {}

  close() { this.closed = true; this.cache.clear(); }
  available() {
    return ["manual", "webhook", "memory", "reminder", "job", ...(this.messenger ? ["messenger"] : []),
      ...(this.deps.emailService ? ["email"] : []), ...(this.deps.calendarService ? ["calendar"] : [])];
  }
  private messages(user: string, rule: ApprovedResponsibility) {
    if (!this.messenger) throw new Error("Messenger unavailable");
    const s = this.messenger.snapshot(user, rule.resource);
    if (s.selectedRoomId !== rule.resource || !s.assistantAccess || s.status !== "ready" || s.session?.userId !== rule.accountId ||
        !s.rooms.some(r => r.id === rule.resource && r.membership === "join" && !r.hidden)) {
      throw new Error("Messenger unavailable");
    }
    return s.messages.filter(m => !m.own && !m.pending && !m.failed && !m.unableToDecrypt).slice(-200);
  }
  allowed(user: string, rule: ApprovedResponsibility) {
    if (this.store.sql("denied").get(user, sourceTools[rule.source], rule.peers.length)) return false;
    if (rule.source === "messenger") {
      try { this.messages(user, rule); } catch { return false; }
    }
    return this.available().includes(rule.source);
  }

  private async fetch(user: string, rule: ApprovedResponsibility): Promise<Snapshot[]> {
    if (rule.source === "calendar" && this.deps.calendarService) {
      const now = this.store.clock();
      const { events, account } = await this.deps.calendarService.listEvents(user, rule.accountId, {
        calendarId: rule.resource, limit: 250, timeMin: new Date(now).toISOString(),
        timeMax: new Date(now + 7 * 86400000).toISOString(),
      });
      if (account.userId !== user || account.id !== rule.accountId || events.length >= 250) throw new Error("Incomplete calendar");
      return events.filter(e => e.calendarId === rule.resource && e.status !== "cancelled" && Date.parse(e.start) > now)
        .map(e => {
          const evidence = JSON.stringify([e.title, e.start, e.end, e.location, e.description.slice(0, 3000)]);
          return { id: e.id, start: Date.parse(e.start), revision: digest(evidence), evidence };
        });
    }
    if (rule.source === "email" && this.deps.emailService) {
      const { messages, account } = await this.deps.emailService.listMessages(user, rule.accountId, { folder: "inbox", limit: 50 });
      if (account.userId !== user || account.id !== rule.accountId) throw new Error("Mailbox unavailable");
      return messages.filter(m => !m.isDraft).map(m => ({ id: m.id, revision: m.id,
        evidence: JSON.stringify([m.from, m.subject, m.date, m.snippet]) }));
    }
    if (rule.source !== "messenger") throw new Error("Source unavailable");
    return this.messages(user, rule).map(m => ({ id: m.id, revision: digest(m.body),
      evidence: JSON.stringify([m.sender, m.timestamp, m.body.slice(0, 4000)]) }));
  }

  async sync() {
    const rows = this.store.sql("sources").all(this.store.clock()) as Source[];
    const keys = new Set(rows.map(r => JSON.stringify([r.user_id, r.source, r.resource])));
    for (const key of this.cache.keys()) if (!keys.has(key)) this.cache.delete(key);
    const tasks = [];
    for (const row of rows) {
      if (this.closed || this.active.size >= 4) break;
      const key = JSON.stringify([row.user_id, row.source, row.resource]);
      if (this.active.has(key) || (this.cache.has(key) && this.store.clock() - (row.synced_ms ?? 0) < (row.source === "messenger" ? 5000 : 60000))) continue;
      this.active.add(key);
      tasks.push(this.refresh(row, key).finally(() => this.active.delete(key)));
    }
    await Promise.all(tasks);
  }

  private async refresh(row: Source, key: string) {
    const { user_id: user, source, resource } = row;
    const rule: ApprovedResponsibility = JSON.parse(row.rule);
    const store = this.store;
    const args = [user, source, resource];
    try {
      if (!this.allowed(user, rule)) throw new Error("Access denied");
      const items = await this.fetch(user, rule);
      if (this.closed || !store.sql("register").get(...args) || !this.allowed(user, rule)) return;
      const last = row.cursor ? JSON.parse(row.cursor) as Cursor | null : null;
      const before = new Map(last);
      const after = new Map(items.map(item => [item.id, item.revision]));
      const gap = source !== "calendar" && !!last?.length && items.length >= (source === "email" ? 50 : 200) &&
        !items.some(i => before.has(i.id));
      store.atomic(() => {
        for (const item of items) {
          if ((source !== "calendar" && !last) || before.get(item.id) === item.revision) continue;
          store.ingest({ user, source, resource, item: item.id, revision: source === "calendar" ? uuidv7() : item.revision, start: item.start });
        }
        if (source === "calendar") for (const item of before.keys()) {
          if (!after.has(item)) store.ingest({ user, source, resource, item, revision: uuidv7(), cancelled: true });
        }
        store.sql("saveCursor").run(...args, JSON.stringify([...after]), store.clock(), gap ? "History gap" : null);
      });
      this.cache.set(key, items);
    } catch {
      this.cache.delete(key);
      if (!this.closed) store.sql("saveCursor").run(...args, row.cursor ?? "null", store.clock(), "Sync unavailable");
    }
  }

  evidence(work: Work) {
    if (!this.allowed(work.user, work.rule)) throw new Error("Grant unavailable");
    if (!external.includes(work.rule.source)) return this.store.evidence(work);
    const item = this.cache.get(JSON.stringify([work.user, work.rule.source, work.resource]))?.find(i => i.id === work.item);
    if (!item || (item.start !== undefined && item.start <= this.store.clock())) throw new Error("Item unavailable");
    if (work.rule.source === "messenger" && !this.messages(work.user, work.rule).some(m => m.id === item.id && digest(m.body) === item.revision)) {
      throw new Error("Message changed");
    }
    return item.evidence.slice(0, 6000);
  }
}
