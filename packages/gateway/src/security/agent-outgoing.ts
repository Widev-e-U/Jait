import type { ToolDefinition } from "../tools/contracts.js";

// Jait rooms and project messages are internal. Connected services can publish
// or change remote state, even when the recipient is the agent's own user.
const writes = new Set([
  "email_send", "email_draft", "email_tag", "email_delete",
  "channel.send", "channel.remind", "messenger.send", "messenger.open",
  "browser.eval", "browser.type", "browser.press", "browser.select",
]);

// Best effort for common CLI operations. Arbitrary code requires isolation at
// the network boundary. A command string cannot establish that code is offline.
function outgoingCommand(command: string): boolean {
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
