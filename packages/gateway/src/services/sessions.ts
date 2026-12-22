/**
 * Session service — CRUD for sessions in SQLite.
 */
import { and, eq, desc, not, sql, isNull } from "drizzle-orm";
import { isSessionUnread } from "@jait/shared";
import type { AgentChatSummary, RuntimeMode } from "@jait/shared/types";
import type { JaitDB } from "../db/connection.js";
import { messageContextMetadata, messages, personaAgents, sessions, sessionState } from "../db/schema.js";
import { uuidv7 } from "../db/uuidv7.js";

export interface CreateSessionParams {
  userId?: string;
  projectId?: string | null;
  name?: string;
  projectPath?: string;
  metadata?: Record<string, unknown>;
}

export interface SessionForkLiveSnapshot {
  persona?: string;
  content: string;
  toolCalls?: string;
  segments?: string;
  thinking?: string;
}

export interface ForkSessionParams {
  userId: string;
  liveSnapshot?: SessionForkLiveSnapshot;
  purpose?: { kind: "manual" };
}

export class SessionService {
  constructor(private db: JaitDB) {}

  /** Count all of this owner's active unread chats, including off-page projects. */
  countUnread(userId: string): number {
    return this.db.select({
      lastActiveAt: sessions.lastActiveAt,
      viewedAt: sessions.viewedAt,
      createdAt: sessions.createdAt,
      metadata: sessions.metadata,
    }).from(sessions).where(and(eq(sessions.userId, userId), eq(sessions.status, "active")))
      .all().filter(isSessionUnread).length;
  }

  /** Create a new session. Returns the created session record. */
  create(params: CreateSessionParams = {}, transaction?: Pick<JaitDB, "insert">) {
    return this.insertSession(params, transaction);
  }

  createChat({ runtimeMode, ...params }: CreateSessionParams & { runtimeMode?: RuntimeMode }, transaction?: Pick<JaitDB, "insert">) {
    return this.insertSession(params, transaction, runtimeMode);
  }

  private insertSession(params: CreateSessionParams, transaction?: Pick<JaitDB, "insert">, runtimeMode?: RuntimeMode) {
    const id = uuidv7();
    const now = new Date().toISOString();

    const insert = (tx: Pick<JaitDB, "insert">) => {
      tx.insert(sessions).values({
        id,
        userId: params.userId ?? null,
        projectId: params.projectId ?? null,
        name: params.name ?? "New Chat",
        projectPath: params.projectPath ?? null,
        createdAt: now,
        lastActiveAt: now,
        viewedAt: now,
        status: "active",
        metadata: params.metadata ? JSON.stringify(params.metadata) : null,
      }).run();
      if (runtimeMode) {
        tx.insert(sessionState).values({
          sessionId: id,
          key: "chat.providerRuntimeMode",
          value: JSON.stringify(runtimeMode),
          updatedAt: now,
        }).run();
      }
    };
    if (transaction) insert(transaction);
    else this.db.transaction(insert);

    return this.getById(id)!;
  }

  /** Create an independent chat from an immutable snapshot of another chat. */
  fork(sourceSessionId: string, params: ForkSessionParams) {
    const source = this.getById(sourceSessionId, params.userId);
    if (!source) return null;

    const branchSessionId = uuidv7();
    const forkedAt = new Date().toISOString();
    let metadata: Record<string, unknown> = {};
    if (source.metadata) {
      try {
        metadata = JSON.parse(source.metadata) as Record<string, unknown>;
      } catch {
        metadata = {};
      }
    }
    delete metadata["loop"];
    delete metadata["loopHistory"];
    const purpose = params.purpose ?? { kind: "question" };
    metadata["branch"] = {
      ...purpose,
      parentSessionId: source.id,
      forkedAt,
    };

    const sourceRows = this.db.select().from(messages).where(eq(messages.sessionId, source.id))
      .orderBy(messages.createdAt, messages.id).all();
    const prefix = purpose.kind === "manual" ? "Fork" : "Question";

    // A streaming assistant checkpoint belongs to the in-flight parent turn.
    // Replace it with the exact live accumulator captured at fork time so the
    // branch sees one frozen partial answer rather than two competing copies.
    if (params.liveSnapshot) {
      for (let index = sourceRows.length - 1; index >= 0; index--) {
        const row = sourceRows[index]!;
        if (row.role === "system") continue;
        if (row.role === "assistant") sourceRows.splice(index, 1);
        break;
      }
    }

    this.db.transaction((tx) => {
      tx.insert(sessions).values({
        id: branchSessionId,
        userId: params.userId,
        projectId: source.projectId,
        name: `${prefix} · ${source.name?.trim() || "Chat"}`,
        projectPath: source.projectPath,
        createdAt: forkedAt,
        lastActiveAt: forkedAt,
        viewedAt: forkedAt,
        status: "active",
        metadata: JSON.stringify(metadata),
      }).run();

      for (const row of sourceRows) {
        const messageId = uuidv7();
        tx.insert(messages).values({
          id: messageId,
          sessionId: branchSessionId,
          role: row.role,
          authorUserId: row.authorUserId,
          content: row.content,
          toolCalls: row.toolCalls,
          segments: row.segments,
          contextFlow: row.contextFlow,
          thinking: row.thinking,
          persona: row.persona,
          createdAt: row.createdAt,
        }).run();
        if (row.contextFlow) {
          tx.insert(messageContextMetadata).values({
            messageId,
            hasMemoryProvenance:
              row.contextFlow.includes('"injectedIds":[')
              && !row.contextFlow.includes('"injectedIds":[]'),
          }).run();
        }
      }

      if (params.liveSnapshot) {
        tx.insert(messages).values({
          id: uuidv7(),
          sessionId: branchSessionId,
          role: "system",
          content: "Forked while the parent response was still running. The following assistant progress is an incomplete snapshot.",
          createdAt: forkedAt,
        }).run();
        const hasLiveAssistant = Boolean(
          params.liveSnapshot.content
          || params.liveSnapshot.thinking
          || params.liveSnapshot.toolCalls
          || params.liveSnapshot.segments,
        );
        if (hasLiveAssistant) {
          tx.insert(messages).values({
            id: uuidv7(),
            sessionId: branchSessionId,
            role: "assistant",
            content: params.liveSnapshot.content,
            toolCalls: params.liveSnapshot.toolCalls ?? null,
            segments: params.liveSnapshot.segments ?? null,
            thinking: params.liveSnapshot.thinking ?? null,
            persona: params.liveSnapshot.persona ?? null,
            createdAt: new Date(Date.parse(forkedAt) + 1).toISOString(),
          }).run();
        }
      }
    });

    return this.getById(branchSessionId, params.userId)!;
  }

  /** Count sessions (optionally by status) without materializing rows. */
  count(status?: string): number {
    if (status) {
      const row = this.db
        .select({ n: sql<number>`count(*)` })
        .from(sessions)
        .where(eq(sessions.status, status))
        .get();
      return row?.n ?? 0;
    }
    const row = this.db.select({ n: sql<number>`count(*)` }).from(sessions).get();
    return row?.n ?? 0;
  }

  /** Include direct agent chats independently of the personal/project sidebar page. */
  listAgentChats(userId: string): AgentChatSummary[] {
    const latestPreview = this.db.select({ content: sql<string>`substr(trim(${messages.content}), 1, 240)` })
      .from(messages)
      .where(and(
        eq(messages.sessionId, sessions.id),
        sql`${messages.role} in ('user', 'assistant')`,
        sql`trim(${messages.content}) <> ''`,
      ))
      .orderBy(desc(messages.createdAt), desc(messages.id)).limit(1);

    return this.db.select({
      id: sessions.id,
      projectId: sessions.projectId,
      createdAt: sessions.createdAt,
      lastActiveAt: sessions.lastActiveAt,
      viewedAt: sessions.viewedAt,
      metadata: sessions.metadata,
      preview: sql<string | null>`(${latestPreview})`,
    }).from(personaAgents)
      .innerJoin(sessions, eq(sessions.id, sql`json_extract(${personaAgents.data}, '$.chatSessionId')`))
      .where(and(eq(personaAgents.userId, userId), eq(sessions.userId, userId), eq(sessions.status, "active")))
      .all();
  }

  /** List sessions, newest first. Apply scope before the optional limit. */
  list(status?: string, userId?: string, limit?: number, personalOnly = false) {
    const normalizedLimit =
      typeof limit === "number" && Number.isFinite(limit) && limit > 0
        ? Math.floor(limit)
        : undefined;
    const conditions = [];
    if (status) conditions.push(eq(sessions.status, status));
    if (userId) conditions.push(eq(sessions.userId, userId));
    if (personalOnly) conditions.push(isNull(sessions.projectId));
    const query = this.db
      .select()
      .from(sessions)
      .where(and(...conditions))
      .orderBy(desc(sessions.lastActiveAt));
    return normalizedLimit ? query.limit(normalizedLimit).all() : query.all();
  }

  listByProject(projectId: string, status?: string, userId?: string, limit?: number) {
    const normalizedLimit =
      typeof limit === "number" && Number.isFinite(limit) && limit > 0
        ? Math.floor(limit)
        : undefined;
    let query = this.db.select().from(sessions).where(eq(sessions.projectId, projectId)).$dynamic();
    if (status && userId) {
      query = query.where(and(eq(sessions.projectId, projectId), eq(sessions.status, status), eq(sessions.userId, userId)));
    } else if (status) {
      query = query.where(and(eq(sessions.projectId, projectId), eq(sessions.status, status)));
    } else if (userId) {
      query = query.where(and(eq(sessions.projectId, projectId), eq(sessions.userId, userId)));
    }
    query = query.orderBy(desc(sessions.lastActiveAt));
    return normalizedLimit ? query.limit(normalizedLimit).all() : query.all();
  }

  /** Get a single session by ID. */
  getById(id: string, userId?: string) {
    if (userId) {
      return this.db
        .select()
        .from(sessions)
        .where(and(eq(sessions.id, id), eq(sessions.userId, userId)))
        .get();
    }
    return this.db
      .select()
      .from(sessions)
      .where(eq(sessions.id, id))
      .get();
  }

  recentChatMessages(id: string, userId: string, role?: "user" | "assistant") {
    if (!this.getById(id, userId)) return [];
    return this.db.select({
      role: messages.role,
      content: sql<string>`substr(${messages.content}, 1, 1200)`,
    }).from(messages).where(and(
      eq(messages.sessionId, id),
      role ? eq(messages.role, role) : sql`${messages.role} in ('user', 'assistant')`,
    )).orderBy(desc(messages.createdAt), desc(messages.id)).limit(8).all().reverse();
  }

  recentProviderUsage(userId: string, now = Date.now()) {
    const since = new Date(now - 90 * 86_400_000).toISOString();
    const provider = sql<string | null>`messages.usage_provider`;
    return this.db.select({ provider, replies: sql<number>`count(*)`, lastReply: sql<string>`max(${messages.createdAt})` })
      .from(messages).innerJoin(sessions, eq(sessions.id, messages.sessionId))
      .where(and(eq(sessions.userId, userId), sql`${messages.role} = 'assistant'`, sql`${messages.createdAt} >= ${since}`))
      .groupBy(provider).having(sql`typeof(${provider}) = 'text'`)
      .orderBy(sql`count(*) desc`, sql`max(${messages.createdAt}) desc`, provider).all()
      .flatMap(row => row.provider ? [{ providerId: row.provider, replies: row.replies, lastReply: row.lastReply }] : []);
  }

  appendTranscriptMessage(params: {
    id?: string;
    sessionId: string;
    userId: string;
    role: "user" | "assistant";
    content: string;
    createdAt: string;
    handoffProvider?: string;
  }) {
    const { userId, handoffProvider, ...message } = params;
    return this.db.transaction((tx) => {
      const session = this.getById(message.sessionId, userId);
      if (!session || session.status !== "active" || session.projectId || session.sharedWithProject) return;
      tx.insert(messages).values({
        ...message,
        id: message.id ?? uuidv7(),
        authorUserId: message.role === "user" ? userId : null,
        contextFlow: handoffProvider ? JSON.stringify({ provider: handoffProvider, rounds: [] }) : undefined,
      }).run();
      this.touch(session.id);
      return this.getById(session.id, userId);
    });
  }

  /** Touch the session (update last_active_at). */
  touch(id: string) {
    const previous = this.getById(id);
    const now = Date.now();
    const lastActive = previous ? Date.parse(previous.lastActiveAt) : -Infinity;
    const nextActive = now > lastActive ? now : lastActive + 1;
    this.db
      .update(sessions)
      .set({ lastActiveAt: new Date(nextActive).toISOString() })
      .where(eq(sessions.id, id))
      .run();
  }

  /** Acknowledge only the activity the client actually displayed. */
  markViewed(id: string, userId?: string, observedLastActiveAt?: string) {
    const existing = this.getById(id, userId);
    if (!existing) return;
    const lastActive = Date.parse(existing.lastActiveAt);
    const observed = observedLastActiveAt === undefined ? lastActive : Date.parse(observedLastActiveAt);
    if (!Number.isFinite(observed)) return;
    const nextViewed = Math.min(lastActive, observed);
    const viewed = existing.viewedAt ? Date.parse(existing.viewedAt) : -Infinity;
    if (viewed >= nextViewed) return;
    this.db
      .update(sessions)
      .set({ viewedAt: new Date(nextViewed).toISOString() })
      .where(userId ? and(eq(sessions.id, id), eq(sessions.userId, userId)) : eq(sessions.id, id))
      .run();
  }

  /** Archive a session. */
  archive(id: string, userId?: string) {
    this.db
      .update(sessions)
      .set({ status: "archived" })
      .where(userId ? and(eq(sessions.id, id), eq(sessions.userId, userId)) : eq(sessions.id, id))
      .run();
  }

  /** Get the most recently active session. */
  lastActive(userId?: string) {
    if (userId) {
      return this.db
        .select()
        .from(sessions)
        .where(and(eq(sessions.status, "active"), eq(sessions.userId, userId)))
        .orderBy(desc(sessions.lastActiveAt))
        .limit(1)
        .get() ?? null;
    }
    return this.db
      .select()
      .from(sessions)
      .where(eq(sessions.status, "active"))
      .orderBy(desc(sessions.lastActiveAt))
      .limit(1)
      .get() ?? null;
  }

  /** Delete (soft) a session. */
  delete(id: string, userId?: string) {
    this.db
      .update(sessions)
      .set({ status: "deleted" })
      .where(userId ? and(eq(sessions.id, id), eq(sessions.userId, userId)) : eq(sessions.id, id))
      .run();
  }

  /** Archive all active sessions in a project. */
  archiveByProject(projectId: string, userId?: string) {
    const conditions = [eq(sessions.projectId, projectId), eq(sessions.status, "active")];
    if (userId) conditions.push(eq(sessions.userId, userId));
    this.db.update(sessions).set({ status: "archived" }).where(and(...conditions)).run();
  }

  /** Restore all archived sessions in a project back to active. */
  restoreByProject(projectId: string, userId?: string) {
    const conditions = [eq(sessions.projectId, projectId), eq(sessions.status, "archived")];
    if (userId) conditions.push(eq(sessions.userId, userId));
    this.db.update(sessions).set({ status: "active" }).where(and(...conditions)).run();
  }

  /** Delete (soft) all non-deleted sessions in a project. */
  deleteByProject(projectId: string, userId?: string) {
    const conditions = [eq(sessions.projectId, projectId), not(eq(sessions.status, "deleted"))];
    if (userId) conditions.push(eq(sessions.userId, userId));
    this.db.update(sessions).set({ status: "deleted" }).where(and(...conditions)).run();
  }

  /**
   * Update session name, metadata, projectPath, or projectId.
   *
   * `undefined` leaves a field untouched, `null` clears it — clearing matters
   * for `projectId`, which is how a chat moves back out of a project into the
   * user's personal chats.
   */
  update(id: string, data: { name?: string; metadata?: Record<string, unknown>; projectPath?: string | null; projectId?: string | null }, userId?: string) {
    const set: Record<string, string | null> = {};
    if (data.name !== undefined) set["name"] = data.name;
    if (data.metadata !== undefined) set["metadata"] = JSON.stringify(data.metadata);
    if (data.projectPath !== undefined) set["projectPath"] = data.projectPath;
    if (data.projectId !== undefined) set["projectId"] = data.projectId;
    if (Object.keys(set).length > 0) {
      this.db
        .update(sessions)
        .set(set)
        .where(userId ? and(eq(sessions.id, id), eq(sessions.userId, userId)) : eq(sessions.id, id))
        .run();
    }
  }

  /** Rename an active chat only if its name still matches the automatic title placeholder. */
  renameActiveIfNamed(id: string, userId: string, currentName: string | null, name: string) {
    return this.db.update(sessions).set({ name }).where(and(
      eq(sessions.id, id), eq(sessions.userId, userId), eq(sessions.status, "active"),
      currentName === null ? isNull(sessions.name) : eq(sessions.name, currentName),
    )).returning().get();
  }

  /**
   * Move a session into a project, or out of every project when `projectId`
   * is `null` (back to the user's personal chats).
   *
   * `projectPath` is moved along with it: tool execution resolves a session's
   * working directory as `project.rootPath ?? session.projectPath`, so leaving
   * the old path behind would keep pointing a personal chat at the folder of
   * the project it just left.
   */
  moveToProject(id: string, projectId: string | null, projectPath: string | null, userId?: string) {
    this.db.update(sessions).set({ sharedWithProject: false }).where(userId ? and(eq(sessions.id, id), eq(sessions.userId, userId)) : eq(sessions.id, id)).run();
    this.update(id, { projectId, projectPath }, userId);
    return this.getById(id, userId);
  }

  /**
   * Record which provider/model/reasoning-effort a chat was last used with,
   * merged into the session's `metadata.chat` field. This lets the chat/project
   * list render a provider icon per session without subscribing to its
   * (live, WS-only) session state.
   */
  updateChatSelection(
    id: string,
    selection: { provider?: string | null; model?: string | null; reasoningEffort?: string | null; nodeId?: string },
    userId?: string,
  ) {
    const existing = this.getById(id, userId);
    if (!existing) return;
    let metadata: Record<string, unknown> = {};
    if (existing.metadata) {
      try {
        metadata = JSON.parse(existing.metadata) as Record<string, unknown>;
      } catch {
        metadata = {};
      }
    }
    const chat = { ...(metadata["chat"] as Record<string, unknown> | undefined) };
    if (selection.provider !== undefined) chat["provider"] = selection.provider;
    if (selection.model !== undefined) chat["model"] = selection.model;
    if (selection.reasoningEffort !== undefined) chat["reasoningEffort"] = selection.reasoningEffort;
    if (selection.nodeId !== undefined) chat["nodeId"] = selection.nodeId;
    metadata["chat"] = chat;
    this.update(id, { metadata }, userId);
  }

  /**
   * Record whether the chat's most recent turn ended on an error, merged into
   * the session's `metadata.chat` field.
   *
   * The chat and project lists render a red error icon for a session whose last
   * turn failed, so the user can spot a broken chat without opening it. Passing
   * `null` clears the marker (a later successful reply, or a manual retry that
   * succeeded, makes the chat healthy again).
   */
  updateChatError(id: string, error: string | null, userId?: string) {
    const existing = this.getById(id, userId);
    if (!existing) return;
    let metadata: Record<string, unknown> = {};
    if (existing.metadata) {
      try {
        metadata = JSON.parse(existing.metadata) as Record<string, unknown>;
      } catch {
        metadata = {};
      }
    }
    const chat = { ...(metadata["chat"] as Record<string, unknown> | undefined) };
    if (error) {
      chat["lastError"] = error.slice(0, 500);
      chat["lastErrorAt"] = new Date().toISOString();
    } else {
      delete chat["lastError"];
      delete chat["lastErrorAt"];
    }
    metadata["chat"] = chat;
    this.update(id, { metadata }, userId);
  }
}
