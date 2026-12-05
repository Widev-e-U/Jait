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
  const parser = new Parser({
    onopentag(name) {
      if (ignoredTags.has(name)) ignoredDepth++;
      if (ignoredDepth === 0 && (name === "br" || blockTags.has(name))) parts.push("\n");
    },
    ontext(value) {
      if (ignoredDepth === 0) parts.push(value.replace(/\s+/g, " "));
    },
    onclosetag(name) {
      if (ignoredTags.has(name)) ignoredDepth--;
      if (ignoredDepth === 0 && blockTags.has(name)) parts.push("\n");
    },
  });
  parser.end(body);
  return parts.join("");
}

export function assertEmailBodyFormatting(body: string | undefined, html = false): void {
  if (!body?.trim()) return; // An empty draft or an omitted Outlook comment is allowed.
  const lines = (html ? htmlBodyLines(body) : body).split(/\r\n|\n|\r/);
  if (lines.filter(line => line.trim()).length < 2) {
    throw new Error("Email body formatting requires at least two lines of content. " +
      (html ? "Use separate HTML paragraphs or a <br> between lines." : "Use actual newline characters and blank lines between paragraphs."));
  }
}
