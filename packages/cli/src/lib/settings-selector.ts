import {
  getKeybindings,
  matchesKey,
  visibleWidth,
  wrapTextWithAnsi,
  type Component,
} from "@earendil-works/pi-tui";
import type { ChatTuiContext } from "./chat-tui.js";
import { visibleChoices } from "./selector-panel.js";
import { fitLine, keyHint, theme } from "./tui-theme.js";

type ChatPicker = "provider" | "model" | "effort" | "mode";
type Choice = "session" | "background" | "once" | "remember";
type Setting = Choice | ChatPicker | "folder";

interface SettingsOptions {
  current: () => ChatTuiContext;
  folder?: { path: string; isRemembered: () => boolean };
  clean: (value: string) => string;
  requestRender: () => void;
  availableRows: () => number;
  apply: (choice: Choice) => Promise<void>;
  open: (picker: ChatPicker) => void;
  done: () => void;
}

interface Row {
  id: Setting;
  label: string;
  value: string;
  compact?: string;
  help: string;
  active?: boolean;
}

/** Shown in the editor slot, so chat history, scroll and input stay intact. */
export class SettingsSelectorComponent implements Component {
  readonly capturesViewportInput = true;
  private selected: Setting;
  private folderOpen = false;
  private saving = false;
  private error = "";
  private closed = false;

  constructor(private readonly options: SettingsOptions) {
    this.selected = options.current().nodeMode ?? "provider";
  }

  invalidate(): void {}

  get guideClosed() { return this.closed; }
  get guideSelection() { return this.selected; }

  guideTargets() {
    return this.rows(this.options.current()).map(row => row.id).filter(id => id !== "once" && id !== "remember");
  }

  guideActions() {
    return this.guideTargets().filter((id): id is ChatPicker => id === "provider" || id === "model" || id === "mode" || id === "effort");
  }

  guideTo(target: unknown) {
    const row = this.guideTargets().find(id => id === target);
    if (!row || this.closed || this.saving) return false;
    this.selected = row;
    this.options.requestRender();
    return true;
  }

  openGuidedPicker() {
    const picker = this.guideActions().find(id => id === this.selected);
    if (picker && !this.closed) this.options.open(picker);
  }

  leaveGuide() { this.options.done(); }

  close(): void {
    this.closed = true;
  }

  private rows(context: ChatTuiContext): Row[] {
    const folder = this.options.folder;
    const remembered = folder?.isRemembered();
    if (this.folderOpen && folder) {
      return [
        {
          id: "once", label: "This session only", active: !remembered, value: "Ask again next time", compact: "Ask again",
          help: remembered
            ? "Forget this folder when you leave. You can keep using it in this chat."
            : "This chat keeps access until you leave. Jait will ask again next time.",
        },
        {
          id: "remember", label: "Remember this folder", active: remembered, value: "Skip future prompts", compact: "Remember",
          help: context.nodeMode
            ? "Allow web chat to use this folder while the node runs in the background."
            : "Trust this folder on this gateway and skip the trust prompt next time.",
        },
      ];
    }

    const rows: Row[] = [];
    if (context.nodeMode) {
      rows.push(
        {
          id: "session", label: "Single chat session", active: context.nodeMode === "session",
          value: "Disconnect on exit", compact: "Disconnect",
          help: context.nodeMode === "background"
            ? "Turn off background startup and disconnect when you leave this chat."
            : "This device disconnects when you leave terminal chat. Jait saves this choice.",
        },
        {
          id: "background", label: "Run in the background", active: context.nodeMode === "background",
          value: "Stay online for web chat", compact: "Stay online",
          help: remembered === false
            ? "This folder has one-time access. Choose Folder access to keep it available."
            : "Only remembered folders stay available. Jait starts at sign-in when supported.",
        },
      );
    }
    if (folder) {
      rows.push({
        id: "folder", label: "Folder access", value: remembered ? "Remembered" : "This session only",
        compact: remembered ? "Remembered" : "This chat",
        help: "Choose whether Jait remembers this folder after you leave.",
      });
    }
    const label = (value: string) => this.options.clean(value).replace(/\s+/gu, " ").trim();
    rows.push(
      {
        id: "provider", label: "Provider",
        value: label(context.providerLabel ?? context.provider ?? context.resolvedProvider ?? "Gateway default"),
        help: "Choose a provider and model from your gateway.",
      },
      {
        id: "model", label: "Model",
        value: label(context.modelLabel ?? context.model ?? context.resolvedModel ?? "Gateway default"),
        help: "Choose a model for the active provider.",
      },
      {
        id: "effort", label: "Reasoning effort",
        value: label(context.reasoningEffort ?? context.resolvedEffort ?? "Model default"),
        help: "Choose how much reasoning to use on supported models.",
      },
      {
        id: "mode", label: "Chat mode", value: `${context.mode} · ${context.runtimeMode}`,
        compact: context.runtimeMode === "full-access" ? "full-access" : context.mode,
        help: "Choose how the assistant works in this chat.",
      },
    );
    return rows;
  }

  render(width: number): string[] {
    const context = this.options.current();
    const rows = this.rows(context);
    const inner = Math.max(1, width - 2);
    const border = theme.borderMuted("─".repeat(width));
    const line = (text: string) => fitLine(` ${text}`, width);
    const paragraph = (message: string, style = theme.muted) =>
      wrapTextWithAnsi(message, inner).map((part) => line(style(part)));

    const title = this.folderOpen ? (width < 27 ? "Folder access" : "Settings / Folder access") : "Settings";
    const connection = context.nodeMode && !this.folderOpen
      ? theme.muted(width < 29 ? "  ·  Node" : `  ·  Node ${context.nodeState ?? "connecting"}`)
      : "";
    const header = [line(theme.bold(theme.text(title)) + connection)];
    if (this.folderOpen && this.options.folder) {
      header.push(...paragraph(this.options.folder.path));
    } else if (!context.nodeMode) {
      header.push(...paragraph("Use jait setup to pair this computer as a node."));
    }

    const index = rows.findIndex((row) => row.id === this.selected);
    const focused = rows[index]!;
    const labelWidth = Math.max(...rows.map((row) => visibleWidth(row.label) + (row.active !== undefined ? 2 : 0)));
    const valueWidth = width - labelWidth - 5; // Inset, cursor and gap between columns.
    const items = rows.map((row) => {
      const selected = row === focused;
      const cursor = selected ? theme.accent("→ ") : "  ";
      const label = fitLine(row.label, width - (row.active ? 5 : 3));
      const name = selected ? theme.bold(theme.accent(label)) : theme.text(label);
      const mark = row.active ? theme.success(" ✓") : "";
      const left = name + mark;
      const gap = " ".repeat(labelWidth - visibleWidth(left) + 2);
      const value = row.compact && visibleWidth(row.value) > valueWidth ? row.compact : row.value;
      const detail = valueWidth >= 11 ? gap + theme.muted(value) : "";
      const item = fitLine(` ${cursor}${left}${detail}`, width, selected);
      return selected ? theme.selectedBg(item) : item;
    });

    const showValue = focused.active === undefined && (valueWidth < 11 || visibleWidth(focused.value) > valueWidth);
    const help = showValue ? `${focused.value}. ${focused.help}` : focused.help;
    const note = this.saving ? [line(theme.accent("Saving settings…"))]
      : this.error ? paragraph(this.error, theme.error) : paragraph(help);
    const action = focused.active === undefined ? "open" : "apply";
    const keys = [keyHint("↑↓", "move"), keyHint("enter", action), keyHint("esc", this.folderOpen ? "back" : "close")];
    const hint = this.saving ? [] : [line(visibleWidth(keys.join("  ")) <= inner ? keys.join("  ") : keys.slice(1).join("  "))];

    const height = Math.max(1, this.options.availableRows());
    const grouped = [...items];
    const divider = rows.findIndex((row) => row.id === "provider");
    if (divider > 0) grouped.splice(divider, 0, "");
    const panel = [border, ...header, ...grouped, "", ...note, ...hint, border];
    if (panel.length <= height) return panel;

    // Drop decoration first, then scroll the choices around the highlighted row.
    const top = header.slice(0, Math.max(0, height - 4));
    const bottom = [...note, ...hint].slice(-(height - top.length - 1));
    if (height === 1) return [items[index]!];
    const count = height - top.length - bottom.length;
    return [...top, ...visibleChoices(items, index, count), ...bottom];
  }

  handleInput(data: string): void {
    if (this.saving || this.closed) return;
    const kb = getKeybindings();
    const rows = this.rows(this.options.current());
    const index = rows.findIndex((row) => row.id === this.selected);
    this.error = "";
    if (kb.matches(data, "tui.select.cancel") || matchesKey(data, "ctrl+c")) {
      if (!this.folderOpen) return this.options.done();
      this.folderOpen = false;
      this.selected = "folder";
    } else if (kb.matches(data, "tui.select.up") || data === "k") {
      this.selected = rows[(index + rows.length - 1) % rows.length]!.id;
    } else if (kb.matches(data, "tui.select.down") || data === "j") {
      this.selected = rows[(index + 1) % rows.length]!.id;
    } else if (kb.matches(data, "tui.select.confirm") || data === "\n" || data === " ") {
      const choice = this.selected;
      if (choice === "folder") {
        this.folderOpen = true;
        this.selected = this.options.folder?.isRemembered() ? "remember" : "once";
      } else if (choice === "session" || choice === "background" || choice === "once" || choice === "remember") {
        void this.save(choice);
        return;
      } else {
        this.options.open(choice);
        return;
      }
    }
    this.options.requestRender();
  }

  private async save(choice: Choice): Promise<void> {
    this.saving = true;
    this.options.requestRender();
    try {
      await this.options.apply(choice);
      if (!this.closed) this.options.done();
    } catch (error) {
      if (this.closed) return;
      this.saving = false;
      this.error = this.options.clean(error instanceof Error ? error.message : "").trim() || "Could not save this setting.";
      this.options.requestRender();
    }
  }
}
