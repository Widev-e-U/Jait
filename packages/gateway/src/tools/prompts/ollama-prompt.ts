/**
 * Ollama (local model) prompt — lightweight variant for slow local models.
 *
 * Keeps the same tool-use contract but strips verbose instructions down
 * to essentials so that small / slow models spend their context budget on
 * the actual conversation, not on pages of meta-instructions.
 */

import type { ChatMode } from "../chat-modes.js";
import type { IAgentPrompt, ModelEndpoint } from "./prompt-registry.js";
import { isLocalModelBackend, promptRegistry } from "./prompt-registry.js";
import { getModeInstructions } from "./shared-sections.js";

function resolveSystemPrompt(mode: ChatMode, _endpoint: ModelEndpoint): string {
  const modeBlock = getModeInstructions(mode);

  return `You are an expert coding agent. Use tools to read, edit, search files and run commands.
Implement changes directly. Read files before editing. Keep working until done.
Use Markdown in responses. Wrap filenames and symbols in backticks.

CRITICAL — Tool Usage Format:
- ALWAYS use the structured function calling mechanism to invoke tools.
- NEVER write tool names, function calls, or JSON arguments as plain text in your response.
- If you want to call a tool, emit it as a tool_call — do NOT type it out.
- One tool call at a time. Wait for the result before deciding next steps.
- If a tool fails, try a different approach instead of repeating the same call.\n- The todo and user.ask tools are always available; use them for multi-step tracking and real user decisions.\n- Other tools may be deferred. Before saying a capability is unavailable, call tools.search once with a broad description of what you need.\n${modeBlock ? `${modeBlock}\n` : ""}`.trim();
}

const OllamaPromptResolver: IAgentPrompt = {
  name: "ollama",
  familyPrefixes: [],

  matchesModel(endpoint: ModelEndpoint): boolean {
    return isLocalModelBackend(endpoint.backend);
  },

  resolveSystemPrompt,

  resolveReminderInstructions() {
    return `Keep going until the task is fully resolved.`;
  },
};

promptRegistry.register(OllamaPromptResolver);
