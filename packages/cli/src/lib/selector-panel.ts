import {
  Container,
  Text,
  type Input,
  type TUI,
  type TuiMouseEvent,
} from "@earendil-works/pi-tui";
import { fitLine, keyHint, theme } from "./tui-theme.js";

// The chat layout reserves one transcript row and two footer rows.
export function selectorHeight(tui: TUI): number {
  return Math.max(1, tui.terminal.rows - 3);
}

export function visibleChoices(rows: string[], selected: number, height: number): string[] {
  const start = Math.max(0, Math.min(selected - Math.floor(height / 2), rows.length - height));
  return rows.slice(start, start + height);
}

interface CompactPicker {
  title: string;
  action: string;
  escape: string;
  search?: Input;
}

/** Preserve the usual Pi layout unless it would clip the controls. */
export class SelectorPanel extends Container {
  protected readonly listContainer = new Container();
  private highlighted?: Text;
  private compact?: Container;

  protected addChoice(text: string, selected: boolean): void {
    const row = new Text(text, 1, 0, selected ? theme.selectedBg : undefined);
    if (selected) this.highlighted = row;
    this.listContainer.addChild(row);
  }

  protected renderPanel(width: number, tui: TUI, options: CompactPicker): readonly string[] {
    const full = super.render(width);
    const height = selectorHeight(tui);
    this.compact = undefined;
    if (full.length <= height) return full;

    // Use the rendered row offset, since a long provider name may wrap.
    const rows: string[] = [];
    let selected = 0;
    for (const child of this.listContainer.children) {
      if (child === this.highlighted) selected = rows.length;
      rows.push(...child.render(width));
    }

    const panel = new Container();
    const addLine = (text: string) => panel.addChild({
      render: () => [fitLine(` ${text}`, width)],
      invalidate() {},
    });
    if (height >= 4) addLine(theme.bold(theme.accent(options.title)));
    if (height >= 3 && options.search) panel.addChild(options.search);
    const count = height - panel.children.length - (height >= 2 ? 1 : 0);
    panel.addChild({
      render: () => visibleChoices(rows, selected, count),
      invalidate() {},
    });
    if (height >= 2) {
      const move = width >= 36 ? `${keyHint("↑↓", "move")}  ` : "";
      addLine(`${move}${keyHint("enter", options.action)}  ${keyHint("esc", options.escape)}`);
    }
    this.compact = panel;
    return panel.render(width);
  }

  override handleMouse(event: TuiMouseEvent) {
    return this.compact ? this.compact.handleMouse(event) : super.handleMouse(event);
  }
}
