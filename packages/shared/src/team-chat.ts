export type TeamMessageKind = "discussion" | "assignment" | "question" | "review" | "result" | "verification" | "blocked" | "relay";
export interface TeamSender {
  kind: "user" | "agent" | "chat" | "system";
  id: string;
  name: string;
  avatar: string | null;
  sourceSessionId?: string;
  sourceThreadId?: string;
}
export type TeamGoalMilestoneStatus = "pending" | "active" | "met" | "blocked";

/**
 * One acceptance criterion's live progress. Root criteria are mirrored as
 * milestones, and a coordinator can assign each to a direct report without
 * replacing the goal. Evidence is append-only so the user can see how the
 * status was reached.
 */
export interface TeamGoalMilestone {
  /** Stable per-goal identifier used for audit messages and deduplication. */
  id: string;
  /** Zero-based index of the acceptance criterion this milestone belongs to. */
  criterion: number;
  /** Human-readable title, normally the criterion text. */
  title: string;
  status: TeamGoalMilestoneStatus;
  /** Agent accountable for this milestone. */
  ownerId?: string;
  /** Agent that assigned the owner, when it differs from the user or coordinator. */
  assignedBy?: string;
  evidence: string[];
  blockedReason?: string;
  /** Zero-based prerequisite criteria within this goal revision. */
  dependsOn?: number[];
  updatedAt?: string;
  updatedBy?: string;
}

export interface TeamGoal {
  description: string;
  criteria: string[];
  status: "active" | "completed" | "blocked";
  evidence?: string[];
  verificationAfterId?: string;
  /**
   * Definition revision. Replaced goals increment this; milestone progress
   * updates do not, so a stale writer can be rejected without blocking
   * concurrent evidence updates.
   */
  revision?: number;
  /** Live per-criterion progress. Older stored goals are normalized on read. */
  milestones?: TeamGoalMilestone[];
  updatedAt?: string;
  updatedBy?: string;
}
export interface TeamRoom {
  id: string;
  /** User who owns the room; only this user may answer room-linked questions (design §4). */
  ownerUserId?: string;
  rootAgentId: string;
  /** Explicit membership for user-created chats; omitted on legacy hierarchy rooms. */
  memberIds?: string[];
  name: string;
  projectId: string | null;
  projectPath: string | null;
  goal: TeamGoal | null;
  /**
   * Latest message activity, derived by the gateway when listing rooms (the
   * stored room JSON carries no timestamps). Absent on rooms constructed
   * outside the gateway listing. Lets clients order team chats by recency
   * like sessions, whose `lastActiveAt` moves on every use.
   */
  lastActiveAt?: string;
  /** Work IDs for running deliveries, derived only when listing rooms. */
  runningWorkIds?: string[];
}
export interface TeamRoutingDecision {
  source: "system-one" | "fallback";
  recipientId: string;
  model?: string;
  confidence?: number;
  reason: string;
  candidates: Array<{ id: string; name: string; role: string | null; persona: string; score: number }>;
}
export interface TeamRoomMessage {
  id: string;
  roomId: string;
  sender: TeamSender;
  content: string;
  attachments?: Array<{ name: string; mimeType: string; data: string }>;
  kind: TeamMessageKind;
  recipientIds: string[];
  createdAt: string;
  workSessionId?: string;
  workThreadId?: string;
  parentMessageId?: string;
  routingDecision?: TeamRoutingDecision;
  /** Persisted gateway event; clients cannot mint these through team.chat. */
  coordinationEvent?:
    | { kind: "completion" | "recovery" | "progress"; deliveryId: string }
    | { kind: "goal-follow-up"; deliveryId: string; revision: number };
  depth: number;
  targetSessionId?: string;
  replyInSourceChat?: true;
}
export interface TeamDelivery {
  id: string;
  roomId: string;
  messageId: string;
  agentId: string;
  /** Legacy work chat ID, or the thread ID for thread-backed deliveries. */
  sessionId: string;
  threadId?: string;
  threadStatus?: string;
  status: "queued" | "running" | "completed" | "delivered" | "failed" | "blocked" | "interrupted" | "cancelled";
  error: string | null;
}
const TEAM_DELIVERY_RANK = { sent: 1, received: 2, read: 3 } as const;
/**
 * Delivery state of a user's team message, using the shared indicator scale:
 * queued = sent, running/delivered = received by the agent, completed = read
 * (the agent has processed it). Any failed recipient fails the whole message;
 * otherwise the slowest recipient decides.
 */
export function teamMessageDeliveryState(
  deliveries: ReadonlyArray<Pick<TeamDelivery, "status">>,
): "sent" | "received" | "read" | "failed" {
  if (deliveries.length === 0) return "sent";
  let lowest: keyof typeof TEAM_DELIVERY_RANK = "read";
  for (const { status } of deliveries) {
    if (status === "failed" || status === "blocked" || status === "interrupted" || status === "cancelled") return "failed";
    const state = status === "completed" ? "read" : status === "queued" ? "sent" : "received";
    if (TEAM_DELIVERY_RANK[state] < TEAM_DELIVERY_RANK[lowest]) lowest = state;
  }
  return lowest;
}
export interface TeamWorkContext {
  roomId: string;
  agentId: string;
  deliveryId: string;
  messageId: string;
}
/** Pending user question linked to a team room, surfaced in the room snapshot (design §2). */
export interface PendingTeamQuestion {
  id: string;
  title: string;
  attention: "normal" | "urgent";
  questions: Array<{
    id: string; header: string; question: string;
    multiSelect?: boolean; allowFreeformInput?: boolean;
    options?: Array<{ label: string; description?: string; recommended?: boolean }>;
  }>;
  sessionId: string;
  userId: string | null;
  roomId?: string;
  roomMessageId?: string;
  threadId?: string | null;
  requestedBy: string | null;
  expiresAt: string | null;
  createdAt: string;
}
