import type { AgentQuestionNotification } from "@jait/shared";
import { uuidv7 } from "../db/uuidv7.js";

export interface UserQuestionOption {
  label: string;
  description?: string;
  recommended?: boolean;
}

export interface UserQuestion {
  id: string;
  header: string;
  question: string;
  multiSelect?: boolean;
  options?: UserQuestionOption[];
  allowFreeformInput?: boolean;
}

export interface UserQuestionAnswer {
  selected: string[];
  freeText: string | null;
  skipped: boolean;
}

export interface UserQuestionRequest {
  id: string;
  sessionId: string;
  userId: string | null;
  /**
   * Session whose thread is running the ask. For team-room work items this
   * identifies the owning thread so the room snapshot can surface the
   * question without a nested linkage object (design §1).
   */
  threadId?: string | null;
  /**
   * Flat team-room linkage, present only for room questions. Explicit
   * values are caller-asserted and validated against the team service
   * before the question is created; derived values come from the asker's
   * thread delivery. Ordinary chat questions omit this field.
   */
  roomId?: string;
  /** Id of the passive room message posted for this question, when posted. */
  roomMessageId?: string;
  requestedBy: string | null;
  title: string;
  attention: "normal" | "urgent";
  agentNotification?: AgentQuestionNotification;
  questions: UserQuestion[];
  createdAt: string;
  expiresAt: null;
  status: "pending" | "submitted" | "cancelled";
}

export interface UserQuestionResult {
  answers: Record<string, UserQuestionAnswer>;
}

interface PendingUserQuestion {
  request: UserQuestionRequest;
  resolve: (value: UserQuestionResult | null) => void;
}

export interface UserQuestionServiceOptions {
  resolveAgentNotification?: (request: UserQuestionRequest) => AgentQuestionNotification | undefined;
  onRequest?: (request: UserQuestionRequest) => void;
  onResolved?: (request: UserQuestionRequest) => void;
  /** Room owner lookup for room-linked requests (design §4 defense in depth). */
  roomOwner?: (roomId: string) => string | null;
}

export type UserQuestionWaitResult =
  | { status: "pending" }
  | { status: "missing" }
  | { status: "answered"; result: UserQuestionResult | null };

/** Outcome of an answer attempt: resolved, wrong owner, or already resolved. */
export type SubmitOutcome = "submitted" | "forbidden" | "answered";

type UserQuestionInput = {
  sessionId: string;
  userId?: string | null;
  threadId?: string | null;
  roomId?: string;
  requestedBy?: string | null;
  title?: string;
  attention?: "normal" | "urgent";
  questions: UserQuestion[];
};

export class UserQuestionService {
  // MCP clients impose per-call deadlines. Keep the answer until the same
  // owner/session collects it, even if it arrives between wait calls.
  private readonly resumable = new Map<string, {
    sessionId: string;
    userId: string | null;
    result: Promise<UserQuestionResult | null>;
    waiters: number;
    yielded: boolean;
  }>();
  private readonly pending = new Map<string, PendingUserQuestion>();
  private readonly resolveAgentNotification?: UserQuestionServiceOptions["resolveAgentNotification"];
  private readonly onRequest?: (request: UserQuestionRequest) => void;
  private readonly onResolved?: (request: UserQuestionRequest) => void;
  private readonly roomOwner?: (roomId: string) => string | null;

  // Only detached MCP waits need a new turn; an attached tool resumes itself.
  onDetachedResolved?: (request: UserQuestionRequest) => void;

  constructor(options: UserQuestionServiceOptions = {}) {
    this.resolveAgentNotification = options.resolveAgentNotification;
    this.onRequest = options.onRequest;
    this.onResolved = options.onResolved;
    this.roomOwner = options.roomOwner;
  }

  ask(input: UserQuestionInput): Promise<UserQuestionResult | null> {
    return this.createRequest(input).result;
  }

  startResumable(input: UserQuestionInput): string {
    const { request, result } = this.createRequest(input);
    this.resumable.set(request.id, {
      sessionId: request.sessionId, userId: request.userId, result, waiters: 0, yielded: false,
    });
    return request.id;
  }

  async waitForAnswer(requestId: string, sessionId: string, userId?: string | null, options: { yieldAfterMs?: number | null } = {}): Promise<UserQuestionWaitResult> {
    const entry = this.resumable.get(requestId);
    if (!entry || entry.sessionId !== sessionId || entry.userId !== (userId ?? null)) {
      return { status: "missing" };
    }
    entry.waiters += 1;
    let timer: ReturnType<typeof setTimeout> | undefined;
    try {
      const outcome = options.yieldAfterMs === null
        ? { status: "answered" as const, result: await entry.result }
        : await Promise.race([
          entry.result.then(result => ({ status: "answered" as const, result })),
          new Promise<{ status: "pending" }>(resolve => {
            timer = setTimeout(() => resolve({ status: "pending" }), options.yieldAfterMs ?? 60_000);
          }),
        ]);
      if (outcome.status === "answered") this.resumable.delete(requestId);
      else entry.yielded = true;
      return outcome;
    } finally {
      clearTimeout(timer);
      entry.waiters -= 1;
    }
  }

  private createRequest(input: UserQuestionInput): {
    request: UserQuestionRequest;
    result: Promise<UserQuestionResult | null>;
  } {
    const now = new Date();
    const request: UserQuestionRequest = {
      id: uuidv7(),
      sessionId: input.sessionId,
      userId: input.userId ?? null,
      threadId: input.threadId ?? null,
      ...(input.roomId ? { roomId: input.roomId } : {}),
      requestedBy: input.requestedBy ?? null,
      title: input.title?.trim() || "Input requested",
      attention: input.attention === "urgent" ? "urgent" : "normal",
      questions: input.questions,
      createdAt: now.toISOString(),
      expiresAt: null,
      status: "pending",
    };
    const agentNotification = this.resolveAgentNotification?.(request);
    if (agentNotification) request.agentNotification = agentNotification;

    const result = new Promise<UserQuestionResult | null>((resolve) => {
      this.pending.set(request.id, { request, resolve });
      this.onRequest?.(request);
    });
    return { request, result };
  }

  listPending(sessionId?: string, userId?: string | null): UserQuestionRequest[] {
    return [...this.pending.values()]
      .map((entry) => entry.request)
      .filter((request) => {
        if (sessionId && request.sessionId !== sessionId) return false;
        if (userId && request.userId && request.userId !== userId) return false;
        return true;
      });
  }

  private isForbidden(entry: PendingUserQuestion, userId?: string | null): boolean {
    // Room-linked requests (design §4): only the room owner may answer or
    // cancel — decided solely by roomOwner(roomId) === responder, fail-closed.
    // A missing roomOwner resolver, an unresolvable room, or a thrown lookup
    // can never verify the responder as owner, so every attempt is forbidden.
    // The generic request.userId check must not run first here: a team member
    // (request.userId = asker) asking in the room would otherwise lock the
    // owner out with 403 even though the owner is the designated approver.
    if (entry.request.roomId) {
      if (!userId || !this.roomOwner) return true;
      let owner: string | null;
      try { owner = this.roomOwner(entry.request.roomId); } catch { return true; }
      return owner !== userId;
    }
    // Non-room requests: internal callers without a user id (browser handoff,
    // channel manager) must still resolve; only an explicit mismatch is forbidden.
    if (entry.request.userId && userId && entry.request.userId !== userId) return true;
    return false;
  }

  submit(requestId: string, result: UserQuestionResult, userId?: string | null): SubmitOutcome {
    const entry = this.pending.get(requestId);
    if (!entry) return "answered";
    if (this.isForbidden(entry, userId)) return "forbidden";
    this.resolveRequest(requestId, result, "submitted");
    return "submitted";
  }

  /** Pending requests linked to a team room, for the room snapshot. */
  listPendingForRoom(roomId: string): UserQuestionRequest[] {
    return this.listPending()
      .filter((request) => request.roomId === roomId)
      .sort((a, b) => a.createdAt.localeCompare(b.createdAt));
  }

  /** Link the passive room message created for this request after it was raised. */
  setRoomMessageId(requestId: string, roomMessageId: string): void {
    const entry = this.pending.get(requestId);
    if (entry) entry.request.roomMessageId = roomMessageId;
  }

  cancel(requestId: string, userId?: string | null): SubmitOutcome {
    const entry = this.pending.get(requestId);
    if (!entry) return "answered";
    if (this.isForbidden(entry, userId)) return "forbidden";
    this.resolveRequest(requestId, null, "cancelled");
    return "submitted";
  }

  private resolveRequest(
    requestId: string,
    result: UserQuestionResult | null,
    status: UserQuestionRequest["status"],
  ): void {
    const entry = this.pending.get(requestId);
    if (!entry) return;
    this.pending.delete(requestId);
    const request = { ...entry.request, status };
    entry.resolve(result);
    this.onResolved?.(request);
    const resumable = this.resumable.get(requestId);
    if (resumable?.yielded && resumable.waiters === 0) this.onDetachedResolved?.(request);
  }
}
