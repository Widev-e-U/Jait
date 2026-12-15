import { and, eq, sql } from "drizzle-orm";
import { alias } from "drizzle-orm/sqlite-core";
import type { JaitDB } from "../db/index.js";
import { chatHistoryCheckpoints as checkpoints, messages } from "../db/schema.js";

export interface HistoryCheckpoint {
  firstRetainedId: string;
  sourcePromptId: string;
  summarizedPrompts: number;
  summary: string;
}

function validSummary(text: string): boolean {
  return typeof text === "string" && text.length <= 256_000 &&
    text.startsWith("[conversation-summary]\n") && text.endsWith("\n[/conversation-summary]");
}

export function saveHistoryCheckpoint(db: JaitDB, sessionId: string, userId: string, checkpoint: HistoryCheckpoint) {
  if (!validSummary(checkpoint.summary)) return false;
  const { firstRetainedId, sourcePromptId, summary, summarizedPrompts } = checkpoint;
  const row = { userId, firstRetainedId, sourcePromptId, summary: JSON.stringify({ summary, summarizedPrompts }) };
  db.insert(checkpoints).values({ sessionId, ...row })
    .onConflictDoUpdate({ target: checkpoints.sessionId, set: row }).run();
  return true;
}

/** Both prompts must still exist in this chat in transcript order. Never
 * derive the boundary from an array offset: a single row can replay many tools. */
export function loadHistoryCheckpoint(db: JaitDB, sessionId: string, userId: string) {
  const prompt = alias(messages, "source_prompt");
  const checkpoint = db.select({
    firstRetainedId: messages.id,
    createdAt: messages.createdAt,
    summary: checkpoints.summary,
  }).from(checkpoints)
    .innerJoin(messages, eq(messages.id, checkpoints.firstRetainedId))
    .innerJoin(prompt, eq(prompt.id, checkpoints.sourcePromptId))
    .where(and(
      eq(checkpoints.sessionId, sessionId), eq(checkpoints.userId, userId),
      eq(messages.sessionId, sessionId), eq(messages.role, "user"),
      eq(prompt.sessionId, sessionId), eq(prompt.role, "user"),
      sql`(${messages.createdAt}, ${messages.id}) <= (${prompt.createdAt}, ${prompt.id})`,
    )).get();
  if (!checkpoint) return;
  // Plain summaries written without the prompt count can still be replayed.
  if (validSummary(checkpoint.summary)) return { ...checkpoint, summarizedPrompts: 0 };
  try {
    const { summary, summarizedPrompts } = JSON.parse(checkpoint.summary);
    if (validSummary(summary) && Number.isSafeInteger(summarizedPrompts) && summarizedPrompts >= 0) {
      return { ...checkpoint, summary: summary as string, summarizedPrompts: summarizedPrompts as number };
    }
  } catch { /* Corrupt checkpoints are cache misses. */ }
}
