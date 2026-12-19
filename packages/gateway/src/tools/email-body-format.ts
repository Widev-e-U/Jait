import { createRequire } from "node:module";

const { Parser } = createRequire(import.meta.url)("htmlparser2") as typeof import("htmlparser2");

const compositionGuidance = "Use at least two lines of content in a non-empty body. Keep the greeting, message, and closing on separate lines when present. " +
  "Use blank lines between paragraphs and put the sender name on its own line when appropriate. " +
  "Preserve the user's wording and avoid duplicating a saved signature.";

export const plainEmailBodyGuidance = "Use actual newline characters between lines of text. " + compositionGuidance;
export const emailBodyGuidance = "Use actual newline characters for plain text, or paragraph and line-break tags for HTML. " +
  compositionGuidance;

const blockTags = new Set(["address", "blockquote", "div", "h1", "h2", "h3", "h4", "h5", "h6", "li", "p", "pre", "tr"]);
const ignoredTags = new Set(["head", "script", "style", "template"]);

function htmlBodyLines(body: string): string {
  const parts: string[] = [];
  let ignoredDepth = 0;
  let inQuote = false;
  const parser = new Parser({
    onopentag(name) {
      // Quoted history is not new text; nothing from a blockquote onward counts.
      if (name === "blockquote" && !inQuote) { inQuote = true; return; }
      if (inQuote) return;
      if (ignoredTags.has(name)) ignoredDepth++;
      if (ignoredDepth === 0 && (name === "br" || blockTags.has(name))) parts.push("\n");
    },
    ontext(value) {
      if (!inQuote && ignoredDepth === 0) parts.push(value.replace(/\s+/g, " "));
    },
    onclosetag(name) {
      if (inQuote) { if (name === "blockquote") inQuote = false; return; }
      if (ignoredTags.has(name)) ignoredDepth--;
      if (ignoredDepth === 0 && blockTags.has(name)) parts.push("\n");
    },
  });
  parser.end(body);
  return parts.join("");
}

/**
 * Lines from the first quoted-history or signature marker onward are not new
 * text: a long thread must not let a one-line (or empty) reply pass by
 * counting the history it quotes.
 */
function isHistoryMarker(line: string): boolean {
  const trimmed = line.trim();
  return trimmed.startsWith(">")
    || trimmed === "--"
    || /^On .+ wrote:$/.test(trimmed)
    || /^-{2,}.*(original message|ursprüngliche nachricht)/i.test(trimmed)
    || /^---\s*(begin forwarded message|ursprüngliche nachricht)/i.test(trimmed);
}

function newTextLines(lines: string[]): string[] {
  const marker = lines.findIndex(line => isHistoryMarker(line));
  return marker === -1 ? lines : lines.slice(0, marker);
}

export function assertEmailBodyFormatting(body: string | undefined, html = false): void {
  if (!body?.trim()) return; // An empty draft is allowed; conversation drafts require a comment separately.
  const lines = newTextLines((html ? htmlBodyLines(body) : body).split(/\r\n|\n|\r/));
  const content = lines.filter(line => line.trim());
  if (content.length < 2) {
    throw new Error("Email body formatting requires at least two lines of content in the new text. " +
      (html ? "Use separate HTML paragraphs or a <br> between lines." : "Use actual newline characters and blank lines between paragraphs."));
  }
  if (content.length >= 4) {
    const first = lines.findIndex(line => line.trim());
    const last = lines.length - 1 - [...lines].reverse().findIndex(line => line.trim());
    const separated = lines.slice(first, last + 1).some(line => !line.trim());
    if (!separated) {
      throw new Error("Email body formatting requires a blank line between paragraphs in a longer body. " +
        (html ? "Use separate HTML paragraphs with space between them." : "Separate paragraphs with a blank line."));
    }
  }
}
