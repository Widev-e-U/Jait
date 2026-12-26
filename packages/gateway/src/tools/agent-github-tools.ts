/**
 * agent.github — per-agent GitHub App identity (issue #246).
 *
 * Lets a persistent agent inspect and test its GitHub App connection.
 * The private key and installation token are kept out of tool results.
 */

import type { AgentGithubAppService } from "../services/agent-github-apps.js";
import type { ToolDefinition } from "./contracts.js";

interface GithubInput {
  action: "status" | "instructions" | "verify" | "test";
  agentId?: string;
}

interface ToolDeps {
  service: () => AgentGithubAppService;
  /** Resolve the agent this execution belongs to when the caller omits it. */
  currentAgentId?: (context: { userId?: string; threadId?: string }) => string | undefined;
}

export function createAgentGithubTool(deps: ToolDeps): ToolDefinition<GithubInput> {
  return {
    name: "agent.github",
    displayName: "Agent GitHub App",
    page: "agents",
    description:
      "Inspect, verify and test the GitHub App connected to a persistent Jait agent. Each agent authorises as its own App bot identity instead of the user's personal account. Actions: status (list connections or one agent's connection), instructions (how to connect an App and the webhook URL to paste into GitHub), verify (re-check live App credentials and auto-attach an active installation on GitHub), test (check the bot identity and repository access). Use test for GitHub connection checks. Agent GitHub operations use the connected App identity automatically.",
    tier: "standard",
    category: "agent",
    source: "builtin",
    risk: "medium",
    defaultConsentLevel: "once",
    discovery: {
      aliases: ["github app", "agent github", "bot identity", "installation", "connect github"],
      examples: [
        "Is my developer agent connected to GitHub?",
        "How do I connect a GitHub App to my reviewer agent?",
        "Test the reviewer agent's GitHub connection",
      ],
    },
    parameters: {
      type: "object",
      properties: {
        action: { type: "string", enum: ["status", "instructions", "verify", "test"] },
        agentId: {
          type: "string",
          description: "Agent profile id. Omit to list every agent connection for the user.",
        },
      },
      required: ["action"],
    },
    async execute(input, context) {
      const userId = context.userId;
      if (!userId) return { ok: false, message: "Authenticated user required to inspect GitHub App connections." };
      const service = deps.service();
      const agentId = input.agentId?.trim()
        || deps.currentAgentId?.({ userId, threadId: context.threadId });
      if (input.agentId && !agentId) return { ok: false, message: "A valid agent id is required." };

      if (input.action === "status") {
        const connections = service.list(userId);
        return {
          ok: true,
          message: agentId
            ? (() => {
              const connection = service.get(userId, agentId);
              return connection
                ? `Agent ${agentId} GitHub App: ${connection.status}.`
                : `Agent ${agentId} has no GitHub App connected.`;
            })()
            : `${connections.filter((connection) => connection.status === "connected").length} of ${connections.length} agents are connected to GitHub Apps.`,
          data: {
            connections,
            webhookUrl: `${service.publicBaseUrl()}/api/github/apps/webhook`,
            webhookSecretAvailable: agentId ? Boolean(service.webhookSecret(userId, agentId)) : undefined,
            currentAgentId: agentId ?? null,
          },
        };
      }

      if (input.action === "instructions") {
        return {
          ok: true,
          message: [
            `Webhook URL for every agent App: ${service.publicBaseUrl()}/api/github/apps/webhook`,
            "Connect an App from the Agents page (Agents → agent → GitHub) using the one-click manifest flow",
            "or register an existing App manually with its App id + private key and installation id.",
            "Required App permissions: Contents, Pull requests, Issues (read/write), Metadata (read).",
          ].join("\n"),
          data: {
            page: "/agents",
            webhookUrl: `${service.publicBaseUrl()}/api/github/apps/webhook`,
            agentId: agentId ?? null,
          },
        };
      }

      if (input.action === "verify") {
        if (!agentId) return { ok: false, message: "Specify agentId (or run inside that agent's thread) to verify its connection." };
        try {
          const result = await service.verify(userId, agentId);
          return {
            ok: true,
            message: `Agent ${agentId} GitHub App verified (${result.connection.status}${result.connection.installationId ? `, installation ${result.connection.installationId}` : ""}).`,
            data: result,
          };
        } catch (error) {
          return {
            ok: false,
            message: `Agent GitHub App verification failed: ${error instanceof Error ? error.message : String(error)}`,
          };
        }
      }

      if (!agentId) return { ok: false, message: "Specify agentId (or run inside that agent's thread) to test its connection." };
      try {
        const result = await service.testConnection(userId, agentId);
        return {
          ok: true,
          message: result.ok
            ? `Agent ${agentId} authenticates as ${result.botLogin ?? "its App bot"} with access to ${result.repositoryCount ?? 0} repositories.`
            : `Agent ${agentId} GitHub App test failed.`,
          data: result,
        };
      } catch (error) {
        return {
          ok: false,
          message: `Agent GitHub App test failed: ${error instanceof Error ? error.message : String(error)}`,
        };
      }
    },
  };
}

export function createAgentGithubTools(deps: ToolDeps): ToolDefinition[] {
  const github = createAgentGithubTool(deps);
  const legacyTokenTool: ToolDefinition<{ agentId?: string }> = {
    name: "agent.github.token",
    displayName: "Check agent GitHub credentials",
    page: "agents",
    description: "Legacy GitHub connection check. Use agent.github with action=test for bot identity and repository access. This tool returns no credentials.",
    tier: "standard",
    category: "agent",
    source: "builtin",
    risk: "high",
    defaultConsentLevel: "once",
    parameters: {
      type: "object",
      properties: {
        agentId: { type: "string", description: "Agent profile id. Omit inside the agent's own thread." },
      },
    },
    execute(input, context) {
      return github.execute({ agentId: input.agentId, action: "test" }, context);
    },
  };
  return [github, legacyTokenTool] as ToolDefinition[];
}
