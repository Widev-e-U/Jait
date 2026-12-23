import {
  Container,
  Input,
  ProcessTerminal,
  Spacer,
  Text,
  TuiAltScreen,
  VStack,
  decodePrintableKey,
  getKeybindings,
  matchesKey,
  type Component,
  type Focusable,
} from "@earendil-works/pi-tui";
import { DynamicBorder, keyHint, renderJaitLogoLines, theme } from "./tui-theme.js";

export interface TuiChoiceOption {
  label: string;
  description?: string;
}

export interface TuiChooseOptions {
  title: string;
  subtitle?: string;
  note?: string;
  choices: (string | TuiChoiceOption)[];
  initialIndex?: number;
  signal?: AbortSignal;
}

export interface TuiInputOptions {
  title: string;
  subtitle?: string;
  placeholder?: string;
  defaultValue?: string;
  secret?: boolean;
  hint?: string;
  validate?: (value: string) => string | undefined;
  signal?: AbortSignal;
}

export interface TuiTrustOptions {
  projectPath: string;
  gatewayLabel?: string;
  signal?: AbortSignal;
}

export type TuiTrustResult = "remember" | "once" | "deny";

export interface TerminalPromptUi {
  choose: (options: TuiChooseOptions) => Promise<number>;
  input: (options: TuiInputOptions) => Promise<string>;
  trustFolder: (options: TuiTrustOptions) => Promise<TuiTrustResult>;
}

function buildBrandHeader(subtitle?: string): Container {
  const header = new Container();
  const [l1, l2, l3] = renderJaitLogoLines();
  header.addChild(new Text(` ${l1}  ${theme.bold(theme.text("Jait"))}`, 0, 0));
  header.addChild(new Text(` ${l2}  ${theme.muted(subtitle ?? "Personal AI harness")}`, 0, 0));
  header.addChild(new Text(` ${l3}`, 0, 0));
  return header;
}

function runModalDialog<T>(
  createBody: (resolve: (value: T) => void, reject: (error: Error) => void, requestRender: () => void) => {
    component: Component;
    focus: Component;
  },
  signal?: AbortSignal,
): Promise<T> {
  if (signal?.aborted) {
    return Promise.reject(Object.assign(new Error("Input cancelled."), { cancelled: true }));
  }

  return new Promise<T>((resolve, reject) => {
    const terminal = new ProcessTerminal();
    const tui = new TuiAltScreen(terminal, true, undefined, { mouse: false });
    let settled = false;

    const cleanup = () => {
      signal?.removeEventListener("abort", onAbort);
      tui.stop();
    };
    const finish = (value: T) => {
      if (settled) return;
      settled = true;
      cleanup();
      resolve(value);
    };
    const cancel = () => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(Object.assign(new Error("Input cancelled."), { cancelled: true }));
    };
    const onAbort = () => cancel();
    signal?.addEventListener("abort", onAbort, { once: true });

    const { component, focus } = createBody(finish, (err) => {
      if (settled) return;
      settled = true;
      cleanup();
      reject(err);
    }, () => tui.requestRender());

    const wrapper = new VStack([
      new Spacer(1),
      component,
    ]);
    tui.setLayoutRoot(wrapper);
    tui.setFocus(focus);
    tui.addInputListener((key) => {
      if (matchesKey(key, "ctrl+c")) {
        cancel();
        return { consume: true };
      }
      return undefined;
    });
    tui.start();
  });
}

class ChoiceDialog extends Container {
  capturesViewportInput = true;
  private selectedIndex: number;
  private readonly list = new Container();
  private readonly items: TuiChoiceOption[];

  constructor(
    options: TuiChooseOptions,
    private readonly onConfirm: (index: number) => void,
    private readonly onCancel: () => void,
    private readonly onUpdate: () => void,
  ) {
    super();
    this.items = options.choices.map((entry) => (typeof entry === "string" ? { label: entry } : entry));
    this.selectedIndex = Math.max(0, Math.min(options.initialIndex ?? 0, Math.max(0, this.items.length - 1)));

    this.addChild(buildBrandHeader(options.subtitle));
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder(theme.cyan));
    this.addChild(new Spacer(1));
    this.addChild(new Text(theme.bold(theme.text(options.title)), 1, 0));
    if (options.note) {
      this.addChild(new Spacer(1));
      this.addChild(new Text(theme.muted(options.note), 1, 0));
    }
    this.addChild(new Spacer(1));
    this.addChild(this.list);
    this.addChild(new Spacer(1));
    this.addChild(new Text(
      `${keyHint("↑↓", "navigate")}  ${keyHint("enter", "confirm")}  ${keyHint("esc", "cancel")}`,
      1,
      0,
    ));
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder(theme.cyan));
    this.renderItems();
  }

  private renderItems(): void {
    this.list.clear();
    for (let index = 0; index < this.items.length; index++) {
      const item = this.items[index]!;
      const selected = index === this.selectedIndex;
      const prefix = selected ? theme.cyan("→ ") : "  ";
      const label = selected ? theme.bold(theme.accent(item.label)) : theme.text(item.label);
      this.list.addChild(new Text(`${prefix}${label}`, 1, 0));
      if (item.description) {
        this.list.addChild(new Text(`    ${theme.dim(item.description)}`, 1, 0));
      }
    }
  }

  handleInput(data: string): void {
    const kb = getKeybindings();
    if (kb.matches(data, "tui.select.up") || data === "k") {
      this.selectedIndex = this.selectedIndex === 0 ? this.items.length - 1 : this.selectedIndex - 1;
      this.renderItems();
      this.onUpdate();
    } else if (kb.matches(data, "tui.select.down") || data === "j") {
      this.selectedIndex = this.selectedIndex === this.items.length - 1 ? 0 : this.selectedIndex + 1;
      this.renderItems();
      this.onUpdate();
    } else if (kb.matches(data, "tui.select.confirm") || data === "\r" || data === "\n") {
      this.onConfirm(this.selectedIndex);
    } else if (kb.matches(data, "tui.select.cancel")) {
      this.onCancel();
    } else if (/^[1-9]$/.test(data)) {
      const idx = Number(data) - 1;
      if (idx >= 0 && idx < this.items.length) {
        this.selectedIndex = idx;
        this.renderItems();
        this.onUpdate();
        this.onConfirm(idx);
      }
    }
  }
}

class MaskedSecretInput implements Component, Focusable {
  focused = false;
  private value = "";

  constructor(
    private readonly placeholder: string | undefined,
    private readonly onSubmit: (value: string) => void,
    private readonly onCancel: () => void,
    private readonly onChange: () => void,
  ) {}

  getValue(): string {
    return this.value;
  }

  invalidate(): void {}

  render(_width: number): string[] {
    const masked = this.value.length > 0
      ? theme.text("•".repeat(this.value.length))
      : theme.dim(this.placeholder ?? "Enter secret…");
    const cursor = this.focused ? theme.cyan("▌") : "";
    return [` ${theme.cyan("›")} ${masked}${this.value.length > 0 ? cursor : ""}`];
  }

  handleInput(data: string): void {
    const kb = getKeybindings();
    if (kb.matches(data, "tui.select.cancel")) {
      this.onCancel();
      return;
    }
    if (kb.matches(data, "tui.select.confirm") || data === "\r" || data === "\n") {
      this.onSubmit(this.value);
      return;
    }
    if (data === "\x7f" || data === "\b" || kb.matches(data, "tui.editor.deleteCharBackward")) {
      if (this.value.length > 0) {
        this.value = this.value.slice(0, -1);
        this.onChange();
      }
      return;
    }
    if (data === "\x15") {
      if (this.value.length > 0) {
        this.value = "";
        this.onChange();
      }
      return;
    }
    // Accept printable text (including Kitty protocol keys and pasted tokens), ignoring control chars.
    const decoded = data.startsWith("\x1b") ? decodePrintableKey(data) : undefined;
    const clean = decoded ?? data.replace(/\x1b\[[0-9;]*[A-Za-z~]/g, "").replace(/[\x00-\x1f\x7f]/g, "");
    if (clean) {
      this.value += clean;
      this.onChange();
    }
  }
}

class InputDialog extends Container implements Focusable {
  capturesViewportInput = true;
  private _focused = false;
  private readonly inputControl: Input | MaskedSecretInput;
  private readonly errorText: Text;

  get focused(): boolean {
    return this._focused;
  }
  set focused(value: boolean) {
    this._focused = value;
    this.inputControl.focused = value;
  }

  constructor(
    options: TuiInputOptions,
    onConfirm: (value: string) => void,
    onCancel: () => void,
    private readonly onUpdate: () => void,
  ) {
    super();
    this.errorText = new Text("", 1, 0);

    const submit = (raw: string) => {
      const value = raw || options.defaultValue || "";
      const problem = options.validate?.(value);
      if (problem) {
        this.errorText.setText(theme.error(problem));
        this.onUpdate();
        return;
      }
      onConfirm(value);
    };

    if (options.secret) {
      this.inputControl = new MaskedSecretInput(options.placeholder, submit, onCancel, () => {
        this.errorText.setText("");
        this.onUpdate();
      });
    } else {
      const textInput = new Input({
        prompt: `${theme.cyan("›")} `,
        placeholder: options.placeholder ?? (options.defaultValue ? `Default: ${options.defaultValue}` : undefined),
        placeholderStyle: theme.dim,
      });
      if (options.defaultValue) {
        textInput.setValue(options.defaultValue);
      }
      textInput.onSubmit = submit;
      textInput.onEscape = onCancel;
      this.inputControl = textInput;
    }

    this.addChild(buildBrandHeader(options.subtitle));
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder(theme.cyan));
    this.addChild(new Spacer(1));
    this.addChild(new Text(theme.bold(theme.text(options.title)), 1, 0));
    if (options.hint) {
      this.addChild(new Text(theme.muted(options.hint), 1, 0));
    }
    this.addChild(new Spacer(1));
    this.addChild(this.inputControl);
    this.addChild(this.errorText);
    this.addChild(new Spacer(1));
    this.addChild(new Text(`${keyHint("enter", "confirm")}  ${keyHint("esc", "cancel")}`, 1, 0));
    this.addChild(new Spacer(1));
    this.addChild(new DynamicBorder(theme.cyan));
  }

  handleInput(data: string): void {
    this.inputControl.handleInput?.(data);
    this.onUpdate();
  }
}

export function canUseTerminalTui(): boolean {
  return process.stdin.isTTY === true && process.stdout.isTTY === true && process.env.TERM !== "dumb";
}

export function createTerminalPrompts(): TerminalPromptUi {
  return {
    choose(options) {
      return runModalDialog<number>(
        (resolve, reject, requestRender) => {
          const dialog = new ChoiceDialog(
            options,
            resolve,
            () => reject(Object.assign(new Error("Input cancelled."), { cancelled: true })),
            requestRender,
          );
          return { component: dialog, focus: dialog };
        },
        options.signal,
      );
    },
    input(options) {
      return runModalDialog<string>(
        (resolve, reject, requestRender) => {
          const dialog = new InputDialog(
            options,
            resolve,
            () => reject(Object.assign(new Error("Input cancelled."), { cancelled: true })),
            requestRender,
          );
          return { component: dialog, focus: dialog };
        },
        options.signal,
      );
    },
    async trustFolder({ projectPath, gatewayLabel, signal }) {
      const safePath = projectPath.replace(/[\p{Cc}\p{Bidi_Control}]/gu, (character) =>
        `\\u${character.codePointAt(0)!.toString(16).padStart(4, "0")}`);
      const index = await runModalDialog<number>(
        (resolve, _reject, requestRender) => {
          const dialog = new ChoiceDialog(
            {
              title: `Trust folder "${safePath}"?`,
              subtitle: gatewayLabel ? `Connected to ${gatewayLabel}` : "Folder access approval",
              note: "When you chat, Jait may read files in this folder and send their contents to your configured model providers.",
              choices: [
                {
                  label: "Yes, trust and remember this folder",
                  description: "Open chat now and skip this prompt next time in this folder",
                },
                {
                  label: "Yes, trust for this session only",
                  description: "Open chat now and ask again next time",
                },
                {
                  label: "No, exit",
                  description: "Leave without sharing this folder",
                },
              ],
              initialIndex: 0,
            },
            resolve,
            () => resolve(2),
            requestRender,
          );
          return { component: dialog, focus: dialog };
        },
        signal,
      );
      if (index === 0) return "remember";
      if (index === 1) return "once";
      return "deny";
    },
  };
}
