/**
 * Resolves saved agents (Agents page) into the worker snapshot a run stores.
 * The owner check is the thread service's: an agent of another user is not found.
 */
import { personaAgentProfileSchema } from "@jait/shared";
import type { ResolvedAgentWorker } from "@jait/shared/types";

export interface AgentProfileSource {
  getPersonaAgent(id: string, userId: string): Record<string, unknown> | null;
}

export interface AgentResolverOptions {
  /** ACP providers that can carry workflow tasks. Any other non-Jait provider is refused. */
  isAcpProvider?: (providerId: string, userId: string) => boolean;
}

export function createAgentResolver(source: AgentProfileSource, options: AgentResolverOptions = {}) {
  return (userId: string, agentId: string): ResolvedAgentWorker | string => {
    const raw = source.getPersonaAgent(agentId, userId);
    if (!raw) return "not found among your saved agents";
    const parsed = personaAgentProfileSchema.safeParse(raw);
    if (!parsed.success) return "its saved profile is invalid";
    const profile = parsed.data;
    if (profile.paused) return `${profile.name} is paused; resume the agent before running the plan`;
    const model = profile.model?.trim() || undefined;
    let base: ResolvedAgentWorker["base"];
    if (profile.providerId === "jait") {
      base = model ? { kind: "jait", model } : { kind: "jait" };
    } else if (options.isAcpProvider?.(profile.providerId, userId)) {
      base = model ? { kind: "acp", providerId: profile.providerId, model } : { kind: "acp", providerId: profile.providerId };
    } else {
      return `${profile.name} runs on provider ${profile.providerId}, which cannot carry workflow tasks`;
    }
    return {
      kind: "agent",
      agentId: profile.id,
      name: profile.name.trim() || profile.id,
      role: profile.role?.trim() ?? "",
      persona: profile.persona,
      allowedTools: [...profile.allowedTools],
      base,
    };
  };
}
