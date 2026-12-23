import type { Component, EditorTheme, MarkdownTheme, SelectListTheme } from "@earendil-works/pi-tui";

function noColor(): boolean {
  return process.env.NO_COLOR !== undefined;
}

function fgRgb(r: number, g: number, b: number): (text: string) => string {
  return (text) => (noColor() ? text : `\x1b[38;2;${r};${g};${b}m${text}\x1b[39m`);
}

function bgRgb(r: number, g: number, b: number): (text: string) => string {
  return (text) => (noColor() ? text : `\x1b[48;2;${r};${g};${b}m${text}\x1b[49m`);
}

function attr(on: string, off: string): (text: string) => string {
  return (text) => (noColor() ? text : `\x1b[${on}m${text}\x1b[${off}m`);
}

/**
 * Pi-inspired calm dark terminal theme for Jait.
 * Palette mirrors Pi's dark theme (cyan accent borders, warm gold headings,
 * soft slate user message background, muted chrome) with NO_COLOR support.
 */
export const theme = {
  accent: fgRgb(138, 190, 183),      // #8abeb7 — Pi accent teal-mint
  cyan: fgRgb(0, 215, 255),          // #00d7ff — crisp active editor border
  blue: fgRgb(95, 135, 255),         // #5f87ff — selector border
  borderMuted: fgRgb(80, 80, 80),    // #505050 — subtle divider
  success: fgRgb(181, 189, 104),     // #b5bd68 — green
  error: fgRgb(204, 102, 102),       // #cc6666 — coral red
  warning: fgRgb(240, 198, 116),     // #f0c674 — warm amber/gold
  heading: fgRgb(240, 198, 116),     // #f0c674 — markdown headings
  link: fgRgb(129, 162, 190),        // #81a2be — soft sky link
  codeBlock: fgRgb(181, 189, 104),   // #b5bd68 — code blocks
  text: fgRgb(212, 212, 212),        // #d4d4d4 — primary text
  muted: fgRgb(128, 128, 128),       // #808080 — secondary text
  dim: fgRgb(102, 102, 102),         // #666666 — footer & hints
  thinking: fgRgb(136, 136, 150),    // subtle cool gray for thinking
  userBg: bgRgb(52, 53, 65),         // #343541 — Pi user message bg
  selectedBg: bgRgb(58, 58, 74),     // #3a3a4a — highlighted row bg
  toolPendingBg: bgRgb(40, 40, 50),  // #282832
  toolSuccessBg: bgRgb(40, 50, 40),  // #283228
  toolErrorBg: bgRgb(60, 40, 40),    // #3c2828
  bold: attr("1", "22"),
  italic: attr("3", "23"),
  underline: attr("4", "24"),
  strikethrough: attr("9", "29"),

  // Reasoning effort / thinking accent palette (matching Pi)
  effortColor(effort?: string): (text: string) => string {
    switch (effort?.toLowerCase()) {
      case "minimal":
        return fgRgb(110, 110, 110);
      case "low":
        return fgRgb(95, 135, 175);
      case "medium":
        return fgRgb(129, 162, 190);
      case "high":
        return fgRgb(198, 120, 221);
      case "xhigh":
      case "ultra":
      case "max":
        return fgRgb(224, 108, 255);
      default:
        return fgRgb(0, 215, 255);
    }
  },
} as const;

export function createMarkdownTheme(): MarkdownTheme {
  return {
    heading: (t) => theme.bold(theme.heading(t)),
    link: theme.link,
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
    selectedPrefix: theme.cyan,
    selectedText: (t) => theme.bold(theme.accent(t)),
    description: theme.muted,
    scrollInfo: theme.dim,
    noMatch: theme.muted,
  };
}

export function createEditorTheme(borderColor: (text: string) => string = theme.cyan): EditorTheme {
  return {
    borderColor,
    selectList: createSelectListTheme(),
  };
}

/**
 * Full-width horizontal border line matching Pi's DynamicBorder.
 */
export class DynamicBorder implements Component {
  constructor(private readonly color: (str: string) => string = theme.blue) {}
  invalidate(): void {}
  render(width: number): string[] {
    return [this.color("─".repeat(Math.max(1, width)))];
  }
}

/**
 * Compact 3-line colorful pixel-block "J" emblem inspired by Pi's startup header.
 */
export function renderJaitLogoLines(): [string, string, string] {
  if (noColor()) {
    return ["  ████", "    ██", "██████"];
  }
  const coral = fgRgb(235, 111, 146);
  const gold = fgRgb(246, 193, 119);
  const cyan = fgRgb(0, 215, 255);
  const sky = fgRgb(138, 190, 183);
  return [
    `  ${gold("██")}${coral("██")}`,
    `    ${cyan("██")}`,
    `${sky("██")}${cyan("██")}${cyan("██")}`,
  ];
}

export function keyHint(key: string, action: string): string {
  return `${theme.dim(key)} ${theme.muted(action)}`;
}
