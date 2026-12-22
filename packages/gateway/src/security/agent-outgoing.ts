import type { ToolDefinition } from "../tools/contracts.js";

// Jait rooms and project messages are internal. Connected services can publish
// or change remote state, even when the recipient is the agent's own user.
const writes = new Set([
  "email_send", "email_draft", "email_tag", "email_delete",
  "channel.send", "channel.remind", "messenger.send", "messenger.open",
  "browser.eval", "browser.type", "browser.press", "browser.select",
]);

function readOnlyGitHubGraphql(args: string): boolean {
  // Recognize one literal command. Shell operators, substitutions, custom
  // request bodies, and fields read from files keep the normal review path.
  if (/[\p{Cc}‘’“”]/u.test(args.replace(/[\t\r\n]/g, ""))) return false;
  const flag = /[ \t]+(?:(--paginate|--slurp|--silent|--include|-i)|(-[fFqX]|--(?:raw-field|field|jq|method))(?:[ \t]+|=)([a-zA-Z0-9_.,=:/+-]*)(?:'([^'\\]*)'|"([^"!$`\\]*)")?)/y;
  let query: string | undefined;
  while (flag.lastIndex < args.length) {
    const match = flag.exec(args);
    if (!match) return false;
    const [, toggle, option, bare, single, double] = match;
    if (toggle) continue;
    const value = (bare ?? "") + (single ?? double ?? "");
    if (option === "-q" || option === "--jq") continue;
    if (option === "-X" || option === "--method") {
      if (value !== "POST") return false;
      continue;
    }
    const separator = value.indexOf("=");
    const key = value.slice(0, separator);
    const field = value.slice(separator + 1);
    if (separator < 1 || !/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(key) || key === "operationName") return false;
    const typed = option === "-F" || option === "--field";
    if (typed && field.startsWith("@")) return false;
    if (key === "query") {
      if (query !== undefined || (typed && /\{(?:owner|repo|branch)\}/.test(field))) return false;
      query = field;
    }
  }
  return query !== undefined
    && /^[ \t\r\n,]*(?:#[^\r\n]*[\r\n][ \t\r\n,]*)*(?:query\b|\{)/.test(query)
    && !/\b(?:mutation|subscription)\b/.test(query);
}

// Best effort for common CLI operations. Arbitrary code requires isolation at
// the network boundary. A command string cannot establish that code is offline.
function outgoingCommand(command: string): boolean {
  const graphql = /^gh[ \t]+api[ \t]+graphql(?=[ \t]|$)/.exec(command.trim());
  if (graphql) {
    const args = graphql.input.slice(graphql[0].length);
    if (args && args.trim() !== "--help") {
      if (!readOnlyGitHubGraphql(args)) return true;
      // Skip the initial GraphQL invocation and still check for any other
      // publishing commands in the original text.
      command = args;
    }
  }
  return /\bgit\b[^;&|\n]*\s(?:push|send-email)\b|\b(?:npm|pnpm|yarn|cargo)\s+publish\b|\b(?:scp|sftp|rsync|sendmail)\b/i.test(command)
    || /\bgh\s+(?:pr|issue|release|repo)\s+(?:create|edit|comment|close|merge|delete|upload|review|reopen)\b/i.test(command)
    || /\b(?:curl|wget|gh\s+api)\b[^;&|\n]*\s(?:-[a-zA-Z]*[dFTX](?!\s*(?:GET|HEAD)\b)|--(?:data\S*|json|form\S*|upload-file|post-\S+|field|raw-field|(?:request|method)(?![= ]+(?:GET|HEAD)\b)))/.test(command);
}

export function agentOutgoingAction(name: string, args: Record<string, unknown>, tool?: ToolDefinition): boolean {
  // External extensions have no gateway-verified read-only contract.
  if (tool?.tier === "external" || tool?.source === "mcp" || tool?.source === "utcp" || tool?.source?.startsWith("plugin:")) return true;
  if (name === "web" || name === "web.fetch") {
    return args.body != null || !["GET", "HEAD"].includes(String(args.method ?? "GET").toUpperCase());
  }
  if (["jait.terminal", "terminal.run", "terminal.stream", "execute", "os.exec", "ssh.run", "ssh.session.run"].includes(name)) {
    return typeof args.command === "string" && outgoingCommand(args.command);
  }
  return writes.has(name);
}
