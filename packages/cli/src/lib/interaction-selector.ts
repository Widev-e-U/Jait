import {
  getKeybindings,
  matchesKey,
  visibleWidth,
  wrapTextWithAnsi,
  type Component,
} from "@earendil-works/pi-tui";
import type {
  ChatApprovalDecision,
  ChatApprovalRequest,
  ChatQuestionAnswer,
  ChatQuestionRequest,
} from "./chat-gateway.js";
import { fitLine, keyHint, theme } from "./tui-theme.js";

function hasControlChars(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

interface ApprovalPromptOptions {
  request: ChatApprovalRequest;
  clean: (value: string) => string;
  requestRender: () => void;
  onDecide: (decision: ChatApprovalDecision) => Promise<void>;
}

interface ApprovalChoice {
  decision: ChatApprovalDecision;
  hotkey: string;
  label: string;
  detail: string;
}

/** Inline keyboard-accessible tool approval prompt shown in the TUI editor slot. */
export class ApprovalPromptComponent implements Component {
  readonly capturesViewportInput = true;
  private selected = 0;
  private submitting = false;
  private error = "";
  private closed = false;
  private readonly choices: ApprovalChoice[];

  constructor(private readonly options: ApprovalPromptOptions) {
    const choices: ApprovalChoice[] = [
      {
        decision: "approve",
        hotkey: "a",
        label: "Approve once",
        detail: "Allow this single tool call",
      },
    ];
    if (options.request.canApproveForever && !options.request.individualApproval) {
      choices.push({
        decision: "approve-forever",
        hotkey: "f",
        label: "Approve always",
        detail: `Always allow ${options.clean(options.request.toolName)} for your account`,
      });
    }
    choices.push({
      decision: "reject",
      hotkey: "r",
      label: "Reject",
      detail: "Decline this tool call",
    });
    this.choices = choices;
  }

  invalidate(): void {}

  close(): void {
    this.closed = true;
  }

  render(width: number): string[] {
    const safeWidth = Math.max(12, width);
    const inner = Math.max(1, safeWidth - 2);
    const { request, clean } = this.options;
    const border = theme.warning("─".repeat(safeWidth));
    const line = (text: string) => fitLine(` ${text}`, safeWidth);
    const paragraph = (text: string, style = theme.muted) =>
      wrapTextWithAnsi(clean(text), inner).map((part) => line(style(part)));

    const riskLabel = request.risk ? ` [${clean(request.risk).toUpperCase()}]` : "";
    const out: string[] = [
      border,
      line(`${theme.bold(theme.warning("APPROVAL REQUIRED"))}  ${theme.bold(theme.text(clean(request.toolName)))}${theme.dim(riskLabel)}`),
    ];
    if (request.summary) {
      out.push(...paragraph(request.summary, theme.text));
    }
    if (request.previewText) {
      out.push(...paragraph(request.previewText.slice(0, 400), theme.dim));
    }
    out.push("");
    for (let i = 0; i < this.choices.length; i++) {
      const choice = this.choices[i]!;
      const focused = i === this.selected;
      const marker = focused ? theme.accent("→ ") : "  ";
      const keyBadge = theme.dim(`[${choice.hotkey}]`);
      const label = focused ? theme.bold(theme.accent(choice.label)) : theme.text(choice.label);
      const row = fitLine(` ${marker}${keyBadge} ${label}  ${theme.muted(choice.detail)}`, safeWidth, focused);
      out.push(focused ? theme.selectedBg(row) : row);
    }
    out.push("");
    if (this.submitting) {
      out.push(line(theme.accent("Sending decision…")));
    } else if (this.error) {
      out.push(...paragraph(this.error, theme.error));
    } else {
      const keys = [keyHint("↑↓", "move"), keyHint("enter", "confirm"), keyHint("a/r", "approve/reject"), keyHint("esc", "reject")];
      out.push(line(keys.join("  ")));
    }
    out.push(border);
    return out;
  }

  private submit(decision: ChatApprovalDecision): void {
    if (this.submitting || this.closed) return;
    this.submitting = true;
    this.error = "";
    this.options.requestRender();
    void this.options.onDecide(decision).catch((err: unknown) => {
      if (this.closed) return;
      this.submitting = false;
      this.error = err instanceof Error ? err.message : "Could not send approval decision";
      this.options.requestRender();
    });
  }

  handleInput(data: string): void {
    if (this.submitting || this.closed) return;
    const kb = getKeybindings();
    if (kb.matches(data, "tui.select.up")) {
      this.selected = (this.selected - 1 + this.choices.length) % this.choices.length;
      this.options.requestRender();
      return;
    }
    if (kb.matches(data, "tui.select.down")) {
      this.selected = (this.selected + 1) % this.choices.length;
      this.options.requestRender();
      return;
    }
    if (kb.matches(data, "tui.select.confirm")) {
      this.submit(this.choices[this.selected]!.decision);
      return;
    }
    if (kb.matches(data, "tui.select.cancel") || matchesKey(data, "ctrl+c")) {
      this.submit("reject");
      return;
    }
    const lower = data.toLowerCase();
    const byKey = this.choices.find((choice) => choice.hotkey === lower);
    if (byKey) {
      this.submit(byKey.decision);
    }
  }
}

interface QuestionPromptOptions {
  request: ChatQuestionRequest;
  clean: (value: string) => string;
  requestRender: () => void;
  onSubmit: (answers: Record<string, ChatQuestionAnswer>) => Promise<void>;
  onCancel: () => Promise<void>;
}

/** Inline keyboard-accessible user.ask question prompt shown in the TUI editor slot. */
export class QuestionPromptComponent implements Component {
  readonly capturesViewportInput = true;
  private questionIndex = 0;
  private optionIndex = 0;
  private freeformText = "";
  private typingFreeform = false;
  private submitting = false;
  private error = "";
  private closed = false;
  private readonly selectedByQuestion = new Map<string, Set<string>>();
  private readonly freeformByQuestion = new Map<string, string>();

  constructor(private readonly options: QuestionPromptOptions) {
    const first = options.request.questions[0];
    if (first && (!first.options || first.options.length === 0)) {
      this.typingFreeform = true;
    }
  }

  invalidate(): void {}

  close(): void {
    this.closed = true;
  }

  private currentQuestion() {
    return this.options.request.questions[this.questionIndex];
  }

  private allowsFreeform(): boolean {
    const q = this.currentQuestion();
    if (!q) return false;
    return q.allowFreeformInput !== false || !q.options?.length;
  }

  private optionCount(): number {
    const q = this.currentQuestion();
    if (!q) return 0;
    return (q.options?.length ?? 0) + (this.allowsFreeform() ? 1 : 0);
  }

  render(width: number): string[] {
    const safeWidth = Math.max(12, width);
    const inner = Math.max(1, safeWidth - 2);
    const { request, clean } = this.options;
    const q = this.currentQuestion();
    const border = theme.accent("─".repeat(safeWidth));
    const line = (text: string) => fitLine(` ${text}`, safeWidth);
    const paragraph = (text: string, style = theme.muted) =>
      wrapTextWithAnsi(clean(text), inner).map((part) => line(style(part)));

    const step = request.questions.length > 1 ? ` (${this.questionIndex + 1}/${request.questions.length})` : "";
    const out: string[] = [
      border,
      line(`${theme.bold(theme.accent("QUESTION"))}${theme.dim(step)}  ${theme.bold(theme.text(clean(request.title)))}`),
    ];
    if (q) {
      if (q.header) out.push(line(theme.dim(clean(q.header))));
      out.push(...paragraph(q.question, theme.text));
      out.push("");
      const selectedSet = this.selectedByQuestion.get(q.id) ?? new Set<string>();
      const opts = q.options ?? [];
      for (let i = 0; i < opts.length; i++) {
        const opt = opts[i]!;
        const focused = !this.typingFreeform && i === this.optionIndex;
        const checked = selectedSet.has(opt.label);
        const marker = focused ? theme.accent("→ ") : "  ";
        const box = q.multiSelect ? (checked ? "[x] " : "[ ] ") : (checked ? "(*) " : "( ) ");
        const rec = opt.recommended ? theme.success(" (Recommended)") : "";
        const desc = opt.description ? ` — ${clean(opt.description)}` : "";
        const label = focused ? theme.bold(theme.accent(clean(opt.label))) : theme.text(clean(opt.label));
        const row = fitLine(` ${marker}${box}${label}${rec}${theme.muted(desc)}`, safeWidth, focused);
        out.push(focused ? theme.selectedBg(row) : row);
      }
      if (this.allowsFreeform()) {
        const focused = this.typingFreeform || this.optionIndex === opts.length;
        const marker = focused ? theme.accent("→ ") : "  ";
        const text = this.freeformText || (this.typingFreeform ? "" : "Type a custom answer…");
        const cursor = this.typingFreeform ? theme.accent("▏") : "";
        const style = this.freeformText ? theme.text : theme.dim;
        const row = fitLine(` ${marker}Other: ${style(clean(text))}${cursor}`, safeWidth, focused);
        out.push(focused ? theme.selectedBg(row) : row);
      }
    }
    out.push("");
    if (this.submitting) {
      out.push(line(theme.accent("Submitting answer…")));
    } else if (this.error) {
      out.push(...paragraph(this.error, theme.error));
    } else {
      const hint = this.typingFreeform
        ? [keyHint("enter", "submit"), keyHint("esc", "cancel")]
        : q?.multiSelect
          ? [keyHint("↑↓", "move"), keyHint("space", "toggle"), keyHint("enter", "next/submit"), keyHint("esc", "cancel")]
          : [keyHint("↑↓", "move"), keyHint("enter", "select"), keyHint("esc", "cancel")];
      out.push(line(visibleWidth(hint.join("  ")) <= inner ? hint.join("  ") : hint.slice(-2).join("  ")));
    }
    out.push(border);
    return out;
  }

  private advanceOrSubmit(): void {
    const q = this.currentQuestion();
    if (!q) return;
    const opts = q.options ?? [];
    const selected = this.selectedByQuestion.get(q.id) ?? new Set<string>();
    if (this.typingFreeform) {
      if (this.freeformText.trim()) {
        this.freeformByQuestion.set(q.id, this.freeformText.trim());
      }
    } else if (!q.multiSelect && this.optionIndex < opts.length) {
      selected.clear();
      selected.add(opts[this.optionIndex]!.label);
      this.selectedByQuestion.set(q.id, selected);
    }

    if (this.questionIndex + 1 < this.options.request.questions.length) {
      this.questionIndex += 1;
      this.optionIndex = 0;
      const next = this.currentQuestion();
      this.freeformText = next ? (this.freeformByQuestion.get(next.id) ?? "") : "";
      this.typingFreeform = Boolean(next && (!next.options || next.options.length === 0));
      this.options.requestRender();
      return;
    }

    const answers: Record<string, ChatQuestionAnswer> = {};
    for (const item of this.options.request.questions) {
      const chosen = [...(this.selectedByQuestion.get(item.id) ?? [])];
      const free = this.freeformByQuestion.get(item.id);
      answers[item.id] = {
        selected: chosen,
        ...(free ? { freeText: free } : {}),
        skipped: chosen.length === 0 && !free,
      };
    }
    this.submitting = true;
    this.error = "";
    this.options.requestRender();
    void this.options.onSubmit(answers).catch((err: unknown) => {
      if (this.closed) return;
      this.submitting = false;
      this.error = err instanceof Error ? err.message : "Could not submit answer";
      this.options.requestRender();
    });
  }

  private cancel(): void {
    if (this.submitting || this.closed) return;
    this.submitting = true;
    this.error = "";
    this.options.requestRender();
    void this.options.onCancel().catch((err: unknown) => {
      if (this.closed) return;
      this.submitting = false;
      this.error = err instanceof Error ? err.message : "Could not cancel question";
      this.options.requestRender();
    });
  }

  handleInput(data: string): void {
    if (this.submitting || this.closed) return;
    const q = this.currentQuestion();
    if (!q) return;
    const kb = getKeybindings();
    const opts = q.options ?? [];
    const count = this.optionCount();

    if (kb.matches(data, "tui.select.cancel") || matchesKey(data, "ctrl+c")) {
      this.cancel();
      return;
    }

    if (this.typingFreeform) {
      if (kb.matches(data, "tui.select.confirm")) {
        this.advanceOrSubmit();
        return;
      }
      if (kb.matches(data, "tui.select.up") && opts.length > 0) {
        this.typingFreeform = false;
        this.optionIndex = opts.length - 1;
        this.options.requestRender();
        return;
      }
      if (data === "\x7f" || data === "\b") {
        this.freeformText = this.freeformText.slice(0, -1);
        this.options.requestRender();
        return;
      }
      if (data.length > 0 && !data.startsWith("\x1b") && !hasControlChars(data)) {
        this.freeformText += data;
        this.options.requestRender();
      }
      return;
    }

    if (kb.matches(data, "tui.select.up") && count > 0) {
      this.optionIndex = (this.optionIndex - 1 + count) % count;
      this.options.requestRender();
      return;
    }
    if (kb.matches(data, "tui.select.down") && count > 0) {
      this.optionIndex = (this.optionIndex + 1) % count;
      this.options.requestRender();
      return;
    }
    if (data === " " && q.multiSelect && this.optionIndex < opts.length) {
      const label = opts[this.optionIndex]!.label;
      const set = this.selectedByQuestion.get(q.id) ?? new Set<string>();
      if (set.has(label)) set.delete(label);
      else set.add(label);
      this.selectedByQuestion.set(q.id, set);
      this.options.requestRender();
      return;
    }
    if (kb.matches(data, "tui.select.confirm")) {
      if (this.allowsFreeform() && this.optionIndex === opts.length) {
        this.typingFreeform = true;
        this.options.requestRender();
        return;
      }
      this.advanceOrSubmit();
    }
  }
}
