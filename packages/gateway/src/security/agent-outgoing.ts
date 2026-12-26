import type { ToolDefinition } from "../tools/contracts.js";

// Jait rooms and project messages are internal. Connected services can publish
// or change remote state, even when the recipient is the agent's own user.
const writes = new Set([
  "email_send", "email_draft", "email_tag", "email_delete",
  "channel.send", "channel.remind", "messenger.send", "messenger.open",
  "browser.eval", "browser.type", "browser.press", "browser.select",
]);

const GRAPHQL_SPACE = /(?:[ \t]|\\\r?\n)+/y;
const GRAPHQL_TOGGLE = /--paginate|--slurp|--silent|--include|-i/y;
const GRAPHQL_OPTION = /(?:-[fFqX]|--(?:raw-field|field|jq|method))(?:(?:[ \t]|\\\r?\n)+|=)/y;
const GRAPHQL_VALUE_PIECE = /([a-zA-Z0-9_.,=:/+-]+)|'([^']*)'|"([^"!$`\\]*)"/y;
const GRAPHQL_REDIRECT = /(?:[ \t]+(?:[12]?>&[12]|(?:[12]|&)?>{1,2}[ \t]*(?:[a-zA-Z0-9_./~+-]+|'[^']+'|"[^"!$`\\]+"))|[ \t]*(?:>&[12]|&?>{1,2}[ \t]*(?:[a-zA-Z0-9_./~+-]+|'[^']+'|"[^"!$`\\]+")))/y;
const GRAPHQL_TRAILING_SPACE = /(?:[ \t]|\\\r?\n)*/y;
const COMMAND_BOUNDARY = /(?:&&|\|\||[|;\r\n])/y;

function consumeReadOnlyGitHubGraphql(args: string): { ok: true; rest: string } | { ok: false } {
  // Recognize one literal read-only `gh api graphql` command (optionally
  // followed by local output redirections and another shell command segment).
  // Shell substitutions, custom request bodies, input redirections, and fields
  // read from files keep the normal review path.
  let pos = 0;
  let query: string | undefined;

  while (pos < args.length) {
    GRAPHQL_SPACE.lastIndex = pos;
    const space = GRAPHQL_SPACE.exec(args);
    if (!space) break;
    const argStart = GRAPHQL_SPACE.lastIndex;

    GRAPHQL_TOGGLE.lastIndex = argStart;
    const toggle = GRAPHQL_TOGGLE.exec(args);
    if (toggle) {
      const next = GRAPHQL_TOGGLE.lastIndex;
      if (next === args.length || /[ \t\\;&|>\r\n]/.test(args[next]!)) {
        pos = next;
        continue;
      }
    }

    GRAPHQL_OPTION.lastIndex = argStart;
    const optMatch = GRAPHQL_OPTION.exec(args);
    if (!optMatch) break;
    const option = optMatch[0].replace(/(?:[ \t]|\\\r?\n|=)+$/, "");
    let valuePos = GRAPHQL_OPTION.lastIndex;
    let value = "";
    let pieceCount = 0;
    while (valuePos < args.length) {
      GRAPHQL_VALUE_PIECE.lastIndex = valuePos;
      const piece = GRAPHQL_VALUE_PIECE.exec(args);
      if (!piece) break;
      value += piece[1] ?? piece[2] ?? piece[3] ?? "";
      valuePos = GRAPHQL_VALUE_PIECE.lastIndex;
      pieceCount++;
    }
    if (pieceCount === 0) return { ok: false };
    if (valuePos < args.length && !/[ \t\\;&|>\r\n]/.test(args[valuePos]!)) return { ok: false };
    pos = valuePos;

    if (option === "-q" || option === "--jq") continue;
    if (option === "-X" || option === "--method") {
      if (value !== "POST") return { ok: false };
      continue;
    }
    const separator = value.indexOf("=");
    const key = value.slice(0, separator);
    const field = value.slice(separator + 1);
    if (separator < 1 || !/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(key) || key === "operationName") return { ok: false };
    const typed = option === "-F" || option === "--field";
    if (typed && field.startsWith("@")) return { ok: false };
    if (key === "query") {
      if (query !== undefined || (typed && /\{(?:owner|repo|branch)\}/.test(field))) return { ok: false };
      query = field;
    }
  }

  while (pos < args.length) {
    GRAPHQL_REDIRECT.lastIndex = pos;
    const redirect = GRAPHQL_REDIRECT.exec(args);
    if (!redirect) break;
    pos = GRAPHQL_REDIRECT.lastIndex;
  }

  if (/[\p{Cc}‘’“”]/u.test(args.slice(0, pos).replace(/[\t\r\n]/g, ""))) return { ok: false };

  GRAPHQL_TRAILING_SPACE.lastIndex = pos;
  GRAPHQL_TRAILING_SPACE.exec(args);
  pos = GRAPHQL_TRAILING_SPACE.lastIndex;

  let rest = "";
  if (pos < args.length) {
    COMMAND_BOUNDARY.lastIndex = pos;
    const boundary = COMMAND_BOUNDARY.exec(args);
    if (!boundary) return { ok: false };
    rest = args.slice(COMMAND_BOUNDARY.lastIndex);
  }

  if (query === undefined
    || !/^[ \t\r\n,]*(?:#[^\r\n]*[\r\n][ \t\r\n,]*)*(?:query\b|\{)/.test(query)
    || /\b(?:mutation|subscription)\b/.test(query)) {
    return { ok: false };
  }
  return { ok: true, rest };
}

// Best effort for common CLI operations. Arbitrary code requires isolation at
// the network boundary. A command string cannot establish that code is offline.
function outgoingCommand(command: string): boolean {
  let remaining = command.trim();
  while (remaining) {
    const graphql = /^gh[ \t]+api[ \t]+graphql(?=[ \t]|$)/.exec(remaining);
    if (!graphql) break;
    const args = remaining.slice(graphql[0].length);
    if (!args || args.trim() === "--help") return false;
    const parsed = consumeReadOnlyGitHubGraphql(args);
    if (!parsed.ok) return true;
    // Skip the verified read-only GraphQL invocation and still check any
    // chained commands in the remainder of the shell line.
    remaining = parsed.rest.trim();
  }
  if (!remaining) return false;
  return /\bgit\b[^;&|\n]*\s(?:push|send-email)\b|\b(?:npm|pnpm|yarn|cargo)\s+publish\b|\b(?:scp|sftp|rsync|sendmail)\b/i.test(remaining)
    || /\bgh\s+(?:pr|issue|release|repo)\s+(?:create|edit|comment|close|merge|delete|upload|review|reopen)\b/i.test(remaining)
    || /\b(?:curl|wget|gh\s+api)\b[^;&|\n]*\s(?:-[a-zA-Z]*[dFTX](?!\s*(?:GET|HEAD)\b)|--(?:data\S*|json|form\S*|upload-file|post-\S+|field|raw-field|(?:request|method)(?![= ]+(?:GET|HEAD)\b)))/.test(remaining);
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
