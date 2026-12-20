/**
 * Session state service — per-session key-value store for UI and app state.
 *
 * Each entry is (session_id, key) → JSON value.
 * Keys are namespaced strings like "project.panel", "terminal.visible", etc.
 */
import { and, eq, inArray, sql } from "drizzle-orm";
import type { JaitDB } from "../db/connection.js";
import { sessionEvents, sessionState } from "../db/schema.js";

export const CONSUMED_QUEUE_IDS_STATE_KEY = "chat.consumedQueueIds";

export class SessionStateService {
  constructor(private db: JaitDB) {}

  /**
   * Get state values for a session.
   * @param sessionId  The session to read from.
   * @param keys       Optional list of keys to filter. Omit for all keys.
   * @returns          Record mapping key → parsed JSON value (or null).
   */
  get(sessionId: string, keys?: string[]): Record<string, unknown> {
    const rows = keys?.length
      ? this.db
          .select()
          .from(sessionState)
          .where(
            and(
              eq(sessionState.sessionId, sessionId),
              inArray(sessionState.key, keys),
            ),
          )
          .all()
      : this.db
          .select()
          .from(sessionState)
          .where(eq(sessionState.sessionId, sessionId))
          .all();

    const result: Record<string, unknown> = {};
    for (const row of rows) {
      try {
        result[row.key] = row.value ? JSON.parse(row.value) : null;
      } catch {
        result[row.key] = row.value;
      }
    }
    if (Object.hasOwn(result, "queued_messages")) {
      result.queued_messages = this.removeDeliveredMessages(sessionId, result.queued_messages);
    }
    return result;
  }

  private removeDeliveredMessages(sessionId: string, value: unknown): unknown {
    if (!Array.isArray(value) || value.length === 0) return value;
    const saved = this.get(sessionId, [CONSUMED_QUEUE_IDS_STATE_KEY])[CONSUMED_QUEUE_IDS_STATE_KEY];
    const consumed = new Set<string>(Array.isArray(saved) ? saved.filter((id): id is string => typeof id === "string") : []);
    const entries = value.map((entry: unknown) => {
      const row = entry && typeof entry === "object" ? entry as Record<string, unknown> : {};
      return {
        entry,
        id: typeof row.id === "string" ? row.id.trim() : "",
        steerId: typeof row.steerQueuedMessageId === "string" ? row.steerQueuedMessageId.trim() : "",
      };
    });

    // Older gateways could save a pending row after delivering its steer, without
    // persisting the receipt. Match those rows against the durable steering events.
    const unresolvedSteerIds = entries
      .filter(({ id, steerId }) => steerId && !consumed.has(steerId) && !consumed.has(id))
      .map(({ steerId }) => steerId);
    if (unresolvedSteerIds.length > 0) {
      const steerId = sql<string>`CASE WHEN json_valid(${sessionEvents.payload}) THEN json_extract(${sessionEvents.payload}, '$.queuedMessageId') END`;
      const receipts = this.db.selectDistinct({ steerId }).from(sessionEvents).where(and(
        eq(sessionEvents.sessionId, sessionId),
        eq(sessionEvents.type, "steering"),
        sql`${steerId} IN (SELECT value FROM json_each(${JSON.stringify(unresolvedSteerIds)}))`,
      )).all();
      for (const receipt of receipts) {
        consumed.add(receipt.steerId);
        consumed.add(`steer-${receipt.steerId}`);
      }
    }

    const remaining = entries.filter(({ id, steerId }) => !consumed.has(id) && !consumed.has(steerId));
    if (remaining.length === entries.length) return value;
    return remaining.length ? remaining.map(({ entry }) => entry) : null;
  }

  getByKey(key: string): Array<{ sessionId: string; value: unknown; updatedAt: string }> {
    const rows = this.db
      .select()
      .from(sessionState)
      .where(eq(sessionState.key, key))
      .all();

    return rows.map((row) => {
      let value: unknown = null;
      try {
        value = row.value ? JSON.parse(row.value) : null;
      } catch {
        value = row.value;
      }
      return { sessionId: row.sessionId, value, updatedAt: row.updatedAt };
    });
  }

  /**
   * Upsert one or more state entries for a session.
   * Send `null` as a value to delete that key.
   * Return the canonical values for callers that broadcast the update.
   */
  set(sessionId: string, entries: Record<string, unknown>) {
    if (Object.hasOwn(entries, "queued_messages")) {
      entries = { ...entries, queued_messages: this.removeDeliveredMessages(sessionId, entries.queued_messages) };
    }
    const now = new Date().toISOString();

    for (const [key, value] of Object.entries(entries)) {
      if (value === null || value === undefined) {
        // Delete the key
        this.db
          .delete(sessionState)
          .where(
            and(
              eq(sessionState.sessionId, sessionId),
              eq(sessionState.key, key),
            ),
          )
          .run();
      } else {
        // Upsert — try insert, on conflict update
        const serialized = JSON.stringify(value);
        const existing = this.db
          .select()
          .from(sessionState)
          .where(
            and(
              eq(sessionState.sessionId, sessionId),
              eq(sessionState.key, key),
            ),
          )
          .get();

        if (existing) {
          this.db
            .update(sessionState)
            .set({ value: serialized, updatedAt: now })
            .where(
              and(
                eq(sessionState.sessionId, sessionId),
                eq(sessionState.key, key),
              ),
            )
            .run();
        } else {
          this.db
            .insert(sessionState)
            .values({ sessionId, key, value: serialized, updatedAt: now })
            .run();
        }
      }
    }
    return entries;
  }

  /** Delete all state for a session (e.g. on session delete). */
  deleteAll(sessionId: string) {
    this.db
      .delete(sessionState)
      .where(eq(sessionState.sessionId, sessionId))
      .run();
  }
}
