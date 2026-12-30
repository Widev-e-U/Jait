import { realpathSync, statSync } from "node:fs";
import { posix, win32 } from "node:path";
import { and, eq, inArray, desc } from "drizzle-orm";
import type { JaitDB } from "../db/connection.js";
import { agentThreads, sessionState, teamDeliveries, teamMessages, teamRooms } from "../db/schema.js";
import type { RuntimeMode, TeamRoomMessage } from "@jait/shared";

export interface TeamHandoffAuthority {
  runtimeMode: RuntimeMode;
  allowedTools: string[] | null;
  consentSessionId: string;
  selfCheck?: true;
}

export const PERSONA_SELF_CHECK_SCOPE = "thread.personaSelfCheck";
export const THREAD_CREATOR_AUTHORITY = "thread.creatorAuthority";

export interface ThreadCreatorAuthority extends TeamHandoffAuthority {
  projectRoot: string;
  personaAgentId: string;
}

export function readThreadCreatorAuthority(db: JaitDB, userId: string, threadId: string): ThreadCreatorAuthority | undefined {
  const row = db.select({ value: sessionState.value }).from(agentThreads)
    .innerJoin(sessionState, eq(sessionState.sessionId, agentThreads.id)).where(and(
      eq(agentThreads.id, threadId), eq(agentThreads.userId, userId), eq(sessionState.key, THREAD_CREATOR_AUTHORITY),
    )).get();
  return row?.value ? JSON.parse(row.value) as ThreadCreatorAuthority : undefined;
}

export function threadCreatorBindingAllows(
  authority: ThreadCreatorAuthority,
  thread: Pick<typeof agentThreads.$inferSelect, "workingDirectory" | "personaAgentId">,
): boolean {
  const { workingDirectory, personaAgentId } = thread;
  if (!workingDirectory || workingDirectory !== authority.projectRoot || personaAgentId !== authority.personaAgentId) return false;
  try {
    return realpathSync(workingDirectory) === workingDirectory && statSync(workingDirectory).isDirectory();
  } catch {
    return false;
  }
}

// Suppress routine prompts for background checks even after profile removal. Outgoing actions still require consent.
export function suppressAgentApprovalPrompt(hasProfile: boolean, handoff?: TeamHandoffAuthority, inherited?: TeamHandoffAuthority): boolean {
  return hasProfile || handoff?.selfCheck === true || inherited?.selfCheck === true;
}

interface StoredTeamMessage extends TeamRoomMessage {
  handoffAuthority?: TeamHandoffAuthority;
}

export function publicTeamMessage(data: string): TeamRoomMessage {
  const { handoffAuthority: _authority, ...message } = JSON.parse(data) as StoredTeamMessage;
  return message;
}

/** An empty intersection denies every tool; null denotes an unrestricted set. */
export function intersectTeamTools(left: string[] | null, right: string[] | null): string[] | null {
  if (!left) return right;
  if (!right) return left;
  return left.filter(tool => right.includes(tool));
}

export function teamProfileToolScope(allowedTools: unknown): string[] | null {
  return Array.isArray(allowedTools) && allowedTools.length ? [...new Set([...allowedTools.filter((tool): tool is string => typeof tool === "string"), "team.chat", "todo", "tools.search", "jait.catalog"])] : null;
}

export function readTeamHandoffAuthority(data: string, legacy = true): TeamHandoffAuthority | undefined {
  const message = JSON.parse(data) as StoredTeamMessage;
  if (message.handoffAuthority) return message.handoffAuthority;
  // Previously queued model handoffs have no audited grant. Supervise those
  // deliveries and isolate their consent from any target-session approvals.
  const source = message.sender.sourceSessionId;
  if (legacy && message.sender.kind !== "user" && source) {
    return { runtimeMode: "supervised", allowedTools: null, consentSessionId: source };
  }
  return undefined;
}

export function sessionTeamHandoffAuthority(db: JaitDB, userId: string, sessionId: string): TeamHandoffAuthority | undefined {
  const deliveries = db.select({ data: teamMessages.data, status: teamDeliveries.status }).from(teamDeliveries)
    .innerJoin(teamMessages, eq(teamDeliveries.messageId, teamMessages.id))
    .innerJoin(teamRooms, eq(teamRooms.id, teamDeliveries.roomId))
    .where(and(eq(teamDeliveries.sessionId, sessionId), eq(teamRooms.userId, userId),
      inArray(teamDeliveries.status, ["running", "completed", "delivered", "failed", "interrupted", "blocked", "cancelled"])))
    .orderBy(desc(teamDeliveries.id)).all();
  const background = db.select({ scope: sessionState.value }).from(agentThreads)
    .innerJoin(sessionState, eq(sessionState.sessionId, agentThreads.id)).where(and(
      eq(agentThreads.id, sessionId), eq(agentThreads.userId, userId), eq(sessionState.key, PERSONA_SELF_CHECK_SCOPE),
    )).get();
  // Older private checks stored true. Team checks also retain their original tool limits.
  const storedTools: unknown = background?.scope && JSON.parse(background.scope);
  const backgroundAuthority: TeamHandoffAuthority | undefined = background
    ? { runtimeMode: "full-access", allowedTools: Array.isArray(storedTools) ? storedTools : null, consentSessionId: sessionId, selfCheck: true }
    : undefined;
  let authority = readThreadCreatorAuthority(db, userId, sessionId) ?? backgroundAuthority;
  for (const delivery of deliveries) {
    const scope = readTeamHandoffAuthority(delivery.data, delivery.status === "running");
    if (!scope) continue;
    if (!authority) authority = scope;
    else authority = {
      ...authority,
      runtimeMode: authority.runtimeMode === "supervised" ? "supervised" : scope.runtimeMode,
      allowedTools: intersectTeamTools(authority.allowedTools, scope.allowedTools),
      ...(scope.selfCheck ? { selfCheck: true } : {}),
    };
  }
  return authority;
}

export function normalizeProjectPathForScope(path: string): string {
  return /^[A-Za-z]:[\\/]|^\\\\/.test(path)
    ? win32.resolve(path).toLowerCase()
    : posix.resolve(path);
}
