import { z } from "zod";

const id = z.string().trim().min(1).max(512).refine(value => [...value].every(c => c.charCodeAt(0) >= 32));
export const responsibilitySchema = z.object({
  purpose: z.string().trim().min(1).max(2000),
  source: z.enum(["manual", "calendar", "email", "messenger", "memory", "reminder", "job", "webhook"]),
  accountId: id.optional(),
  resource: id.optional(),
  roomId: id.optional(),
  peers: z.array(id).max(8).default([]),
  leadMinutes: z.number().int().min(0).max(1440).default(30),
  dailyRuns: z.number().int().min(1).max(48).default(8),
  quietStartUtc: z.number().int().min(0).max(23).optional(),
  quietEndUtc: z.number().int().min(0).max(23).optional(),
  expiresAt: z.number().int().positive().max(8640000000000000).optional(),
}).strict().refine(rule =>
  (["calendar", "email", "messenger"].includes(rule.source) === !!rule.accountId) &&
  (["calendar", "messenger", "memory", "job", "reminder"].includes(rule.source) === !!rule.resource) &&
  (rule.peers.length === 0 || !!rule.roomId) && new Set(rule.peers).size === rule.peers.length &&
  ((rule.quietStartUtc === undefined) === (rule.quietEndUtc === undefined)),
  "Select the exact account, resource, team members and quiet hours for this source.");

export type Responsibility = z.input<typeof responsibilitySchema>;
export type ApprovedResponsibility = z.output<typeof responsibilitySchema>;
export interface AgentSubscription {
  id: string;
  revision: number;
  paused: boolean;
  rule: ApprovedResponsibility;
  syncedAt: number | null;
  gap: string | null;
}
export interface AgentWorkPage {
  id: string;
  subscriptionId: string;
  agentId: string;
  state: string;
  item: string;
  threadId: string | null;
  dueAt: number | null;
  note: string;
  noteRevision: number;
  result: string | null;
  blocker: string | null;
}
export interface AgentResponsibilities {
  subscriptions: AgentSubscription[];
  work: AgentWorkPage[];
}
