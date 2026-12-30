import { existsSync, readFileSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { Readable } from "node:stream";
import {
  Container,
  Editor,
  Loader,
  Markdown,
  ProcessTerminal,
  ScrollView,
  Spacer,
  Text,
  TuiAltScreen,
  VStack,
  matchesKey,
  truncateToWidth,
  visibleWidth,
  type AutocompleteItem,
  type Component,
  type ProgramStatus,
  type TUI,
} from "@earendil-works/pi-tui";
import type {
  ChatContextUsage,
  ChatMode,
  ChatRuntimeMode,
  ChatToolEvent,
} from "./chat-gateway.js";
import {
  DynamicBorder,
  createEditorTheme,
  createMarkdownTheme,
  keyHint,
  renderJaitLogoLines,
  theme,
} from "./tui-theme.js";

export interface ChatTuiContext {
  sessionId: string;
  provider?: string;
  providerLabel?: string;
  model?: string;
  modelLabel?: string;
  reasoningEffort?: string;
  resolvedProvider?: string;
  resolvedModel?: string;
  resolvedEffort?: string;
  mode: ChatMode;
  runtimeMode: ChatRuntimeMode;
  gatewayUrl?: string;
  role?: "gateway" | "node";
  nodeMode?: "background" | "session";
  nodeState?: "connecting" | "connected" | "disconnected" | "error";
  version?: string;
  skillCount?: number;
  contextUsage?: ChatContextUsage;
}

export interface ChatTuiOptions {
  context: ChatTuiContext;
  clean: (text: string) => string;
  completions: (prefix: string) => Promise<AutocompleteItem[]>;
  interrupt: () => void;
  onExit?: () => void;
  onOpenProviders?: () => void;
  onCycleEffort?: () => void;
}

export interface ChatTuiHandle {
  readonly tui: TUI;
  readonly input: Readable;
  start(): void;
  reportProgramStatus(status: Omit<ProgramStatus, "app">): void;
  close(): void;
  prompt(value: Partial<ChatTuiContext>): void;
  updateContext(patch: Partial<ChatTuiContext>): void;
  status(value: string, kind?: "muted" | "success" | "warning" | "error"): void;
  banner(title: string, lines: string[], variant?: "info" | "warning" | "error"): void;
  begin(message: string): void;
  updateActivity(value: string): void;
  updateThinking(value: string): void;
  recordTool(event: ChatToolEvent): void;
  preview(value: string): void;
  finish(): void;
  showSelector(
    create: (done: () => void) => { component: Component; focus: Component; onClose?: () => void },
  ): void;
  clearTranscript(): void;
  isSelectorOpen(): boolean;
}

function formatCwd(cwd: string): string {
  const home = process.env.HOME || process.env.USERPROFILE;
  if (!home) return cwd;
  const resolvedCwd = resolve(cwd);
  const resolvedHome = resolve(home);
  const rel = relative(resolvedHome, resolvedCwd);
  const insideHome = rel === "" || (rel !== ".." && !rel.startsWith(`..${sep}`) && !isAbsolute(rel));
  if (!insideHome) return cwd;
  return rel === "" ? "~" : `~${sep}${rel}`;
}

function detectGitBranch(cwd: string): string | undefined {
  let current = resolve(cwd);
  for (let depth = 0; depth < 12; depth++) {
    const headPath = join(current, ".git", "HEAD");
    if (existsSync(headPath)) {
      try {
        const content = readFileSync(headPath, "utf8").trim();
        if (content.startsWith("ref: refs/heads/")) {
          return content.slice("ref: refs/heads/".length);
        }
        if (/^[0-9a-f]{7,40}$/i.test(content)) {
          return content.slice(0, 7);
        }
      } catch {
        return undefined;
      }
      return undefined;
    }
    const parent = dirname(current);
    if (parent === current) break;
    current = parent;
  }
  return undefined;
}

function formatTokenCount(count: number): string {
  if (count < 1_000) return String(Math.round(count));
  if (count < 10_000) return `${(count / 1_000).toFixed(1)}k`;
  if (count < 1_000_000) return `${Math.round(count / 1_000)}k`;
  if (count < 10_000_000) return `${(count / 1_000_000).toFixed(1)}M`;
  return `${Math.round(count / 1_000_000)}M`;
}

class ToolEntryComponent extends Container {
  private readonly lineText: Text;
  private readonly detailText: Text;
  private expanded = false;
  private toolName: string;
  private phase: "start" | "result" = "start";
  private ok = true;
  private detail = "";

  constructor(toolName: string, expanded: boolean) {
    super();
    this.toolName = toolName;
    this.expanded = expanded;
    this.lineText = new Text("", 1, 0);
    this.detailText = new Text("", 3, 0);
    this.addChild(this.lineText);
    this.addChild(this.detailText);
    this.sync();
  }

  update(event: ChatToolEvent): void {
    this.toolName = event.tool || this.toolName;
    this.phase = event.phase;
    if (event.ok !== undefined) this.ok = event.ok;
    if (event.message) this.detail = event.message;
    this.sync();
  }

  setExpanded(expanded: boolean): void {
    this.expanded = expanded;
    this.sync();
  }

  private sync(): void {
    if (this.phase === "start") {
      this.lineText.setText(`${theme.cyan("▸")} ${theme.text(this.toolName)} ${theme.dim("running…")}`);
      this.detailText.setText("");
      return;
    }
    const icon = this.ok ? theme.success("✓") : theme.error("✗");
    const suffix = !this.expanded && this.detail ? theme.dim(` · ${this.detail.slice(0, 72)}`) : "";
    this.lineText.setText(`${icon} ${theme.muted(this.toolName)}${suffix}`);
    this.detailText.setText(this.expanded && this.detail ? theme.dim(this.detail) : "");
  }
}

class ThinkingBlockComponent extends Container {
  private readonly text = new Text("", 1, 0);
  private content = "";
  private visible: boolean;

  constructor(visible: boolean) {
    super();
    this.visible = visible;
    this.addChild(this.text);
  }

  setContent(content: string): void {
    this.content = content;
    this.sync();
  }

  setVisible(visible: boolean): void {
    this.visible = visible;
    this.sync();
  }

  private sync(): void {
    if (!this.content) {
      this.text.setText("");
      return;
    }
    if (!this.visible) {
      const lines = this.content.split("\n").length;
      this.text.setText(theme.dim(`▸ Thinking (${lines} ${lines === 1 ? "line" : "lines"} · ctrl+t to expand)`));
      return;
    }
    const preview = this.content
      .split("\n")
      .map((line) => theme.italic(theme.thinking(`│ ${line}`)))
      .join("\n");
    this.text.setText(`${theme.dim("▾ Thinking")}\n${preview}`);
  }
}

export function createChatTui({
  context: initialContext,
  clean,
  completions,
  interrupt,
  onExit,
  onOpenProviders,
  onCycleEffort,
}: ChatTuiOptions): ChatTuiHandle {
  let context: ChatTuiContext = { ...initialContext };
  const terminal = new ProcessTerminal();
  const tui = new TuiAltScreen(terminal, true, undefined, {
    mouse: true,
    wheelScrollLines: "auto",
    scrollToEndIndicator: () => theme.bold(theme.cyan(" ↓ Jump to bottom ")),
  });
  const input = new Readable({ objectMode: true, read() {} });
  const markdownTheme = createMarkdownTheme();

  const headerContainer = new Container();
  const transcript = new Container();
  const documentContainer = new Container();
  documentContainer.addChild(headerContainer);
  documentContainer.addChild(transcript);

  const scrollView = new ScrollView(documentContainer, {
    follow: "end",
    primary: true,
    scrollbar: "auto",
    scrollbarTrackStyle: theme.dim,
    scrollbarThumbStyle: theme.muted,
  });

  const statusArea = new Container();
  const editorContainer = new Container();
  const editor = new Editor(tui, createEditorTheme(theme.cyan), { paddingX: 1, autocompleteMaxVisible: 8 });
  editorContainer.addChild(editor);

  const loader = new Loader(tui, theme.cyan, theme.muted, "Working…");
  loader.stop();

  let working = false;
  let expandedHelp = false;
  let showThinking = false;
  let response: Markdown | undefined;
  let responseText = "";
  let currentThinking: ThinkingBlockComponent | undefined;
  let currentToolsContainer: Container | undefined;
  const activeToolEntries = new Map<string, ToolEntryComponent>();
  const allToolEntries: ToolEntryComponent[] = [];
  const allThinkingBlocks: ThinkingBlockComponent[] = [];

  let activeSelectorCleanup: (() => void) | undefined;
  let lastEmptyCtrlC = 0;

  const gitBranch = detectGitBranch(process.cwd());
  const cwdLabel = formatCwd(process.cwd());

  const renderHeader = () => {
    headerContainer.clear();
    const [l1, l2, l3] = renderJaitLogoLines();
    const versionTag = context.version ? theme.dim(`v${context.version}`) : theme.dim("terminal");
    const compactHints = [
      keyHint("escape", "interrupt"),
      keyHint("ctrl+c/ctrl+d", "clear/exit"),
      keyHint("/", "commands"),
      keyHint("ctrl+p", "providers"),
      keyHint("ctrl+o", "more"),
    ].join(theme.dim(" · "));

    headerContainer.addChild(new Spacer(1));
    headerContainer.addChild(new Text(` ${l1}  ${theme.bold(theme.text("Jait"))} ${versionTag}`, 0, 0));
    headerContainer.addChild(new Text(` ${l2}  ${compactHints}`, 0, 0));
    headerContainer.addChild(
      new Text(` ${l3}  ${theme.dim("Press ctrl+o to show full startup help, connection details, and skills.")}`, 0, 0),
    );

    if (expandedHelp) {
      headerContainer.addChild(new Spacer(1));
      const shortcuts = [
        `${theme.accent("Shortcuts")}`,
        `  ${keyHint("/providers", "choose provider → model → mode (ctrl+p)")}`,
        `  ${keyHint("/model", "choose model for the current provider")}`,
        `  ${keyHint("/mode", "switch chat mode (agent/ask/plan/swarm) or runtime permissions")}`,
        `  ${keyHint("shift+tab", "cycle reasoning effort on supported models")}`,
        `  ${keyHint("/resume", "pick and resume an existing session")}`,
        `  ${keyHint("/new", "start a fresh chat session")}`,
        `  ${keyHint("/skills", "list enabled Jait skills")}`,
        `  ${keyHint("/settings", "check or change the node connection mode")}`,
        `  ${keyHint("/trust", "manage trust for this folder")}`,
        `  ${keyHint("/logout", "clear saved sign-in session")}`,
        `  ${keyHint("ctrl+t", "toggle thinking blocks")}  ·  ${keyHint("ctrl+o", "collapse help & tool details")}`,
        `  ${keyHint("pgup/pgdn", "scroll transcript")}  ·  ${keyHint("ctrl+f", "search transcript")}`,
      ];
      headerContainer.addChild(new Text(shortcuts.join("\n"), 1, 0));
      const connLines: string[] = [];
      if (context.gatewayUrl) {
        connLines.push(`  Gateway   ${theme.text(clean(context.gatewayUrl))}`);
      }
      if (context.role) {
        const nodeDetail = context.role === "node"
          ? `node (${context.nodeState ?? "connected"})`
          : "local gateway";
        connLines.push(`  Mode      ${theme.text(nodeDetail)}`);
      }
      if (typeof context.skillCount === "number") {
        connLines.push(`  Skills    ${theme.text(String(context.skillCount))} enabled`);
      }
      if (connLines.length > 0) {
        headerContainer.addChild(new Spacer(1));
        headerContainer.addChild(new Text(`${theme.accent("Connection")}\n${connLines.join("\n")}`, 1, 0));
      }
    }

    headerContainer.addChild(new Spacer(1));
  };

  const updateEditorBorder = () => {
    const effort = context.reasoningEffort ?? context.resolvedEffort;
    editor.borderColor = effort ? theme.effortColor(effort) : theme.cyan;
  };

  const formatRightModelSummary = (): string => {
    const singleLine = (text: string) => clean(text).replace(/\s+/gu, " ").trim();
    const activeProvider = context.providerLabel ?? context.provider ?? context.resolvedProvider;
    const activeModel = context.modelLabel ?? context.model ?? context.resolvedModel;
    const activeEffort = context.reasoningEffort ?? context.resolvedEffort;

    if (!activeProvider && !activeModel) {
      return "gateway default";
    }
    const base = activeProvider && activeModel
      ? `(${singleLine(activeProvider)}) ${singleLine(activeModel)}`
      : singleLine(activeModel ?? activeProvider ?? "gateway default");
    return activeEffort ? `${base} · ${singleLine(activeEffort)}` : base;
  };

  const footer: Component = {
    invalidate() {},
    render(width: number) {
      const safeWidth = Math.max(10, width);
      const singleLine = (text: string) => clean(text).replace(/\s+/gu, " ").trim();

      // Line 1: ~/project (branch) · node
      const branchPart = gitBranch ? ` (${gitBranch})` : "";
      let nodePart = "";
      if (context.role === "node") {
        const dot = context.nodeState === "connected"
          ? theme.success("●")
          : context.nodeState === "error" || context.nodeState === "disconnected"
            ? theme.warning("●")
            : theme.cyan("●");
        const label = context.nodeState === "disconnected"
          ? "reconnecting"
          : context.nodeState === "connecting"
            ? "connecting"
            : context.nodeMode === "background" ? "background node" : "session node";
        nodePart = `  ${dot} ${theme.dim(label)}`;
      }
      const line1Raw = `${theme.dim(singleLine(cwdLabel + branchPart))}${nodePart}`;
      const line1 = truncateToWidth(line1Raw, safeWidth);

      // Line 2: left = context % + session + non-default modes; right = (provider) model · effort
      const leftParts: string[] = [];
      if (context.contextUsage && context.contextUsage.limit > 0) {
        const pct = context.contextUsage.ratio * 100;
        const text = `${pct.toFixed(1)}%/${formatTokenCount(context.contextUsage.limit)}`;
        leftParts.push(
          pct > 90 ? theme.error(text) : pct > 70 ? theme.warning(text) : theme.dim(text),
        );
      }
      const shortSession = clean(context.sessionId).slice(0, 12);
      if (shortSession) {
        leftParts.push(theme.dim(`#${shortSession}`));
      }
      if (context.mode !== "agent") {
        leftParts.push(theme.warning(context.mode));
      }
      if (context.runtimeMode === "full-access") {
        leftParts.push(theme.warning("full-access"));
      }
      const leftStr = leftParts.join(theme.dim(" · "));

      const rightText = formatRightModelSummary();
      const effort = context.reasoningEffort ?? context.resolvedEffort;
      const rightStyled = effort
        ? theme.dim(rightText.slice(0, rightText.lastIndexOf(" · "))) +
          theme.dim(" · ") +
          theme.effortColor(effort)(rightText.slice(rightText.lastIndexOf(" · ") + 3))
        : theme.dim(rightText);

      const minGap = 2;
      const leftWidth = visibleWidth(leftStr);
      const maxRightWidth = Math.max(0, safeWidth - leftWidth - minGap);
      const rightClamped = maxRightWidth > 0 ? truncateToWidth(rightStyled, maxRightWidth) : "";
      const rightWidth = visibleWidth(rightClamped);
      const gap = Math.max(0, safeWidth - leftWidth - rightWidth);
      const line2 = rightWidth > 0
        ? `${leftStr}${" ".repeat(gap)}${rightClamped}`
        : truncateToWidth(leftStr, safeWidth);

      return [line1, line2];
    },
  };

  const rootLayout = new VStack([
    { component: scrollView, grow: 1, shrink: 1, minSize: 1 },
    statusArea,
    editorContainer,
    footer,
  ]);
  tui.setLayoutRoot(rootLayout);
  tui.setFocus(editor);
  renderHeader();
  updateEditorBorder();

  editor.setAutocompleteProvider({
    triggerCharacters: ["/"],
    async getSuggestions(lines, cursorLine, cursorCol) {
      const prefix = lines[cursorLine]?.slice(0, cursorCol) ?? "";
      if (cursorLine !== 0 || !/^\/(?:[a-z0-9-]*|skill\s+[a-z0-9-]*)$/iu.test(prefix)) return null;
      const items = await completions(prefix);
      return items.length ? { items, prefix } : null;
    },
    applyCompletion(lines, cursorLine, cursorCol, item, prefix) {
      const index = cursorCol - prefix.length;
      const line = lines[cursorLine] ?? "";
      const insert = `${item.value}${line[cursorCol] === " " ? "" : " "}`;
      const updated = [...lines];
      updated[cursorLine] = `${line.slice(0, index)}${insert}${line.slice(cursorCol)}`;
      return { lines: updated, cursorLine, cursorCol: index + insert.length };
    },
  });

  editor.onSubmit = (message) => {
    const trimmed = message.trim();
    if (trimmed) editor.addToHistory(trimmed);
    editor.disableSubmit = true;
    input.push(message);
  };

  const restoreEditor = () => {
    activeSelectorCleanup = undefined;
    editor.disableSubmit = false;
    editorContainer.clear();
    editorContainer.addChild(editor);
    tui.setFocus(editor);
    tui.requestRender();
  };

  tui.addInputListener((key) => {
    // When a selector is open inside editorContainer, let it own all keys.
    if (activeSelectorCleanup) return undefined;

    if (matchesKey(key, "ctrl+c")) {
      if (working) {
        interrupt();
        return { consume: true };
      }
      if (!editor.disableSubmit && editor.getText()) {
        editor.setText("");
        lastEmptyCtrlC = 0;
        tui.requestRender();
        return { consume: true };
      }
      const now = Date.now();
      if (now - lastEmptyCtrlC < 1500) {
        (onExit ?? interrupt)();
      } else {
        lastEmptyCtrlC = now;
        tui.flash(theme.muted("Press Ctrl+C again to exit (or Ctrl+D)"), 1500);
      }
      return { consume: true };
    }

    if (matchesKey(key, "escape") && working && !editor.isShowingAutocomplete()) {
      interrupt();
      return { consume: true };
    }

    if (matchesKey(key, "ctrl+d") && !editor.getText() && !editor.disableSubmit && !working) {
      (onExit ?? interrupt)();
      return { consume: true };
    }

    if (matchesKey(key, "ctrl+p") && !working && !editor.disableSubmit && onOpenProviders) {
      onOpenProviders();
      return { consume: true };
    }

    if (matchesKey(key, "shift+tab") && !working && !editor.disableSubmit && !editor.isShowingAutocomplete() && onCycleEffort) {
      onCycleEffort();
      return { consume: true };
    }

    if (matchesKey(key, "ctrl+o")) {
      expandedHelp = !expandedHelp;
      renderHeader();
      for (const entry of allToolEntries) entry.setExpanded(expandedHelp);
      tui.requestRender();
      return { consume: true };
    }

    if (matchesKey(key, "ctrl+t")) {
      showThinking = !showThinking;
      for (const block of allThinkingBlocks) block.setVisible(showThinking);
      tui.flash(theme.muted(showThinking ? "Thinking blocks expanded" : "Thinking blocks collapsed"), 1200);
      tui.requestRender();
      return { consume: true };
    }

    return undefined;
  });

  const preview = (value: string) => {
    responseText = value;
    if (!response && value) {
      response = new Markdown("", 1, 0, markdownTheme, undefined, { renderLatex: false });
      transcript.addChild(response);
    }
    response?.setText(value);
    scrollView.scrollToEnd();
    tui.requestRender();
  };

  const finish = () => {
    if (response && !responseText) transcript.removeChild(response);
    if (response && responseText) transcript.addChild(new Spacer(1));
    response = undefined;
    responseText = "";
    currentThinking = undefined;
    currentToolsContainer = undefined;
    activeToolEntries.clear();
    working = false;
    loader.stop();
    statusArea.clear();
    editor.disableSubmit = false;
    tui.requestRender();
  };

  return {
    tui,
    input,
    start() {
      terminal.setTitle(`Jait — ${basename(process.cwd())}`);
      tui.start();
    },
    reportProgramStatus(status: Omit<ProgramStatus, "app">) {
      terminal.setProgramStatus({ ...status, app: "jait" });
    },
    close() {
      activeSelectorCleanup?.();
      activeSelectorCleanup = undefined;
      loader.stop();
      input.push(null);
      tui.stop();
    },
    prompt(patch) {
      context = { ...context, ...patch };
      updateEditorBorder();
      editor.disableSubmit = false;
      tui.requestRender();
    },
    updateContext(patch) {
      const headerNeedsRefresh = patch.skillCount !== undefined || patch.nodeState !== undefined || patch.version !== undefined;
      context = { ...context, ...patch };
      updateEditorBorder();
      if (headerNeedsRefresh && expandedHelp) renderHeader();
      tui.requestRender();
    },
    status(value, kind = "muted") {
      const color = kind === "error"
        ? theme.error
        : kind === "warning"
          ? theme.warning
          : kind === "success"
            ? theme.success
            : theme.muted;
      transcript.addChild(new Text(color(value), 1, 0));
      scrollView.scrollToEnd();
      tui.requestRender();
    },
    banner(title, lines, variant = "info") {
      const borderColor = variant === "error"
        ? theme.error
        : variant === "warning"
          ? theme.warning
          : theme.accent;
      const box = new Container();
      box.addChild(new DynamicBorder(borderColor));
      box.addChild(new Text(theme.bold(borderColor(title)), 1, 0));
      for (const line of lines) {
        box.addChild(new Text(theme.text(line), 1, 0));
      }
      box.addChild(new DynamicBorder(borderColor));
      box.addChild(new Spacer(1));
      transcript.addChild(box);
      scrollView.scrollToEnd();
      tui.requestRender();
    },
    begin(message) {
      transcript.addChild(new Text(theme.text(clean(message)), 1, 1, theme.userBg));
      transcript.addChild(new Spacer(1));
      currentThinking = undefined;
      currentToolsContainer = undefined;
      activeToolEntries.clear();
      working = true;
      loader.setMessage("Working… · Esc to cancel");
      statusArea.clear();
      statusArea.addChild(loader);
      loader.start();
      scrollView.scrollToEnd();
      tui.requestRender();
    },
    updateActivity(value) {
      loader.setMessage(value);
      tui.requestRender();
    },
    updateThinking(value) {
      if (!value) return;
      if (!currentThinking) {
        currentThinking = new ThinkingBlockComponent(showThinking);
        allThinkingBlocks.push(currentThinking);
        transcript.addChild(currentThinking);
      }
      currentThinking.setContent(value);
      scrollView.scrollToEnd();
      tui.requestRender();
    },
    recordTool(event) {
      if (!currentToolsContainer) {
        currentToolsContainer = new Container();
        transcript.addChild(currentToolsContainer);
        transcript.addChild(new Spacer(1));
      }
      let entry = activeToolEntries.get(event.callId);
      if (!entry) {
        entry = new ToolEntryComponent(event.tool, expandedHelp);
        activeToolEntries.set(event.callId, entry);
        allToolEntries.push(entry);
        currentToolsContainer.addChild(entry);
      }
      entry.update(event);
      scrollView.scrollToEnd();
      tui.requestRender();
    },
    preview,
    finish,
    showSelector(create) {
      activeSelectorCleanup?.();
      let closed = false;
      const done = () => {
        if (closed) return;
        closed = true;
        restoreEditor();
      };
      const { component, focus, onClose } = create(done);
      activeSelectorCleanup = () => {
        if (closed) return;
        closed = true;
        onClose?.();
        restoreEditor();
      };
      editorContainer.clear();
      editorContainer.addChild(component);
      tui.setFocus(focus);
      tui.requestRender();
    },
    clearTranscript() {
      transcript.clear();
      allToolEntries.length = 0;
      allThinkingBlocks.length = 0;
      tui.resetTextSelection();
      tui.requestRender();
    },
    isSelectorOpen() {
      return activeSelectorCleanup !== undefined;
    },
  };
}
