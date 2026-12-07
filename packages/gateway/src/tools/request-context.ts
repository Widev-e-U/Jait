import type { AgentMessage, OpenAIToolSchema } from "./agent-loop.js";
import { computeContextUsage } from "./token-estimator.js";

export function isContextCheckpoint(message: AgentMessage): boolean {
  return message.role === "system" && typeof message.content === "string"
    && /^\[(conversation-summary|active-turn-summary)\]/.test(message.content.trimStart());
}

export function fitRequestContext(
  history: AgentMessage[],
  tools: OpenAIToolSchema[],
  inputBudget: number,
  estimate: (messages: AgentMessage[], schemas: OpenAIToolSchema[], tokens: number) => number,
) {
  let messages = history;
  let schemas = tools;
  const fits = () => estimate(messages, schemas, computeContextUsage(messages, schemas, inputBudget).total) <= inputBudget;
  if (fits()) return { messages, schemas, fits: true };

  // Keep the most recent user request and all system instructions. Earlier
  // turns are optional here because the full conversation is still persisted.
  const currentUser = history.findLastIndex(message => message.role === "user" && !message.synthetic);
  // Text-only synthetic user messages can carry the restored task or a gateway
  // notice. Tool-generated images belong to their original tool exchange.
  const isSyntheticText = (message: AgentMessage) => message.role === "user" && message.synthetic && typeof message.content === "string";
  const shortenEvidence = (chars: number, includeCheckpoints = false) => {
    const projected = messages.map(message => {
      const checkpoint = includeCheckpoints && isContextCheckpoint(message);
      if ((!checkpoint && message.role !== "tool") || message.content.length <= chars) return message;
      const marker = message.evidenceReference
        ? `\n[Tool output shortened. Read more with context.read reference=${message.evidenceReference}.]\n`
        : checkpoint ? "\n[Conversation checkpoint shortened for the model's context window.]\n"
          : "\n[Tool output shortened for the model's context window.]\n";
      const head = Math.max(0, Math.floor((chars - marker.length) / 2));
      const content = message.content.slice(0, head).replace(/[\uD800-\uDBFF]$/, "") + marker
        + (head ? message.content.slice(-head).replace(/^[\uDC00-\uDFFF]/, "") : "");
      return content.length < message.content.length ? { ...message, content } : message;
    });
    if (projected.some((message, index) => message !== messages[index])) messages = projected;
  };

  shortenEvidence(2_048);
  if (fits()) return { messages, schemas, fits: true };

  // Keep discovery, evidence recovery and the latest active tools available
  // as long as possible. Omitted schemas remain eligible for discovery.
  const recent = new Set(history.slice(Math.max(0, currentUser)).flatMap(message =>
    message.tool_calls?.map(call => call.function.name) ?? []));
  const priority = (schema: OpenAIToolSchema) => {
    const name = schema.function.name;
    if (name === "tools_search" || name === "context_read") return 2;
    return recent.has(name) ? 1 : 0;
  };
  const removals = [...tools].sort((left, right) => priority(left) - priority(right));
  const fitWithTools = (minimum: number) => {
    if (fits()) return true;
    // Test only the highest-priority schemas that still fit. Binary search
    // avoids repeatedly estimating an almost identical large schema set.
    let lower = minimum;
    let upper = tools.length;
    const keep = (count: number) => {
      const omitted = new Set(removals.slice(0, tools.length - count));
      schemas = tools.filter(tool => !omitted.has(tool));
    };
    keep(lower);
    if (!fits()) return false;
    while (lower < upper) {
      const middle = Math.ceil((lower + upper) / 2);
      keep(middle);
      if (fits()) lower = middle;
      else upper = middle - 1;
    }
    keep(lower);
    return true;
  };

  const minimumTools = Math.min(1, tools.length);
  if (fitWithTools(minimumTools)) return { messages, schemas, fits: true };

  if (currentUser > 0) {
    messages = messages.filter((message, index) => message.role === "system" || isSyntheticText(message) || index >= currentUser);
    schemas = tools;
    if (fitWithTools(minimumTools)) return { messages, schemas, fits: true };
  }

  shortenEvidence(1_024, true);
  schemas = tools;
  if (fitWithTools(minimumTools)) return { messages, schemas, fits: true };

  // Under sustained pressure, retain the latest tool exchange as a unit.
  const lastToolRound = messages.findLastIndex(message => message.role === "assistant" && !!message.tool_calls?.length);
  if (lastToolRound >= 0) {
    messages = messages.filter((message, index) => message.role === "system" || (message.role === "user" && !message.synthetic) || isSyntheticText(message) || index >= lastToolRound);
  }
  shortenEvidence(256, true);
  schemas = tools;
  const fitsWithoutMinimum = fitWithTools(0);
  return { messages, schemas, fits: fitsWithoutMinimum };
}
