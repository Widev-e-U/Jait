import { stripTerminalSequences, truncateToWidth, type Component, type EditorTheme, type MarkdownTheme, type SelectListTheme } from "@earendil-works/pi-tui";

function noColor(): boolean {
  return process.env.NO_COLOR !== undefined;
}

type Style = (text: string) => string;

// Mirror the web app's foreground, surface, primary and status colors.
// Terminals that advertise a light background get the corresponding light palette.
const light = ["7", "15"].includes(process.env.COLORFGBG?.split(";").at(-1) ?? "");

function color(dark: number, onLight: number, background = false): Style {
  const rgb = light ? onLight : dark;
  const start = `\x1b[${background ? 48 : 38};2;${rgb >> 16};${(rgb >> 8) & 255};${rgb & 255}m`;
  const end = background ? "\x1b[49m" : "\x1b[39m";
  return (text) => noColor() ? text : start + text + end;
}

function attr(on: string, off: string): Style {
  return (text) => (noColor() ? text : `\x1b[${on}m${text}\x1b[${off}m`);
}

const accent = color(0x5e99f7, 0x0a55cc);
const text = color(0xf3f5f7, 0x0a0a0a);
const effortColors = {
  minimal: color(0x909bab, 0x5a6576),
  low: color(0x81a8d1, 0x416688),
  medium: accent,
  high: color(0xa6a7fa, 0x4f46e5),
  max: color(0xc4a2ff, 0x7538bc),
};

export const theme = {
  accent,
  text,
  borderMuted: color(0x454e5e, 0xb9c2ce),
  success: color(0x55cc81, 0x19753b),
  error: color(0xf47d7d, 0xb91c1c),
  warning: color(0xf6af34, 0x935100),
  muted: color(0x9facbb, 0x555f6a),
  dim: color(0x8c99ab, 0x616d7d),
  thinking: color(0xa8b5c8, 0x505c6e),
  codeBlock: color(0xc4d8f6, 0x244675),
  userBg: color(0x22262b, 0xe4e9ef, true),
  selectedBg: color(0x182940, 0xdce9fc, true),
  bold: attr("1", "22"),
  italic: attr("3", "23"),
  underline: attr("4", "24"),
  strikethrough: attr("9", "29"),

  effortColor(effort?: string): Style {
    switch (effort?.toLowerCase()) {
      case "minimal": return effortColors.minimal;
      case "low": return effortColors.low;
      case "medium": return effortColors.medium;
      case "high": return effortColors.high;
      case "xhigh":
      case "ultra":
      case "max": return effortColors.max;
      default: return accent;
    }
  },
} as const;

export function createMarkdownTheme(): MarkdownTheme {
  return {
    heading: (t) => theme.bold(theme.text(t)),
    link: theme.accent,
    linkUrl: theme.dim,
    code: theme.accent,
    codeBlock: theme.codeBlock,
    codeBlockBorder: theme.muted,
    quote: theme.muted,
    quoteBorder: theme.borderMuted,
    hr: theme.borderMuted,
    listBullet: theme.accent,
    bold: theme.bold,
    italic: theme.italic,
    strikethrough: theme.strikethrough,
    underline: theme.underline,
  };
}

export function createSelectListTheme(): SelectListTheme {
  return {
    selectedPrefix: theme.accent,
    selectedText: (t) => theme.bold(theme.accent(t)),
    description: theme.muted,
    scrollInfo: theme.dim,
    noMatch: theme.muted,
  };
}

export function createEditorTheme(borderColor: (text: string) => string = theme.accent): EditorTheme {
  return {
    borderColor,
    selectList: createSelectListTheme(),
  };
}

export class DynamicBorder implements Component {
  constructor(private readonly color: (str: string) => string = theme.borderMuted) {}
  invalidate(): void {}
  render(width: number): string[] {
    return [this.color("─".repeat(Math.max(1, width)))];
  }
}

/** Terminal rendition of the chevron and curved J in apps/web/public/icon.svg. */
export function renderJaitLogoLines(): [string, string, string] {
  return [
    theme.text("   ╷"),
    ` ${theme.bold(theme.accent("❯"))}${theme.text(" │")}`,
    theme.text(" ╰─╯"),
  ];
}

export function keyHint(key: string, action: string): string {
  return `${theme.text(key)} ${theme.muted(action)}`;
}

// Pi may append an ANSI reset when truncating even plain text.
export function fitLine(line: string, width: number, pad = false): string {
  const clipped = truncateToWidth(line, width, "…", pad);
  return noColor() ? stripTerminalSequences(clipped) : clipped;
}
